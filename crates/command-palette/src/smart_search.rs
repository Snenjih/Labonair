// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Prepared, field-aware matching for Smart command-palette search.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;

use labonair_command_palette_core::CommandSubmenu;

use crate::model::PaletteData;
use labonair_util::fuzzy::SearchMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaletteMode {
    Smart,
    Legacy(SearchMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Title,
    Alias,
    SearchTerm,
    Subtitle,
    Section,
}

impl FieldKind {
    fn priority(self) -> u8 {
        match self {
            Self::Title => 0,
            Self::Alias | Self::SearchTerm => 1,
            Self::Subtitle | Self::Section => 2,
        }
    }

    fn is_primary(self) -> bool {
        matches!(self, Self::Title | Self::Alias | Self::SearchTerm)
    }
}

#[derive(Clone, Debug)]
struct SearchToken {
    chars: Vec<char>,
    source_ranges: Vec<Range<usize>>,
    word_index: usize,
}

impl SearchToken {
    fn value(&self) -> String {
        self.chars.iter().collect()
    }
}

#[derive(Clone, Debug)]
struct SearchField {
    kind: FieldKind,
    normalized: String,
    acronym: String,
    tokens: Vec<SearchToken>,
}

impl SearchField {
    fn new(kind: FieldKind, text: &str) -> Self {
        let mut tokens = Vec::new();
        let mut current_chars = Vec::new();
        let mut current_ranges = Vec::new();
        for (start, ch) in text.char_indices() {
            let end = start + ch.len_utf8();
            if ch.is_alphanumeric() {
                for value in ch.to_lowercase() {
                    current_chars.push(value);
                    current_ranges.push(start..end);
                }
            } else if !current_chars.is_empty() {
                tokens.push(SearchToken {
                    chars: std::mem::take(&mut current_chars),
                    source_ranges: std::mem::take(&mut current_ranges),
                    word_index: tokens.len(),
                });
            }
        }
        if !current_chars.is_empty() {
            tokens.push(SearchToken {
                chars: current_chars,
                source_ranges: current_ranges,
                word_index: tokens.len(),
            });
        }
        let normalized = tokens
            .iter()
            .map(SearchToken::value)
            .collect::<Vec<_>>()
            .join(" ");
        let acronym = tokens
            .iter()
            .filter_map(|token| token.chars.first().copied())
            .collect();
        Self {
            kind,
            normalized,
            acronym,
            tokens,
        }
    }
}

/// One command or static submenu row, normalized once when palette data lands.
#[derive(Clone, Debug)]
pub(crate) struct SearchDocument {
    fields: Vec<SearchField>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SearchIndex {
    pub commands: Vec<SearchDocument>,
    pub submenus: HashMap<CommandSubmenu, Vec<SearchDocument>>,
}

impl SearchIndex {
    pub(crate) fn from_data(data: &PaletteData) -> Self {
        let mut submenus = HashMap::new();
        for snapshot in data.submenus.iter() {
            submenus
                .entry(snapshot.descriptor.submenu)
                .or_insert_with(|| {
                    snapshot
                        .items
                        .iter()
                        .map(|item| {
                            SearchDocument::new(
                                &item.title,
                                &[],
                                &item.search_terms,
                                item.subtitle.as_deref(),
                                item.section.as_deref().or(Some(&snapshot.descriptor.title)),
                            )
                        })
                        .collect()
                });
        }
        Self {
            commands: data
                .commands
                .iter()
                .map(|command| {
                    SearchDocument::new(
                        &command.title,
                        &command.aliases,
                        &command.search_terms,
                        None,
                        Some(&command.section),
                    )
                })
                .collect(),
            submenus,
        }
    }
}

impl SearchDocument {
    pub(crate) fn new(
        title: &str,
        aliases: &[String],
        search_terms: &[String],
        subtitle: Option<&str>,
        section: Option<&str>,
    ) -> Self {
        let mut fields = vec![SearchField::new(FieldKind::Title, title)];
        fields.extend(
            aliases
                .iter()
                .map(|value| SearchField::new(FieldKind::Alias, value)),
        );
        fields.extend(
            search_terms
                .iter()
                .map(|value| SearchField::new(FieldKind::SearchTerm, value)),
        );
        if let Some(subtitle) = subtitle {
            fields.push(SearchField::new(FieldKind::Subtitle, subtitle));
        }
        if let Some(section) = section {
            fields.push(SearchField::new(FieldKind::Section, section));
        }
        Self { fields }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SmartQuery {
    normalized: String,
    compact: String,
    tokens: Vec<Vec<char>>,
}

impl SmartQuery {
    pub(crate) fn new(query: &str) -> Self {
        let field = SearchField::new(FieldKind::Title, query);
        let tokens = field
            .tokens
            .iter()
            .map(|token| token.chars.clone())
            .collect::<Vec<Vec<char>>>();
        let normalized = tokens
            .iter()
            .map(|token| token.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join(" ");
        let compact = tokens.iter().flatten().collect();
        Self {
            normalized,
            compact,
            tokens,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    pub(crate) fn token_strings(&self) -> Vec<String> {
        self.tokens
            .iter()
            .map(|token| token.iter().collect())
            .collect()
    }
}

#[derive(Clone, Debug, Default)]
struct ScratchHit {
    matched: bool,
    quality: u8,
    field_index: usize,
    word_index: usize,
    consecutive: usize,
    positions: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct SmartScratch {
    hits: Vec<ScratchHit>,
    candidate_positions: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct SmartMatch {
    pub class: u8,
    pub coverage: usize,
    pub query_tokens: usize,
    field_priority: u8,
    position: usize,
    consecutive: usize,
    pub title_ranges: Vec<Range<usize>>,
}

impl SmartMatch {
    pub(crate) fn compare_primary(&self, other: &Self) -> Ordering {
        let self_full = self.coverage == self.query_tokens;
        let other_full = other.coverage == other.query_tokens;
        other_full
            .cmp(&self_full)
            .then_with(|| other.coverage.cmp(&self.coverage))
            .then_with(|| other.class.cmp(&self.class))
    }

    pub(crate) fn compare_details(&self, other: &Self) -> Ordering {
        self.field_priority
            .cmp(&other.field_priority)
            .then_with(|| self.position.cmp(&other.position))
            .then_with(|| other.consecutive.cmp(&self.consecutive))
    }

    pub(crate) fn compare_text(&self, other: &Self) -> Ordering {
        self.compare_primary(other)
            .then_with(|| self.compare_details(other))
    }
}

#[cfg(test)]
pub(crate) fn rank(document: &SearchDocument, query: &SmartQuery) -> Option<SmartMatch> {
    rank_with_scratch(document, query, &mut SmartScratch::default())
}

pub(crate) fn rank_with_scratch(
    document: &SearchDocument,
    query: &SmartQuery,
    scratch: &mut SmartScratch,
) -> Option<SmartMatch> {
    if query.is_empty() {
        return Some(SmartMatch {
            class: 0,
            coverage: 0,
            query_tokens: 0,
            field_priority: 0,
            position: 0,
            consecutive: 0,
            title_ranges: Vec::new(),
        });
    }

    scratch
        .hits
        .resize_with(query.tokens.len(), ScratchHit::default);
    for hit in &mut scratch.hits {
        hit.matched = false;
        hit.positions.clear();
    }

    let title = &document.fields[0];
    let exact_title = title.normalized == query.normalized;
    let exact_alias_or_term = document.fields.iter().any(|field| {
        matches!(field.kind, FieldKind::Alias | FieldKind::SearchTerm)
            && field.normalized == query.normalized
    });
    let title_prefix = title.normalized.starts_with(&query.normalized);
    let title_phrase = title.normalized.contains(&query.normalized);
    let alias_phrase = document.fields.iter().any(|field| {
        matches!(field.kind, FieldKind::Alias | FieldKind::SearchTerm)
            && field.normalized.contains(&query.normalized)
    });
    let acronym_field = (query.tokens.len() == 1 && query.compact.chars().count() >= 2)
        .then(|| {
            document
                .fields
                .iter()
                .position(|field| field.kind.is_primary() && field.acronym == query.compact)
        })
        .flatten();

    for (query_index, query_token) in query.tokens.iter().enumerate() {
        for (field_index, field) in document.fields.iter().enumerate() {
            for token in &field.tokens {
                let Some(quality) =
                    token_quality_into(query_token, &token.chars, &mut scratch.candidate_positions)
                else {
                    continue;
                };
                let consecutive = scratch
                    .candidate_positions
                    .windows(2)
                    .filter(|pair| pair[1] == pair[0] + 1)
                    .count();
                let best = &mut scratch.hits[query_index];
                let better = !best.matched
                    || quality
                        .cmp(&best.quality)
                        .then_with(|| {
                            document.fields[best.field_index]
                                .kind
                                .priority()
                                .cmp(&field.kind.priority())
                        })
                        .then_with(|| best.field_index.cmp(&field_index))
                        .then_with(|| best.word_index.cmp(&token.word_index))
                        .then_with(|| consecutive.cmp(&best.consecutive))
                        == Ordering::Greater;
                if better {
                    best.matched = true;
                    best.quality = quality;
                    best.field_index = field_index;
                    best.word_index = token.word_index;
                    best.consecutive = consecutive;
                    best.positions.clone_from(&scratch.candidate_positions);
                }
            }
        }
    }

    let found_tokens = scratch.hits.iter().filter(|hit| hit.matched).count();
    if found_tokens == 0 && acronym_field.is_none() {
        return None;
    }
    let coverage = if found_tokens == 0 { 1 } else { found_tokens };
    let full = coverage == query.tokens.len();
    let all_title_exact_or_prefix = full
        && query.tokens.iter().all(|query_token| {
            title.tokens.iter().any(|token| {
                token_quality_into(query_token, &token.chars, &mut scratch.candidate_positions)
                    .is_some_and(|quality| quality >= 4)
            })
        });
    let all_primary_exact_or_prefix = full
        && query.tokens.iter().all(|query_token| {
            document.fields.iter().any(|field| {
                field.kind.is_primary()
                    && field.tokens.iter().any(|token| {
                        token_quality_into(
                            query_token,
                            &token.chars,
                            &mut scratch.candidate_positions,
                        )
                        .is_some_and(|quality| quality >= 4)
                    })
            })
        });
    let is_primary = |hit: &ScratchHit| document.fields[hit.field_index].kind.is_primary();
    let typo = scratch
        .hits
        .iter()
        .filter(|hit| hit.matched)
        .any(|hit| is_primary(hit) && hit.quality == 3);
    let fuzzy = scratch
        .hits
        .iter()
        .filter(|hit| hit.matched)
        .any(|hit| is_primary(hit) && hit.quality == 2);
    let has_primary = scratch
        .hits
        .iter()
        .filter(|hit| hit.matched)
        .any(is_primary);
    let has_title = scratch
        .hits
        .iter()
        .filter(|hit| hit.matched)
        .any(|hit| document.fields[hit.field_index].kind == FieldKind::Title);
    let has_alias_or_term = scratch.hits.iter().filter(|hit| hit.matched).any(|hit| {
        matches!(
            document.fields[hit.field_index].kind,
            FieldKind::Alias | FieldKind::SearchTerm
        )
    });
    let class = if full && exact_title {
        11
    } else if full && exact_alias_or_term {
        10
    } else if full && title_prefix {
        9
    } else if full && all_title_exact_or_prefix {
        8
    } else if full && title_phrase {
        7
    } else if full && all_primary_exact_or_prefix {
        6
    } else if full && (alias_phrase || has_alias_or_term) {
        5
    } else if full && acronym_field.is_some() {
        4
    } else if typo {
        3
    } else if fuzzy {
        2
    } else if !has_primary {
        1
    } else if has_title {
        8
    } else {
        5
    };

    let mut field_priority = u8::MAX;
    let mut position = 0;
    let mut consecutive = 0;
    let mut title_ranges = Vec::new();
    for hit in scratch.hits.iter().filter(|hit| hit.matched) {
        let field = &document.fields[hit.field_index];
        field_priority = field_priority.min(field.kind.priority());
        let char_position = hit.positions.first().copied().unwrap_or(0);
        position += hit.field_index * 100_000 + hit.word_index * 1_000 + char_position;
        consecutive += hit.consecutive;
        if field.kind == FieldKind::Title {
            let token = &title.tokens[hit.word_index];
            for index in &hit.positions {
                if let Some(range) = token.source_ranges.get(*index) {
                    title_ranges.push(range.clone());
                }
            }
        }
    }
    if found_tokens == 0 {
        if let Some(field_index) = acronym_field {
            field_priority = document.fields[field_index].kind.priority();
            position = field_index * 100_000;
            if field_index == 0 {
                for token in &title.tokens {
                    if let Some(range) = token.source_ranges.first() {
                        title_ranges.push(range.clone());
                    }
                }
            }
        }
    }
    title_ranges.sort_by_key(|range| range.start);
    let mut merged_ranges: Vec<Range<usize>> = Vec::new();
    for range in title_ranges {
        if let Some(last) = merged_ranges.last_mut() {
            if range.start <= last.end {
                last.end = last.end.max(range.end);
                continue;
            }
        }
        merged_ranges.push(range);
    }

    Some(SmartMatch {
        class,
        coverage,
        query_tokens: query.tokens.len(),
        field_priority,
        position,
        consecutive,
        title_ranges: merged_ranges,
    })
}

fn token_quality_into(
    query: &[char],
    candidate: &[char],
    positions: &mut Vec<usize>,
) -> Option<u8> {
    positions.clear();
    if query.is_empty() || candidate.is_empty() {
        return None;
    }
    if query == candidate {
        positions.extend(0..query.len());
        return Some(5);
    }
    if candidate.starts_with(query) {
        positions.extend(0..query.len());
        return Some(4);
    }
    if query.len() == 1 {
        return None;
    }
    if query.len() >= 4 && one_edit_away(query, candidate) {
        positions.extend(0..candidate.len());
        return Some(3);
    }
    let mut candidate_index = 0;
    for query_char in query {
        let offset = candidate[candidate_index..]
            .iter()
            .position(|candidate_char| candidate_char == query_char)?;
        candidate_index += offset;
        positions.push(candidate_index);
        candidate_index += 1;
        if candidate_index == candidate.len() && positions.len() < query.len() {
            return None;
        }
    }
    Some(2)
}

fn one_edit_away(a: &[char], b: &[char]) -> bool {
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    if a.len() == b.len() {
        let mut first = None;
        let mut second = None;
        for (index, (left, right)) in a.iter().zip(b).enumerate() {
            if left != right {
                if first.is_none() {
                    first = Some(index);
                } else if second.is_none() {
                    second = Some(index);
                } else {
                    return false;
                }
            }
        }
        return match (first, second) {
            (None, None) | (Some(_), None) => true,
            (Some(first), Some(second)) if second == first + 1 => {
                a[first] == b[second] && a[second] == b[first]
            }
            _ => false,
        };
    }
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let mut short_index = 0;
    let mut long_index = 0;
    let mut skipped = false;
    while short_index < short.len() && long_index < long.len() {
        if short[short_index] == long[long_index] {
            short_index += 1;
            long_index += 1;
        } else if skipped {
            return false;
        } else {
            skipped = true;
            long_index += 1;
        }
    }
    true
}

pub(crate) fn normalized_tokens(query: &str) -> Vec<String> {
    SmartQuery::new(query).token_strings()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(title: &str, aliases: &[&str], terms: &[&str]) -> SearchDocument {
        SearchDocument::new(
            title,
            &aliases.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &terms.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            None,
            None,
        )
    }

    #[test]
    fn ranks_text_classes_and_partial_coverage() {
        let query = SmartQuery::new("open project");
        let exact = rank(&doc("Open Project", &[], &[]), &query).unwrap();
        let alias = rank(&doc("Open Workspace", &["Open Project"], &[]), &query).unwrap();
        let title_tokens = rank(&doc("Project Open", &[], &[]), &query).unwrap();
        let typo = rank(&doc("Open Projct", &[], &[]), &query).unwrap();
        assert!(exact.compare_text(&alias).is_lt());
        assert!(alias.compare_text(&title_tokens).is_lt());
        assert_eq!(typo.coverage, 2);
        assert!(typo.class < title_tokens.class);

        let partial = rank(
            &doc("Open Terminal", &[], &[]),
            &SmartQuery::new("open missing"),
        )
        .unwrap();
        assert_eq!(partial.coverage, 1);
    }

    #[test]
    fn finds_search_terms_acronyms_typos_and_unicode_ranges() {
        let document = doc("Öffne Projekt", &[], &["open project", "op"]);
        assert!(rank(&document, &SmartQuery::new("open project")).is_some());
        assert!(rank(&doc("Go to Symbol", &[], &[]), &SmartQuery::new("gts")).is_some());
        assert!(rank(&doc("Open Project", &[], &[]), &SmartQuery::new("opne")).is_some());

        let match_ = rank(&doc("Öffne Projekt", &[], &[]), &SmartQuery::new("öffne")).unwrap();
        assert_eq!(&"Öffne Projekt"[match_.title_ranges[0].clone()], "Öffne");
    }

    #[test]
    fn punctuation_and_case_normalize_without_splitting_unicode() {
        assert_eq!(
            normalized_tokens("  ÄÖß / Project-File! "),
            ["äöß", "project", "file"]
        );
        let accent_fallback = rank(&doc("Café Mode", &[], &[]), &SmartQuery::new("cafe"))
            .expect("one-character accent difference is a bounded typo match");
        assert_eq!(accent_fallback.class, 3);
        assert!(one_edit_away(
            &['p', 'r', 'o', 'j', 'e', 'c', 't'],
            &['p', 'r', 'o', 'j', 'c', 'e', 't']
        ));
    }

    #[test]
    #[ignore = "release-mode performance measurement"]
    fn benchmark_500_documents() {
        use std::time::Instant;

        let verbs = ["Open", "Close", "Create", "Switch", "Toggle"];
        let objects = [
            "Terminal", "Pane", "Project", "Symbol", "Host", "Forward", "Theme", "Snippet",
        ];
        let sections = ["Workspace", "Terminal", "Editor", "Settings", "Remote"];
        let documents: Vec<_> = (0..500)
            .map(|index| {
                let (title, section, terms) = match index {
                    0 => (
                        "Go to Symbol".to_string(),
                        "Editor",
                        vec!["symbol outline".to_string()],
                    ),
                    1 => (
                        "Receive Clipboard".to_string(),
                        "Terminal",
                        vec!["paste clipboard".to_string()],
                    ),
                    2 => (
                        "Split Pane Right".to_string(),
                        "Layout",
                        vec!["split view".to_string()],
                    ),
                    3 => (
                        "Open Terminal".to_string(),
                        "Terminal",
                        vec!["new shell".to_string()],
                    ),
                    _ => (
                        format!(
                            "{} {} {}",
                            verbs[index % verbs.len()],
                            objects[index % objects.len()],
                            objects[(index / 3) % objects.len()]
                        ),
                        sections[index % sections.len()],
                        vec![format!(
                            "{}{}",
                            verbs[index % verbs.len()],
                            objects[index % objects.len()]
                        )],
                    ),
                };
                SearchDocument::new(&title, &[], &terms, None, Some(section))
            })
            .collect();
        let queries = ["terminal", "split pane", "gts", "recieve"];
        let mut samples = Vec::with_capacity(queries.len() * 50);
        let mut scratch = SmartScratch::default();
        for query in queries {
            for _ in 0..50 {
                let start = Instant::now();
                let query = SmartQuery::new(query);
                let mut results: Vec<_> = documents
                    .iter()
                    .enumerate()
                    .filter_map(|(index, document)| {
                        rank_with_scratch(document, &query, &mut scratch)
                            .map(|score| (score, (index % 7) as f64, index))
                    })
                    .collect();
                results.sort_by(|left, right| {
                    left.0
                        .compare_primary(&right.0)
                        .then_with(|| right.1.total_cmp(&left.1))
                        .then_with(|| left.0.compare_details(&right.0))
                        .then_with(|| left.2.cmp(&right.2))
                });
                std::hint::black_box(results);
                samples.push(start.elapsed());
            }
        }
        samples.sort_unstable();
        let quantile = |percent: usize| samples[(samples.len() * percent).div_ceil(100) - 1];
        let p50 = quantile(50);
        let p95 = quantile(95);
        let machine = std::process::Command::new("sysctl")
            .args(["-n", "hw.model"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let os_version = std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .unwrap_or_else(|| std::env::consts::OS.to_string());
        println!(
            "smart_search_bench machine={machine} os={os_version} arch={} profile=release catalog={} query_samples={} p50_us={} p95_us={}",
            std::env::consts::ARCH,
            documents.len(),
            samples.len(),
            p50.as_micros(),
            p95.as_micros(),
        );
        assert!(
            p95 <= std::time::Duration::from_millis(4),
            "p95 rank time was {p95:?}"
        );
    }
}
