//! Small helpers shared by the rest of the crate.

use std::collections::HashSet;

use once_cell::sync::Lazy;
use regex::Regex;

pub fn normalize_url_for_compare(input: &str) -> String {
    let mut s = input.trim();
    if let Some(idx) = s.find('#') {
        s = &s[..idx];
    }
    let s = s.trim_end_matches('/');
    match s.find("://") {
        Some(idx) => s[idx + 3..].to_string(),
        None => s.to_string(),
    }
}

pub fn strip_fragment(input: &str) -> &str {
    match input.find('#') {
        Some(idx) => &input[..idx],
        None => input,
    }
}

pub fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn resolve_url(base: &url::Url, href: &str) -> Option<url::Url> {
    let href = href.trim();
    if href.is_empty() {
        return None;
    }
    base.join(href)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
}

pub fn host_of(url: &url::Url) -> String {
    url.host_str()
        .unwrap_or("")
        .trim_start_matches("www.")
        .to_ascii_lowercase()
}

pub fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

pub fn ext_for_mime(mime: &str) -> &'static str {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
        "image/png" | "image/apng" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" | "image/x-bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/svg+xml" | "image/svg" => "svg",
        "image/avif" => "avif",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        _ => "jpg",
    }
}

/// Image formats an EPUB 3 reader is expected to render.
///
/// AVIF/HEIC/BMP/TIFF are foreign resources: packaging them makes the book
/// fail validation, so they are skipped instead.
pub fn is_epub_image_mime(mime: &str) -> bool {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    matches!(
        mime.as_str(),
        "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "image/svg+xml"
    )
}

pub fn mime_for_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "png" | "apng" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tiff" | "tif" => "image/tiff",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "ico" => "image/x-icon",
        _ => "image/jpeg",
    }
}

/// Sniff the media type of an image from its leading bytes.
pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some("image/png");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.starts_with(&[0x49, 0x49, 0x2A, 0x00]) || bytes.starts_with(&[0x4D, 0x4D, 0x00, 0x2A])
    {
        return Some("image/tiff");
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some("image/x-icon");
    }
    if bytes.len() > 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("image/avif");
        }
        if brand == b"heic" || brand == b"heix" || brand == b"hevc" {
            return Some("image/heic");
        }
        if brand == b"mif1" || brand == b"msf1" {
            return Some("image/heif");
        }
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    if head.contains("<svg") {
        return Some("image/svg+xml");
    }
    None
}

pub fn image_ext_for_url(url: &url::Url) -> String {
    let path = url.path().to_ascii_lowercase();
    let ext = path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or("");
    match ext {
        "jpg" | "jpeg" | "jpe" | "png" | "gif" | "webp" | "bmp" | "tiff" | "tif" | "svg"
        | "avif" | "heic" | "heif" | "ico" => ext.to_string(),
        _ => String::new(),
    }
}

static CHAPTER_START: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^\s*(chapter|ch\.?|episode|ep\.?|part|volume|vol\.?|book|section|prologue|epilogue|interlude|afterword|side[ -]?story|番外|序章|终章)\s*[-:#.]?\s*([0-9]+|[ivxlcdm]+)?",
    )
    .unwrap()
});

static CN_CHAPTER: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(第\s*[0-9一二三四五六七八九十百千零〇两]+\s*[章节回卷部话話]|[0-9]+\s*[章节回卷部话話])",
    )
    .unwrap()
});

static CHAPTER_URL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(/|^)(chapter|chapters|ch|episode|ep|part|read|view|book|novel)[-_/]?\d+")
        .unwrap()
});

pub fn looks_like_chapter_title(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.len() > 200 {
        return false;
    }
    if CHAPTER_START.is_match(t) || CN_CHAPTER.is_match(t) {
        return true;
    }
    // "12. The Beginning" / "12 - The Beginning"
    let digit_count = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digit_count > 0 && digit_count <= 4 {
        let rest = t[digit_count..].trim_start();
        if ['.', ')', ':', '-', '–', '—']
            .iter()
            .any(|prefix| rest.starts_with(*prefix))
        {
            return true;
        }
    }
    false
}

pub fn looks_like_chapter_url(url: &url::Url) -> bool {
    CHAPTER_URL.is_match(url.path())
}

/// Extract the chapter's own number from a title or URL.
///
/// Delegates to [`crate::chapter_title`] so that titles carrying two numbers
/// (`Chapter 1430 - 630: ...`) report the number that belongs to the chapter
/// instead of whichever number happens to come first in the raw digits.
pub fn chapter_number(text: &str) -> Option<f64> {
    crate::chapter_title::detect_number(text)
}

pub fn zero_pad(n: usize, width: usize) -> String {
    format!("{n:0width$}")
}

