// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;

use gpui::AppContext;

#[test]
fn previewable_matches_reference_extensions() {
    assert!(is_previewable("/x/report.md"));
    assert!(is_previewable("/x/pic.PNG"));
    assert!(is_previewable("/x/data.csv"));
    assert!(is_previewable("https://example.com/a.html"));
    assert!(!is_previewable("/x/main.rs"));
    assert!(!is_previewable("/x/Makefile"));
}

#[test]
fn remote_urls_resolve_to_external() {
    assert!(matches!(
        resolve("https://example.com"),
        Content::External { .. }
    ));
    assert!(matches!(resolve("/tmp/x.html"), Content::External { .. }));
    assert!(matches!(resolve(""), Content::Empty));
}

#[test]
fn delimited_preview_parses_quotes_escaped_quotes_and_embedded_newlines() {
    let table = parse_delimited(
        "name,note\r\nAda,\"hello, \"\"world\"\"\"\r\nGrace,\"line 1\nline 2\"\r\n",
        ',',
    )
    .expect("valid CSV");
    assert_eq!(table.column_count, 2);
    assert_eq!(table.total_rows, 3);
    assert_eq!(table.rows[0], ["name", "note"]);
    assert_eq!(table.rows[1], ["Ada", "hello, \"world\""]);
    assert_eq!(table.rows[2], ["Grace", "line 1\nline 2"]);

    let tabular = parse_delimited("left\tright\n1\t2", '\t').expect("valid TSV");
    assert_eq!(tabular.rows[1], ["1", "2"]);
}

#[test]
fn delimited_preview_reports_unclosed_quotes_and_caps_rendered_rows() {
    assert!(parse_delimited("name,comment\nAda,\"unfinished", ',').is_err());

    let text = (0..MAX_TABLE_PREVIEW_ROWS + 5)
        .map(|index| format!("{index},value"))
        .collect::<Vec<_>>()
        .join("\n");
    let table = parse_delimited(&text, ',').expect("valid CSV");
    assert_eq!(table.total_rows, MAX_TABLE_PREVIEW_ROWS + 5);
    assert_eq!(table.rows.len(), MAX_TABLE_PREVIEW_ROWS);
}

#[test]
fn csv_resolves_to_a_native_table_preview() {
    let path = std::env::temp_dir().join(format!(
        "labonair-preview-table-{}-{}.csv",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&path, "name,score\nAda,10\n").expect("write fixture");

    match resolve(path.to_str().expect("UTF-8 temp path")) {
        Content::Table(table) => {
            assert_eq!(table.total_rows, 2);
            assert_eq!(table.rows[1], ["Ada", "10"]);
        }
        _ => panic!("CSV should resolve to a table preview"),
    }

    let _ = std::fs::remove_file(path);
}

#[test]
fn svg_preview_renders_a_bounded_native_image() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="4096"><rect width="100%" height="100%" fill="#d33"/></svg>"##;

    let image = render_svg(svg).expect("valid SVG should render");

    assert_eq!(image.format, "SVG");
    assert_eq!(image.width, 2_048);
    assert_eq!(image.height, 1_024);
    assert_eq!(image.byte_len, svg.len());
}

