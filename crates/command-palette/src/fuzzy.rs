// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Fuzzy / prefix / substring matcher (port of the reference `filter` in
//! `CommandPalette.tsx`, which switches on `commandPaletteSearchMode`).
//!
//! Palette-only (the settings search has its own matcher); it lives in its own
//! module with no view dependencies so it stays unit-testable.

/// The three search modes the reference footer cycles through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SearchMode {
    Contains,
    StartsWith,
    Fuzzy,
}

impl SearchMode {
    /// Next mode in the cycle (matches the reference `cycleSearchMode` order).
    pub fn next(self) -> Self {
        match self {
            SearchMode::Contains => SearchMode::StartsWith,
            SearchMode::StartsWith => SearchMode::Fuzzy,
            SearchMode::Fuzzy => SearchMode::Contains,
        }
    }

    /// The persisted / displayed slug (matches `commandPaletteSearchMode`).
    pub fn label(self) -> &'static str {
        match self {
            SearchMode::Contains => "contains",
            SearchMode::StartsWith => "startsWith",
            SearchMode::Fuzzy => "fuzzy",
        }
    }

    /// Inverse of [`SearchMode::label`].
    pub fn from_label(s: &str) -> Option<Self> {
        Some(match s {
            "contains" => SearchMode::Contains,
            "startsWith" => SearchMode::StartsWith,
            "fuzzy" => SearchMode::Fuzzy,
            _ => return None,
        })
    }
}

/// A prepared query: the needle is normalised once and the haystack scratch
/// buffer is reused across candidates, so ranking a few hundred rows per
/// keystroke allocates nothing per row.
pub struct Matcher {
    mode: SearchMode,
    needle: String,
    needle_chars: Vec<char>,
    hay: String,
}

impl Matcher {
    pub fn new(mode: SearchMode, query: &str) -> Self {
        let needle = query.trim().to_lowercase();
        let needle_chars = needle.chars().collect();
        Self {
            mode,
            needle,
            needle_chars,
            hay: String::new(),
        }
    }

    /// Score the space-joined `parts` as one haystack. `None` = no match;
    /// higher = better; an empty query matches everything with score `0`.
    pub fn score(&mut self, parts: &[&str]) -> Option<i64> {
        if self.needle.is_empty() {
            return Some(0);
        }
        self.hay.clear();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                self.hay.push(' ');
            }
            self.hay.extend(part.chars().flat_map(char::to_lowercase));
        }
        match self.mode {
            SearchMode::StartsWith => self.hay.starts_with(&self.needle).then_some(1_000),
            SearchMode::Contains => self.hay.find(&self.needle).map(|idx| 1_000 - idx as i64),
            SearchMode::Fuzzy => {
                let mut chars = self.hay.chars();
                let mut hi = 0usize;
                let mut score = 0i64;
                let mut last_hit: Option<usize> = None;
                for &nc in &self.needle_chars {
                    loop {
                        let hc = chars.next()?;
                        if hc == nc {
                            if last_hit == Some(hi.wrapping_sub(1)) {
                                score += 8; // consecutive-match bonus
                            }
                            if hi == 0 {
                                score += 6; // start-of-string bonus
                            }
                            last_hit = Some(hi);
                            hi += 1;
                            break;
                        }
                        score -= 1; // gap penalty
                        hi += 1;
                    }
                }
                Some(score)
            }
        }
    }
}

/// Score `needle` against `haystack` under `mode`. `None` = no match.
/// Convenience over [`Matcher`] for one-off comparisons.
pub fn match_score(mode: SearchMode, haystack: &str, needle: &str) -> Option<i64> {
    Matcher::new(mode, needle).score(&[haystack])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_score_modes() {
        // Empty needle always matches.
        assert!(match_score(SearchMode::Fuzzy, "anything", "").is_some());
        // StartsWith is anchored.
        assert!(match_score(SearchMode::StartsWith, "split pane right", "split").is_some());
        assert!(match_score(SearchMode::StartsWith, "split pane right", "pane").is_none());
        // Contains is a substring anywhere, earlier = higher score.
        let early = match_score(SearchMode::Contains, "split pane", "split").unwrap();
        let late = match_score(SearchMode::Contains, "split pane", "pane").unwrap();
        assert!(early > late);
        // Fuzzy matches a subsequence with gaps.
        assert!(match_score(SearchMode::Fuzzy, "split pane right", "spr").is_some());
        assert!(match_score(SearchMode::Fuzzy, "split pane right", "xyz").is_none());
        // Consecutive letters outrank scattered ones.
        let consec = match_score(SearchMode::Fuzzy, "format document", "format").unwrap();
        let scattered = match_score(SearchMode::Fuzzy, "focus source control mode", "format");
        assert!(scattered.is_none() || consec > scattered.unwrap());
    }

    #[test]
    fn matcher_joins_parts_and_reuses_state_across_candidates() {
        let mut m = Matcher::new(SearchMode::Contains, "  PANE ");
        assert!(m.score(&["Split", "Pane Right"]).is_some());
        assert!(m.score(&["Split", "Right"]).is_none());
        // Parts are joined by a space, so a needle can span the boundary.
        assert!(Matcher::new(SearchMode::Contains, "split pane")
            .score(&["Split", "Pane"])
            .is_some());
        // Fuzzy ranks like the one-shot helper.
        let mut f = Matcher::new(SearchMode::Fuzzy, "format");
        assert_eq!(
            f.score(&["format document"]),
            match_score(SearchMode::Fuzzy, "format document", "format")
        );
    }

    #[test]
    fn search_mode_cycles_and_maps_labels() {
        assert_eq!(SearchMode::Contains.next(), SearchMode::StartsWith);
        assert_eq!(SearchMode::StartsWith.next(), SearchMode::Fuzzy);
        assert_eq!(SearchMode::Fuzzy.next(), SearchMode::Contains);
        for m in [
            SearchMode::Contains,
            SearchMode::StartsWith,
            SearchMode::Fuzzy,
        ] {
            assert_eq!(SearchMode::from_label(m.label()), Some(m));
        }
    }
}
