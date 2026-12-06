//! Smart chapter-title parsing.
//!
//! Many sites repeat the chapter number inside the title, or leak a stale one
//! into it, so a single chapter ends up looking like two:
//!
//! ```text
//! Chapter 1430 - 630: Hongmeng Purple Qi Emerges! (Part 2)
//! Chapter 1429: Chapter 630: The Emergence of Hongmeng Purple Qi!
//! ```
//!
//! In both cases only the first number belongs to the chapter: the second one
//! is followed by `:` (a title delimiter) and sits either behind a range dash
//! (`-`) or behind a repeated `Chapter` keyword.  This module decides which
//! number is the chapter's own, removes the leftover one, and — when a title
//! carries no usable number at all (`Side Story 3`, `Prologue`) — continues the
//! sequence from the previous chapter (`previous + 1`).

use once_cell::sync::Lazy;
use regex::Regex;

use crate::util;

/// Outcome of inspecting one chapter title.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedTitle {
    /// The chapter number this entry belongs to, when it could be worked out.
    pub number: Option<f64>,
    /// Title with stray duplicate numbering removed; when the title had no
    /// number at all and a previous chapter is known, the inferred number is
    /// inserted into the text.
    pub title: String,
    /// True when the number was read from the title itself.
    pub explicit: bool,
}

/// `Chapter 1430`, `Ch. 12`, `chapter-665`, `Chapters 3`.
static EXPLICIT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:chapters|chapter|chap|ch)(?:\.|\b)\s*[-:#.]?\s*(\d{1,9}(?:\.\d+)?)")
        .unwrap()
});

/// `第12章` / `第 3 节` with Arabic digits.
static CJK: Lazy<Regex> = Lazy::new(|| Regex::new(r"第\s*(\d{1,9})\s*[章节回卷部话話]").unwrap());

/// `Chapter 1430 - 630:` → the `- 630` part is a stray duplicate.
static STRAY_RANGE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^(?P<head>\s*(?:chapters|chapter|chap|ch)(?:\.|\b)\s*[-:#.]?\s*\d{1,9}(?:\.\d+)?)\s*[-–—~]\s*\d{1,9}(?:\.\d+)?\s*:",
    )
    .unwrap()
});

/// A second `Chapter N:` marker inside the title body.  The trailing delimiter
/// is required so ordinary prose such as "The Chapter 2 Rebellion" survives.
static SECONDARY: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\s*\b(?:chapters|chapter|chap|ch)(?:\.|\b)\s*[-:#.]?\s*\d{1,9}(?:\.\d+)?\s*[:.\-–—]",
    )
    .unwrap()
});

/// `12. The Beginning`, `7) Home`, `3 - Prologue`, or a bare `630`.
static BARE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d{1,9})\s*(?:[.:\-–—)\]]\s*|\s*$)").unwrap());

/// First chapter-ish keyword, used to place an inferred number.
static INSERT_AFTER: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:chapters|chapter|chap|ch|episode|ep|part|volume|vol|book|section)\b")
        .unwrap()
});

/// The chapter number carried by `text`, without touching the text itself.
///
/// * `"Chapter 1430 - 630: Hongmeng..."` → `1430`
/// * `"Chapter 1429: Chapter 630: ..."` → `1429`
/// * `"chapter-665"` (URL slug) → `665`
/// * `"12. The Beginning"` → `12`
pub fn detect_number(text: &str) -> Option<f64> {
    let text = util::collapse_whitespace(text);
    explicit_number(&text).or_else(|| leading_bare_number(&text))
}