#[test]
fn svg_file_resolves_to_a_native_preview_image() {
    let path = std::env::temp_dir().join(format!(
        "labonair-preview-svg-{}-{}.svg",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::write(
        &path,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="16"><circle cx="8" cy="8" r="6" fill="blue"/></svg>"#,
    )
    .expect("write SVG fixture");

    match resolve(path.to_str().expect("UTF-8 temp path")) {
        Content::Image(image) => {
            assert_eq!(image.format, "SVG");
            assert_eq!((image.width, image.height), (24, 16));
        }
        _ => panic!("SVG should resolve to a native image preview"),
    }

    let _ = std::fs::remove_file(path);
}

#[test]
fn svg_preview_rejects_malformed_documents() {
    assert!(render_svg(b"<svg><rect></svg>").is_err());
}

#[test]
fn svg_raster_density_follows_zoom_within_the_texture_cap() {
    assert_eq!(svg_raster_density(0.25, 100, 100), 1.0);
    assert_eq!(svg_raster_density(2.0, 100, 100), 4.0);
    // 1000 px logical edge: capped at 4096 / 1000.
    assert!((svg_raster_density(8.0, 1000, 500) - 4.096).abs() < 1e-3);
    assert!(svg_needs_reraster(1.0, 4.0));
    assert!(!svg_needs_reraster(4.0, 4.2));
    assert!(svg_needs_reraster(4.0, 1.0));
}

#[test]
fn svg_rasterizes_at_the_requested_density() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red"/></svg>"#;
    let (_, w, h) = rasterize_svg(svg, 3.0).expect("renders");
    assert_eq!((w, h), (60, 30));
}

#[test]
fn image_fit_preserves_aspect_ratio_and_zoom_stays_bounded() {
    assert_eq!(fit_image_scale(4000, 2000, 1000.0, 500.0), 0.25);
    assert_eq!(fit_image_scale(100, 100, 1000.0, 800.0), 1.0);
    assert_eq!(image_zoom_scale(ImageZoom::ActualSize, 0.25), 1.0);
    assert_eq!(image_zoom_scale(ImageZoom::Fit, 0.25), 0.25);
    assert_eq!(
        image_zoom_preset(PreviewImageAction::ResetZoom),
        Some(ImageZoom::ActualSize)
    );
    assert_eq!(
        image_zoom_preset(PreviewImageAction::ZoomToActualSize),
        Some(ImageZoom::ActualSize)
    );
    assert_eq!(
        image_zoom_preset(PreviewImageAction::ZoomToFit),
        Some(ImageZoom::Fit)
    );
    assert_eq!(
        parse_image_zoom_percent("75%"),
        Some(ImageZoom::Scale(0.75))
    );
    assert_eq!(parse_image_zoom_percent("100"), Some(ImageZoom::ActualSize));
    assert_eq!(
        parse_image_zoom_percent("2000%"),
        Some(ImageZoom::Scale(MAX_IMAGE_ZOOM))
    );
    assert_eq!(parse_image_zoom_percent("not a zoom"), None);
    assert_eq!(parse_image_zoom_percent("NaN"), None);
    assert_eq!(
        image_zoom_scale(ImageZoom::Scale(20.0), 0.25),
        MAX_IMAGE_ZOOM
    );
    assert_eq!(
        image_zoom_scale(ImageZoom::Scale(0.0), 0.25),
        MIN_IMAGE_ZOOM
    );
}

#[test]
fn image_zoom_keeps_the_point_under_the_pointer_stationary() {
    assert_eq!(image_scroll_offset_after_zoom(100.0, 0.0, 2.0), -100.0);
    assert_eq!(image_scroll_offset_after_zoom(80.0, -20.0, 1.5), -70.0);
}

#[test]
fn image_pan_tracks_pointer_delta_from_the_drag_origin() {
    assert_eq!(image_scroll_offset_after_pan(100.0, -20.0, 130.0), 10.0);
    assert_eq!(image_scroll_offset_after_pan(40.0, -60.0, 20.0), -80.0);
}

#[test]
fn image_preview_records_decoded_metadata() {
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 3)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let path = std::env::temp_dir().join(format!(
        "labonair-preview-image-{}-{}.png",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&path, encoded.into_inner()).unwrap();

    let preview = load_image(path.to_str().unwrap()).unwrap();
    assert_eq!((preview.width, preview.height), (2, 3));
    assert_eq!(preview.format, "PNG");
    assert_eq!(preview.bits_per_pixel, 24);
    assert!(preview
        .metadata(labonair_settings::content::editor::ImageViewerUnit::Binary)
        .contains("2 × 3 · PNG · 24 bpp"));
    assert!(preview
        .metadata(labonair_settings::content::editor::ImageViewerUnit::Binary)
        .ends_with(&format_image_size(
            preview.byte_len,
            labonair_settings::content::editor::ImageViewerUnit::Binary
        )));

    let _ = std::fs::remove_file(path);
}

#[test]
fn image_size_uses_binary_units() {
    use labonair_settings::content::editor::ImageViewerUnit;

    assert_eq!(format_image_size(0, ImageViewerUnit::Binary), "0 B");
    assert_eq!(format_image_size(1023, ImageViewerUnit::Binary), "1023 B");
    assert_eq!(format_image_size(1024, ImageViewerUnit::Binary), "1.0 KiB");
    assert_eq!(
        format_image_size(1024 * 1024, ImageViewerUnit::Binary),
        "1.0 MiB"
    );
}

#[test]
fn image_size_uses_decimal_units_when_configured() {
    use labonair_settings::content::editor::ImageViewerUnit;

    assert_eq!(format_image_size(999, ImageViewerUnit::Decimal), "999 B");
    assert_eq!(format_image_size(1000, ImageViewerUnit::Decimal), "1.0 kB");
    assert_eq!(
        format_image_size(1_000_000, ImageViewerUnit::Decimal),
        "1.0 MB"
    );
}

#[test]
fn markdown_links_resolve_relative_files_and_allow_only_known_external_schemes() {
    assert_eq!(
        resolve_markdown_link("/docs/readme.md", "guide/next.md#intro"),
        Some(MarkdownLinkTarget::Local {
            path: PathBuf::from("/docs/guide/next.md"),
            fragment: Some("intro".into()),
        })
    );
    assert_eq!(
        resolve_markdown_link("/docs/readme.md", "https://example.com/help"),
        Some(MarkdownLinkTarget::External(
            "https://example.com/help".into()
        ))
    );
    assert_eq!(
        resolve_markdown_link("/docs/readme.md", "mailto:docs@example.com"),
        Some(MarkdownLinkTarget::External(
            "mailto:docs@example.com".into()
        ))
    );
    assert_eq!(
        resolve_markdown_link("/docs/readme.md", "javascript:alert(1)"),
        None
    );
    assert_eq!(
        resolve_markdown_link("/docs/readme.md", "#section"),
        Some(MarkdownLinkTarget::Anchor("section".into()))
    );
}

#[test]
fn markdown_images_resolve_only_to_local_files() {
    assert_eq!(
        resolve_markdown_image_path("/docs/readme.md", "images/diagram.png"),
        Some(PathBuf::from("/docs/images/diagram.png"))
    );
    assert_eq!(
        resolve_markdown_image_path("/docs/readme.md", "https://example.com/image.png"),
        None
    );
    assert_eq!(
        resolve_markdown_image_path("/docs/readme.md", "#section"),
        None
    );
}

#[test]
fn markdown_fence_languages_map_to_editor_languages() {
    assert_eq!(markdown_fence_language("rust"), Some(Language::Rust));
    assert_eq!(markdown_fence_language("{.rs}").unwrap(), Language::Rust);
    assert_eq!(
        markdown_fence_language("typescript title=sample.ts"),
        Some(Language::TypeScript)
    );
    assert_eq!(markdown_fence_language("unknown"), None);
}

#[test]
fn heading_fragments_normalize_text_and_distinguish_duplicates() {
    let blocks = parse_markdown("# Hello, World!\n\n## Hello World\n\n### Other");
    assert_eq!(heading_index_for_fragment(&blocks, "hello-world"), Some(0));
    assert_eq!(
        heading_index_for_fragment(&blocks, "hello-world-1"),
        Some(1)
    );
    assert_eq!(heading_index_for_fragment(&blocks, "other"), Some(2));
    assert_eq!(heading_index_for_fragment(&blocks, "missing"), None);
}

#[test]
fn markdown_file_resolves_to_blocks() {
    let dir = std::env::temp_dir().join(format!("labonair-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("a.md");
    std::fs::write(&f, "# Title\n\nbody text\n").unwrap();
    match resolve(f.to_str().unwrap()) {
        Content::Markdown(blocks) => assert!(!blocks.is_empty()),
        _ => panic!("expected markdown"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn local_preview_shows_loading_then_resolves_file(cx: &mut gpui::TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "labonair-preview-async-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("async.md");
    std::fs::write(&path, "# Loaded in background").unwrap();

    let view = cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| PreviewView::new(theme, cx))
    });
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_url(path.to_string_lossy().into_owned(), cx);
            assert!(matches!(preview.content, Content::Loading));
        });
    });
    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        let preview = view.read(cx);
        assert!(matches!(
            &preview.content,
            Content::Markdown(blocks)
                if matches!(blocks.first(), Some(MdBlock::Heading { spans, .. })
                    if spans.iter().any(|span| span.plain() == "Loaded in background"))
        ));
    });

    let stale_path = dir.join("stale.md");
    std::fs::write(&stale_path, "# Stale disk content").unwrap();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_url(stale_path.to_string_lossy().into_owned(), cx);
            preview.set_editor_source(
                Some(path.clone()),
                Language::Markdown,
                labonair_editor::EditorBuffer::from_text("# Current editor source").snapshot(),
                cx,
            );
        });
    });
    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        let preview = view.read(cx);
        assert!(matches!(
            &preview.content,
            Content::Markdown(blocks)
                if matches!(blocks.first(), Some(MdBlock::Heading { spans, .. })
                    if spans.iter().any(|span| span.plain() == "Current editor source"))
        ));
        assert!(preview.source_bound);
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn svg_preview_renders_the_current_editor_revision_in_background(cx: &mut gpui::TestAppContext) {
    let view = cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| PreviewView::new(theme, cx))
    });
    let source = labonair_editor::EditorBuffer::from_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="16"><rect width="24" height="16" fill="red"/></svg>"#,
    )
    .snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_svg_source(Some(PathBuf::from("/assets/icon.svg")), source, cx);
            assert!(matches!(preview.content, Content::Loading));
        });
    });

    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        let preview = view.read(cx);
        assert_eq!(preview.url(), "/assets/icon.svg");
        assert!(preview.source_bound);
        assert!(matches!(
            &preview.content,
            Content::Image(image) if image.format == "SVG" && image.width == 24
        ));
    });

    let updated_source = labonair_editor::EditorBuffer::from_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="16"><rect width="30" height="16" fill="blue"/></svg>"#,
    )
    .snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.image_zoom = ImageZoom::Scale(1.5);
            preview.set_editor_svg_source(
                Some(PathBuf::from("/assets/icon.svg")),
                updated_source,
                cx,
            );
            assert_eq!(preview.image_zoom, ImageZoom::Scale(1.5));
        });
    });
    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        assert!(matches!(
            &view.read(cx).content,
            Content::Image(image) if image.format == "SVG" && image.width == 30
        ));
    });

    let not_svg = labonair_editor::EditorBuffer::from_text("<root />").snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_svg_source(Some(PathBuf::from("/docs/readme.xml")), not_svg, cx);
            assert!(matches!(
                &preview.content,
                Content::Unsupported(message) if message.contains("not SVG")
            ));
        });
    });
}

