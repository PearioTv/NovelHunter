//! Article-body extraction and cleanup, ported from the extension's
//! `Parser.convertRawDomToContent` pipeline plus its heuristic scanner.

use std::collections::{HashMap, HashSet};

use once_cell::sync::Lazy;
use regex::Regex;

use crate::dom::{self, Document, Handle};
use crate::util;

pub struct CleanOptions<'a> {
    pub keep_images: bool,
    pub remove_author_notes: bool,
    pub chapter_links: &'a HashMap<String, String>,
}

static JUNK: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(^|[^a-z0-9])(comments?|commentlist|disqus|sharedaddy|share|sharing|social|socials|ad|ads|advert|advertisement|adslot|adsbygoogle|promo|promotion|widget|sidebar|related|relatedposts|recommend|recommended|breadcrumb|breadcrumbs|pagination|pager|pagenav|nav|navigation|menu|toolbar|modal|popup|newsletter|subscribe|donate|donation|patreon|supportus|rating|ratings|vote|report|dmca|disclaimer|nukezone)([^a-z0-9]|$)",
    )
    .unwrap()
});

static CJK_JUNK: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(评论|評論|推薦|推荐|广告|廣告|分享|上一章|下一章|返回目录|返回目錄)").unwrap()
});

static BAD_CLASS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(comment|footer|sidebar|menu|nav|advert|\bad\b|promo|widget|share|social|related|recommend|breadcrumb|pagination|评论|推薦|推荐|留言|コメント|댓글)",
    )
    .unwrap()
});

static GOOD_CLASS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(content|chapter|article|text|body|正文|内容|內容|本編|本文|read)").unwrap()
});

static PAGINATION_PATH: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)/(page|pages|paged)/(\d+)").unwrap());

/// Selectors known to hold chapter bodies on many sites.
const CONTENT_SELECTORS: &[&str] = &[
    "#chr-content",
    "#chapter-content",
    "#chaptercontent",
    "#chapter_content",
    "#chapter-body",
    "#chp_raw",
    "#chapters",
    "#storytext",
    ".chapter-content",
    ".chapter-content-inner",
    ".chapter-body",
    ".chapterText",
    ".chapter-text",
    ".reading-content .text-left",
    ".reading-content",
    ".entry-content",
    ".post-content",
    ".storytext",
    ".story-text",
    ".novel-content",
    "article .content",
    "article",
    "main",
];

fn count_tag(doc: &Document, root: &Handle, tag: &str) -> usize {
    doc.get_elements_by_tag(root, tag).len()
}

fn text_len(node: &Handle) -> usize {
    dom::text_content(node).chars().count()
}

fn node_is_content_sized(doc: &Document, node: &Handle) -> bool {
    text_len(node) >= 20 || !doc.get_elements_by_tag(node, "img").is_empty()
}

pub fn find_content(doc: &Document) -> Option<Handle> {
    for selector in CONTENT_SELECTORS {
        if let Some(node) = doc.select_first(selector) {
            if node_is_content_sized(doc, &node) {
                return Some(node);
            }
        }
    }
    if let Some(node) = heuristic_content(doc) {
        return Some(node);
    }
    doc.body()
}