/// Resolve one title, using `previous` (the last known chapter number) as the
/// fallback for titles that carry no number of their own.
pub fn normalize_title(raw: &str, previous: Option<f64>) -> ParsedTitle {
    let original = util::collapse_whitespace(raw);
    if original.is_empty() {
        return ParsedTitle {
            number: None,
            title: original,
            explicit: false,
        };
    }

    let mut title = original;

    // 1. An explicit "Chapter N" is authoritative; clean any duplicate away.
    if explicit_number(&title).is_some() {
        title = strip_stray_range(&title);
        title = strip_secondary_markers(&title);
        title = tidy(&title);
        if let Some(number) = explicit_number(&title) {
            return ParsedTitle {
                number: Some(number),
                title,
                explicit: true,
            };
        }
    }

    // 2. A leading bare number ("12. The Beginning") is the chapter number.
    if let Some(number) = leading_bare_number(&title) {
        return ParsedTitle {
            number: Some(number),
            title,
            explicit: false,
        };
    }

    // 3. Nothing usable: continue the sequence after the previous chapter.
    match previous {
        Some(prev) => {
            let number = prev + 1.0;
            let title = insert_number(&title, number);
            ParsedTitle {
                number: Some(number),
                title,
                explicit: false,
            }
        }
        None => ParsedTitle {
            number: None,
            title,
            explicit: false,
        },
    }
}

/// Normalize a whole chapter list in reading order, chaining `previous + 1`
/// through titles that carry no number of their own.
pub fn normalize_titles(titles: &mut [String]) {
    let mut previous: Option<f64> = None;
    for title in titles.iter_mut() {
        let parsed = normalize_title(title, previous);
        if let Some(number) = parsed.number {
            previous = Some(number);
        }
        *title = parsed.title;
    }
}

fn explicit_number(text: &str) -> Option<f64> {
    if let Some(captures) = EXPLICIT.captures(text) {
        return captures.get(1)?.as_str().parse::<f64>().ok();
    }
    if let Some(captures) = CJK.captures(text) {
        return captures.get(1)?.as_str().parse::<f64>().ok();
    }
    None
}

fn leading_bare_number(text: &str) -> Option<f64> {
    BARE.captures(text)?.get(1)?.as_str().parse::<f64>().ok()
}

/// `Chapter 1430 - 630: X` → `Chapter 1430: X`.
fn strip_stray_range(text: &str) -> String {
    let Some(captures) = STRAY_RANGE.captures(text) else {
        return text.to_string();
    };
    let head = captures
        .name("head")
        .map(|m| m.as_str().trim())
        .unwrap_or_default();
    let end = captures.get(0).map(|m| m.end()).unwrap_or(text.len());
    format!("{head}:{}", &text[end..])
}

/// Remove later `Chapter N:` markers, keeping the first (canonical) one.
fn strip_secondary_markers(text: &str) -> String {
    let Some(canonical) = EXPLICIT.find(text).or_else(|| CJK.find(text)) else {
        return text.to_string();
    };

    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    let mut removed = false;
    for found in SECONDARY.find_iter(text) {
        if found.start() < canonical.end() {
            continue; // the canonical marker itself
        }
        out.push_str(&text[last..found.start()]);
        out.push(' ');
        last = found.end();
        removed = true;
    }
    out.push_str(&text[last..]);
    if removed {
        util::collapse_whitespace(&out)
    } else {
        out
    }
}

fn tidy(text: &str) -> String {
    let mut out = util::collapse_whitespace(text);
    while matches!(out.chars().last(), Some(':' | '-' | '–' | '—')) {
        out.pop();
        out = out.trim_end().to_string();
    }
    out.trim().to_string()
}

/// Put an inferred number where a number would normally sit.
fn insert_number(title: &str, number: f64) -> String {
    let label = number_label(number);
    let Some(found) = INSERT_AFTER.find(title) else {
        return format!("Chapter {label}: {title}");
    };

    let mut out = String::with_capacity(title.len() + label.len() + 8);
    out.push_str(&title[..found.end()]);
    out.push(' ');
    out.push_str(&label);
    out.push(':');

    let rest = title[found.end()..].trim_start_matches([':', '.', '-', '–', '—', ' ']);
    let rest = rest.trim();
    if !rest.is_empty() {
        out.push(' ');
        out.push_str(rest);
    }
    util::collapse_whitespace(&out)
}

