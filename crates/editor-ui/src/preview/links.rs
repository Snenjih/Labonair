// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Markdown link, image-source and heading-anchor resolution.

use super::*;

pub(super) fn ext_of(target: &str) -> Option<String> {
    let path = match target.split_once("://") {
        Some((_, rest)) => rest,
        None => target,
    };
    Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

pub(super) fn is_remote_url(target: &str) -> bool {
    target.starts_with("http://") || target.starts_with("https://")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MarkdownLinkTarget {
    External(String),
    Anchor(String),
    Local {
        path: PathBuf,
        fragment: Option<String>,
    },
}

pub(super) fn resolve_markdown_link(base: &str, href: &str) -> Option<MarkdownLinkTarget> {
    let href = href.trim();
    if href.is_empty() {
        return None;
    }
    if let Some(fragment) = href.strip_prefix('#') {
        return Some(MarkdownLinkTarget::Anchor(fragment.to_string()));
    }
    if let Some((scheme, _)) = href.split_once(':') {
        let is_scheme = !scheme.is_empty()
            && scheme.chars().enumerate().all(|(index, character)| {
                character.is_ascii_alphabetic()
                    || (index > 0
                        && (character.is_ascii_digit() || matches!(character, '+' | '.' | '-')))
            });
        if is_scheme {
            return matches!(
                scheme.to_ascii_lowercase().as_str(),
                "http" | "https" | "mailto"
            )
            .then(|| MarkdownLinkTarget::External(href.to_string()));
        }
    }
    if is_remote_url(base) {
        return None;
    }
    let (target, fragment) = href
        .split_once('#')
        .map(|(target, fragment)| (target, Some(fragment.to_string())))
        .unwrap_or((href, None));
    let target = target.split('?').next().unwrap_or_default();
    if target.is_empty() {
        return None;
    }
    let target = Path::new(target);
    let path = if target.is_absolute() {
        target.to_path_buf()
    } else {
        Path::new(base).parent()?.join(target)
    };
    Some(MarkdownLinkTarget::Local { path, fragment })
}

pub(super) fn resolve_markdown_image_path(base: &str, src: &str) -> Option<PathBuf> {
    match resolve_markdown_link(base, src)? {
        MarkdownLinkTarget::Local { path, .. } => Some(path),
        MarkdownLinkTarget::External(_) | MarkdownLinkTarget::Anchor(_) => None,
    }
}

pub(super) fn markdown_fence_language(value: &str) -> Option<Language> {
    let value = value
        .trim()
        .trim_start_matches('{')
        .trim_start_matches('.')
        .split_whitespace()
        .next()?
        .trim_end_matches('}')
        .to_ascii_lowercase();
    Some(match value.as_str() {
        "rs" | "rust" => Language::Rust,
        "toml" => Language::Toml,
        "json" | "jsonc" => Language::Json,
        "yaml" | "yml" => Language::Yaml,
        "md" | "markdown" => Language::Markdown,
        "html" | "htm" => Language::Html,
        "xml" | "svg" => Language::Xml,
        "css" | "scss" | "less" => Language::Css,
        "js" | "javascript" | "jsx" | "mjs" | "cjs" => Language::JavaScript,
        "ts" | "typescript" | "tsx" => Language::TypeScript,
        "py" | "python" | "pyi" => Language::Python,
        "go" => Language::Go,
        "c" | "h" => Language::C,
        "cc" | "cpp" | "cxx" | "hpp" | "c++" => Language::Cpp,
        "sh" | "bash" | "shell" => Language::Shell,
        "sql" => Language::Sql,
        "java" => Language::Java,
        "php" => Language::Php,
        "rb" | "ruby" => Language::Ruby,
        "swift" => Language::Swift,
        "kt" | "kotlin" => Language::Kotlin,
        _ => return None,
    })
}

pub(super) fn markdown_image_sources(blocks: &[MdBlock]) -> Vec<String> {
    pub(super) fn append(spans: &[Inline], seen: &mut HashSet<String>, sources: &mut Vec<String>) {
        for span in spans {
            if let Inline::Image { src, .. } = span {
                if seen.insert(src.clone()) {
                    sources.push(src.clone());
                }
            }
        }
    }

    let mut seen = HashSet::new();
    let mut sources = Vec::new();
    for block in blocks {
        match block {
            MdBlock::Heading { spans, .. } | MdBlock::Paragraph(spans) | MdBlock::Quote(spans) => {
                append(spans, &mut seen, &mut sources)
            }
            MdBlock::Bullets(items) => {
                for item in items {
                    append(item, &mut seen, &mut sources);
                }
            }
            MdBlock::Ordered(items) => {
                for (_, item) in items {
                    append(item, &mut seen, &mut sources);
                }
            }
            MdBlock::Table { headers, rows } => {
                for cell in headers.iter().chain(rows.iter().flatten()) {
                    append(cell, &mut seen, &mut sources);
                }
            }
            MdBlock::Code { .. } | MdBlock::Rule => {}
        }
    }
    sources
}

pub(super) fn heading_index_for_fragment(blocks: &[MdBlock], fragment: &str) -> Option<usize> {
    let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
    let mut seen = HashMap::<String, usize>::new();
    for (index, block) in blocks.iter().enumerate() {
        let MdBlock::Heading { spans, .. } = block else {
            continue;
        };
        let text = spans.iter().map(Inline::plain).collect::<String>();
        let base = heading_slug(&text);
        if base.is_empty() {
            continue;
        }
        let duplicate_index = seen.entry(base.clone()).or_default();
        let slug = if *duplicate_index == 0 {
            base
        } else {
            format!("{base}-{duplicate_index}")
        };
        *duplicate_index += 1;
        if slug == fragment {
            return Some(index);
        }
    }
    None
}

pub(super) fn heading_slug(text: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for character in text.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(character);
            pending_dash = false;
        } else {
            pending_dash = true;
        }
    }
    slug
}
