// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The image viewer: zoom and pan state, SVG re-rasterization and the transparency backdrop.

use super::*;

#[derive(Clone)]
pub(super) struct PreviewImage {
    pub(super) image: Arc<Image>,
    /// Vector source kept so zooming can re-rasterize instead of scaling a bitmap.
    pub(super) svg: Option<SvgRaster>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: String,
    pub(super) bits_per_pixel: u16,
    pub(super) byte_len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ImageZoom {
    Fit,
    ActualSize,
    Scale(f32),
}

#[derive(Clone, Copy)]
pub(super) struct ImagePan {
    pub(super) pointer_x: f32,
    pub(super) pointer_y: f32,
    pub(super) scroll_x: f32,
    pub(super) scroll_y: f32,
}

pub(super) const MIN_IMAGE_ZOOM: f32 = 0.05;
pub(super) const MAX_IMAGE_ZOOM: f32 = 8.0;
pub(super) const MAX_SVG_EDGE_PIXELS: f32 = 2_048.0;
pub(super) const MAX_SVG_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
/// Longest edge of a zoom-time SVG raster (bounds texture memory).
pub(super) const MAX_SVG_RASTER_EDGE: f32 = 4_096.0;
/// Assumed device pixel ratio when choosing a raster scale.
pub(super) const SVG_RASTER_DPR: f32 = 2.0;
pub(super) const SVG_RERASTER_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);

/// The vector source of a rasterized SVG and the density of its bitmap.
#[derive(Clone)]
pub(super) struct SvgRaster {
    pub(super) bytes: Arc<[u8]>,
    /// Scale of the initial raster relative to the SVG's own size (<= 1).
    pub(super) base_scale: f32,
    /// Pixels of the current bitmap per logical image pixel.
    pub(super) density: f32,
}

/// Bitmap density wanted for a view zoom: crisp on `SVG_RASTER_DPR` screens,
/// never below the logical size and capped by [`MAX_SVG_RASTER_EDGE`].
pub(super) fn svg_raster_density(zoom: f32, logical_width: u32, logical_height: u32) -> f32 {
    let longest = logical_width.max(logical_height).max(1) as f32;
    (zoom * SVG_RASTER_DPR)
        .min(MAX_SVG_RASTER_EDGE / longest)
        .max(1.0)
}

/// Whether the current density is far enough off to pay for a re-raster.
pub(super) fn svg_needs_reraster(current: f32, wanted: f32) -> bool {
    wanted > current * 1.1 || wanted < current * 0.5
}

pub(super) fn fit_image_scale(image_width: u32, image_height: u32, width: f32, height: f32) -> f32 {
    if image_width == 0 || image_height == 0 || width <= 0.0 || height <= 0.0 {
        return 1.0;
    }
    ((width / image_width as f32).min(height / image_height as f32))
        .min(1.0)
        .clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM)
}

pub(super) fn image_zoom_scale(zoom: ImageZoom, fit_scale: f32) -> f32 {
    match zoom {
        ImageZoom::Fit => fit_scale,
        ImageZoom::ActualSize => 1.0,
        ImageZoom::Scale(scale) => scale.clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM),
    }
}

pub(super) fn parse_image_zoom_percent(value: &str) -> Option<ImageZoom> {
    let value = value.trim();
    let value = value.strip_suffix('%').unwrap_or(value).trim();
    let percent = value.parse::<f32>().ok()?;
    if !percent.is_finite() {
        return None;
    }
    if (percent - 100.0).abs() < f32::EPSILON {
        Some(ImageZoom::ActualSize)
    } else {
        Some(ImageZoom::Scale(
            (percent / 100.0).clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM),
        ))
    }
}

pub(super) fn image_zoom_input_seed(zoom: ImageZoom) -> String {
    match zoom {
        ImageZoom::Fit | ImageZoom::ActualSize => "100".into(),
        ImageZoom::Scale(scale) => format!("{:.0}", scale * 100.0),
    }
}

pub(super) fn image_zoom_preset(action: PreviewImageAction) -> Option<ImageZoom> {
    match action {
        PreviewImageAction::ResetZoom | PreviewImageAction::ZoomToActualSize => {
            Some(ImageZoom::ActualSize)
        }
        PreviewImageAction::ZoomToFit => Some(ImageZoom::Fit),
        PreviewImageAction::ZoomIn | PreviewImageAction::ZoomOut => None,
    }
}

pub(super) fn image_scroll_offset_after_zoom(anchor: f32, offset: f32, ratio: f32) -> f32 {
    anchor - (anchor - offset) * ratio
}