fn heuristic_content(doc: &Document) -> Option<Handle> {
    let body = doc.body()?;
    let body_len = text_len(&body);
    let mut candidates: Vec<(i64, Handle)> = Vec::new();

    for node in dom::descendants(&body) {
        let Some(tag) = dom::tag_name(&node) else {
            continue;
        };
        if matches!(
            tag.as_str(),
            "script" | "style" | "nav" | "header" | "footer" | "aside" | "form" | "select"
        ) {
            continue;
        }
        let p_count = count_tag(doc, &node, "p");
        let br_count = count_tag(doc, &node, "br");
        let img_count = count_tag(doc, &node, "img");
        if p_count <= 2 && br_count <= 4 && img_count == 0 {
            continue;
        }
        let classes = format!(
            "{} {}",
            dom::attr(&node, "class").unwrap_or_default(),
            dom::attr(&node, "id").unwrap_or_default()
        )
        .to_ascii_lowercase();
        if BAD_CLASS.is_match(&classes) {
            continue;
        }
        let node_text_len = text_len(&node);
        let mut score = (p_count as i64) * 2
            + (br_count as i64)
            + (img_count as i64) * 3
            + (node_text_len / 400).min(30) as i64;
        if GOOD_CLASS.is_match(&classes) {
            score += 50;
        }
        candidates.push((score, node));
    }

    if candidates.is_empty() {
        return if body_len > 200 { Some(body) } else { None };
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let mut best = candidates[0].clone();
    for (score, node) in candidates.iter().skip(1) {
        if (*score as f64) >= (best.0 as f64) * 0.8 {
            if dom::is_ancestor_of(&best.1, node) {
                best = (*score, node.clone());
            }
        } else {
            break;
        }
    }

    // If the winning node captured very little text, prefer a larger ancestor
    // that looks like a chapter container.
    if text_len(&best.1) < 200 && body_len > 1000 {
        for ancestor in dom::ancestors(&best.1) {
            if !dom::is_element(&ancestor) {
                continue;
            }
            let classes = format!(
                "{} {}",
                dom::attr(&ancestor, "class").unwrap_or_default(),
                dom::attr(&ancestor, "id").unwrap_or_default()
            )
            .to_ascii_lowercase();
            if GOOD_CLASS.is_match(&classes) && text_len(&ancestor) > text_len(&best.1) {
                best = (best.0, ancestor);
                break;
            }
        }
    }

    Some(best.1)
}

/// Port of `HeuristicScanner.isTableOfContents`: a page is a ToC when most of
/// its text is inside links.
pub fn is_toc_page(doc: &Document) -> bool {
    let Some(body) = doc.body() else {
        return false;
    };
    let total = text_len(&body);
    if total < 80 {
        return false;
    }
    let mut link_text = 0usize;
    for link in doc.get_elements_by_tag(&body, "a") {
        link_text += text_len(&link);
    }
    (link_text as f64 / total as f64) > 0.4
}

pub fn clean_content(doc: &Document, content: &Handle, base: &url::Url, options: &CleanOptions) {
    remove_forbidden_elements(content);
    remove_hidden_elements(content);
    remove_junk_elements(content, options);
    fix_images(content, options.keep_images);
    convert_legacy_tags(content);
    unwrap_redundant_inline(content);
    normalize_links(doc, content, base, options.chapter_links);
    sanitize_styles(content);
    remove_empty_attributes(content);
    clean_text_nodes(content);
    for _ in 0..3 {
        remove_empty_elements(content);
    }
    dedupe_ids(content);
    trim_boundary_breaks(content);
}

fn remove_forbidden_elements(content: &Handle) {
    dom::remove_by(content, |node| {
        dom::tag_name(node)
            .map(|tag| {
                matches!(
                    tag.as_str(),
                    "script"
                        | "style"
                        | "noscript"
                        | "iframe"
                        | "canvas"
                        | "form"
                        | "input"
                        | "button"
                        | "select"
                        | "textarea"
                        | "object"
                        | "embed"
                        | "audio"
                        | "video"
                        | "svg"
                        | "link"
                        | "meta"
                )
            })
            .unwrap_or(false)
    });
    // <nav>, <footer> and <aside> inside the body are almost always chrome.
    dom::remove_by(content, |node| {
        dom::tag_name(node)
            .map(|tag| matches!(tag.as_str(), "nav" | "footer" | "aside"))
            .unwrap_or(false)
    });
}

fn remove_hidden_elements(content: &Handle) {
    dom::remove_by(content, |node| {
        if dom::has_attr(node, "hidden") {
            return true;
        }
        if dom::attr(node, "aria-hidden")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
        {
            return true;
        }
        if let Some(style) = dom::attr(node, "style") {
            let style = style.to_ascii_lowercase().replace(' ', "");
            if style.contains("display:none") || style.contains("visibility:hidden") {
                return true;
            }
        }
        let class = dom::attr(node, "class")
            .unwrap_or_default()
            .to_ascii_lowercase();
        [
            "hidden",
            "sr-only",
            "screen-reader-text",
            "visually-hidden",
            "d-none",
        ]
        .iter()
        .any(|token| class.split_ascii_whitespace().any(|c| c == *token))
    });
}

fn remove_junk_elements(content: &Handle, options: &CleanOptions) {
    dom::remove_by(content, |node| {
        let class = dom::attr(node, "class").unwrap_or_default();
        let id = dom::attr(node, "id").unwrap_or_default();
        let attr_text = format!("{class} {id}").to_ascii_lowercase();
        if JUNK.is_match(&attr_text) || CJK_JUNK.is_match(&attr_text) {
            return true;
        }
        if options.remove_author_notes {
            let lowered = attr_text.replace('_', "-");
            if lowered.contains("author-note") || lowered.contains("authornote") {
                return true;
            }
        }
        false
    });
}

fn is_placeholder_image(src: &str) -> bool {
    let lower = src.to_ascii_lowercase();
    lower.starts_with("data:image/gif;base64,r0lgod")
        || lower.contains("spacer")
        || lower.contains("blank.gif")
        || lower.contains("transparent.gif")
        || lower.contains("pixel.gif")
        || lower.contains("1x1.")
        || lower.trim().is_empty()
        || lower.starts_with("about:")
}

fn first_srcset_url(srcset: &str) -> Option<String> {
    srcset
        .split(',')
        .next()
        .map(|candidate| {
            candidate
                .trim()
                .split_ascii_whitespace()
                .next()
                .unwrap_or("")
                .to_string()
        })
        .filter(|s| !s.is_empty())
}

fn fix_images(content: &Handle, keep_images: bool) {
    let images = {
        let mut out = Vec::new();
        collect_images(content, &mut out);
        out
    };
    if !keep_images {
        for image in images {
            dom::remove(&image);
        }
        return;
    }
    for image in images {
        let mut src = dom::attr(&image, "src").unwrap_or_default();
        if is_placeholder_image(&src) {
            for attr in [
                "data-src",
                "data-lazy-src",
                "data-original",
                "data-url",
                "data-cfsrc",
                "data-echo",
                "data-image",
                "data-thumb",
                "data-lazy",
            ] {
                if let Some(value) = dom::attr(&image, attr) {
                    if !value.trim().is_empty() {
                        src = value;
                        break;
                    }
                }
            }
        }
        if is_placeholder_image(&src) {
            if let Some(srcset) = dom::attr(&image, "srcset") {
                if let Some(value) = first_srcset_url(&srcset) {
                    src = value;
                }
            }
        }
        if src.trim().is_empty() {
            dom::remove(&image);
            continue;
        }
        for attr in [
            "srcset",
            "sizes",
            "loading",
            "decoding",
            "data-src",
            "data-lazy-src",
            "data-original",
            "data-url",
            "data-cfsrc",
            "data-echo",
            "data-image",
            "data-thumb",
            "data-lazy",
            "data-srcset",
        ] {
            dom::remove_attr(&image, attr);
        }
        let tiny = ["width", "height"].iter().any(|dim| {
            dom::attr(&image, dim)
                .and_then(|v| v.trim().parse::<u32>().ok())
                .map(|n| n <= 1)
                .unwrap_or(false)
        });
        if tiny && text_len(&image) == 0 {
            dom::remove(&image);
            continue;
        }
        dom::set_attr(&image, "src", src.trim());
        dom::remove_attr(&image, "srcset");
    }
}

fn collect_images(node: &Handle, out: &mut Vec<Handle>) {
    for kid in dom::children(node) {
        if dom::has_tag(&kid, "img") {
            out.push(kid.clone());
        }
        collect_images(&kid, out);
    }
}

fn convert_legacy_tags(content: &Handle) {
    for center in dom::descendants(content) {
        if dom::has_tag(&center, "center") {
            let div = dom::create_element("div");
            dom::set_attr(&div, "style", "text-align: center;");
            dom::move_children(&center, &div);
            dom::replace_node(&center, div);
        }
    }
    for node in dom::descendants(content) {
        let Some(tag) = dom::tag_name(&node) else {
            continue;
        };
        match tag.as_str() {
            "font" | "tt" | "strike" | "big" => {
                if tag == "font" {
                    dom::unwrap_node(&node);
                } else if tag == "big" {
                    let span = dom::create_element("span");
                    dom::set_attr(&span, "style", "font-size: 1.2em;");
                    dom::move_children(&node, &span);
                    dom::replace_node(&node, span);
                } else if tag == "tt" {
                    let code = dom::create_element("code");
                    dom::move_children(&node, &code);
                    dom::replace_node(&node, code);
                } else {
                    let s = dom::create_element("s");
                    dom::move_children(&node, &s);
                    dom::replace_node(&node, s);
                }
            }
            _ => {}
        }
    }
}

fn unwrap_redundant_inline(content: &Handle) {
    let mut to_unwrap = Vec::new();
    for node in dom::descendants(content) {
        let Some(tag) = dom::tag_name(&node) else {
            continue;
        };
        if tag == "span" && dom::attrs_of(&node).is_empty() {
            to_unwrap.push(node);
        } else if tag == "a" {
            let href = dom::attr(&node, "href").unwrap_or_default();
            if href.trim().is_empty()
                || href.to_ascii_lowercase().starts_with("javascript:")
                || href.trim() == "#"
            {
                to_unwrap.push(node);
            }
        }
    }
    for node in to_unwrap {
        dom::unwrap_node(&node);
    }
}

fn normalize_links(
    doc: &Document,
    content: &Handle,
    base: &url::Url,
    chapter_links: &HashMap<String, String>,
) {
    let _ = doc;
    for link in dom::descendants(content) {
        if !dom::has_tag(&link, "a") {
            continue;
        }
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let href = href.trim().to_string();
        if href.is_empty() || href.starts_with('#') {
            continue;
        }
        let lower = href.to_ascii_lowercase();
        if lower.starts_with("mailto:") || lower.starts_with("tel:") {
            continue;
        }
        let Some(mut absolute) = util::resolve_url(base, &href) else {
            continue;
        };
        let fragment = absolute.fragment().map(str::to_string);
        absolute.set_fragment(None);
        let key = util::normalize_url_for_compare(absolute.as_str());
        if let Some(target) = chapter_links.get(&key) {
            let mut new_href = target.clone();
            if let Some(fragment) = fragment {
                new_href.push('#');
                new_href.push_str(&fragment);
            }
            dom::set_attr(&link, "href", &new_href);
        } else {
            let mut new_href = absolute.to_string();
            if let Some(fragment) = fragment {
                new_href.push('#');
                new_href.push_str(&fragment);
            }
            dom::set_attr(&link, "href", &new_href);
        }
        dom::remove_attr(&link, "target");
        dom::remove_attr(&link, "rel");
    }
}

fn sanitize_styles(content: &Handle) {
    const KEEP: &[&str] = &[
        "color",
        "background-color",
        "font-weight",
        "font-style",
        "font-size",
        "font-family",
        "text-align",
        "text-decoration",
        "text-indent",
        "line-height",
        "letter-spacing",
        "vertical-align",
        "white-space",
        "border",
        "border-collapse",
        "width",
        "height",
    ];
    for node in dom::descendants(content) {
        let Some(style) = dom::attr(&node, "style") else {
            continue;
        };
        let mut kept = Vec::new();
        for declaration in style.split(';') {
            let Some((property, value)) = declaration.split_once(':') else {
                continue;
            };
            let property = property.trim().to_ascii_lowercase();
            let value = value.trim();
            if KEEP.contains(&property.as_str()) && !value.is_empty() {
                kept.push(format!("{property}: {value}"));
            }
        }
        if kept.is_empty() {
            dom::remove_attr(&node, "style");
        } else {
            dom::set_attr(&node, "style", &kept.join("; "));
        }
    }
}

fn remove_empty_attributes(content: &Handle) {
    for node in dom::descendants(content) {
        for (name, value) in dom::attrs_of(&node) {
            if value.trim().is_empty() && !matches!(name.as_str(), "alt" | "href" | "src") {
                dom::remove_attr(&node, &name);
            }
        }
    }
}

fn clean_text_nodes(node: &Handle) {
    const PRESERVE: &[&str] = &["pre", "code", "textarea"];
    let tag = dom::tag_name(node).unwrap_or_default();
    let preserve = PRESERVE.contains(&tag.as_str());
    let is_block = matches!(
        tag.as_str(),
        "body"
            | "div"
            | "p"
            | "section"
            | "article"
            | "main"
            | "li"
            | "ul"
            | "ol"
            | "blockquote"
            | "table"
            | "tr"
            | "td"
            | "th"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "figure"
            | "figcaption"
    );
    let kids = dom::children(node);
    let kid_count = kids.len();
    for (index, kid) in kids.iter().enumerate() {
        if dom::is_text(kid) {
            if preserve {
                continue;
            }
            let Some(text) = dom::text_of_text_node(kid) else {
                continue;
            };
            let normalized = normalize_whitespace(&text);
            let boundary = index == 0 || index + 1 == kid_count;
            if normalized.trim().is_empty() {
                if is_block && boundary {
                    dom::remove(kid);
                } else {
                    dom::set_text(kid, " ");
                }
            } else {
                dom::set_text(kid, &normalized);
            }
        } else if dom::is_element(kid) {
            clean_text_nodes(kid);
        }
    }
}

fn normalize_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_space = false;
    for c in text.chars() {
        if c == '\n' || c == '\r' || c == '\t' || c == ' ' {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else if c == '\u{00A0}' {
            out.push(c);
            in_space = false;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

fn remove_empty_elements(content: &Handle) {
    const REMOVABLE: &[&str] = &[
        "div",
        "p",
        "span",
        "section",
        "article",
        "li",
        "ul",
        "ol",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "blockquote",
        "figure",
        "table",
        "thead",
        "tbody",
        "tr",
        "td",
        "th",
        "dl",
        "dt",
        "dd",
    ];
    // Collect leaf-most empty elements first, then work upwards.
    let mut empty: Vec<(usize, Handle)> = Vec::new();
    for node in dom::descendants(content) {
        let Some(tag) = dom::tag_name(&node) else {
            continue;
        };
        if REMOVABLE.contains(&tag.as_str()) && dom::is_visibly_empty(&node) {
            let depth = dom::ancestors(&node).len();
            empty.push((depth, node));
        }
    }
    empty.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, node) in empty {
        if dom::parent(&node).is_some() {
            dom::remove(&node);
        }
    }
    // A container that only held whitespace/empty children.
    if content.children.borrow().is_empty() {
        let p = dom::create_element("p");
        dom::append_child(content, p);
    }
}

fn dedupe_ids(content: &Handle) {
    let mut seen = HashSet::new();
    for node in dom::descendants(content) {
        if let Some(id) = dom::attr(&node, "id") {
            if id.trim().is_empty() || !seen.insert(id.clone()) {
                dom::remove_attr(&node, "id");
            }
        }
    }
}

fn trim_boundary_breaks(content: &Handle) {
    loop {
        let first = dom::first_child(content);
        match first {
            Some(child) if dom::has_tag(&child, "br") => dom::remove(&child),
            Some(child)
                if dom::is_text(&child)
                    && dom::text_of_text_node(&child)
                        .map(|t| t.trim().is_empty())
                        .unwrap_or(false) =>
            {
                dom::remove(&child)
            }
            _ => break,
        }
    }
    loop {
        let last = dom::last_child(content);
        match last {
            Some(child) if dom::has_tag(&child, "br") => dom::remove(&child),
            Some(child)
                if dom::is_text(&child)
                    && dom::text_of_text_node(&child)
                        .map(|t| t.trim().is_empty())
                        .unwrap_or(false) =>
            {
                dom::remove(&child)
            }
            _ => break,
        }
    }
}

/// Some sites print the chapter title again as a body paragraph (often with
/// different capitalisation).  Such a paragraph adds nothing to the book.
pub fn drop_duplicate_title_paragraphs(content: &Handle, title: &str) {
    let wanted = title_key(title);
    if wanted.is_empty() {
        return;
    }
    for node in dom::children(content) {
        if !dom::is_element(&node) || !dom::has_tag(&node, "p") {
            continue;
        }
        let text = util::collapse_whitespace(&dom::text_content(&node));
        if title_key(&text) == wanted {
            dom::remove(&node);
        }
    }
}

/// Comparison key that ignores case, spaces, punctuation and number spelling
/// (`Chapter 4: …` and `Chapter Four: …` compare equal).
fn title_key(text: &str) -> String {
    let mut out = String::new();
    for token in text.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        let lower = token.to_lowercase();
        let digit = match lower.as_str() {
            "one" => Some("1"),
            "two" => Some("2"),
            "three" => Some("3"),
            "four" => Some("4"),
            "five" => Some("5"),
            "six" => Some("6"),
            "seven" => Some("7"),
            "eight" => Some("8"),
            "nine" => Some("9"),
            "ten" => Some("10"),
            "eleven" => Some("11"),
            "twelve" => Some("12"),
            "thirteen" => Some("13"),
            "fourteen" => Some("14"),
            "fifteen" => Some("15"),
            "sixteen" => Some("16"),
            "seventeen" => Some("17"),
            "eighteen" => Some("18"),
            "nineteen" => Some("19"),
            "twenty" => Some("20"),
            "thirty" => Some("30"),
            "forty" => Some("40"),
            "fifty" => Some("50"),
            "sixty" => Some("60"),
            "seventy" => Some("70"),
            "eighty" => Some("80"),
            "ninety" => Some("90"),
            "hundred" => Some("100"),
            _ => None,
        };
        match digit {
            Some(digit) => out.push_str(digit),
            None => out.push_str(&lower),
        }
    }
    out
}

/// The first heading printed inside a chapter body, if any.
pub fn first_heading_text(doc: &Document, content: &Handle) -> Option<String> {
    for selector in ["h1", "h2", "h3", "h4", "h5", "h6"] {
        if let Some(node) = doc.select_first_in(content, selector) {
            let text = util::collapse_whitespace(&dom::text_content(&node));
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// Prefer the fuller title the chapter page prints when it extends the list
/// title: the ToC often says `Chapter 1` while the page says
/// `Chapter 1: Crossing the Otherworld, the Castle, and the Maid!`.
pub fn richer_page_title(doc: &Document, content: &Handle, title: &str) -> Option<String> {
    let title = util::collapse_whitespace(title);
    if title.is_empty() {
        return None;
    }
    let selectors = [
        "h1[class*=title]",
        "h2[class*=title]",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "a.chr-title",
        ".chapter-title",
        "strong.chapter-title",
    ];
    for selector in selectors {
        let Some(node) = doc.select_first_in(content, selector) else {
            continue;
        };
        let candidate = util::collapse_whitespace(&dom::text_content(&node));
        if extends_title(&title, &candidate) {
            return Some(candidate);
        }
    }
    None
}

/// `short` must be the leading part of `long`, ending on a word boundary
/// (`Chapter 1` extends to `Chapter 1: …` but not to `Chapter 10: …`).
fn extends_title(short: &str, long: &str) -> bool {
    let short = short.trim().to_lowercase();
    let long = long.trim().to_lowercase();
    if !long.starts_with(&short) || long.len() <= short.len() {
        return false;
    }
    match long[short.len()..].chars().next() {
        Some(next) => matches!(next, ':' | '.' | '-' | '–' | '—' | '(' | ',' | ' '),
        None => false,
    }
}

/// Make the body's own heading agree with the chapter title.
///
/// Sites often print the chapter heading themselves, sometimes with a stray
/// duplicate number (`Chapter 1150: Chapter 491: …`).  Left alone, that heading
/// survives next to the clean title and the chapter shows two different titles.
pub fn sync_chapter_heading(doc: &Document, content: &Handle, title: &str) {
    let title = title.trim();
    if title.is_empty() {
        return;
    }
    let Some(heading) = doc.select_first_in(content, "h1, h2, h3, h4, h5, h6") else {
        return;
    };
    let text = util::collapse_whitespace(&dom::text_content(&heading));
    if text.is_empty() || text.eq_ignore_ascii_case(title) {
        return;
    }
    let normalized = crate::chapter_title::normalize_title(&text, None).title;
    let is_chapter_heading =
        util::looks_like_chapter_title(&text) || normalized.eq_ignore_ascii_case(title);
    if !is_chapter_heading {
        return;
    }
    for child in dom::children(&heading) {
        dom::remove(&child);
    }
    dom::append_child(&heading, dom::create_text(title));
}

/// Insert `<h1>title</h1>` unless the content already starts with a heading that
/// carries the same text.
pub fn add_title_to_content(doc: &Document, content: &Handle, title: &str) {
    let title = title.trim();
    if title.is_empty() {
        return;
    }
    for heading in doc.select_all_in(content, "h1, h2, h3, h4, h5, h6") {
        if util::collapse_whitespace(&dom::text_content(&heading))
            .eq_ignore_ascii_case(&util::collapse_whitespace(title))
        {
            return;
        }
        break;
    }
    let h1 = dom::create_element("h1");
    dom::append_child(&h1, dom::create_text(title));
    dom::prepend_child(content, h1);
}

/// Build a simple paragraph container for a chapter that could not be fetched.
pub fn placeholder_content(source_url: &str, error: &str) -> Handle {
    let div = dom::create_element("div");
    let p = dom::create_element("p");
    dom::append_child(
        &p,
        dom::create_text(&format!(
            "This chapter could not be downloaded from {source_url}."
        )),
    );
    let p2 = dom::create_element("p");
    dom::append_child(&p2, dom::create_text(error));
    dom::append_child(&div, p);
    dom::append_child(&div, p2);
    div
}

pub fn extract_page_heading(doc: &Document) -> Option<String> {
    for selector in ["h1", "h2", ".chapter-title", ".entry-title", ".page-title"] {
        if let Some(node) = doc.select_first(selector) {
            let text = util::collapse_whitespace(&dom::text_content(&node));
            if !text.is_empty() && text.len() < 200 {
                return Some(text);
            }
        }
    }
    None
}

/// Pagination controls look like chapter links to the generic scorer (e.g.
/// `/novel/book/page/2/` with the text "2"), so exclude them explicitly.
fn is_pagination_anchor(link: &Handle, url: &url::Url) -> bool {
    let rel = dom::attr(link, "rel")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if rel
        .split_ascii_whitespace()
        .any(|token| token == "next" || token == "prev" || token == "previous")
    {
        return true;
    }
    let text = util::collapse_whitespace(&dom::text_content(link)).to_ascii_lowercase();
    if matches!(
        text.as_str(),
        "next"
            | "next page"
            | "previous"
            | "prev"
            | "«"
            | "»"
            | "‹"
            | "›"
            | "→"
            | "←"
            | "first"
            | "last"
            | "التالي"
            | "السابق"
            | "الصفحة التالية"
    ) {
        return true;
    }
    let mut current = Some(link.clone());
    for _ in 0..5 {
        let Some(node) = current else {
            break;
        };
        let classes = format!(
            "{} {}",
            dom::attr(&node, "class").unwrap_or_default(),
            dom::attr(&node, "id").unwrap_or_default()
        )
        .to_ascii_lowercase();
        if classes.contains("pagination")
            || classes.contains("pager")
            || classes.contains("page-numbers")
            || classes.contains("page-nav")
            || classes.contains("paginate")
            || classes.contains("paging")
            || classes.contains("pagenavi")
        {
            return true;
        }
        current = dom::parent(&node);
    }
    if PAGINATION_PATH.is_match(url.path()) {
        return true;
    }
    for (key, value) in url.query_pairs() {
        let key = key.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "page" | "paged" | "toc" | "page_num" | "pagenum" | "page-no" | "chpage" | "pg"
        ) && value.parse::<u64>().is_ok()
        {
            return true;
        }
    }
    false
}

/// The text of a chapter link, preferring the clean label when the anchor glues
/// several bits together (`Ch. 1` + `Chapter 1` + `5 years ago`).
fn chapter_link_text(doc: &Document, link: &Handle) -> String {
    let text = util::collapse_whitespace(&dom::text_content(link));
    if let Some(attribute) = dom::attr(link, "title") {
        let attribute = util::collapse_whitespace(&attribute);
        if util::looks_like_chapter_title(&attribute)
            && attribute.chars().count() + 4 < text.chars().count()
        {
            return attribute;
        }
    }
    for selector in [
        "strong.chapter-title",
        ".chapter-title",
        "span.chapter-title",
    ] {
        if let Some(node) = doc.select_first_in(link, selector) {
            let candidate = util::collapse_whitespace(&dom::text_content(&node));
            if util::looks_like_chapter_title(&candidate)
                && candidate.chars().count() + 2 < text.chars().count()
            {
                return candidate;
            }
        }
    }
    text
}

/// Collect links that plausibly point at chapters, in document order.
pub fn collect_chapter_links(doc: &Document, root: &Handle) -> Vec<(String, String)> {
    let Some(base) = doc.base_url() else {
        return Vec::new();
    };
    let base_host = util::host_of(&base);
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for link in doc.get_elements_by_tag(root, "a") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            continue;
        }
        let lower = href.to_ascii_lowercase();
        if lower.starts_with("javascript:") || lower.starts_with("mailto:") {
            continue;
        }
        let Some(url) = util::resolve_url(&base, href) else {
            continue;
        };
        if util::normalize_url_for_compare(url.as_str())
            == util::normalize_url_for_compare(base.as_str())
        {
            continue;
        }
        if is_pagination_anchor(&link, &url) {
            continue;
        }
        let text = chapter_link_text(doc, &link);
        if text.is_empty() || text.len() > 200 {
            continue;
        }
        let text_lower = text.to_ascii_lowercase();
        if matches!(
            text_lower.as_str(),
            "next"
                | "previous"
                | "next chapter"
                | "previous chapter"
                | "back"
                | "home"
                | "table of contents"
                | "index"
                | "login"
                | "register"
                | "sign up"
        ) {
            continue;
        }
        if url.path().contains("/tag/")
            || url.path().contains("/tags/")
            || url.path().contains("/genre/")
            || url.path().contains("/author/")
            || url.path().contains("/search")
            || url.path().contains("/login")
            || url.path().contains("/register")
            || url.path().contains("/privacy")
            || url.path().contains("/terms")
            || url.path().contains("/contact")
        {
            continue;
        }
        // The chapter-list page itself is not a chapter.
        let path = url.path().trim_end_matches('/');
        if path.ends_with("/chapters") || path.ends_with("/chapter-list") {
            continue;
        }
        let mut score = 0i32;
        if util::looks_like_chapter_title(&text) {
            score += 3;
        }
        if util::looks_like_chapter_url(&url) {
            score += 2;
        }
        if url.path().split('/').any(|p| {
            p.parse::<u32>().is_ok() && (1..=5000).contains(&p.parse::<u32>().unwrap_or(0))
        }) {
            score += 1;
        }
        if util::chapter_number(&text).is_some() {
            score += 1;
        }
        if text.len() > 100 {
            score -= 2;
        }
        if util::host_of(&url) != base_host {
            score -= 1;
        }
        if score < 2 {
            continue;
        }
        let key = util::normalize_url_for_compare(url.as_str());
        if !seen.insert(key) {
            continue;
        }
        out.push((url.to_string(), text));
    }
    out
}

/// If the list is in newest-first order, flip it into reading order.
pub fn sort_chapters_reading_order(chapters: &mut Vec<(String, String)>) {
    let numbers: Vec<f64> = chapters
        .iter()
        .filter_map(|(url, title)| {
            util::chapter_number(title).or_else(|| {
                let parsed = url::Url::parse(url).ok()?;
                let last = parsed
                    .path_segments()?
                    .filter(|s| !s.is_empty())
                    .next_back()?;
                util::chapter_number(last)
            })
        })
        .collect();
    if numbers.len() < 3 {
        return;
    }
    let mut descending: usize = 0;
    let mut ascending: usize = 0;
    for pair in numbers.windows(2) {
        if pair[0] > pair[1] {
            descending += 1;
        } else if pair[0] < pair[1] {
            ascending += 1;
        }
    }
    if descending > ascending.saturating_mul(2) {
        chapters.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title_upgrade(list_title: &str, page_title: &str) -> Option<String> {
        let html = format!(
            "<html><body><div id=\"chapter-content\"><h4>{page_title}</h4><p>Body text.</p></div></body></html>"
        );
        let doc = Document::parse(&html, None);
        let content = doc.select_first("#chapter-content").unwrap();
        richer_page_title(&doc, &content, list_title)
    }

    #[test]
    fn page_title_extends_the_list_title() {
        assert_eq!(
            title_upgrade(
                "Chapter 1",
                "Chapter 1: Crossing the Otherworld, the Castle, and the Maid!"
            )
            .as_deref(),
            Some("Chapter 1: Crossing the Otherworld, the Castle, and the Maid!")
        );
        // A different chapter number must never be taken over.
        assert_eq!(
            title_upgrade("Chapter 1", "Chapter 10: Something else"),
            None
        );
        assert_eq!(title_upgrade("Chapter 4", "Chapter 4"), None);
    }

    #[test]
    fn duplicate_title_paragraphs_are_dropped() {
        let html = "<html><body><div id=\"chapter-content\"><h4>Chapter 4: The Wizard</h4>\
                    <p>Chapter Four: the wizard</p><p>Real text.</p></div></body></html>";
        let doc = Document::parse(html, None);
        let content = doc.select_first("#chapter-content").unwrap();
        drop_duplicate_title_paragraphs(&content, "Chapter 4: The Wizard");
        let text = dom::text_content(&content);
        assert!(!text.contains("Chapter Four"), "text: {text}");
        assert!(text.contains("Real text."), "text: {text}");
    }
}
