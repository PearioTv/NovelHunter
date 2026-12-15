//! Book metadata extraction from a story / table-of-contents page.

use crate::dom::{self, Document};
use crate::util;

#[derive(Debug, Clone)]
pub struct BookMeta {
    pub title: String,
    pub author: String,
    pub language: String,
    pub publisher: String,
    pub description: String,
    pub subjects: Vec<String>,
    pub date: Option<String>,
    pub cover_url: Option<String>,
    pub series_name: Option<String>,
    pub series_index: Option<String>,
    /// Site-reported state ("ongoing", "completed", ...), when the site exposes it.
    pub status: Option<String>,
    pub views: Option<u64>,
    pub readers: Option<u64>,
    pub chars: Option<u64>,
    pub rating: Option<f64>,
    pub rating_count: Option<u64>,
}

impl Default for BookMeta {
    fn default() -> Self {
        Self {
            title: "Unknown".to_string(),
            author: "Unknown".to_string(),
            language: "en".to_string(),
            publisher: String::new(),
            description: String::new(),
            subjects: Vec::new(),
            date: None,
            cover_url: None,
            series_name: None,
            series_index: None,
            status: None,
            views: None,
            readers: None,
            chars: None,
            rating: None,
            rating_count: None,
        }
    }
}

fn meta_content(doc: &Document, selector: &str) -> Option<String> {
    doc.select_first(selector)
        .and_then(|node| dom::attr(&node, "content"))
        .map(|value| util::collapse_whitespace(&value))
        .filter(|value| !value.is_empty())
}

pub fn title_from_document(doc: &Document) -> Option<String> {
    if let Some(title) = meta_content(doc, "meta[property='og:title']")
        .or_else(|| meta_content(doc, "meta[name='og:title']"))
        .or_else(|| meta_content(doc, "meta[property='twitter:title']"))
    {
        return Some(title);
    }
    if let Some(h1) = doc.select_first("h1") {
        let text = util::collapse_whitespace(&dom::text_content(&h1));
        if !text.is_empty() {
            return Some(text);
        }
    }
    let html_title = doc
        .select_first("title")
        .map(|node| util::collapse_whitespace(&dom::text_content(&node)))
        .filter(|text| !text.is_empty())?;
    // Strip a trailing " - Site Name" / " | Site Name" suffix when it looks like a site name.
    let stripped = html_title
        .rsplit_once(" | ")
        .map(|(left, _)| left.trim().to_string())
        .or_else(|| {
            html_title
                .rsplit_once(" - ")
                .map(|(left, _)| left.trim().to_string())
        })
        .unwrap_or(html_title);
    Some(stripped)
}

fn first_non_empty(values: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    values.into_iter().flatten().find(|v| !v.trim().is_empty())
}

fn collect_subjects(doc: &Document) -> Vec<String> {
    let mut subjects: Vec<String> = Vec::new();
    if let Some(keywords) = meta_content(doc, "meta[name='keywords']") {
        for part in keywords.split(',') {
            let part = part.trim();
            if !part.is_empty() && part.len() < 60 {
                subjects.push(part.to_string());
            }
        }
    }
    let selectors = [
        "[rel='tag']",
        ".tags a",
        ".tag a",
        "a[href*='/tag/']",
        "a[href*='/tags/']",
        ".genres-content a",
        ".fiction-tag",
        "a[href*='tagsAdd=']",
        ".genre a",
        ".categories a",
        "[property='genre']",
    ];
    for selector in selectors {
        for node in doc.select_all(selector) {
            let text = util::collapse_whitespace(&dom::text_content(&node));
            if !text.is_empty() && text.len() < 60 {
                subjects.push(text);
            }
        }
    }
    subjects = util::unique_preserving_order(subjects);
    subjects.truncate(25);
    subjects
}

/// Metadata available from generic markup (OpenGraph, schema.org, WordPress, AO3, ...).
pub fn from_document(doc: &Document, url: &url::Url) -> BookMeta {
    let title = title_from_document(doc).unwrap_or_else(|| "Unknown".to_string());

    let author = first_non_empty([
        meta_content(doc, "meta[name='author']"),
        meta_content(doc, "meta[property='books:author']"),
        meta_content(doc, "meta[property='article:author']"),
        doc.select_first("a[rel='author']")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
        doc.select_first("[itemprop='author']")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
        doc.select_first(".author a")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
    ])
    .unwrap_or_else(|| "Unknown".to_string());

    let language = first_non_empty([
        doc.select_first("html[lang]")
            .and_then(|n| dom::attr(&n, "lang")),
        doc.select_first("meta[name='language']")
            .and_then(|n| dom::attr(&n, "content")),
        meta_content(doc, "meta[property='og:locale']"),
    ])
    .map(|value| {
        value
            .split(['_', '-'])
            .next()
            .unwrap_or("en")
            .to_ascii_lowercase()
    })
    .filter(|value| !value.is_empty())
    .unwrap_or_else(|| "en".to_string());

    let publisher = first_non_empty([
        meta_content(doc, "meta[property='og:site_name']"),
        Some(util::host_of(url)),
    ])
    .unwrap_or_default();

    let description = first_non_empty([
        meta_content(doc, "meta[property='og:description']"),
        meta_content(doc, "meta[name='description']"),
        meta_content(doc, "meta[property='twitter:description']"),
        doc.select_first("div.summary blockquote")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
        doc.select_first(".summary__content")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
        doc.select_first("#editdescription")
            .map(|n| dom::text_content(&n).trim().to_string()),
        doc.select_first(".wi_fic_desc")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
        doc.select_first(".description")
            .map(|n| util::collapse_whitespace(&dom::text_content(&n))),
    ])
    .unwrap_or_default();

    let date = first_non_empty([
        meta_content(doc, "meta[property='article:published_time']"),
        doc.select_first("time[datetime]")
            .and_then(|n| dom::attr(&n, "datetime")),
        meta_content(doc, "meta[name='date']"),
    ]);

    let cover_url = first_non_empty([
        meta_content(doc, "meta[property='og:image']"),
        meta_content(doc, "meta[property='og:image:secure_url']"),
        meta_content(doc, "meta[name='twitter:image']"),
    ])
    .and_then(|href| {
        util::resolve_url(url, &href)
            .or_else(|| url.join(&href).ok())
            .map(|u| u.to_string())
    });

    BookMeta {
        title,
        author,
        language,
        publisher,
        description,
        subjects: collect_subjects(doc),
        date,
        cover_url,
        series_name: None,
        series_index: None,
        status: None,
        views: None,
        readers: None,
        chars: None,
        rating: None,
        rating_count: None,
    }
}
