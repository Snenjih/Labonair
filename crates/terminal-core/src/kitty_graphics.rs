use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use image::ImageEncoder as _;

const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_STORED_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGE_PLACEMENTS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePlacement {
    pub id: u32,
    pub placement_id: u32,
    pub column: usize,
    pub line: usize,
    pub columns: usize,
    pub lines: usize,
    pub render_columns: usize,
    pub render_lines: usize,
    pub clip_top: usize,
    pub z: i32,
    pub png: Arc<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct KittyGraphics {
    images: BTreeMap<u32, Arc<Vec<u8>>>,
    placements: Vec<ImagePlacement>,
    upload: Option<Upload>,
    apc: ApcState,
    next_id: u32,
    cursor_advance: usize,
}

#[derive(Debug, Clone)]
struct Upload {
    id: u32,
    display: bool,
    placement: BTreeMap<u8, Vec<u8>>,
    format: u32,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(crate) struct PlacementContext {
    pub(crate) cursor: (usize, usize),
    pub(crate) cell_pixels: (u16, u16),
    pub(crate) columns: usize,
    pub(crate) lines: usize,
    pub(crate) history_size: usize,
    pub(crate) display_offset: usize,
}

#[derive(Debug, Clone, Default)]
enum ApcState {
    #[default]
    Ground,
    Escape,
    Apc(Vec<u8>),
    ApcEscape(Vec<u8>),
}

impl KittyGraphics {
    pub(crate) fn feed_byte(&mut self, byte: u8, context: PlacementContext) -> Option<Vec<u8>> {
        let state = std::mem::take(&mut self.apc);
        self.apc = match state {
            ApcState::Ground if byte == 0x1b => ApcState::Escape,
            ApcState::Ground => ApcState::Ground,
            ApcState::Escape if byte == b'_' => ApcState::Apc(Vec::new()),
            ApcState::Escape if byte == 0x1b => ApcState::Escape,
            ApcState::Escape => ApcState::Ground,
            ApcState::Apc(content) if byte == 0x1b => ApcState::ApcEscape(content),
            ApcState::Apc(mut content) => {
                if content.len() < MAX_IMAGE_BYTES + 512 {
                    content.push(byte);
                }
                ApcState::Apc(content)
            }
            ApcState::ApcEscape(content) if byte == b'\\' => {
                return self.command(&content, context);
            }
            ApcState::ApcEscape(mut content) => {
                if content.len() < MAX_IMAGE_BYTES + 512 {
                    content.push(0x1b);
                    content.push(byte);
                }
                ApcState::Apc(content)
            }
        };
        None
    }

    pub(crate) fn visible(
        &self,
        columns: usize,
        lines: usize,
        history_size: usize,
        display_offset: usize,
    ) -> Vec<ImagePlacement> {
        let viewport_start = history_size.saturating_sub(display_offset);
        self.placements
            .iter()
            .filter(|placement| {
                placement.column < columns
                    && placement.line < viewport_start.saturating_add(lines)
                    && placement.line.saturating_add(placement.lines) > viewport_start
            })
            .cloned()
            .map(|mut placement| {
                let viewport_end = viewport_start.saturating_add(lines);
                let placement_end = placement.line.saturating_add(placement.lines);
                let visible_start = placement.line.max(viewport_start);
                let visible_end = placement_end.min(viewport_end);
                placement.render_columns = placement.columns;
                placement.render_lines = placement.lines;
                placement.clip_top = visible_start - placement.line;
                placement.line = visible_start - viewport_start;
                placement.lines = visible_end - visible_start;
                placement.columns = placement.columns.min(columns - placement.column);
                placement
            })
            .collect()
    }

    pub(crate) fn take_cursor_advance(&mut self) -> usize {
        std::mem::take(&mut self.cursor_advance)
    }

    pub(crate) fn snapshot_bytes(
        &self,
        columns: usize,
        lines: usize,
        history_size: usize,
        max_bytes: usize,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut sent = std::collections::BTreeSet::new();
        for placement in self.visible(columns, lines, history_size, 0) {
            let placement_id = if placement.placement_id == 0 {
                String::new()
            } else {
                format!(",p={}", placement.placement_id)
            };
            let mut candidate = Vec::new();
            if !sent.contains(&placement.id) {
                let Some(png) = self.images.get(&placement.id) else {
                    continue;
                };
                let encoded = base64::engine::general_purpose::STANDARD.encode(png.as_slice());
                for (index, chunk) in encoded.as_bytes().chunks(4096).enumerate() {
                    let more = usize::from((index + 1) * 4096 < encoded.len());
                    if index == 0 {
                        candidate.extend_from_slice(
                            format!("\x1b_Ga=t,f=100,i={},m={more};", placement.id).as_bytes(),
                        );
                    } else {
                        candidate.extend_from_slice(format!("\x1b_Gm={more};").as_bytes());
                    }
                    candidate.extend_from_slice(chunk);
                    candidate.extend_from_slice(b"\x1b\\");
                }
            }
            candidate.extend_from_slice(
                format!(
                    "\x1b[{};{}H\x1b_Ga=p,i={},c={},r={},z={}{};\x1b\\",
                    placement.line + 1,
                    placement.column + 1,
                    placement.id,
                    placement.columns,
                    placement.lines,
                    placement.z,
                    placement_id
                )
                .as_bytes(),
            );
            if bytes.len().saturating_add(candidate.len()) <= max_bytes {
                bytes.extend_from_slice(&candidate);
                sent.insert(placement.id);
            }
        }
        bytes
    }

    fn command(&mut self, content: &[u8], context: PlacementContext) -> Option<Vec<u8>> {
        if content.first() != Some(&b'G') {
            return None;
        }
        let (control, payload) = split_byte(&content[1..], b';')
            .map_or((&content[1..], &[][..]), |(control, payload)| {
                (control, payload)
            });
        let values = parse_control(control)?;
        let action = values
            .get(&b'a')
            .and_then(|v| v.first())
            .copied()
            .unwrap_or(b't');
        let quiet = values
            .get(&b'q')
            .and_then(|v| std::str::from_utf8(v).ok()?.parse::<u8>().ok())
            .unwrap_or(0);
        let requested_id = number(&values, b'i').unwrap_or(0);
        let mut response = Vec::new();

        let direct = values.get(&b't').is_none_or(|medium| medium == b"d");
        if !direct && matches!(action, b'q' | b't' | b'T') {
            self.upload = None;
            if quiet < 2 {
                let id = if requested_id != 0 {
                    format!("i={requested_id}")
                } else {
                    String::new()
                };
                response.extend_from_slice(
                    format!("\x1b_G{id};ENOTSUPPORTED:only direct transmission is supported\x1b\\")
                        .as_bytes(),
                );
            }
            return Some(response);
        }

        if action == b'q' {
            if quiet == 0 {
                let id = (requested_id != 0).then(|| format!("i={requested_id};"));
                response.extend_from_slice(
                    format!("\x1b_G{}OK\x1b\\", id.unwrap_or_else(|| ";".to_owned())).as_bytes(),
                );
            }
            return Some(response);
        }
        if action == b'd' {
            self.upload = None;
            match values
                .get(&b'd')
                .and_then(|v| v.first())
                .copied()
                .unwrap_or(b'a')
            {
                b'a' | b'A' => {
                    let start = context.history_size.saturating_sub(context.display_offset);
                    let end = start.saturating_add(context.lines);
                    self.placements
                        .retain(|p| p.line >= end || p.line.saturating_add(p.lines) <= start);
                    if values.get(&b'd').is_some_and(|value| value == b"A") {
                        self.images.retain(|id, _| {
                            self.placements.iter().any(|placement| placement.id == *id)
                        });
                    }
                }
                b'i' | b'I' => {
                    let placement_id = number::<u32>(&values, b'p').unwrap_or(0);
                    self.placements.retain(|p| {
                        p.id != requested_id
                            || (placement_id != 0 && p.placement_id != placement_id)
                    });
                    if values.get(&b'd').is_some_and(|value| value == b"I")
                        && !self.placements.iter().any(|p| p.id == requested_id)
                    {
                        self.images.remove(&requested_id);
                    }
                }
                b'c' | b'C' => self.placements.retain(|p| {
                    !(context.cursor.0 >= p.column
                        && context.cursor.0 < p.column + p.columns
                        && context.history_size.saturating_add(context.cursor.1) >= p.line
                        && context.history_size.saturating_add(context.cursor.1) < p.line + p.lines)
                }),
                _ => {}
            }
            return Some(response);
        }

        let more = values.get(&b'm').is_some_and(|v| v == b"1");
        if action == b'p' {
            self.cursor_advance = self.place(requested_id, &values, context);
            return Some(response);
        }
        if action != b't' && action != b'T' {
            return Some(response);
        }

        let mut upload = if more {
            if let Some(upload) = self.upload.take() {
                upload
            } else {
                Upload {
                    id: self.image_id(requested_id),
                    display: action == b'T',
                    placement: values.clone(),
                    format: number(&values, b'f').unwrap_or(32),
                    width: number(&values, b's').unwrap_or(0),
                    height: number(&values, b'v').unwrap_or(0),
                    bytes: Vec::new(),
                }
            }
        } else if let Some(upload) = self.upload.take() {
            upload
        } else {
            Upload {
                id: self.image_id(requested_id),
                display: action == b'T',
                placement: values.clone(),
                format: number(&values, b'f').unwrap_or(32),
                width: number(&values, b's').unwrap_or(0),
                height: number(&values, b'v').unwrap_or(0),
                bytes: Vec::new(),
            }
        };
        if !payload.is_empty() {
            upload.bytes.extend_from_slice(payload);
        }
        if upload.bytes.len() > MAX_IMAGE_BYTES {
            return Some(response);
        }
        if more {
            self.upload = Some(upload);
            return Some(response);
        }

        let decoded = base64::engine::general_purpose::STANDARD
            .decode(upload.bytes)
            .ok()?;
        let png = match upload.format {
            100 => {
                if decoded.len() > MAX_IMAGE_BYTES {
                    return Some(response);
                }
                if image::ImageReader::new(std::io::Cursor::new(&decoded))
                    .with_guessed_format()
                    .ok()?
                    .into_dimensions()
                    .ok()?
                    .0 as u64
                    * image::ImageReader::new(std::io::Cursor::new(&decoded))
                        .with_guessed_format()
                        .ok()?
                        .into_dimensions()
                        .ok()?
                        .1 as u64
                    > MAX_IMAGE_PIXELS
                {
                    return Some(response);
                }
                decoded
            }
            24 | 32 => {
                let channels = if upload.format == 24 { 3 } else { 4 };
                let expected = upload.width as u64 * upload.height as u64 * channels;
                if upload.width == 0
                    || upload.height == 0
                    || expected > MAX_IMAGE_BYTES as u64
                    || expected != decoded.len() as u64
                    || upload.width as u64 * upload.height as u64 > MAX_IMAGE_PIXELS
                {
                    return Some(response);
                }
                let rgba = if channels == 3 {
                    let mut rgba =
                        Vec::with_capacity(upload.width as usize * upload.height as usize * 4);
                    for pixel in decoded.chunks_exact(3) {
                        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
                    }
                    rgba
                } else {
                    decoded
                };
                let mut png = Vec::new();
                image::codecs::png::PngEncoder::new(&mut png)
                    .write_image(
                        &rgba,
                        upload.width,
                        upload.height,
                        image::ExtendedColorType::Rgba8,
                    )
                    .ok()?;
                png
            }
            _ => return Some(response),
        };
        let image = Arc::new(png);
        let retained_bytes = self
            .images
            .iter()
            .filter(|(id, _)| **id != upload.id)
            .map(|(_, image)| image.len())
            .sum::<usize>();
        if retained_bytes.saturating_add(image.len()) > MAX_STORED_IMAGE_BYTES {
            return Some(response);
        }
        self.placements
            .retain(|placement| placement.id != upload.id);
        self.images.insert(upload.id, Arc::clone(&image));
        if upload.display {
            self.cursor_advance = self.place(upload.id, &upload.placement, context);
        }
        if quiet == 0 && requested_id != 0 {
            response.extend_from_slice(format!("\x1b_Gi={requested_id};OK\x1b\\").as_bytes());
        }
        Some(response)
    }

    fn image_id(&mut self, requested: u32) -> u32 {
        if requested != 0 {
            return requested;
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        while self.images.contains_key(&self.next_id) {
            self.next_id = self.next_id.wrapping_add(1).max(1);
        }
        self.next_id
    }

    fn place(
        &mut self,
        id: u32,
        values: &BTreeMap<u8, Vec<u8>>,
        context: PlacementContext,
    ) -> usize {
        let Some(png) = self.images.get(&id).cloned() else {
            return 0;
        };
        let dimensions = image::ImageReader::new(std::io::Cursor::new(png.as_slice()))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok());
        let Some((width, height)) = dimensions else {
            return 0;
        };
        let c = values
            .get(&b'c')
            .and_then(|v| std::str::from_utf8(v).ok()?.parse::<usize>().ok())
            .unwrap_or_else(|| (width as usize).div_ceil(context.cell_pixels.0.max(1) as usize))
            .max(1);
        let r = values
            .get(&b'r')
            .and_then(|v| std::str::from_utf8(v).ok()?.parse::<usize>().ok())
            .unwrap_or_else(|| (height as usize).div_ceil(context.cell_pixels.1.max(1) as usize))
            .max(1);
        let (column, line) = context.cursor;
        if column >= context.columns || line >= context.lines {
            return 0;
        }
        let placement_id = number::<u32>(values, b'p').unwrap_or(0);
        let replaces_existing = placement_id != 0
            && self
                .placements
                .iter()
                .any(|placement| placement.id == id && placement.placement_id == placement_id);
        if self.placements.len() >= MAX_IMAGE_PLACEMENTS && !replaces_existing {
            return 0;
        }
        let placement = ImagePlacement {
            id,
            placement_id,
            column,
            line: context.history_size.saturating_add(line),
            columns: c,
            lines: r,
            render_columns: c,
            render_lines: r,
            clip_top: 0,
            z: number(values, b'z').unwrap_or(0),
            png,
        };
        if let Some(existing) = self
            .placements
            .iter_mut()
            .find(|p| placement_id != 0 && p.id == id && p.placement_id == placement_id)
        {
            *existing = placement;
        } else {
            self.placements.push(placement);
        }
        r
    }
}

fn parse_control(control: &[u8]) -> Option<BTreeMap<u8, Vec<u8>>> {
    let mut values = BTreeMap::new();
    for pair in control.split(|byte| *byte == b',') {
        let Some((key, value)) = split_byte(pair, b'=') else {
            continue;
        };
        if key.len() != 1 || value.len() > 32 {
            return None;
        }
        values.insert(key[0], value.to_vec());
    }
    Some(values)
}

fn split_byte(bytes: &[u8], delimiter: u8) -> Option<(&[u8], &[u8])> {
    let index = bytes.iter().position(|byte| *byte == delimiter)?;
    Some((&bytes[..index], &bytes[index + 1..]))
}

fn number<T: std::str::FromStr>(values: &BTreeMap<u8, Vec<u8>>, key: u8) -> Option<T> {
    std::str::from_utf8(values.get(&key)?).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&[255, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .expect("encode fixture");
        bytes
    }

    fn feed(graphics: &mut KittyGraphics, command: &[u8]) -> Option<Vec<u8>> {
        let mut output = None;
        for &byte in command {
            if let Some(reply) = graphics.feed_byte(
                byte,
                PlacementContext {
                    cursor: (2, 3),
                    cell_pixels: (8, 16),
                    columns: 80,
                    lines: 24,
                    history_size: 0,
                    display_offset: 0,
                },
            ) {
                output = Some(reply);
            }
        }
        output
    }

    fn feed_at_history(graphics: &mut KittyGraphics, command: &[u8], history: usize) {
        for &byte in command {
            graphics.feed_byte(
                byte,
                PlacementContext {
                    cursor: (2, 3),
                    cell_pixels: (8, 16),
                    columns: 80,
                    lines: 24,
                    history_size: history,
                    display_offset: 0,
                },
            );
        }
    }

    fn kitty(command: &str, payload: &[u8]) -> Vec<u8> {
        [b"\x1b_G", command.as_bytes(), b";", payload, b"\x1b\\"].concat()
    }

    #[test]
    fn direct_png_transmit_and_display_creates_a_cell_placement() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let mut graphics = KittyGraphics::default();
        feed(
            &mut graphics,
            &kitty("a=T,f=100,i=7,c=2,r=3", data.as_bytes()),
        );
        let visible = graphics.visible(80, 24, 0, 0);
        assert_eq!(visible.len(), 1);
        assert_eq!(
            (visible[0].id, visible[0].column, visible[0].line),
            (7, 2, 3)
        );
        assert_eq!((visible[0].columns, visible[0].lines), (2, 3));
    }

    #[test]
    fn file_transmission_is_rejected_so_clients_fall_back_to_direct() {
        let mut graphics = KittyGraphics::default();
        let reply = feed(&mut graphics, &kitty("a=q,t=t,f=100,i=31", b"L3RtcC94"));
        let reply = String::from_utf8(reply.expect("reply")).unwrap();
        assert!(reply.contains("ENOTSUPPORTED"), "{reply}");
        feed(&mut graphics, &kitty("a=T,t=f,f=100,i=32", b"L3RtcC94"));
        assert!(graphics.visible(80, 24, 0, 0).is_empty());
    }

    #[test]
    fn chunked_png_transmit_finishes_before_display() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let split = data.len() / 2;
        let mut graphics = KittyGraphics::default();
        feed(
            &mut graphics,
            &kitty("a=T,f=100,i=9,c=1,r=1,m=1", &data.as_bytes()[..split]),
        );
        assert!(graphics.visible(80, 24, 0, 0).is_empty());
        feed(&mut graphics, &kitty("m=0", &data.as_bytes()[split..]));
        assert_eq!(graphics.visible(80, 24, 0, 0).len(), 1);
    }

    #[test]
    fn delete_all_removes_visible_image_placements() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let mut graphics = KittyGraphics::default();
        feed(&mut graphics, &kitty("a=T,f=100,i=4", data.as_bytes()));
        feed(&mut graphics, &kitty("a=d,d=a", b""));
        assert!(graphics.visible(80, 24, 0, 0).is_empty());
        assert_eq!(graphics.images.len(), 1);
        feed(&mut graphics, &kitty("a=d,d=A", b""));
        assert!(graphics.images.is_empty());
    }

    #[test]
    fn one_image_can_have_multiple_identified_placements() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let mut graphics = KittyGraphics::default();
        feed(&mut graphics, &kitty("a=T,f=100,i=5,p=1", data.as_bytes()));
        feed(&mut graphics, &kitty("a=p,i=5,p=2", b""));
        let visible = graphics.visible(80, 24, 0, 0);
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].placement_id, 1);
        assert_eq!(visible[1].placement_id, 2);
    }

    #[test]
    fn image_placements_move_with_scrollback() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let mut graphics = KittyGraphics::default();
        feed_at_history(
            &mut graphics,
            &kitty("a=T,f=100,i=8,c=1,r=1", data.as_bytes()),
            4,
        );
        assert_eq!(graphics.visible(80, 24, 4, 0)[0].line, 3);
        assert_eq!(graphics.visible(80, 24, 5, 0)[0].line, 2);
        assert!(graphics.visible(80, 24, 30, 0).is_empty());
        assert_eq!(graphics.visible(80, 24, 30, 23)[0].line, 0);
    }

    #[test]
    fn delete_visible_does_not_remove_scrollback_images() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let mut graphics = KittyGraphics::default();
        feed_at_history(
            &mut graphics,
            &kitty("a=T,f=100,i=8,c=1,r=1", data.as_bytes()),
            4,
        );
        feed_at_history(&mut graphics, &kitty("a=d,d=a", b""), 20);
        assert_eq!(graphics.images.len(), 1);
        assert_eq!(graphics.visible(80, 24, 4, 0).len(), 1);
    }

    #[test]
    fn query_response_echoes_the_request_id() {
        let mut graphics = KittyGraphics::default();
        assert_eq!(
            feed(&mut graphics, &kitty("a=q,i=42", b"")),
            Some(b"\x1b_Gi=42;OK\x1b\\".to_vec())
        );
    }

    #[test]
    fn emulator_snapshot_restores_image_bytes_and_placements() {
        use crate::engine::{TermDimensions, TerminalEmulator};
        use crate::TerminalColors;
        use std::sync::mpsc::sync_channel;

        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let command = kitty("a=T,f=100,i=12,c=2,r=2", data.as_bytes());
        let (source_tx, _source_rx) = sync_channel(16);
        let mut source = TerminalEmulator::new(
            TerminalColors::xterm_default(),
            TermDimensions::new(80, 24),
            source_tx,
        );
        source.feed(&command);
        let source_screen = source.render();
        assert_eq!(source_screen.cursor.line, 2);
        let source_cursor = source_screen.cursor;
        let source_images = source_screen.images;
        let snapshot = source.snapshot(&Default::default());

        let (restored_tx, _restored_rx) = sync_channel(16);
        let mut restored = TerminalEmulator::new(
            TerminalColors::xterm_default(),
            TermDimensions::new(80, 24),
            restored_tx,
        );
        restored.feed(&snapshot);
        assert_eq!(restored.render().images, source_images);
        assert_eq!(restored.render().cursor, source_cursor);
    }

    #[test]
    fn snapshot_keeps_a_fitting_image_within_its_byte_budget() {
        let data = base64::engine::general_purpose::STANDARD.encode(png());
        let mut graphics = KittyGraphics::default();
        feed(
            &mut graphics,
            &kitty("a=T,f=100,i=7,c=2,r=3", data.as_bytes()),
        );

        assert!(graphics.snapshot_bytes(80, 24, 0, 256).len() <= 256);
        assert!(!graphics.snapshot_bytes(80, 24, 0, 256).is_empty());
        assert!(graphics.snapshot_bytes(80, 24, 0, 32).is_empty());
    }
}