/// Stable 64-bit FNV-1a hash, used for on-disk chapter cache names.
pub fn stable_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn safe_file_name(title: &str, max_len: usize) -> String {
    let mut out = String::new();
    for c in title.trim().chars() {
        if out.chars().count() >= max_len {
            break;
        }
        match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
            '\n' | '\r' | '\t' => out.push(' '),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    let out = out.trim().trim_matches('.').trim().to_string();
    if out.is_empty() {
        "web".to_string()
    } else {
        out
    }
}

/// Normalize a URL for deduplication of image sources: drop fragment, keep query.
pub fn dedupe_key(url: &url::Url) -> String {
    let mut u = url.clone();
    u.set_fragment(None);
    u.to_string()
}

pub fn unique_preserving_order(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

/// Parse a 1-based chapter selection such as "1-10,15,20-".
pub fn parse_chapter_selection(spec: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let start = a.trim().parse::<usize>().unwrap_or(1);
            let end = if b.trim().is_empty() {
                usize::MAX
            } else {
                b.trim().parse::<usize>().unwrap_or(start)
            };
            if start <= end {
                out.extend(start..=end.min(start.saturating_add(100_000)));
            }
        } else if let Ok(n) = part.parse::<usize>() {
            out.push(n);
        }
    }
    out
}

pub fn decode_data_uri(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let is_base64 = meta.split(';').any(|p| p.eq_ignore_ascii_case("base64"));
    let mime = meta.split(';').next().unwrap_or("image/jpeg").to_string();
    let bytes = if is_base64 {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data.trim()))
            .ok()?
    } else {
        percent_encoding::percent_decode_str(data).collect::<Vec<u8>>()
    };
    Some((mime, bytes))
}

/// Cheap relative-link test used when rewriting chapter-to-chapter links.
pub fn same_url(a: &str, b: &str) -> bool {
    normalize_url_for_compare(a) == normalize_url_for_compare(b)
}

/// A stable identity for a chapter URL.
///
/// Two links to the same chapter must produce the same key even when the site
/// decorates them differently (`?page=2`, `www.`, uppercase, `.html`, trailing
/// slash, or a mirror host).  Meanwhile distinct chapters — including extra
/// parts such as `/chapter-5/2` — keep distinct keys.
pub fn chapter_identity(url: &str) -> String {
    let normalized = normalize_url_for_compare(url).to_ascii_lowercase();
    let trimmed = normalized.trim_end_matches('/').to_string();
    let path = trimmed.split_once('/').map(|(_, path)| path).unwrap_or("");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let Some(index) = segments
        .iter()
        .position(|segment| matches!(*segment, "novel" | "novels" | "book" | "books"))
    else {
        return trimmed;
    };
    let (Some(slug), Some(chapter)) = (segments.get(index + 1), segments.get(index + 2)) else {
        return trimmed;
    };
    let chapter = chapter.trim_end_matches(".html").trim_end_matches(".htm");
    let Some(number) = chapter
        .strip_prefix("chapter")
        .map(|rest| rest.trim_start_matches(['-', '_', '/', ' ']))
        .filter(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .and_then(|rest| {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().ok()
        })
    else {
        return trimmed;
    };
    let rest: Vec<&str> = segments[index + 3..].to_vec();
    if rest.is_empty() {
        // The host is deliberately ignored: a mirror serves the same chapter.
        format!("novel/{slug}/chapter-{number}")
    } else {
        format!("novel/{slug}/chapter-{number}/{}", rest.join("/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_detection() {
        assert!(looks_like_chapter_title("Chapter 12: Home"));
        assert!(looks_like_chapter_title("12. The Beginning"));
        assert!(looks_like_chapter_title("第3章 初见"));
        assert!(!looks_like_chapter_title("Home"));
        assert_eq!(chapter_number("Chapter 12"), Some(12.0));
    }

    #[test]
    fn url_normalization() {
        assert_eq!(
            normalize_url_for_compare("https://a.com/x/#frag"),
            "a.com/x"
        );
        assert_eq!(normalize_url_for_compare("http://a.com/x"), "a.com/x");
    }

    #[test]
    fn epub_image_formats() {
        for mime in [
            "image/jpeg",
            "image/png",
            "image/gif",
            "image/webp",
            "image/svg+xml",
        ] {
            assert!(is_epub_image_mime(mime), "{mime} should be packaged");
        }
        for mime in [
            "image/avif",
            "image/heic",
            "image/heif",
            "image/bmp",
            "image/tiff",
        ] {
            assert!(!is_epub_image_mime(mime), "{mime} must be skipped");
        }
    }

    #[test]
    fn chapter_identity_collapses_url_decorations() {
        let base = "https://freewebnovel.com/novel/x/chapter-41";
        for decorated in [
            "https://freewebnovel.com/novel/x/chapter-41/",
            "https://www.freewebnovel.com/novel/x/chapter-41?page=2",
            "https://freewebnovel.com/novel/x/chapter-41.html",
            "https://bednovel.com/novel/x/chapter-41",
            "https://freewebnovel.com/novel/x/CHAPTER-41",
            "https://freewebnovel.com/novel/x/chapter-0041",
        ] {
            assert_eq!(
                chapter_identity(base),
                chapter_identity(decorated),
                "should be the same chapter: {decorated}"
            );
        }
        assert_ne!(
            chapter_identity(base),
            chapter_identity("https://freewebnovel.com/novel/x/chapter-42")
        );
        assert_ne!(
            chapter_identity(base),
            chapter_identity("https://freewebnovel.com/novel/y/chapter-41")
        );
        assert_ne!(
            chapter_identity(base),
            chapter_identity("https://freewebnovel.com/novel/x/chapter-41/2")
        );
    }
}
