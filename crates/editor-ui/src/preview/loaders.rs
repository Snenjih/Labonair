// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Loading and decoding of previewed content: text, tables, rasters and SVG.

use super::*;

pub(super) fn resolve(url: &str) -> Content {
    if url.is_empty() {
        return Content::Empty;
    }
    if is_remote_url(url) {
        return Content::External {
            why: "Remote pages open in your default browser (GPUI has no embedded WebView).".into(),
        };
    }

    let ext = ext_of(url).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => match load_image(url) {
            Ok(image) => Content::Image(image),
            Err(e) => Content::Error(format!("Could not load image: {e}").into()),
        },
        "md" | "markdown" | "txt" | "text" => match std::fs::read_to_string(url) {
            Ok(text) => Content::Markdown(parse_markdown(&text)),
            Err(e) => Content::Error(format!("Could not read file: {e}").into()),
        },
        "csv" | "tsv" | "ssv" | "psv" => {
            let delimiter = match ext.as_str() {
                "tsv" => '\t',
                "ssv" => ';',
                "psv" => '|',
                _ => ',',
            };
            match std::fs::read_to_string(url).map_err(|error| error.to_string()) {
                Ok(text) => match parse_delimited(&text, delimiter) {
                    Ok(table) => Content::Table(table),
                    Err(error) => Content::Error(error.into()),
                },
                Err(error) => Content::Error(format!("Could not read file: {error}").into()),
            }
        }
        "html" | "htm" => Content::External {
            why: "HTML pages need a browser engine — opening in your default browser.".into(),
        },
        "pdf" => Content::External {
            why: "PDF files open in your system PDF viewer.".into(),
        },
        "svg" => match load_svg(url) {
            Ok(image) => Content::Image(image),
            Err(e) => Content::Error(format!("Could not render SVG: {e}").into()),
        },
        _ => Content::External {
            why: "This file type opens in your default application.".into(),
        },
    }
}

pub(super) fn parse_delimited(text: &str, delimiter: char) -> Result<TabularPreview, String> {
    if text.is_empty() {
        return Ok(TabularPreview::default());
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut ended_on_row_boundary = false;
    let mut column_count = 0;
    let mut total_rows = 0;
    let mut characters = normalized.chars().peekable();

    while let Some(character) = characters.next() {
        if in_quotes {
            if character == '"' {
                if characters.peek() == Some(&'"') {
                    characters.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(character);
            }
            ended_on_row_boundary = false;
            continue;
        }

        match character {
            '"' if field.is_empty() => {
                in_quotes = true;
                ended_on_row_boundary = false;
            }
            '\n' => {
                row.push(std::mem::take(&mut field));
                total_rows += 1;
                column_count = column_count.max(row.len());
                if rows.len() < MAX_TABLE_PREVIEW_ROWS {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
                ended_on_row_boundary = true;
            }
            value if value == delimiter => {
                row.push(std::mem::take(&mut field));
                ended_on_row_boundary = false;
            }
            value => {
                field.push(value);
                ended_on_row_boundary = false;
            }
        }
    }

    if in_quotes {
        return Err("The table contains an unterminated quoted field.".to_string());
    }
    if !ended_on_row_boundary {
        row.push(field);
        total_rows += 1;
        column_count = column_count.max(row.len());
        if rows.len() < MAX_TABLE_PREVIEW_ROWS {
            rows.push(row);
        }
    }

    Ok(TabularPreview {
        rows,
        column_count,
        total_rows,
    })
}

pub(super) fn load_image(path: &str) -> Result<PreviewImage, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    // Validate + normalise via the `image` crate, re-encoding to PNG so GPUI's
    // decoder always gets a format it supports (mirrors `background.rs`).
    let decoded = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let width = decoded.width();
    let height = decoded.height();
    let bits_per_pixel = decoded.color().bits_per_pixel();
    let format = image::guess_format(&bytes)
        .map(|format| format!("{format:?}").to_uppercase())
        .unwrap_or_else(|_| "IMAGE".to_string());
    let byte_len = bytes.len();
    let mut out = std::io::Cursor::new(Vec::new());
    decoded
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(PreviewImage {
        svg: None,
        image: Arc::new(Image::from_bytes(ImageFormat::Png, out.into_inner())),
        width,
        height,
        format,
        bits_per_pixel,
        byte_len,
    })
}

pub(super) fn load_svg(path: &str) -> Result<PreviewImage, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if metadata.len() > MAX_SVG_SOURCE_BYTES {
        return Err(format!(
            "SVG exceeds the {} MiB preview limit",
            MAX_SVG_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_SVG_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_SVG_SOURCE_BYTES {
        return Err(format!(
            "SVG exceeds the {} MiB preview limit",
            MAX_SVG_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    render_svg(&bytes)
}

pub(super) fn render_svg(bytes: &[u8]) -> Result<PreviewImage, String> {
    if bytes.len() as u64 > MAX_SVG_SOURCE_BYTES {
        return Err(format!(
            "SVG exceeds the {} MiB preview limit",
            MAX_SVG_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    let tree =
        resvg::usvg::Tree::from_data(bytes, &svg_options()).map_err(|error| error.to_string())?;
    let size = tree.size();
    let scale = (MAX_SVG_EDGE_PIXELS / size.width())
        .min(MAX_SVG_EDGE_PIXELS / size.height())
        .min(1.0);
    let (image, width, height) = rasterize_svg_tree(&tree, scale)?;
    Ok(PreviewImage {
        image,
        svg: Some(SvgRaster {
            bytes: Arc::from(bytes),
            base_scale: scale,
            density: 1.0,
        }),
        width,
        height,
        format: "SVG".to_string(),
        bits_per_pixel: 32,
        byte_len: bytes.len(),
    })
}

pub(super) fn svg_options() -> resvg::usvg::Options<'static> {
    let mut options = resvg::usvg::Options::default();
    // Do not let a document read local or remote files through <image href>.
    // Embedded data URLs remain supported by the default data resolver.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options
}

/// Rasterize `bytes` at `scale` times the SVG's own size.
pub(super) fn rasterize_svg(bytes: &[u8], scale: f32) -> Result<(Arc<Image>, u32, u32), String> {
    let tree =
        resvg::usvg::Tree::from_data(bytes, &svg_options()).map_err(|error| error.to_string())?;
    rasterize_svg_tree(&tree, scale)
}

pub(super) fn rasterize_svg_tree(
    tree: &resvg::usvg::Tree,
    scale: f32,
) -> Result<(Arc<Image>, u32, u32), String> {
    let size = tree.size();
    let width = (size.width() * scale).round().max(1.0) as u32;
    let height = (size.height() * scale).round().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "SVG has invalid or unsupported dimensions".to_string())?;
    resvg::render(
        tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().map_err(|error| error.to_string())?;
    Ok((
        Arc::new(Image::from_bytes(ImageFormat::Png, png)),
        width,
        height,
    ))
}
