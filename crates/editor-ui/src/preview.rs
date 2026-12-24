// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! In-app preview tab.
//!
//! There is no embedded web view; the cases that do not need a browser engine
//! are rendered natively:
//!
//! * **Images** (`png`, `jpg`, `jpeg`, `gif`, `webp`, `bmp`, `ico`) render
//!   natively via GPUI's `img()`.
//! * **Markdown / plain text** (`md`, `markdown`, `txt`, `text`) render through
//!   the native [`markdown`](crate::markdown) parser.
//! * **Delimited tables** (`csv`, `tsv`, `ssv`, `psv`) render in a bounded
//!   native table view with quoted-field parsing.
//! * **SVG** is rasterized through `resvg` with local and remote image
//!   references disabled. HTML, PDF and remote URLs show an external-open
//!   fallback because GPUI has no embedded WebView.
//!
//! Browser-dependent documents use the native external-open fallback.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    div, img, px, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Image, ImageFormat,
    InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, ScrollHandle, ScrollWheelEvent, SharedString, StatefulInteractiveElement, Window,
};

use labonair_editor::{
    BufferSnapshot, EditorBuffer, HighlightKind, Language, StyledRun, SyntaxHighlighter,
};
use labonair_notifications::{notification_center, Notification};
use labonair_settings::{EditorSettings, Settings as _};
use labonair_ui_kit::{
    button, divider, icon_button_builder, text_field, text_field_surface, text_input, Axis,
    ButtonSize, ButtonVariant, IconName, InputEvent, InputState, Palette, TextFieldState, Tooltip,
};

use crate::markdown::{parse_markdown, Inline, MdBlock};

mod links;
mod loaders;
mod markdown_render;
use labonair_theme::ThemeStore;
use links::*;
use loaders::*;
use markdown_render::{render_block, MarkdownRenderContext, MARKDOWN_COLUMN_MAX_WIDTH};

/// The previewable-extension list and predicate are shared with the Explorer
/// panel through the `labonair-explorer-host` value crate.
pub use labonair_explorer_host::{is_previewable, PREVIEW_EXTENSIONS};

/// Resolved preview payload for the current address.
enum Content {
    Empty,
    Loading,
    Image(PreviewImage),
    Markdown(Vec<MdBlock>),
    Table(TabularPreview),
    /// Needs a browser engine — offer "open externally" only. `why` explains it.
    External {
        why: SharedString,
    },
    Unsupported(SharedString),
    Error(SharedString),
}

#[derive(Clone)]
struct PreviewImage {
    image: Arc<Image>,
    /// Vector source kept so zooming can re-rasterize instead of scaling a bitmap.
    svg: Option<SvgRaster>,
    width: u32,
    height: u32,
    format: String,
    bits_per_pixel: u16,
    byte_len: usize,
}

#[derive(Clone, Default)]
struct TabularPreview {
    rows: Vec<Vec<String>>,
    column_count: usize,
    total_rows: usize,
}

const MAX_TABLE_PREVIEW_ROWS: usize = 1_000;
const MAX_MARKDOWN_CODE_BLOCK_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
enum ImageZoom {
    Fit,
    ActualSize,
    Scale(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewImageAction {
    ZoomIn,
    ZoomOut,
    ResetZoom,
    ZoomToActualSize,
    ZoomToFit,
}

#[derive(Clone, Copy)]
struct ImagePan {
    pointer_x: f32,
    pointer_y: f32,
    scroll_x: f32,
    scroll_y: f32,
}

const MIN_IMAGE_ZOOM: f32 = 0.05;
const MAX_IMAGE_ZOOM: f32 = 8.0;
const MAX_SVG_EDGE_PIXELS: f32 = 2_048.0;
const MAX_SVG_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
/// Longest edge of a zoom-time SVG raster (bounds texture memory).
const MAX_SVG_RASTER_EDGE: f32 = 4_096.0;
/// Assumed device pixel ratio when choosing a raster scale.
const SVG_RASTER_DPR: f32 = 2.0;
const SVG_RERASTER_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);

/// The vector source of a rasterized SVG and the density of its bitmap.
#[derive(Clone)]
struct SvgRaster {
    bytes: Arc<[u8]>,
    /// Scale of the initial raster relative to the SVG's own size (<= 1).
    base_scale: f32,
    /// Pixels of the current bitmap per logical image pixel.
    density: f32,
}

/// Bitmap density wanted for a view zoom: crisp on `SVG_RASTER_DPR` screens,
/// never below the logical size and capped by [`MAX_SVG_RASTER_EDGE`].
fn svg_raster_density(zoom: f32, logical_width: u32, logical_height: u32) -> f32 {
    let longest = logical_width.max(logical_height).max(1) as f32;
    (zoom * SVG_RASTER_DPR)
        .min(MAX_SVG_RASTER_EDGE / longest)
        .max(1.0)
}

/// Whether the current density is far enough off to pay for a re-raster.
fn svg_needs_reraster(current: f32, wanted: f32) -> bool {
    wanted > current * 1.1 || wanted < current * 0.5
}

fn fit_image_scale(image_width: u32, image_height: u32, width: f32, height: f32) -> f32 {
    if image_width == 0 || image_height == 0 || width <= 0.0 || height <= 0.0 {
        return 1.0;
    }
    ((width / image_width as f32).min(height / image_height as f32))
        .min(1.0)
        .clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM)
}