fn number_label(number: f64) -> String {
    if number.fract().abs() < f64::EPSILON && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(raw: &str) -> (Option<f64>, String) {
        let parsed = normalize_title(raw, None);
        (parsed.number, parsed.title)
    }

    #[test]
    fn dash_and_stray_number() {
        // The `-` and the `:` mark the second number as part of the title
        // machinery, not as the chapter's own number.
        let (number, title) = parsed(
            "Chapter 1430 - 630: Hongmeng Purple Qi Emerges! Zhao Feng’s Stealing Heaven and Changing Day! (Part 2)",
        );
        assert_eq!(number, Some(1430.0));
        assert_eq!(
            title,
            "Chapter 1430: Hongmeng Purple Qi Emerges! Zhao Feng’s Stealing Heaven and Changing Day! (Part 2)"
        );
    }

    #[test]
    fn repeated_chapter_marker_is_dropped() {
        let (number, title) = parsed(
            "Chapter 1429: Chapter 630: The Emergence of Hongmeng Purple Qi! Zhao Feng’s Stealing Heaven and Changing Day!",
        );
        assert_eq!(number, Some(1429.0));
        assert_eq!(
            title,
            "Chapter 1429: The Emergence of Hongmeng Purple Qi! Zhao Feng’s Stealing Heaven and Changing Day!"
        );
    }

    #[test]
    fn single_number_titles_are_untouched() {
        let (number, title) = parsed("Chapter 12: Chapter of Secrets");
        assert_eq!(number, Some(12.0));
        assert_eq!(title, "Chapter 12: Chapter of Secrets");
    }

    #[test]
    fn dash_with_words_is_not_a_duplicate() {
        let (number, title) = parsed("Chapter 328 - Deciding the Battle (2)");
        assert_eq!(number, Some(328.0));
        assert_eq!(title, "Chapter 328 - Deciding the Battle (2)");
    }

    #[test]
    fn real_world_sample_title() {
        let (number, title) = parsed("Chapter 494 - 493: Youth Performing Arts Department");
        assert_eq!(number, Some(494.0));
        assert_eq!(title, "Chapter 494: Youth Performing Arts Department");
    }

    #[test]
    fn url_slug_numbers() {
        assert_eq!(detect_number("chapter-665"), Some(665.0));
        assert_eq!(detect_number("chapter-1368"), Some(1368.0));
        assert_eq!(detect_number("Chapter 12"), Some(12.0));
        assert_eq!(detect_number("12. The Beginning"), Some(12.0));
        assert_eq!(detect_number("630"), Some(630.0));
        assert_eq!(detect_number("Home"), None);
    }

    #[test]
    fn missing_number_continues_from_previous() {
        let side_story = normalize_title("Side Story 3", Some(1365.0));
        assert_eq!(side_story.number, Some(1366.0));
        assert_eq!(side_story.title, "Chapter 1366: Side Story 3");

        let bonus = normalize_title("Bonus Chapter: Dao-Seeking Fairy (Part 2)", Some(1366.0));
        assert_eq!(bonus.number, Some(1367.0));
        assert_eq!(
            bonus.title,
            "Bonus Chapter 1367: Dao-Seeking Fairy (Part 2)"
        );
    }

    #[test]
    fn nothing_to_infer_without_a_previous_chapter() {
        let (number, title) = parsed("Prologue");
        assert_eq!(number, None);
        assert_eq!(title, "Prologue");
    }

    #[test]
    fn list_normalization_chains_previous_plus_one() {
        let mut titles = vec![
            "Chapter 1428: A".to_string(),
            "Chapter 1429: Chapter 630: B".to_string(),
            "Side Story 1".to_string(),
            "Chapter 1431 - 1430: C".to_string(),
        ];
        normalize_titles(&mut titles);
        assert_eq!(
            titles,
            vec![
                "Chapter 1428: A".to_string(),
                "Chapter 1429: B".to_string(),
                "Chapter 1430: Side Story 1".to_string(),
                "Chapter 1431: C".to_string(),
            ]
        );
    }

    #[test]
    fn normalization_is_idempotent() {
        for raw in [
            "Chapter 1429: The Emergence of Hongmeng Purple Qi!",
            "Chapter 494: Youth Performing Arts Department",
            "Chapter 1431 - Deciding the Battle (2)",
        ] {
            let once = normalize_title(raw, None);
            let twice = normalize_title(&once.title, None);
            assert_eq!(once.title, twice.title, "not idempotent for {raw}");
            assert_eq!(once.number, twice.number, "number drifted for {raw}");
        }
    }
}