pub(super) fn image_scroll_offset_after_pan(
    pointer_origin: f32,
    scroll_origin: f32,
    pointer_now: f32,
) -> f32 {
    scroll_origin + pointer_now - pointer_origin
}

pub(super) fn format_image_size(
    byte_len: usize,
    unit: labonair_settings::content::editor::ImageViewerUnit,
) -> String {
    use labonair_settings::content::editor::ImageViewerUnit;

    let (base, units): (f64, &[&str]) = match unit {
        ImageViewerUnit::Binary => (1024.0, &["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]),
        ImageViewerUnit::Decimal => (1000.0, &["kB", "MB", "GB", "TB", "PB", "EB"]),
    };
    let mut size = byte_len as f64;
    let mut unit_index = 0;
    while size >= base && unit_index < units.len() {
        size /= base;
        unit_index += 1;
    }
    if unit_index == 0 {
        format!("{byte_len} B")
    } else {
        format!("{size:.1} {}", units[unit_index - 1])
    }
}

impl PreviewImage {
    pub(super) fn metadata(
        &self,
        unit: labonair_settings::content::editor::ImageViewerUnit,
    ) -> String {
        format!(
            "{} × {} · {} · {} bpp · {}",
            self.width,
            self.height,
            self.format,
            self.bits_per_pixel,
            format_image_size(self.byte_len, unit)
        )
    }
}

/// A single preview tab. Feed it an address (local path or URL) via
impl PreviewView {
    pub(super) fn zoom_image(
        &mut self,
        factor: f32,
        viewport_width: f32,
        viewport_height: f32,
        anchor: Option<gpui::Point<gpui::Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Content::Image(image) = &self.content else {
            return;
        };
        let bounds = self.image_scroll.bounds();
        let content_width = if f32::from(bounds.size.width) > 0.0 {
            f32::from(bounds.size.width) - 16.0
        } else {
            viewport_width - 32.0
        };
        let content_height = if f32::from(bounds.size.height) > 0.0 {
            f32::from(bounds.size.height) - 16.0
        } else {
            viewport_height - 64.0
        };
        let fit_scale = fit_image_scale(
            image.width,
            image.height,
            content_width.max(1.0),
            content_height.max(1.0),
        );
        let current = image_zoom_scale(self.image_zoom, fit_scale);
        let next = (current * factor).clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM);
        let offset = self.image_scroll.offset();
        let anchor = anchor
            .map(|point| {
                (
                    f32::from(point.x - bounds.origin.x),
                    f32::from(point.y - bounds.origin.y),
                )
            })
            .unwrap_or_else(|| {
                (
                    f32::from(bounds.size.width) / 2.0,
                    f32::from(bounds.size.height) / 2.0,
                )
            });
        let ratio = next / current.max(MIN_IMAGE_ZOOM);
        let offset_x = image_scroll_offset_after_zoom(anchor.0, f32::from(offset.x), ratio);
        let offset_y = image_scroll_offset_after_zoom(anchor.1, f32::from(offset.y), ratio);
        self.image_scroll
            .set_offset(gpui::point(px(offset_x), px(offset_y)));
        self.image_zoom = ImageZoom::Scale(next);
        self.request_svg_raster(next, cx);
        cx.notify();
    }

    /// Re-rasterize a displayed SVG for `zoom` after a short debounce, off the
    /// UI thread. Superseded or stale requests are dropped.
    pub(super) fn request_svg_raster(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let Content::Image(image) = &self.content else {
            return;
        };
        let Some(svg) = &image.svg else {
            return;
        };
        let wanted = svg_raster_density(zoom, image.width, image.height);
        if !svg_needs_reraster(svg.density, wanted) {
            return;
        }
        self.svg_raster_generation = self.svg_raster_generation.wrapping_add(1);
        let generation = self.svg_raster_generation;
        let load_generation = self.load_generation;
        let source = svg.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SVG_RERASTER_DEBOUNCE).await;
            let still_wanted = this
                .update(cx, |this, _| {
                    this.svg_raster_generation == generation
                        && this.load_generation == load_generation
                })
                .unwrap_or(false);
            if !still_wanted {
                return;
            }
            let bytes = source.bytes.clone();
            let base_scale = source.base_scale;
            let result = cx
                .background_executor()
                .spawn(async move { rasterize_svg(&bytes, base_scale * wanted) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.svg_raster_generation != generation
                    || this.load_generation != load_generation
                {
                    return;
                }
                if let (Ok((image, _, _)), Content::Image(current)) = (result, &mut this.content) {
                    current.image = image;
                    if let Some(svg) = current.svg.as_mut() {
                        svg.density = wanted;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn set_image_zoom(&mut self, zoom: ImageZoom, cx: &mut Context<Self>) {
        if matches!(self.content, Content::Image(_)) {
            self.image_zoom = zoom;
            if let ImageZoom::Scale(scale) = zoom {
                self.request_svg_raster(scale, cx);
            } else if zoom == ImageZoom::ActualSize {
                self.request_svg_raster(1.0, cx);
            }
            self.image_zoom_input = None;
            self.image_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
            cx.notify();
        }
    }

    pub(super) fn edit_image_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.content, Content::Image(_)) || self.image_zoom_input.is_some() {
            return;
        }
        let input = cx
            .new(|cx| text_field(window, cx).default_value(image_zoom_input_seed(self.image_zoom)));
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { secondary: false } = event {
                    let value = input.read(cx).value().to_string();
                    if let Some(zoom) = parse_image_zoom_percent(&value) {
                        view.update(cx, |this, cx| this.set_image_zoom(zoom, cx));
                    }
                }
            })
            .detach();
        window.focus(&input.read(cx).focus_handle(cx));
        self.image_zoom_input = Some(input);
        cx.notify();
    }

    pub(crate) fn perform_image_action(
        &mut self,
        action: PreviewImageAction,
        viewport_width: f32,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) {
        match action {
            PreviewImageAction::ZoomIn => {
                self.zoom_image(1.25, viewport_width, viewport_height, None, cx)
            }
            PreviewImageAction::ZoomOut => {
                self.zoom_image(0.8, viewport_width, viewport_height, None, cx)
            }
            PreviewImageAction::ResetZoom
            | PreviewImageAction::ZoomToActualSize
            | PreviewImageAction::ZoomToFit => {
                if let Some(zoom) = image_zoom_preset(action) {
                    self.set_image_zoom(zoom, cx);
                }
            }
        }
    }

    pub(super) fn begin_image_pan(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.content, Content::Image(_)) {
            return;
        }
        let offset = self.image_scroll.offset();
        self.image_pan = Some(ImagePan {
            pointer_x: f32::from(position.x),
            pointer_y: f32::from(position.y),
            scroll_x: f32::from(offset.x),
            scroll_y: f32::from(offset.y),
        });
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn move_image_pan(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(pan) = self.image_pan else {
            return;
        };
        let offset_x =
            image_scroll_offset_after_pan(pan.pointer_x, pan.scroll_x, f32::from(position.x));
        let offset_y =
            image_scroll_offset_after_pan(pan.pointer_y, pan.scroll_y, f32::from(position.y));
        self.image_scroll
            .set_offset(gpui::point(px(offset_x), px(offset_y)));
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn end_image_pan(&mut self, cx: &mut Context<Self>) {
        if self.image_pan.take().is_some() {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// Transparency backdrop: two subtle theme tones in alternating tiles,
/// painted only for the visible part so large zoomed images stay cheap.
pub(super) fn checkerboard(a: gpui::Hsla, b: gpui::Hsla) -> impl IntoElement {
    const TILE: f32 = 12.0;
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let visible = bounds.intersect(&window.content_mask().bounds);
            if visible.size.width <= px(0.0) || visible.size.height <= px(0.0) {
                return;
            }
            window.paint_quad(gpui::fill(visible, a));
            let origin = bounds.origin;
            let first_x = ((f32::from(visible.origin.x - origin.x)) / TILE)
                .floor()
                .max(0.0) as i32;
            let first_y = ((f32::from(visible.origin.y - origin.y)) / TILE)
                .floor()
                .max(0.0) as i32;
            let end_x = visible.origin.x + visible.size.width;
            let end_y = visible.origin.y + visible.size.height;
            let mut iy = first_y;
            loop {
                let y = origin.y + px(iy as f32 * TILE);
                if y >= end_y {
                    break;
                }
                let mut ix = first_x;
                loop {
                    let x = origin.x + px(ix as f32 * TILE);
                    if x >= end_x {
                        break;
                    }
                    if (ix + iy) % 2 != 0 {
                        let tile =
                            gpui::Bounds::new(gpui::point(x, y), gpui::size(px(TILE), px(TILE)))
                                .intersect(&visible);
                        window.paint_quad(gpui::fill(tile, b));
                    }
                    ix += 1;
                }
                iy += 1;
            }
        },
    )
    .absolute()
    .size_full()
}