fn image_zoom_scale(zoom: ImageZoom, fit_scale: f32) -> f32 {
    match zoom {
        ImageZoom::Fit => fit_scale,
        ImageZoom::ActualSize => 1.0,
        ImageZoom::Scale(scale) => scale.clamp(MIN_IMAGE_ZOOM, MAX_IMAGE_ZOOM),
    }
}

fn parse_image_zoom_percent(value: &str) -> Option<ImageZoom> {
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

fn image_zoom_input_seed(zoom: ImageZoom) -> String {
    match zoom {
        ImageZoom::Fit | ImageZoom::ActualSize => "100".into(),
        ImageZoom::Scale(scale) => format!("{:.0}", scale * 100.0),
    }
}

fn image_zoom_preset(action: PreviewImageAction) -> Option<ImageZoom> {
    match action {
        PreviewImageAction::ResetZoom | PreviewImageAction::ZoomToActualSize => {
            Some(ImageZoom::ActualSize)
        }
        PreviewImageAction::ZoomToFit => Some(ImageZoom::Fit),
        PreviewImageAction::ZoomIn | PreviewImageAction::ZoomOut => None,
    }
}

fn image_scroll_offset_after_zoom(anchor: f32, offset: f32, ratio: f32) -> f32 {
    anchor - (anchor - offset) * ratio
}

fn image_scroll_offset_after_pan(pointer_origin: f32, scroll_origin: f32, pointer_now: f32) -> f32 {
    scroll_origin + pointer_now - pointer_origin
}

fn format_image_size(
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
    fn metadata(&self, unit: labonair_settings::content::editor::ImageViewerUnit) -> String {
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
/// [`Self::set_url`].
pub struct PreviewView {
    theme: Entity<ThemeStore>,
    focus_handle: FocusHandle,
    url: String,
    /// Hosted inside an editor tab: the address is shown by the editor chrome.
    embedded: bool,
    content: Content,
    source_bound: bool,
    load_generation: u64,
    pending_fragment: Option<String>,
    markdown_scroll: ScrollHandle,
    markdown_images: HashMap<String, PreviewImage>,
    markdown_source_path: Option<PathBuf>,
    markdown_syntax_runs: HashMap<usize, Vec<Vec<StyledRun>>>,
    image_scroll: ScrollHandle,
    image_zoom: ImageZoom,
    image_zoom_input: Option<Entity<InputState>>,
    image_pan: Option<ImagePan>,
    svg_raster_generation: u64,
}

impl PreviewView {
    pub fn new(theme: Entity<ThemeStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        Self {
            theme,
            focus_handle: cx.focus_handle(),
            url: String::new(),
            embedded: false,
            content: Content::Empty,
            source_bound: false,
            load_generation: 0,
            pending_fragment: None,
            markdown_scroll: ScrollHandle::new(),
            markdown_images: HashMap::new(),
            markdown_source_path: None,
            markdown_syntax_runs: HashMap::new(),
            image_scroll: ScrollHandle::new(),
            image_zoom: ImageZoom::Fit,
            image_zoom_input: None,
            image_pan: None,
            svg_raster_generation: 0,
        }
    }

    /// Mark this view as embedded in an editor tab (hides the address).
    pub(crate) fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Point the pane at a new address and re-resolve its content.
    pub(crate) fn set_url(&mut self, url: impl Into<String>, cx: &mut Context<Self>) {
        self.url = url.into();
        self.source_bound = false;
        self.pending_fragment = None;
        self.markdown_source_path = None;
        self.markdown_images.clear();
        self.markdown_syntax_runs.clear();
        self.image_zoom = ImageZoom::Fit;
        self.image_zoom_input = None;
        self.image_pan = None;
        self.image_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.resolve_content(cx);
        cx.notify();
    }

    fn set_url_with_fragment(
        &mut self,
        url: impl Into<String>,
        fragment: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.url = url.into();
        self.source_bound = false;
        self.pending_fragment = fragment;
        self.markdown_source_path = None;
        self.markdown_images.clear();
        self.markdown_syntax_runs.clear();
        self.image_zoom = ImageZoom::Fit;
        self.image_zoom_input = None;
        self.image_pan = None;
        self.image_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.resolve_content(cx);
        cx.notify();
    }

    /// Bind this preview tab to an immutable Markdown editor revision.
    /// Switching the source editor to another language leaves an explicit
    /// unavailable state instead of stale rendered content.
    pub(crate) fn set_editor_source(
        &mut self,
        path: Option<PathBuf>,
        language: Language,
        snapshot: BufferSnapshot,
        cx: &mut Context<Self>,
    ) {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.pending_fragment = None;
        if self.markdown_source_path != path || language != Language::Markdown {
            self.markdown_images.clear();
        }
        self.markdown_syntax_runs.clear();
        self.markdown_source_path = path.clone();
        self.image_zoom = ImageZoom::Fit;
        self.image_zoom_input = None;
        self.image_pan = None;
        self.image_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.url = path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled.md".to_string());
        self.source_bound = true;
        self.content = if language == Language::Markdown {
            Content::Markdown(parse_markdown(&snapshot.text()))
        } else {
            Content::Unsupported("The followed editor buffer is not Markdown.".into())
        };
        self.load_markdown_images(cx);
        self.load_markdown_code_highlights(cx);
        cx.notify();
    }

    /// Render an immutable SVG editor revision in the background. This keeps
    /// following previews in sync with unsaved edits and never blocks GPUI.
    pub(crate) fn set_editor_svg_source(
        &mut self,
        path: Option<PathBuf>,
        snapshot: BufferSnapshot,
        cx: &mut Context<Self>,
    ) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        let next_url = path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled.svg".to_string());
        let changed_source = !self.source_bound || self.url != next_url;
        self.pending_fragment = None;
        self.markdown_images.clear();
        self.markdown_syntax_runs.clear();
        self.markdown_source_path = None;
        if changed_source {
            self.image_zoom = ImageZoom::Fit;
            self.image_zoom_input = None;
            self.image_pan = None;
            self.image_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        }
        self.url = next_url;
        self.source_bound = true;

        let is_svg = path
            .as_deref()
            .and_then(Path::extension)
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
        if !is_svg {
            self.content = Content::Unsupported("The followed editor buffer is not SVG.".into());
            cx.notify();
            return;
        }

        self.content = Content::Loading;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if snapshot.byte_len() as u64 > MAX_SVG_SOURCE_BYTES {
                        return Err(format!(
                            "SVG exceeds the {} MiB preview limit",
                            MAX_SVG_SOURCE_BYTES / (1024 * 1024)
                        ));
                    }
                    let source = snapshot.text();
                    render_svg(source.as_bytes())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_generation != generation {
                    return;
                }
                match result {
                    Ok(image) => {
                        this.content = Content::Image(image);
                        if let ImageZoom::Scale(scale) = this.image_zoom {
                            this.request_svg_raster(scale, cx);
                        }
                    }
                    Err(error) => {
                        let url = this.url.clone();
                        let message: SharedString = format!("Could not render SVG: {error}").into();
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::problem(
                                    &crate::problems::PREVIEW_UNAVAILABLE,
                                    "Could not render the SVG preview.",
                                )
                                .source("preview")
                                .details(message.clone())
                                .dedupe_key(format!("preview:svg:{url}")),
                                cx,
                            );
                        });
                        this.content = Content::Error(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Parse an immutable table editor revision off the GPUI thread.
    pub(crate) fn set_editor_tabular_source(
        &mut self,
        path: Option<PathBuf>,
        snapshot: BufferSnapshot,
        cx: &mut Context<Self>,
    ) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        let next_url = path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled.csv".to_string());
        self.pending_fragment = None;
        self.markdown_images.clear();
        self.markdown_syntax_runs.clear();
        self.markdown_source_path = None;
        self.image_zoom = ImageZoom::Fit;
        self.image_zoom_input = None;
        self.image_pan = None;
        self.image_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.url = next_url;
        self.source_bound = true;

        let delimiter = path
            .as_deref()
            .and_then(Path::extension)
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .and_then(|extension| match extension.as_str() {
                "csv" => Some(','),
                "tsv" => Some('\t'),
                "ssv" => Some(';'),
                "psv" => Some('|'),
                _ => None,
            });
        let Some(delimiter) = delimiter else {
            self.content =
                Content::Unsupported("The followed editor buffer is not tabular data.".into());
            cx.notify();
            return;
        };

        self.content = Content::Loading;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let text = snapshot.text();
                    parse_delimited(&text, delimiter)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_generation != generation {
                    return;
                }
                match result {
                    Ok(table) => this.content = Content::Table(table),
                    Err(error) => {
                        let url = this.url.clone();
                        let message: SharedString = error.into();
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::problem(
                                    &crate::problems::PREVIEW_UNAVAILABLE,
                                    "Could not parse the table preview.",
                                )
                                .source("preview")
                                .details(message.clone())
                                .dedupe_key(format!("preview:table:{url}")),
                                cx,
                            );
                        });
                        this.content = Content::Error(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Re-read the current address from disk.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.source_bound {
            return;
        }
        self.resolve_content(cx);
        cx.notify();
    }

    fn resolve_content(&mut self, cx: &mut Context<Self>) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        self.markdown_images.clear();
        self.markdown_syntax_runs.clear();
        self.markdown_source_path = None;
        let url = self.url.clone();
        if url.is_empty() || is_remote_url(&url) {
            self.content = resolve(&url);
            return;
        }

        self.content = Content::Loading;
        cx.spawn(async move |this, cx| {
            let content = cx
                .background_executor()
                .spawn(async move { resolve(&url) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_generation != generation {
                    return;
                }
                if let Content::Error(message) = &content {
                    let url = this.url.clone();
                    notification_center(cx).update(cx, |center, cx| {
                        center.push(
                            Notification::problem(
                                &crate::problems::PREVIEW_UNAVAILABLE,
                                "Could not load the preview.",
                            )
                            .source("preview")
                            .details(message.clone())
                            .dedupe_key(format!("preview:load:{url}")),
                            cx,
                        );
                    });
                }
                this.content = content;
                this.load_markdown_images(cx);
                this.load_markdown_code_highlights(cx);
                if let Some(fragment) = this.pending_fragment.take() {
                    this.scroll_to_heading(&fragment, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_markdown_images(&mut self, cx: &mut Context<Self>) {
        let Content::Markdown(blocks) = &self.content else {
            return;
        };
        let Some(base) = self
            .markdown_source_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .or_else(|| (!self.source_bound).then(|| self.url.clone()))
        else {
            return;
        };
        let generation = self.load_generation;
        let referenced_sources = markdown_image_sources(blocks);
        self.markdown_images
            .retain(|source, _| referenced_sources.contains(source));
        let sources = referenced_sources
            .into_iter()
            .filter_map(|source| {
                if self.markdown_images.contains_key(&source) {
                    return None;
                }
                resolve_markdown_image_path(&base, &source).map(|path| (source, path))
            })
            .collect::<Vec<_>>();
        if sources.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let images = cx
                .background_executor()
                .spawn(async move {
                    sources
                        .into_iter()
                        .filter_map(|(source, path)| {
                            let path = path.to_string_lossy().into_owned();
                            load_image(&path).ok().map(|image| (source, image))
                        })
                        .collect::<HashMap<_, _>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_generation != generation {
                    return;
                }
                this.markdown_images.extend(images);
                cx.notify();
            });
        })
        .detach();
    }

    fn load_markdown_code_highlights(&mut self, cx: &mut Context<Self>) {
        let Content::Markdown(blocks) = &self.content else {
            return;
        };
        let sources = blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let MdBlock::Code { lang, text, .. } = block else {
                    return None;
                };
                if text.len() > MAX_MARKDOWN_CODE_BLOCK_BYTES {
                    return None;
                }
                Some((
                    index,
                    markdown_fence_language(lang.as_deref()?)?,
                    text.clone(),
                ))
            })
            .collect::<Vec<_>>();
        if sources.is_empty() {
            return;
        }
        let generation = self.load_generation;
        cx.spawn(async move |this, cx| {
            let highlights = cx
                .background_executor()
                .spawn(async move {
                    sources
                        .into_iter()
                        .map(|(index, language, text)| {
                            let buffer = EditorBuffer::from_text(&text);
                            let snapshot = buffer.snapshot();
                            let mut highlighter = SyntaxHighlighter::new(language);
                            highlighter.update(&snapshot, 0..snapshot.byte_len());
                            let lines = (0..snapshot.line_count())
                                .map(|line| highlighter.line_runs(&snapshot, line))
                                .collect();
                            (index, lines)
                        })
                        .collect::<HashMap<_, _>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_generation != generation {
                    return;
                }
                this.markdown_syntax_runs = highlights;
                cx.notify();
            });
        })
        .detach();
    }

    fn open_external(&self) {
        if !self.url.is_empty() {
            open_external(&self.url);
        }
    }

    fn open_markdown_link(&mut self, base: &str, href: &str, cx: &mut Context<Self>) {
        match resolve_markdown_link(base, href) {
            Some(MarkdownLinkTarget::External(target)) => open_external(&target),
            Some(MarkdownLinkTarget::Anchor(fragment)) => {
                self.scroll_to_heading(&fragment, cx);
            }
            Some(MarkdownLinkTarget::Local { path, fragment }) => {
                self.set_url_with_fragment(path.to_string_lossy().into_owned(), fragment, cx);
            }
            None => {}
        }
    }

    fn scroll_to_heading(&mut self, fragment: &str, cx: &mut Context<Self>) {
        let Content::Markdown(blocks) = &self.content else {
            return;
        };
        if let Some(index) = heading_index_for_fragment(blocks, fragment) {
            self.markdown_scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    fn zoom_image(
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
    fn request_svg_raster(&mut self, zoom: f32, cx: &mut Context<Self>) {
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

    fn set_image_zoom(&mut self, zoom: ImageZoom, cx: &mut Context<Self>) {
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

    fn edit_image_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn begin_image_pan(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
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

    fn move_image_pan(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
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

    fn end_image_pan(&mut self, cx: &mut Context<Self>) {
        if self.image_pan.take().is_some() {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

/// Transparency backdrop: two subtle theme tones in alternating tiles,
/// painted only for the visible part so large zoomed images stay cheap.
fn checkerboard(a: gpui::Hsla, b: gpui::Hsla) -> impl IntoElement {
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

/// Hand `target` (a path or URL) to the OS "open" handler.
pub fn open_external(target: &str) {
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    if let Err(e) = std::process::Command::new(program).arg(target).spawn() {
        tracing::warn!(%e, target, "preview: failed to open externally");
    }
}

impl Focusable for PreviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        let image_viewer_unit = EditorSettings::try_get(cx)
            .and_then(|settings| settings.content().image_viewer_unit)
            .unwrap_or_default();
        let bg = theme.background();
        let fg = theme.foreground();
        let muted = theme.muted_foreground();
        let border = theme.border();
        let accent = theme.accent();
        let c = Palette::from_theme(theme);

        let address = if self.embedded {
            SharedString::default()
        } else if self.url.is_empty() {
            SharedString::from("No address")
        } else {
            SharedString::from(self.url.clone())
        };

        let body: gpui::AnyElement = match &self.content {
            Content::Empty => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("Open a file from the Explorer to preview it here.")
                .into_any_element(),
            Content::Loading => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("Loading preview…")
                .into_any_element(),
            Content::Image(image) => {
                let viewport = window.viewport_size();
                let fallback_width = f32::from(viewport.width);
                let fallback_height = f32::from(viewport.height);
                let bounds = self.image_scroll.bounds();
                let viewport_width = if f32::from(bounds.size.width) > 0.0 {
                    f32::from(bounds.size.width)
                } else {
                    fallback_width
                };
                let viewport_height = if f32::from(bounds.size.height) > 0.0 {
                    f32::from(bounds.size.height)
                } else {
                    fallback_height
                };
                let mut container = div()
                    .id("preview-image-canvas")
                    .flex_1()
                    .p_2()
                    .track_scroll(&self.image_scroll)
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                        if !(event.modifiers.platform || event.modifiers.control) {
                            return;
                        }
                        let delta = event.delta.pixel_delta(px(18.0)).y;
                        let factor = if delta < px(0.0) { 1.1 } else { 0.9 };
                        let viewport = window.viewport_size();
                        this.zoom_image(
                            factor,
                            f32::from(viewport.width),
                            f32::from(viewport.height),
                            Some(event.position),
                            cx,
                        );
                        cx.stop_propagation();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle);
                            this.begin_image_pan(event.position, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle);
                            this.begin_image_pan(event.position, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                        if matches!(
                            event.pressed_button,
                            Some(MouseButton::Left | MouseButton::Middle)
                        ) {
                            this.move_image_pan(event.position, cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                            this.end_image_pan(cx);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                            this.end_image_pan(cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                            this.end_image_pan(cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Middle,
                        cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                            this.end_image_pan(cx);
                        }),
                    );
                let image_body = match self.image_zoom {
                    ImageZoom::Fit => container
                        .relative()
                        .overflow_hidden()
                        .child(checkerboard(c.bg, c.muted_bg))
                        .child(
                            img(image.image.clone())
                                .object_fit(ObjectFit::Contain)
                                .size_full(),
                        ),
                    zoom => {
                        let scale = image_zoom_scale(zoom, 1.0);
                        let image_width = image.width as f32 * scale;
                        let image_height = image.height as f32 * scale;
                        let center_image = image_width <= viewport_width - 16.0
                            && image_height <= viewport_height - 16.0;
                        container = container
                            .overflow_x_scroll()
                            .overflow_y_scroll()
                            .flex()
                            .when(center_image, |element| {
                                element.items_center().justify_center()
                            });
                        container.child(
                            div()
                                .relative()
                                .w(px(image_width))
                                .h(px(image_height))
                                .flex_none()
                                .child(checkerboard(c.bg, c.muted_bg))
                                .child(img(image.image.clone()).size_full().flex_none()),
                        )
                    }
                };
                image_body.into_any_element()
            }
            Content::Markdown(blocks) => {
                let render = MarkdownRenderContext {
                    foreground: fg,
                    muted,
                    border,
                    accent,
                    primary: c.primary,
                    success: c.success,
                    warning: c.warning,
                    info: c.info,
                    base: &self.url,
                    images: &self.markdown_images,
                    syntax_runs: &self.markdown_syntax_runs,
                };
                let column = div()
                    .w_full()
                    .max_w(px(MARKDOWN_COLUMN_MAX_WIDTH))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(
                        blocks
                            .iter()
                            .enumerate()
                            .map(|(index, block)| render_block(index, block, &render, cx)),
                    );
                div()
                    .id("preview-md")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.markdown_scroll)
                    .px_6()
                    .py_5()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_color(fg)
                    .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                    .line_height(gpui::relative(1.55))
                    .child(column)
                    .into_any_element()
            }
            Content::Table(table) => {
                let row_status = if table.total_rows > table.rows.len() {
                    format!(
                        "Showing first {} of {} rows · {} columns",
                        table.rows.len(),
                        table.total_rows,
                        table.column_count
                    )
                } else {
                    format!("{} rows · {} columns", table.total_rows, table.column_count)
                };
                let rows = table.rows.iter().enumerate().map(|(row_index, row)| {
                    let cells = (0..table.column_count).map(|column_index| {
                        let value = row.get(column_index).cloned().unwrap_or_default();
                        div()
                            .w(px(180.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .px_2()
                            .py_1()
                            .border_r_1()
                            .border_b_1()
                            .border_color(border)
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .when(row_index == 0, |cell| {
                                cell.bg(accent)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(fg)
                            })
                            .child(SharedString::from(value))
                    });
                    div().flex().flex_none().children(cells)
                });
                div()
                    .id("preview-table")
                    .flex_1()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .track_scroll(&self.markdown_scroll)
                    .flex()
                    .flex_col()
                    .text_color(fg)
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_3()
                            .py_1()
                            .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                            .text_color(muted)
                            .child(SharedString::from(row_status)),
                    )
                    .children(rows)
                    .into_any_element()
            }
            Content::External { why } => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(div().text_color(muted).child(why.clone()))
                .child(
                    button(
                        "preview-open-external",
                        c,
                        ButtonVariant::Outlined,
                        ButtonSize::Sm,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, _| this.open_external()))
                    .child("Open in system browser"),
                )
                .into_any_element(),
            Content::Error(_) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_color(muted)
                .child("Preview unavailable")
                .into_any_element(),
            Content::Unsupported(message) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .text_color(muted)
                .child(message.clone())
                .into_any_element(),
        };

        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(30.0))
            .px_3()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                    .text_color(muted)
                    .overflow_hidden()
                    .child(address),
            )
            .when(matches!(self.content, Content::Image(_)), |element| {
                let zoom = match self.image_zoom {
                    ImageZoom::Fit => "Fit".to_string(),
                    ImageZoom::ActualSize => "100%".to_string(),
                    ImageZoom::Scale(scale) => format!("{:.0}%", scale * 100.0),
                };
                let metadata = match &self.content {
                    Content::Image(image) => image.metadata(image_viewer_unit),
                    _ => String::new(),
                };
                let zoom_control = if let Some(input) = self.image_zoom_input.as_ref() {
                    text_field_surface(
                        "preview-image-zoom-input",
                        c,
                        TextFieldState::Focused,
                        text_input(input, c),
                    )
                    .w(px(58.0))
                    .into_any_element()
                } else {
                    button(
                        "preview-image-zoom-level",
                        c,
                        ButtonVariant::Transparent,
                        ButtonSize::Xs,
                    )
                    .min_w(px(38.0))
                    .tooltip(|window, cx| {
                        Tooltip::new("Click to edit; right-click to reset to 100%.")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.edit_image_zoom(window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _event: &MouseDownEvent, _, cx| {
                            this.set_image_zoom(ImageZoom::ActualSize, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(zoom)
                    .into_any_element()
                };
                element
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                            .text_color(muted)
                            .child(metadata),
                    )
                    .child(
                        icon_button_builder("preview-image-zoom-out", c, IconName::Dash)
                            .size(ButtonSize::IconXs)
                            .render()
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let viewport = window.viewport_size();
                                this.zoom_image(
                                    0.8,
                                    f32::from(viewport.width),
                                    f32::from(viewport.height),
                                    None,
                                    cx,
                                );
                            })),
                    )
                    .child(zoom_control)
                    .child(
                        icon_button_builder("preview-image-zoom-in", c, IconName::Plus)
                            .size(ButtonSize::IconXs)
                            .render()
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let viewport = window.viewport_size();
                                this.zoom_image(
                                    1.25,
                                    f32::from(viewport.width),
                                    f32::from(viewport.height),
                                    None,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        labonair_ui_kit::button(
                            "preview-image-actual-size",
                            c,
                            ButtonVariant::Transparent,
                            ButtonSize::Xs,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_image_zoom(ImageZoom::ActualSize, cx);
                        }))
                        .child("100%"),
                    )
                    .child(
                        labonair_ui_kit::button(
                            "preview-image-fit",
                            c,
                            ButtonVariant::Transparent,
                            ButtonSize::Xs,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_image_zoom(ImageZoom::Fit, cx);
                        }))
                        .child("Fit"),
                    )
            })
            .when(!self.source_bound, |d| {
                d.child(
                    labonair_ui_kit::button(
                        "preview-reload",
                        c,
                        ButtonVariant::Transparent,
                        ButtonSize::Xs,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx)))
                    .child("Reload"),
                )
            })
            .when(!self.url.is_empty(), |d| {
                d.child(
                    labonair_ui_kit::button(
                        "preview-external",
                        c,
                        ButtonVariant::Transparent,
                        ButtonSize::Xs,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, _| this.open_external()))
                    .child("Open externally"),
                )
            });

        div()
            .track_focus(&self.focus_handle)
            .key_context("Preview")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.image_zoom_input.is_some() {
                    this.image_zoom_input = None;
                    window.focus(&this.focus_handle);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .child(header)
            .child(body)
    }
}

#[cfg(test)]
mod tests;