#[gpui::test]
fn table_preview_parses_the_current_editor_revision_in_background(cx: &mut gpui::TestAppContext) {
    let view = cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| PreviewView::new(theme, cx))
    });
    let source =
        labonair_editor::EditorBuffer::from_text("name,note\nAda,\"hello, world\"").snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_tabular_source(Some(PathBuf::from("/data/people.csv")), source, cx);
            assert!(matches!(preview.content, Content::Loading));
        });
    });

    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        let preview = view.read(cx);
        assert!(preview.source_bound);
        assert!(matches!(
            &preview.content,
            Content::Table(table)
                if table.total_rows == 2 && table.rows[1] == ["Ada", "hello, world"]
        ));
    });
}

#[gpui::test]
fn local_markdown_images_load_in_the_background(cx: &mut gpui::TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "labonair-preview-markdown-image-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(dir.join("images")).unwrap();
    let image_path = dir.join("images/diagram.png");
    let markdown_path = dir.join("readme.md");
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 3)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&image_path, encoded.into_inner()).unwrap();
    std::fs::write(&markdown_path, "![Diagram](images/diagram.png)").unwrap();

    let view = cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| PreviewView::new(theme, cx))
    });
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_url(markdown_path.to_string_lossy().into_owned(), cx);
        });
    });
    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        let preview = view.read(cx);
        let image = preview
            .markdown_images
            .get("images/diagram.png")
            .expect("local Markdown image should be decoded");
        assert_eq!((image.width, image.height), (2, 3));
    });

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn markdown_code_blocks_use_editor_syntax_highlighting(cx: &mut gpui::TestAppContext) {
    let view = cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| PreviewView::new(theme, cx))
    });
    let source =
        labonair_editor::EditorBuffer::from_text("```rust\nfn main() { let answer = 42; }\n```")
            .snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_source(
                Some(PathBuf::from("/docs/readme.md")),
                Language::Markdown,
                source,
                cx,
            );
        });
    });

    cx.background_executor.run_until_parked();
    cx.update(|cx| {
        let preview = view.read(cx);
        let lines = preview
            .markdown_syntax_runs
            .get(&0)
            .expect("the Rust fence should have highlighted runs");
        assert!(lines
            .iter()
            .flatten()
            .any(|run| { run.kind == Some(HighlightKind::Keyword) && run.text == "fn" }));
    });
}

#[gpui::test]
fn markdown_preview_tracks_editor_buffer_revisions(cx: &mut gpui::TestAppContext) {
    let view = cx.update(|cx| {
        let theme = cx.new(|_| ThemeStore::new(gpui::WindowAppearance::Light));
        cx.new(|cx| PreviewView::new(theme, cx))
    });
    let first = labonair_editor::EditorBuffer::from_text("# Initial").snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_source(
                Some(PathBuf::from("/docs/readme.md")),
                Language::Markdown,
                first,
                cx,
            );
        });
    });
    cx.update(|cx| {
        let preview = view.read(cx);
        assert_eq!(preview.url(), "/docs/readme.md");
        assert!(preview.source_bound);
        assert!(matches!(
            preview.content,
            Content::Markdown(ref blocks)
                if matches!(blocks.first(), Some(MdBlock::Heading { spans, .. })
                    if spans.iter().any(|span| span.plain() == "Initial"))
        ));
    });

    let second = labonair_editor::EditorBuffer::from_text("# Updated").snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_source(
                Some(PathBuf::from("/docs/readme.md")),
                Language::Markdown,
                second,
                cx,
            );
        });
    });
    cx.update(|cx| {
        let preview = view.read(cx);
        assert!(matches!(
            preview.content,
            Content::Markdown(ref blocks)
                if matches!(blocks.first(), Some(MdBlock::Heading { spans, .. })
                    if spans.iter().any(|span| span.plain() == "Updated"))
        ));
    });

    let code = labonair_editor::EditorBuffer::from_text("fn main() {}").snapshot();
    cx.update(|cx| {
        view.update(cx, |preview, cx| {
            preview.set_editor_source(
                Some(PathBuf::from("/docs/main.rs")),
                Language::Rust,
                code,
                cx,
            );
        });
    });
    cx.update(|cx| {
        let preview = view.read(cx);
        assert_eq!(preview.url(), "/docs/main.rs");
        assert!(matches!(preview.content, Content::Unsupported(_)));
    });
}
