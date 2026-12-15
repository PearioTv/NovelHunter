//! Site adapters: the Rust counterparts of the extension's per-site parsers.
//!
//! Each adapter knows how to find the chapter list and the chapter body for a
//! family of sites.  Anything not recognised falls back to the generic adapter,
//! which uses the extension's link/TOC heuristics.

use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, HashSet};

use once_cell::sync::Lazy;
use regex::Regex;

use crate::dom::{self, Document, Handle};
use crate::extract;
use crate::http::HttpClient;
use crate::meta::BookMeta;
use crate::util;
use crate::wtr_crypto::{self, Decrypted};

#[derive(Debug, Clone)]
pub struct Chapter {
    pub url: String,
    pub title: String,
    pub new_arc: Option<String>,
}

/// A site-wide block (anti-bot challenge, exhausted free quota) that makes the
/// rest of the run pointless.  The pipeline stops on this instead of writing a
/// book made of error pages.
#[derive(Debug)]
pub struct ChapterAbort(pub String);

impl std::fmt::Display for ChapterAbort {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ChapterAbort {}

/// A single chapter that cannot be downloaded and should be skipped without
/// counting as a failure or writing an error placeholder (for example a
/// WTR-Lab chapter that is locked behind the site's ticket system).
#[derive(Debug)]
pub struct ChapterSkip(pub String);

impl std::fmt::Display for ChapterSkip {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ChapterSkip {}

pub struct SiteContext<'a> {
    pub http: &'a mut HttpClient,
    pub log: &'a mut dyn FnMut(&str),
}

pub trait Adapter {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn domains(&self) -> &'static [&'static str] {
        &[]
    }
    fn detect(&self, _doc: &Document) -> bool {
        false
    }
    /// Minimum politeness delay requested by this site family.
    fn min_delay_ms(&self) -> u64 {
        0
    }
    fn chapters(
        &self,
        _doc: &Document,
        _url: &url::Url,
        _ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        Ok(Vec::new())
    }
    fn content(&self, _doc: &Document) -> Option<Handle> {
        None
    }
    /// Chapter links on one page of a paginated table of contents.
    fn page_chapters(&self, _doc: &Document) -> Vec<Chapter> {
        Vec::new()
    }
    fn chapter_title(&self, _doc: &Document) -> Option<String> {
        None
    }
    /// Chapter body fetched straight from a site API, when the page itself is
    /// only a JavaScript shell.  `Ok(None)` keeps the normal page flow; an
    /// error marks the chapter as failed with a readable reason.
    fn chapter_body(&self, _url: &url::Url, _http: &mut HttpClient) -> Result<Option<String>> {
        Ok(None)
    }
    /// Optionally unlock chapters that the site hides behind its own paid
    /// unlock system.  This is a no-op unless an adapter supports it *and* the
    /// user explicitly asked for it (e.g. WTR-Lab `--unlock all`).
    fn unlock_chapters(
        &self,
        _doc: &Document,
        _url: &url::Url,
        _ctx: &mut SiteContext,
        _count: &str,
    ) -> Result<()> {
        Ok(())
    }
    fn preprocess(&self, _doc: &Document) {}
    fn book_meta(&self, _doc: &Document, _url: &url::Url, _meta: &mut BookMeta) {}
    fn cover(&self, _doc: &Document) -> Option<String> {
        None
    }
}

pub fn adapter_catalog() -> Vec<(&'static str, &'static str)> {
    all_adapters()
        .iter()
        .map(|adapter| (adapter.id(), adapter.label()))
        .collect()
}

fn all_adapters() -> Vec<Box<dyn Adapter>> {
    vec![
        Box::new(FreeWebNovelAdapter),
        Box::new(MadaraAdapter),
        Box::new(NovelFullAdapter),
        Box::new(NovelFireAdapter),
        Box::new(ReadwnAdapter),
        Box::new(NoblemtlAdapter),
        Box::new(LightNovelWorldAdapter),
        Box::new(RoyalRoadAdapter),
        Box::new(ScribbleHubAdapter),
        Box::new(Ao3Adapter),
        Box::new(FanFictionAdapter),
        Box::new(WordPressAdapter),
        Box::new(WtrLabAdapter),
        Box::new(GenericAdapter),
    ]
}

/// Pick an adapter: forced id > host match > DOM detection > generic.
pub fn select(url: &url::Url, doc: &Document, forced: Option<&str>) -> Box<dyn Adapter> {
    let adapters = all_adapters();
    if let Some(forced) = forced {
        let forced = forced.trim().to_ascii_lowercase();
        if !forced.is_empty() {
            if let Some(adapter) = adapters
                .iter()
                .find(|adapter| adapter.id().eq_ignore_ascii_case(&forced))
            {
                return clone_adapter(adapter.id());
            }
        }
    }
    let host = util::host_of(url);
    let mut best: Option<(usize, &'static str)> = None;
    for adapter in &adapters {
        for domain in adapter.domains() {
            if util::host_matches(&host, domain) {
                let specificity = domain.len();
                if best.map(|(len, _)| specificity > len).unwrap_or(true) {
                    best = Some((specificity, adapter.id()));
                }
            }
        }
    }
    if let Some((_, id)) = best {
        return clone_adapter(id);
    }
    for adapter in &adapters {
        if adapter.id() != "generic" && adapter.detect(doc) {
            return clone_adapter(adapter.id());
        }
    }
    clone_adapter("generic")
}

fn clone_adapter(id: &'static str) -> Box<dyn Adapter> {
    // `all_adapters` is cheap; build one fresh instance of the requested kind.
    match id {
        "freewebnovel" => Box::new(FreeWebNovelAdapter),
        "madara" => Box::new(MadaraAdapter),
        "novelfull" => Box::new(NovelFullAdapter),
        "novelfire" => Box::new(NovelFireAdapter),
        "readwn" => Box::new(ReadwnAdapter),
        "noblemtl" => Box::new(NoblemtlAdapter),
        "lightnovelworld" => Box::new(LightNovelWorldAdapter),
        "royalroad" => Box::new(RoyalRoadAdapter),
        "scribblehub" => Box::new(ScribbleHubAdapter),
        "ao3" => Box::new(Ao3Adapter),
        "fanfiction" => Box::new(FanFictionAdapter),
        "wordpress" => Box::new(WordPressAdapter),
        "wtrlab" => Box::new(WtrLabAdapter),
        _ => Box::new(GenericAdapter),
    }
}

fn text_of(node: &Handle) -> String {
    util::collapse_whitespace(&dom::text_content(node))
}

fn resolve(doc: &Document, href: &str) -> Option<String> {
    let base = doc.base_url()?;
    util::resolve_url(&base, href).map(|url| url.to_string())
}

fn links_to_chapters(doc: &Document, selector: &str) -> Vec<Chapter> {
    doc.select_all(selector)
        .into_iter()
        .filter_map(|link| {
            let href = dom::attr(&link, "href")?;
            let url = resolve(doc, &href)?;
            let title = text_of(&link);
            if title.is_empty() {
                return None;
            }
            Some(Chapter {
                url,
                title,
                new_arc: None,
            })
        })
        .collect()
}

fn dedupe_chapters(chapters: Vec<Chapter>) -> Vec<Chapter> {
    let mut seen = std::collections::HashSet::new();
    chapters
        .into_iter()
        .filter(|chapter| seen.insert(util::normalize_url_for_compare(&chapter.url)))
        .collect()
}

fn sort_chapters(chapters: &mut Vec<Chapter>) {
    let mut pairs: Vec<(String, String)> = chapters
        .iter()
        .map(|chapter| (chapter.url.clone(), chapter.title.clone()))
        .collect();
    extract::sort_chapters_reading_order(&mut pairs);
    let by_url: std::collections::HashMap<_, _> = chapters
        .drain(..)
        .map(|chapter| (util::normalize_url_for_compare(&chapter.url), chapter))
        .collect();
    for (url, title) in pairs {
        if let Some(mut chapter) = by_url.get(&util::normalize_url_for_compare(&url)).cloned() {
            chapter.title = title;
            chapters.push(chapter);
        }
    }
}

// ---------------------------------------------------------------------------
// Table-of-contents pagination
// ---------------------------------------------------------------------------

static PATH_PAGE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)/(page|pages|paged)/(\d+)").unwrap());

fn is_page_query_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "page" | "paged" | "toc" | "page_num" | "pagenum" | "page-no" | "chpage" | "pg"
    )
}

fn in_pagination_container(node: &Handle) -> bool {
    let mut current = Some(node.clone());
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
        {
            return true;
        }
        current = dom::parent(&node);
    }
    false
}

fn is_pagination_link(node: &Handle, text: &str) -> bool {
    let numeric = text
        .trim()
        .parse::<u64>()
        .map(|n| (1..=9999).contains(&n))
        .unwrap_or(false);
    if numeric {
        return true;
    }
    let rel = dom::attr(node, "rel")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if rel.split_ascii_whitespace().any(|token| token == "next") {
        return true;
    }
    let lowered = text.trim().to_ascii_lowercase();
    if matches!(
        lowered.as_str(),
        "next"
            | "next page"
            | "next »"
            | "»"
            | "›"
            | "→"
            | "last"
            | "last »"
            | "التالي"
            | "الصفحة التالية"
            | "التالي »"
    ) {
        return true;
    }
    in_pagination_container(node)
}

#[derive(Debug, Clone)]
enum PaginationStyle {
    Query(String),
    Path(String),
    LastNumeric,
    Direct,
}

#[derive(Debug, Clone)]
struct PaginationPlan {
    template: url::Url,
    style: PaginationStyle,
    max_page: u64,
    direct: HashMap<u64, String>,
}

impl PaginationPlan {
    fn url_for(&self, page: u64) -> Option<String> {
        if let Some(url) = self.direct.get(&page) {
            return Some(url.clone());
        }
        match &self.style {
            PaginationStyle::Query(key) => {
                let mut url = self.template.clone();
                let pairs: Vec<(String, String)> = url
                    .query_pairs()
                    .filter(|(name, _)| !is_page_query_key(name))
                    .map(|(name, value)| (name.into_owned(), value.into_owned()))
                    .collect();
                {
                    let mut query = url.query_pairs_mut();
                    query.clear();
                    query.extend_pairs(
                        pairs
                            .iter()
                            .map(|(name, value)| (name.as_str(), value.as_str())),
                    );
                    query.append_pair(key, &page.to_string());
                }
                Some(url.to_string())
            }
            PaginationStyle::Path(segment) => {
                let mut url = self.template.clone();
                let path = url.path().to_string();
                let replaced = PATH_PAGE
                    .replace(&path, format!("/{segment}/{page}").as_str())
                    .to_string();
                if replaced == path {
                    return None;
                }
                url.set_path(&replaced);
                Some(url.to_string())
            }
            PaginationStyle::LastNumeric => {
                let mut url = self.template.clone();
                let path = url.path().to_string();
                let replaced = replace_last_numeric_segment(&path, page)?;
                url.set_path(&replaced);
                Some(url.to_string())
            }
            PaginationStyle::Direct => None,
        }
    }
}

/// Inspect a ToC page for page-number links. Returns a plan that can generate
/// the URL of any later page.
#[derive(Default)]
struct PaginationCandidates {
    query_best: Option<(u64, url::Url, String)>,
    path_best: Option<(u64, url::Url, String)>,
    last_numeric_best: Option<(u64, url::Url)>,
    direct: HashMap<u64, String>,
}

impl PaginationCandidates {
    fn consider(&mut self, target: &url::Url, text: &str, pagination_context: bool) {
        let numeric: Option<u64> = text
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|page| (1..=100_000).contains(page));
        let mut has_page_signature = false;

        for (key, value) in target.query_pairs() {
            if !is_page_query_key(&key) {
                continue;
            }
            let Ok(page) = value.parse::<u64>() else {
                continue;
            };
            if !(1..=100_000).contains(&page) {
                continue;
            }
            has_page_signature = true;
            if self
                .query_best
                .as_ref()
                .map(|(best, _, _)| page > *best)
                .unwrap_or(true)
            {
                self.query_best = Some((page, target.clone(), key.to_string()));
            }
            self.direct
                .entry(page)
                .or_insert_with(|| target.to_string());
        }

        if let Some(captures) = PATH_PAGE.captures(target.path()) {
            let word = captures
                .get(1)
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            if let Some(page) = captures.get(2).and_then(|m| m.as_str().parse::<u64>().ok()) {
                has_page_signature = true;
                if self
                    .path_best
                    .as_ref()
                    .map(|(best, _, _)| page > *best)
                    .unwrap_or(true)
                {
                    self.path_best = Some((page, target.clone(), word));
                }
                self.direct
                    .entry(page)
                    .or_insert_with(|| target.to_string());
            }
        }

        if let Some(page) = numeric {
            if pagination_context || has_page_signature {
                self.direct
                    .entry(page)
                    .or_insert_with(|| target.to_string());
            }
            if !has_page_signature && pagination_context {
                if let Some(last) = target
                    .path()
                    .split('/')
                    .filter(|segment| !segment.is_empty())
                    .next_back()
                {
                    if last.chars().all(|c| c.is_ascii_digit()) {
                        if self
                            .last_numeric_best
                            .as_ref()
                            .map(|(best, _)| page > *best)
                            .unwrap_or(true)
                        {
                            self.last_numeric_best = Some((page, target.clone()));
                        }
                        self.direct
                            .entry(page)
                            .or_insert_with(|| target.to_string());
                    }
                }
            }
        }
    }

    fn into_plan(self, base: &url::Url) -> Option<PaginationPlan> {
        let max_query = self
            .query_best
            .as_ref()
            .map(|(page, _, _)| *page)
            .unwrap_or(0);
        let max_path = self
            .path_best
            .as_ref()
            .map(|(page, _, _)| *page)
            .unwrap_or(0);
        let max_last = self
            .last_numeric_best
            .as_ref()
            .map(|(page, _)| *page)
            .unwrap_or(0);
        let max_direct = self.direct.keys().copied().max().unwrap_or(0);
        let max_page = max_query.max(max_path).max(max_last).max(max_direct);
        if max_page < 2 {
            return None;
        }

        let (template, style) = if let Some((_, url, key)) = self.query_best {
            (url, PaginationStyle::Query(key))
        } else if let Some((_, url, segment)) = self.path_best {
            (url, PaginationStyle::Path(segment))
        } else if let Some((_, url)) = self.last_numeric_best {
            (url, PaginationStyle::LastNumeric)
        } else {
            (base.clone(), PaginationStyle::Direct)
        };

        Some(PaginationPlan {
            template,
            style,
            max_page,
            direct: self.direct,
        })
    }
}

fn detect_pagination_plan(doc: &Document, base: &url::Url) -> Option<PaginationPlan> {
    let host = util::host_of(base);
    let mut candidates = PaginationCandidates::default();

    for link in doc.select_all("a[href], link[href]") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(target) = util::resolve_url(base, &href) else {
            continue;
        };
        if util::host_of(&target) != host || util::looks_like_chapter_url(&target) {
            continue;
        }
        let text = text_of(&link);
        let pagination_context = is_pagination_link(&link, &text);
        candidates.consider(&target, &text, pagination_context);
    }

    // Some sites put the ToC pages in a <select> (novelfull-style indexes).
    for option in doc.select_all("select option") {
        let raw = dom::attr(&option, "data-url")
            .or_else(|| dom::attr(&option, "data-href"))
            .or_else(|| dom::attr(&option, "value"));
        let Some(raw) = raw else {
            continue;
        };
        let raw = raw.trim();
        if raw.is_empty() || raw == "#" || raw.starts_with("javascript:") {
            continue;
        }
        let Some(target) = util::resolve_url(base, raw) else {
            continue;
        };
        if util::host_of(&target) != host || util::looks_like_chapter_url(&target) {
            continue;
        }
        candidates.consider(&target, &text_of(&option), true);
    }

    let plan = candidates.into_plan(base);
    if plan.is_some() {
        return plan;
    }

    // "Load more" style buttons often carry only data-page="2".
    let mut max_page = 0u64;
    for node in doc.select_all("[data-page]") {
        let Some(value) = dom::attr(&node, "data-page") else {
            continue;
        };
        let Ok(page) = value.trim().parse::<u64>() else {
            continue;
        };
        if page <= 1 {
            continue;
        }
        let classes = format!(
            "{} {}",
            dom::attr(&node, "class").unwrap_or_default(),
            dom::attr(&node, "id").unwrap_or_default()
        )
        .to_ascii_lowercase();
        let load_more = classes.contains("load")
            || classes.contains("more")
            || classes.contains("next")
            || classes.contains("page");
        if load_more || in_pagination_container(&node) {
            max_page = max_page.max(page);
        }
    }
    if max_page >= 2 {
        return Some(PaginationPlan {
            template: base.clone(),
            style: PaginationStyle::Query("page".to_string()),
            max_page,
            direct: HashMap::new(),
        });
    }
    None
}

fn replace_last_numeric_segment(path: &str, page: u64) -> Option<String> {
    let segments: Vec<&str> = path.split('/').collect();
    let index = segments
        .iter()
        .rposition(|segment| !segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit()))?;
    let mut out = String::new();
    for (position, segment) in segments.iter().enumerate() {
        if position > 0 {
            out.push('/');
        }
        if position == index {
            out.push_str(&page.to_string());
        } else {
            out.push_str(segment);
        }
    }
    Some(out)
}

fn next_page_url(doc: &Document, base: &url::Url) -> Option<String> {
    let host = util::host_of(base);
    let mut best: Option<(i32, String)> = None;
    for link in doc.select_all("a[href], link[href]") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(target) = util::resolve_url(base, &href) else {
            continue;
        };
        if util::host_of(&target) != host {
            continue;
        }
        if util::looks_like_chapter_url(&target) {
            continue;
        }
        let text = text_of(&link);
        let lowered = text.trim().to_ascii_lowercase();
        if lowered.contains("chapter") || lowered.contains("فصل") {
            continue;
        }
        let rel = dom::attr(&link, "rel")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let classes = format!(
            "{} {}",
            dom::attr(&link, "class").unwrap_or_default(),
            dom::attr(&link, "id").unwrap_or_default()
        )
        .to_ascii_lowercase();
        let mut score = 0;
        if rel.split_ascii_whitespace().any(|token| token == "next") {
            score = 3;
        } else if matches!(
            lowered.as_str(),
            "next" | "next page" | "next »" | "»" | "›" | "→" | "التالي" | "الصفحة التالية"
        ) {
            score = 2;
        } else if classes.contains("next")
            && (classes.contains("page") || in_pagination_container(&link))
        {
            score = 1;
        }
        if score == 0 {
            continue;
        }
        if best
            .as_ref()
            .map(|(best_score, _)| score > *best_score)
            .unwrap_or(true)
        {
            best = Some((score, target.to_string()));
        }
    }
    best.map(|(_, url)| url)
}

fn generic_page_chapters(doc: &Document) -> Vec<Chapter> {
    let Some(body) = doc.body().or_else(|| doc.document_element()) else {
        return Vec::new();
    };
    let pairs = extract::collect_chapter_links(doc, &body);
    let pairs = match doc.base_url() {
        Some(base) => keep_own_novel(pairs, &base),
        None => pairs,
    };
    pairs
        .into_iter()
        .map(|(url, title)| Chapter {
            url,
            title,
            new_arc: None,
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum ProbeStyle {
    Query(&'static str),
    Path(&'static str),
    LastNumeric,
}

fn probe_url(base: &url::Url, style: ProbeStyle, page: u64) -> Option<String> {
    let mut url = base.clone();
    match style {
        ProbeStyle::Query(key) => {
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(name, _)| !is_page_query_key(name))
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect();
            {
                let mut query = url.query_pairs_mut();
                query.clear();
                query.extend_pairs(
                    pairs
                        .iter()
                        .map(|(name, value)| (name.as_str(), value.as_str())),
                );
                query.append_pair(key, &page.to_string());
            }
            Some(url.to_string())
        }
        ProbeStyle::Path(segment) => {
            let path = url.path().trim_end_matches('/').to_string();
            url.set_path(&format!("{path}/{segment}/{page}/"));
            Some(url.to_string())
        }
        ProbeStyle::LastNumeric => {
            let path = url.path().trim_end_matches('/').to_string();
            url.set_path(&format!("{path}/{page}/"));
            Some(url.to_string())
        }
    }
}

fn chapter_shape(url: &url::Url) -> String {
    url.path()
        .split('/')
        .filter(|segment| !segment.is_empty())
        .find(|segment| !segment.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("")
        .to_string()
}

fn matching_chapter_shapes(chapters: &[Chapter], shapes: &HashSet<String>) -> usize {
    chapters
        .iter()
        .filter(|chapter| {
            url::Url::parse(&chapter.url)
                .ok()
                .map(|url| shapes.contains(&chapter_shape(&url)))
                .unwrap_or(false)
        })
        .count()
}

fn append_new_chapters(
    chapters: &mut Vec<Chapter>,
    seen: &mut HashSet<String>,
    found: Vec<Chapter>,
) -> usize {
    let mut added = 0;
    for mut chapter in found {
        let key = util::normalize_url_for_compare(&chapter.url);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        if chapter.title.trim().is_empty() {
            chapter.title = format!("Chapter {}", chapters.len() + 1);
        }
        chapters.push(chapter);
        added += 1;
    }
    added
}

/// When a site's pagination is drawn by JavaScript, no page links exist in the
/// HTML. Probe the common ToC URL shapes once; only accept a probe when it
/// yields several chapters with the same URL shape as the first page.
fn probe_pagination(
    adapter: &dyn Adapter,
    first_url: &url::Url,
    ctx: &mut SiteContext,
    chapters: &mut Vec<Chapter>,
    seen_chapters: &mut HashSet<String>,
    seen_pages: &mut HashSet<String>,
) -> (usize, usize) {
    let shapes: HashSet<String> = chapters
        .iter()
        .filter_map(|chapter| {
            url::Url::parse(&chapter.url)
                .ok()
                .map(|url| chapter_shape(&url))
        })
        .collect();
    let styles = [
        ProbeStyle::Query("page"),
        ProbeStyle::Query("paged"),
        ProbeStyle::Path("page"),
        ProbeStyle::LastNumeric,
    ];

    for style in styles {
        let Some(first_probe_url) = probe_url(first_url, style, 2) else {
            continue;
        };
        if !seen_pages.insert(util::normalize_url_for_compare(&first_probe_url)) {
            continue;
        }
        let Ok(fetched) = ctx
            .http
            .fetch_html(&first_probe_url, Some(first_url.as_str()))
        else {
            continue;
        };
        let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
        let mut found: Vec<Chapter> = Vec::new();
        let mut seen_local = seen_chapters.clone();
        for chapter in adapter.page_chapters(&page_doc) {
            let key = util::normalize_url_for_compare(&chapter.url);
            if key.is_empty() || seen_local.contains(&key) {
                continue;
            }
            seen_local.insert(key);
            found.push(chapter);
        }
        if found.len() < 3 || matching_chapter_shapes(&found, &shapes) * 5 < found.len() * 4 {
            continue;
        }

        let mut pages = 0usize;
        let mut added = append_new_chapters(chapters, seen_chapters, found);
        pages += 1;
        (ctx.log)(&format!(
            "  table of contents: probing found a page-2 list via {:?}",
            style
        ));

        for page in 3..=300u64 {
            let Some(url) = probe_url(first_url, style, page) else {
                break;
            };
            if !seen_pages.insert(util::normalize_url_for_compare(&url)) {
                break;
            }
            let Ok(fetched) = ctx.http.fetch_html(&url, Some(first_url.as_str())) else {
                break;
            };
            let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
            let found = adapter.page_chapters(&page_doc);
            let new_count = append_new_chapters(chapters, seen_chapters, found);
            if new_count == 0 {
                break;
            }
            added += new_count;
            pages += 1;
        }
        return (pages, added);
    }
    (0, 0)
}

/// Follow every page of a paginated table of contents and append the chapters.
fn paginate_toc(
    adapter: &dyn Adapter,
    first_doc: &Document,
    first_url: &url::Url,
    ctx: &mut SiteContext,
    chapters: &mut Vec<Chapter>,
) {
    if chapters.len() < 5 {
        return;
    }
    if !extract::is_toc_page(first_doc) && chapters.len() < 10 {
        return;
    }

    let mut seen_pages: HashSet<String> = HashSet::new();
    seen_pages.insert(util::normalize_url_for_compare(first_url.as_str()));
    let mut seen_chapters: HashSet<String> = chapters
        .iter()
        .map(|chapter| util::normalize_url_for_compare(&chapter.url))
        .collect();
    let mut appended = 0usize;
    let mut pages_read = 0usize;

    if let Some(plan) = detect_pagination_plan(first_doc, first_url) {
        (ctx.log)(&format!(
            "  table of contents: up to {} page(s)",
            plan.max_page.min(300)
        ));
        let mut max_page = plan.max_page.min(300);
        let mut page = 2u64;
        while page <= max_page && pages_read < 300 {
            let Some(page_url) = plan.url_for(page) else {
                break;
            };
            page += 1;
            if !seen_pages.insert(util::normalize_url_for_compare(&page_url)) {
                continue;
            }
            let fetched = match ctx.http.fetch_html(&page_url, Some(first_url.as_str())) {
                Ok(fetched) => fetched,
                Err(err) => {
                    (ctx.log)(&format!("  ToC page failed ({page_url}): {err}"));
                    break;
                }
            };
            let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
            if let Some(more) = detect_pagination_plan(&page_doc, &fetched.final_url) {
                max_page = max_page.max(more.max_page.min(300));
            }
            let found = adapter.page_chapters(&page_doc);
            if found.is_empty() {
                break;
            }
            pages_read += 1;
            let before = chapters.len();
            for mut chapter in found {
                let key = util::normalize_url_for_compare(&chapter.url);
                if key.is_empty() || !seen_chapters.insert(key) {
                    continue;
                }
                if chapter.title.trim().is_empty() {
                    chapter.title = format!("Chapter {}", chapters.len() + 1);
                }
                chapters.push(chapter);
            }
            appended += chapters.len() - before;
            if chapters.len() == before {
                break;
            }
        }
    } else {
        // Some sites only expose a "next page" link at a time.
        let mut next = next_page_url(first_doc, first_url);
        if next.is_none() {
            let page_like = matches!(chapters.len(), 20 | 25 | 30 | 40 | 50 | 60 | 75 | 100);
            if page_like && extract::is_toc_page(first_doc) {
                (ctx.log)("  table of contents: no page links; probing common page URLs");
                let (probe_pages, probe_added) = probe_pagination(
                    adapter,
                    first_url,
                    ctx,
                    chapters,
                    &mut seen_chapters,
                    &mut seen_pages,
                );
                pages_read += probe_pages;
                appended += probe_added;
                if probe_pages == 0 {
                    (ctx.log)("  table of contents: no pagination found");
                }
            } else {
                (ctx.log)("  table of contents: no pagination links found");
            }
        }
        while let Some(page_url) = next {
            if pages_read >= 300 {
                break;
            }
            if !seen_pages.insert(util::normalize_url_for_compare(&page_url)) {
                break;
            }
            let fetched = match ctx.http.fetch_html(&page_url, Some(first_url.as_str())) {
                Ok(fetched) => fetched,
                Err(err) => {
                    (ctx.log)(&format!("  ToC page failed ({page_url}): {err}"));
                    break;
                }
            };
            let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
            let found = adapter.page_chapters(&page_doc);
            if found.is_empty() {
                break;
            }
            pages_read += 1;
            let before = chapters.len();
            for mut chapter in found {
                let key = util::normalize_url_for_compare(&chapter.url);
                if key.is_empty() || !seen_chapters.insert(key) {
                    continue;
                }
                if chapter.title.trim().is_empty() {
                    chapter.title = format!("Chapter {}", chapters.len() + 1);
                }
                chapters.push(chapter);
            }
            appended += chapters.len() - before;
            if chapters.len() == before {
                break;
            }
            next = next_page_url(&page_doc, &fetched.final_url);
        }
    }

    if pages_read > 0 {
        (ctx.log)(&format!(
            "  table of contents: read {pages_read} extra page(s), added {appended} chapter(s)"
        ));
    }
}

fn looks_like_catalog_page(doc: &Document, url: &url::Url) -> bool {
    let path = url.path().to_ascii_lowercase();
    let catalog_path = [
        "/sort/",
        "/genre/",
        "/tag/",
        "/category/",
        "/latest",
        "/completed",
        "/list/",
        "/search",
    ]
    .iter()
    .any(|marker| path.contains(marker));
    if !catalog_path {
        return false;
    }
    let mut book_links = 0usize;
    for link in doc.select_all("a[href]") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(target) = util::resolve_url(url, &href) else {
            continue;
        };
        let target_path = target.path().to_ascii_lowercase();
        if target_path.contains("chapter") {
            continue;
        }
        let segments: Vec<&str> = target_path.trim_matches('/').split('/').collect();
        if segments.len() >= 2 && matches!(segments[0], "novel" | "book") {
            book_links += 1;
        }
    }
    book_links >= 5
}

// ---------------------------------------------------------------------------
// Generic
// ---------------------------------------------------------------------------

/// True when `target` is a chapter of a *different* novel than `page`.
///
/// Novel pages carry "latest chapters" boxes that link to other books; those
/// must never become chapters of the book being downloaded.  Only links that
/// are clearly `/novel/<other-slug>/…` or `/book/<other-slug>/…` are rejected,
/// so sites that host chapters under a neutral path (`/chapter/12`) still work.
fn is_other_novel_link(target: &url::Url, page: &url::Url) -> bool {
    let Some(prefix) = novel_chapter_prefix(page) else {
        return false;
    };
    let path = target.path().to_ascii_lowercase();
    if path.starts_with(prefix.as_str()) {
        return false;
    }
    let mut segments = path.split('/').filter(|segment| !segment.is_empty());
    while let Some(segment) = segments.next() {
        if matches!(segment, "novel" | "novels" | "book" | "books") {
            return segments.next().is_some();
        }
    }
    false
}

fn keep_own_novel(pairs: Vec<(String, String)>, page: &url::Url) -> Vec<(String, String)> {
    pairs
        .into_iter()
        .filter(|(href, _)| match url::Url::parse(href) {
            Ok(target) => !is_other_novel_link(&target, page),
            Err(_) => true,
        })
        .collect()
}

pub struct GenericAdapter;

impl Adapter for GenericAdapter {
    fn id(&self) -> &'static str {
        "generic"
    }
    fn label(&self) -> &'static str {
        "Generic (automatic detection)"
    }

    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        if looks_like_catalog_page(doc, url) {
            return Err(anyhow!(
                "هذا الرابط صفحة قائمة روايات (كتالوج) وليس صفحة رواية. افتح صفحة الرواية المطلوبة ثم أعد المحاولة."
            ));
        }
        let body = doc.body().or_else(|| doc.document_element());
        let Some(body) = body else {
            return Ok(Vec::new());
        };
        let mut pairs = extract::collect_chapter_links(doc, &body);
        let mut toc_page = extract::is_toc_page(doc);
        let mut followed_toc: Option<(Document, url::Url)> = None;

        if pairs.len() < 3 {
            // The current page is probably a story/chapter page: look for a link
            // to the table of contents and try that page instead.
            if let Some(toc_url) = find_toc_link(doc, url) {
                if toc_url != url.as_str() {
                    (ctx.log)(&format!("  following table of contents: {toc_url}"));
                    if let Ok(fetched) = ctx.http.fetch_html(&toc_url, Some(url.as_str())) {
                        let doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                        if let Some(toc_body) = doc.body() {
                            let candidate = extract::collect_chapter_links(&doc, &toc_body);
                            if candidate.len() > pairs.len() {
                                pairs = candidate;
                                toc_page = true;
                                // Pagination belongs to this table of contents,
                                // not to the novel page we started from.
                                followed_toc = Some((doc, fetched.final_url.clone()));
                            }
                        }
                    }
                }
            }
        }

        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        // Drop chapters that belong to other novels advertised on the page.
        pairs = keep_own_novel(pairs, url);
        if !toc_page && pairs.len() < 3 {
            return Ok(Vec::new());
        }

        let mut chapters: Vec<Chapter> = pairs
            .into_iter()
            .map(|(url, title)| Chapter {
                url,
                title,
                new_arc: None,
            })
            .collect();
        match &followed_toc {
            Some((toc_doc, toc_url)) => paginate_toc(self, toc_doc, toc_url, ctx, &mut chapters),
            None => paginate_toc(self, doc, url, ctx, &mut chapters),
        }
        // If the page listed several volumes with repeated numbering, keep the
        // document order; only flip clearly newest-first lists.
        if chapters.len() > 3 {
            let titles: Vec<f64> = chapters
                .iter()
                .filter_map(|chapter| util::chapter_number(&chapter.title))
                .collect();
            if titles.len() >= 3
                && titles.windows(2).filter(|w| w[0] > w[1]).count() * 2 > titles.len()
            {
                chapters.reverse();
            }
        }
        Ok(dedupe_chapters(chapters))
    }

    fn content(&self, doc: &Document) -> Option<Handle> {
        extract::find_content(doc)
    }

    fn chapter_title(&self, doc: &Document) -> Option<String> {
        extract::extract_page_heading(doc)
    }

    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        generic_page_chapters(doc)
    }
}

fn find_toc_link(doc: &Document, url: &url::Url) -> Option<String> {
    let base_host = util::host_of(url);
    let mut best: Option<(i32, String)> = None;
    let body = doc.body()?;
    for link in doc.get_elements_by_tag(&body, "a") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(target) = util::resolve_url(url, &href) else {
            continue;
        };
        if util::host_of(&target) != base_host {
            continue;
        }
        let text = text_of(&link).to_ascii_lowercase();
        let path = target.path().to_ascii_lowercase();
        let mut score = 0;
        if [
            "table of contents",
            "contents",
            "chapters",
            "chapter list",
            "index",
            "toc",
            "all chapters",
        ]
        .iter()
        .any(|needle| text == *needle)
        {
            score += 5;
        } else if text.contains("table of contents") || text.contains("chapter list") {
            score += 4;
        }
        if path.contains("chapter-list")
            || path.contains("/toc")
            || path.contains("table-of-contents")
            || path.ends_with("/chapters")
        {
            score += 3;
        }
        if path.contains("/novel/") || path.contains("/book/") {
            score += 1;
        }
        if score >= 3 {
            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, target.to_string()));
            }
        }
    }
    best.map(|(_, url)| url)
}

// ---------------------------------------------------------------------------
// FreeWebNovel (and close mirrors)
// ---------------------------------------------------------------------------

/// `/novel/<slug>/` — the path every chapter of one novel lives under.
fn novel_chapter_prefix(url: &url::Url) -> Option<String> {
    let path = url.path();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let index = segments
        .iter()
        .position(|segment| matches!(*segment, "novel" | "novels" | "book" | "books"))?;
    let slug = segments.get(index + 1)?;
    if slug.is_empty() {
        return None;
    }
    let marker = format!("/{}/", segments[index]);
    let start = path
        .to_ascii_lowercase()
        .find(&marker.to_ascii_lowercase())?;
    Some(format!("{}{slug}/", &path[..start + marker.len()]).to_ascii_lowercase())
}

/// `chapter-41`, `chapter_41/`, `chapter-41.html` → `41`.
static CHAPTER_NUMBER_IN_PATH: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^chapter[-_/ ]?(\d+)").unwrap());

/// Keeps only chapters that belong to the novel page we were given, and only
/// the first time each chapter is seen.
///
/// The site happily answers `?ajax=chapters&page=N` for any `N`: past the last
/// page it repeats the final chunk of chapters.  Deduplicating by chapter
/// number (not by URL) is what keeps the list at exactly the novel's length.
struct NovelChapterFilter {
    prefix: Option<String>,
    seen_numbers: HashSet<u64>,
    seen_urls: HashSet<String>,
}

impl NovelChapterFilter {
    fn new(page: &url::Url) -> Self {
        Self {
            prefix: novel_chapter_prefix(page),
            seen_numbers: HashSet::new(),
            seen_urls: HashSet::new(),
        }
    }

    /// True when this chapter belongs to the novel and has not been seen yet.
    fn accept(&mut self, chapter: &Chapter) -> bool {
        let Ok(parsed) = url::Url::parse(&chapter.url) else {
            return false;
        };
        if let Some(prefix) = &self.prefix {
            let path = parsed.path().to_ascii_lowercase();
            let Some(rest) = path.strip_prefix(prefix.as_str()) else {
                return false; // another novel, or not a chapter URL at all
            };
            let segment = rest.trim_end_matches('/').split('/').next().unwrap_or("");
            if !segment.starts_with("chapter") {
                return false;
            }
            if let Some(captures) = CHAPTER_NUMBER_IN_PATH.captures(segment) {
                if let Some(number) = captures.get(1).and_then(|m| m.as_str().parse::<u64>().ok()) {
                    return self.seen_numbers.insert(number);
                }
            }
        }
        self.seen_urls
            .insert(util::normalize_url_for_compare(&chapter.url))
    }
}

pub struct FreeWebNovelAdapter;

impl Adapter for FreeWebNovelAdapter {
    fn id(&self) -> &'static str {
        "freewebnovel"
    }
    fn label(&self) -> &'static str {
        "FreeWebNovel"
    }
    fn domains(&self) -> &'static [&'static str] {
        &[
            "freewebnovel.com",
            "freewebnovel.co",
            "bednovel.com",
            "innnovel.com",
            "libread.com",
        ]
    }
    fn detect(&self, doc: &Document) -> bool {
        doc.select_first("ul#idData").is_some()
    }
    fn min_delay_ms(&self) -> u64 {
        1000
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let is_novel_page = doc.select_first("ul#idData").is_some()
            || doc
                .select_first("meta[property='og:novel:read_url']")
                .is_some();
        if !is_novel_page {
            return Err(anyhow!(
                "هذا الرابط صفحة قائمة روايات (كتالوج) وليس صفحة رواية. افتح صفحة الرواية نفسها ثم أعد المحاولة، مثل: https://freewebnovel.com/novel/<اسم-الرواية>"
            ));
        }

        // Only the novel's own chapters, each exactly once.
        let mut filter = NovelChapterFilter::new(url);
        let mut chapters: Vec<Chapter> = links_to_chapters(doc, "ul#idData a")
            .into_iter()
            .filter(|chapter| filter.accept(chapter))
            .collect();
        let declared_total = doc
            .select_first("[data-total-chapters]")
            .and_then(|node| dom::attr(&node, "data-total-chapters"))
            .and_then(|value| value.trim().parse::<usize>().ok());

        let mut total_pages = doc.select_all("#indexselect option").len();
        if total_pages == 0 {
            for script in doc.get_elements_by_tag(&doc.root(), "script") {
                let text = dom::text_content(&script);
                if let Some(captures) = Regex::new(r"totalPage:\s*(\d+)")
                    .ok()
                    .and_then(|re| re.captures(&text))
                {
                    if let Some(value) = captures.get(1) {
                        total_pages = value.as_str().parse().unwrap_or(0);
                        break;
                    }
                }
            }
        }
        // A select that lists every chapter (not every page) must not make us
        // request hundreds of pages that only repeat the last chunk.
        if let Some(total) = declared_total {
            let per_page = chapters.len().max(1);
            let needed = total.div_ceil(per_page).max(1);
            total_pages = total_pages.min(needed);
        }
        if total_pages == 0 {
            total_pages = 1;
        }

        let mut base = url.clone();
        base.set_query(None);
        base.set_fragment(None);
        (ctx.log)(&format!(
            "  FreeWebNovel: {} chapter(s) on the first page, {} page(s) total, {} declared",
            chapters.len(),
            total_pages,
            declared_total
                .map(|total| total.to_string())
                .unwrap_or_else(|| "?".to_string())
        ));

        let mut page = 2usize;
        while page <= total_pages && page <= 300 {
            let mut ajax = base.clone();
            ajax.query_pairs_mut()
                .append_pair("ajax", "chapters")
                .append_pair("page", &page.to_string());
            let json = match ctx.http.fetch_json(ajax.as_str(), Some(url.as_str())) {
                Ok(json) => json,
                Err(err) => {
                    (ctx.log)(&format!("  FreeWebNovel page {page} failed: {err}"));
                    break;
                }
            };
            if json.get("code").and_then(|value| value.as_i64()) != Some(200) {
                (ctx.log)(&format!("  FreeWebNovel page {page}: unexpected response"));
                break;
            }
            let Some(html) = json.get("html").and_then(|value| value.as_str()) else {
                break;
            };
            let page_doc = Document::parse(html, Some(ajax.clone()));
            // `accept` drops duplicates and foreign links, so an empty result
            // means this page had nothing new: the list is over.
            let partial: Vec<Chapter> = links_to_chapters(&page_doc, "a[href]")
                .into_iter()
                .filter(|chapter| filter.accept(chapter))
                .collect();
            if partial.is_empty() {
                (ctx.log)(&format!(
                    "  FreeWebNovel page {page}: no new chapters, stopping"
                ));
                break;
            }
            chapters.extend(partial);
            if declared_total
                .map(|total| chapters.len() >= total)
                .unwrap_or(false)
            {
                break;
            }
            if chapters.len() > 20_000 {
                break;
            }
            page += 1;
        }

        let mut chapters = dedupe_chapters(chapters);
        if let Some(total) = declared_total {
            if chapters.len() < total {
                (ctx.log)(&format!(
                    "  FreeWebNovel: found {} of {} chapters",
                    chapters.len(),
                    total
                ));
            } else if chapters.len() > total {
                (ctx.log)(&format!(
                    "  FreeWebNovel: trimming {} extra chapter(s) down to the declared {}",
                    chapters.len() - total,
                    total
                ));
                chapters.truncate(total);
            }
        }
        (ctx.log)(&format!(
            "  FreeWebNovel: {} chapter(s) discovered",
            chapters.len()
        ));
        Ok(chapters)
    }
    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        links_to_chapters(doc, "ul#idData a")
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div#article")
            .or_else(|| doc.select_first("div.txt"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("span.chapter")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn preprocess(&self, doc: &Document) {
        dom::remove_by(&doc.root(), |node| {
            if dom::has_tag(node, "sub") {
                if let Some(parent) = dom::parent(node) {
                    if dom::has_tag(&parent, "p") {
                        return true;
                    }
                }
            }
            if let Some(id) = dom::attr(node, "id") {
                if id.starts_with("bg-ssp-") || id.starts_with("pf-") {
                    return true;
                }
            }
            if dom::has_tag(node, "p") {
                let text = dom::text_content(node).to_ascii_lowercase();
                if text.contains("this story originates from")
                    || text.contains("ensure the author gets the support")
                {
                    return true;
                }
            }
            false
        });
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("h1.tit")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if let Some(author) = freewebnovel_author(doc) {
            meta.author = author;
        }
        let mut genres = freewebnovel_genres(doc);
        if !genres.is_empty() {
            genres.truncate(25);
            meta.subjects = genres;
        }
        if let Some(description) = doc
            .select_first("meta[property='og:description']")
            .and_then(|node| dom::attr(&node, "content"))
            .map(|text| util::collapse_whitespace(&text))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
        if meta.publisher.trim().is_empty() {
            meta.publisher = "FreeWebNovel".to_string();
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("div.pic img")
            .and_then(|node| dom::attr(&node, "src").or_else(|| dom::attr(&node, "data-src")))
            .or_else(|| {
                doc.select_first("meta[property='og:image']")
                    .and_then(|node| dom::attr(&node, "content"))
            })
    }
}

fn freewebnovel_author(doc: &Document) -> Option<String> {
    let marker = doc.select_first("[title=Author]")?;
    let mut current = Some(marker);
    for _ in 0..4 {
        let Some(node) = current else {
            break;
        };
        if let Some(link) = doc.select_first_in(&node, "a[href*='/author/']") {
            let name = text_of(&link);
            if !name.is_empty() {
                return Some(name);
            }
        }
        current = dom::parent(&node);
    }
    doc.select_first("a[href*='/author/']")
        .map(|link| text_of(&link))
        .filter(|text| !text.is_empty())
}

fn freewebnovel_genres(doc: &Document) -> Vec<String> {
    let Some(marker) = doc.select_first("[title=Genre]") else {
        return Vec::new();
    };
    let mut current = Some(marker);
    for _ in 0..4 {
        let node = match current {
            Some(node) => node,
            None => break,
        };
        let mut genres: Vec<String> = doc
            .select_all_in(&node, "a[href*='/genre/']")
            .iter()
            .map(text_of)
            .filter(|text| !text.is_empty())
            .collect();
        if !genres.is_empty() {
            genres = util::unique_preserving_order(genres);
            return genres;
        }
        current = dom::parent(&node);
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// Madara (a huge WordPress manga/novel theme family)
// ---------------------------------------------------------------------------

pub struct MadaraAdapter;

impl Adapter for MadaraAdapter {
    fn id(&self) -> &'static str {
        "madara"
    }
    fn label(&self) -> &'static str {
        "Madara / WP-Manga theme"
    }
    fn domains(&self) -> &'static [&'static str] {
        &[
            "listnovel.com",
            "wuxiaworld.site",
            "morenovel.net",
            "nightcomic.com",
            "mangasushi.net",
            "indratranslations.com",
            "kdtnovels.com",
            "greenztl2.com",
            "readwebnovel.xyz",
            "pery.info",
            "noveltrench.com",
            "mangabob.com",
            "webnovel.live",
        ]
    }
    fn detect(&self, doc: &Document) -> bool {
        !doc.select_all("li.wp-manga-chapter a").is_empty()
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let mut chapters = links_to_chapters(doc, "li.wp-manga-chapter a");
        if chapters.is_empty() {
            chapters = links_to_chapters(doc, ".wp-manga-chapter a");
        }
        chapters.retain(|chapter| {
            !chapter.title.eq_ignore_ascii_case("read first")
                && !chapter.title.eq_ignore_ascii_case("read last")
        });
        paginate_toc(self, doc, url, ctx, &mut chapters);
        let mut chapters = dedupe_chapters(chapters);
        sort_chapters(&mut chapters);
        Ok(chapters)
    }
    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        let mut chapters = links_to_chapters(doc, "li.wp-manga-chapter a");
        if chapters.is_empty() {
            chapters = links_to_chapters(doc, ".wp-manga-chapter a");
        }
        chapters.retain(|chapter| {
            !chapter.title.eq_ignore_ascii_case("read first")
                && !chapter.title.eq_ignore_ascii_case("read last")
        });
        chapters
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        [
            ".reading-content .text-left",
            "div.reading-content",
            "#chapter-content-text",
            ".entry-content",
            "#content",
        ]
        .iter()
        .find_map(|selector| doc.select_first(selector))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        [
            "ol.breadcrumb li.active",
            "h1#chapter-heading",
            "h3.chapter-name",
            ".wp-manga-chapter.reading a",
            "h1",
        ]
        .iter()
        .find_map(|selector| {
            doc.select_first(selector)
                .map(|node| text_of(&node))
                .filter(|text| !text.is_empty() && text.len() < 200)
        })
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(author) = doc
            .select_first("div.author-content a")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
        if let Some(description) = doc
            .select_first(".summary__content")
            .map(|node| util::collapse_whitespace(&dom::text_content(&node)))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
        let mut tags: Vec<String> = doc
            .select_all("div.genres-content [rel='tag']")
            .iter()
            .map(text_of)
            .filter(|text| !text.is_empty())
            .collect();
        tags.extend(doc.select_all(".genres-content a").iter().map(text_of));
        meta.subjects = util::unique_preserving_order(tags);
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("div.summary_image img")
            .and_then(|node| dom::attr(&node, "src"))
    }
}

// ---------------------------------------------------------------------------
// NovelFull / NovelBin family
// ---------------------------------------------------------------------------

pub struct NovelFullAdapter;

const NOVELFULL_DOMAINS: &[&str] = &[
    "allnovel.org",
    "allnovelbin.net",
    "allnovelfull.app",
    "allnovelfull.com",
    "allnovelfull.net",
    "allnovelnext.com",
    "all-novelfull.net",
    "boxnovelfull.com",
    "freewn.com",
    "novel-bin.com",
    "novel-bin.net",
    "novel-bin.org",
    "novel-next.com",
    "novelactive.org",
    "novelbin.com",
    "novelbin.me",
    "novelbin.net",
    "novelbin.org",
    "noveldrama.org",
    "novelfull.com",
    "novelfull.net",
    "novelfullbook.com",
    "novelfulll.com",
    "novellume.com",
    "novelmax.net",
    "novelnext.com",
    "novelnext.net",
    "novelnext.dramanovels.io",
    "readnovelfull.com",
    "readnovelfull.org",
    "novelnextz.com",
    "noveltrust.net",
    "novelusb.com",
    "novelusb.net",
    "novelxo.net",
    "novlove.com",
    "readnovelfull.me",
    "topnovelfull.com",
    "zinnovel.net",
    "novelbin.xyz",
    "novelping.com",
];

/// Hosts whose whole chapter archive is served by `/ajax/chapter-archive`.
fn uses_chapter_archive(host: &str) -> bool {
    ["novelbin.com", "novelbin.xyz", "novelping.com"]
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

/// Chapters from `/ajax/chapter-archive`: the links live inside a `<template>`,
/// whose contents the HTML parser keeps in a separate fragment, so the archive
/// body is parsed on its own.  The `title` attribute is preferred over the
/// link text (the text often carries a comment count).
fn archive_chapters_html(body: &str, base: &url::Url) -> Vec<Chapter> {
    let fragment = template_inner_html(body).unwrap_or_else(|| body.to_string());
    let doc = Document::parse(&fragment, Some(base.clone()));
    let mut out: Vec<Chapter> = Vec::new();
    for link in doc.select_all("a[href]") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        if !href.contains("chapter") {
            continue;
        }
        let Some(url) = resolve(&doc, &href) else {
            continue;
        };
        let title = dom::attr(&link, "title")
            .map(|value| util::collapse_whitespace(&value))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| text_of(&link));
        if title.is_empty() {
            continue;
        }
        out.push(Chapter {
            url,
            title,
            new_arc: None,
        });
    }
    out
}

/// Inner HTML of the first `<template>` element, if any.
fn template_inner_html(body: &str) -> Option<String> {
    let start = body.find("<template")?;
    let open_end = body[start..].find('>')? + start + 1;
    let close = body[open_end..].find("</template>")? + open_end;
    Some(body[open_end..close].to_string())
}

impl Adapter for NovelFullAdapter {
    fn id(&self) -> &'static str {
        "novelfull"
    }
    fn label(&self) -> &'static str {
        "NovelFull / NovelBin"
    }
    fn domains(&self) -> &'static [&'static str] {
        NOVELFULL_DOMAINS
    }
    fn detect(&self, doc: &Document) -> bool {
        let has_list = !doc.select_all("ul.list-chapter a").is_empty()
            || doc.select_first("#list-chapter").is_some()
            || !doc.select_all("ul.ul-list5 a.con").is_empty();
        has_list
            && (doc.select_first("div.book").is_some()
                || doc.select_first("h3.title").is_some()
                || doc.select_first(".desc-text").is_some()
                || doc.select_first("ul.info-meta").is_some())
    }
    fn min_delay_ms(&self) -> u64 {
        800
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let host = util::host_of(url);
        let mut chapters: Vec<Chapter> = Vec::new();

        // NovelBin, NovelPing and their clones load the chapter archive over AJAX.
        let mut from_archive = false;
        if uses_chapter_archive(&host) {
            if let Some(slug) = url
                .path_segments()
                .and_then(|parts| parts.filter(|p| !p.is_empty()).next_back())
            {
                let ajax = format!("https://{host}/ajax/chapter-archive?novelId={slug}");
                if let Ok(fetched) = ctx.http.fetch_html(&ajax, Some(url.as_str())) {
                    chapters = archive_chapters_html(&fetched.body, &fetched.final_url);
                    from_archive = !chapters.is_empty();
                    (ctx.log)(&format!("  chapter archive: {} chapter(s)", chapters.len()));
                }
            }
        }

        if chapters.is_empty() {
            chapters = links_to_chapters(doc, "ul.list-chapter a");
        }
        if chapters.is_empty() {
            chapters = links_to_chapters(doc, "#list-chapter a");
        }
        if chapters.is_empty() {
            chapters = links_to_chapters(doc, "ul.ul-list5 a.con");
        }

        if chapters.is_empty() {
            return Ok(Vec::new());
        }

        // Multi-page chapter list (50 chapters per page by default).
        let mut page_urls: Vec<String> = Vec::new();
        if let Some(last) = doc.select_first("li.last a") {
            let mut limit =
                dom::attr(&last, "data-page").and_then(|v| v.trim().parse::<i64>().ok());
            let href = dom::attr(&last, "href").unwrap_or_default();
            let mut page_is_one_indexed = false;
            let mut template = url::Url::parse(&href)
                .ok()
                .or_else(|| util::resolve_url(url, &href));
            if limit.is_none() {
                if let Some(template) = &template {
                    let mut query = template.query_pairs();
                    if let Some((_, value)) = query.find(|(key, _)| key == "page") {
                        limit = value.parse::<i64>().ok();
                        page_is_one_indexed = true;
                    } else if let Some((_, value)) = query.find(|(key, _)| key == "page_num") {
                        limit = value.parse::<i64>().ok();
                    }
                }
            }
            let pages = match limit {
                Some(n) if page_is_one_indexed => n,
                Some(n) => n + 1,
                None => 1,
            };
            if pages > 1 && pages <= 100 {
                for page in 2..=pages {
                    if let Some(template) = template.as_mut() {
                        let mut pairs: Vec<(String, String)> = template
                            .query_pairs()
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect();
                        pairs.retain(|(key, _)| key != "page" && key != "page_num");
                        pairs.push(("page".to_string(), page.to_string()));
                        pairs.push(("per-page".to_string(), "50".to_string()));
                        template.query_pairs_mut().clear().extend_pairs(&pairs);
                        page_urls.push(template.to_string());
                    }
                }
            }
        }
        if !from_archive {
            for page_url in page_urls.iter() {
                if let Ok(fetched) = ctx.http.fetch_html(page_url, Some(url.as_str())) {
                    let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                    chapters.extend(self.page_chapters(&page_doc));
                }
            }
            if page_urls.is_empty() {
                // The site may use another pagination scheme (page/2/, ?paged=2, ...).
                paginate_toc(self, doc, url, ctx, &mut chapters);
            }
        }

        let mut chapters = dedupe_chapters(chapters);
        sort_chapters(&mut chapters);
        Ok(chapters)
    }
    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        for selector in ["ul.list-chapter a", "#list-chapter a", "ul.ul-list5 a.con"] {
            let chapters = links_to_chapters(doc, selector);
            if !chapters.is_empty() {
                return chapters;
            }
        }
        Vec::new()
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        [
            "#chr-content",
            "#chapter-content",
            "div.chapter-content",
            "#content",
        ]
        .iter()
        .find_map(|selector| doc.select_first(selector))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        ["h2", ".chapter-title", "span.chapter-heading-text", "h1"]
            .iter()
            .find_map(|selector| {
                doc.select_first(selector)
                    .map(|node| text_of(&node))
                    .filter(|text| !text.is_empty() && text.len() < 200)
            })
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("h3.title")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        let author = doc
            .select_all("ul.info-meta li")
            .into_iter()
            .find(|item| {
                doc.select_first_in(item, "h3")
                    .map(|h| {
                        text_of(&h)
                            .trim_end_matches(':')
                            .eq_ignore_ascii_case("author")
                    })
                    .unwrap_or(false)
            })
            .and_then(|item| doc.select_first_in(&item, "a"))
            .map(|link| text_of(&link))
            .filter(|text| !text.is_empty());
        if let Some(author) = author {
            meta.author = author;
        }
        if let Some(description) = doc
            .select_first(".desc-text")
            .map(|node| util::collapse_whitespace(&dom::text_content(&node)))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("div.book img")
            .or_else(|| doc.select_first("div.book img[data-src]"))
            .and_then(|node| dom::attr(&node, "src").or_else(|| dom::attr(&node, "data-src")))
    }
}

// ---------------------------------------------------------------------------
// NovelFire / NovelPhoenix family (`/novel/<slug>/chapters` list pages)
// ---------------------------------------------------------------------------

pub struct NovelFireAdapter;

impl Adapter for NovelFireAdapter {
    fn id(&self) -> &'static str {
        "novelfire"
    }
    fn label(&self) -> &'static str {
        "NovelFire / NovelPhoenix"
    }
    fn domains(&self) -> &'static [&'static str] {
        &["novelfire.net", "novelphoenix.com"]
    }
    fn min_delay_ms(&self) -> u64 {
        2000
    }
    fn chapters(
        &self,
        _doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let toc_url = novel_fire_toc_url(url)?;
        let mut pending: Vec<String> = vec![toc_url];
        let mut seen_pages: HashSet<String> = HashSet::new();
        let mut seen_chapters: HashSet<String> = HashSet::new();
        let mut chapters: Vec<Chapter> = Vec::new();

        while let Some(page_url) = pending.pop() {
            if seen_pages.len() >= 200 || !seen_pages.insert(page_url.clone()) {
                continue;
            }
            let fetched = match ctx.http.fetch_html(&page_url, Some(url.as_str())) {
                Ok(fetched) => fetched,
                Err(err) => {
                    (ctx.log)(&format!("  {page_url} failed: {err}"));
                    continue;
                }
            };
            let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
            for chapter in novel_fire_page_chapters(&page_doc) {
                if seen_chapters.insert(util::chapter_identity(&chapter.url)) {
                    chapters.push(chapter);
                }
            }
            for next in novel_fire_page_links(&page_doc, &fetched.final_url) {
                if !seen_pages.contains(&next) {
                    pending.push(next);
                }
            }
        }

        // Keep the order the site lists the chapters in.
        (ctx.log)(&format!(
            "  NovelFire: {} chapter(s) over {} page(s)",
            chapters.len(),
            seen_pages.len()
        ));
        Ok(chapters)
    }
    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        novel_fire_page_chapters(doc)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("#content")
            .or_else(|| doc.select_first("div.chapter-content"))
            .or_else(|| doc.select_first(".d-chapter-content"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("#content h4")
            .or_else(|| doc.select_first("#content h1"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn preprocess(&self, doc: &Document) {
        dom::remove_by(&doc.root(), |node| {
            if dom::has_tag(node, "iframe") {
                return true;
            }
            let classes = format!(
                "{} {}",
                dom::attr(node, "class").unwrap_or_default(),
                dom::attr(node, "id").unwrap_or_default()
            )
            .to_ascii_lowercase();
            classes.contains("nf-ads") || classes.contains("restore-scroll")
        });
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("h1 a.booktitle")
            .or_else(|| doc.select_first("h1"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if meta.publisher.trim().is_empty() {
            meta.publisher = "NovelFire".to_string();
        }
    }
}

/// `/book/<slug>` and `/novel/<slug>` both list their chapters at `<path>/chapters`.
/// Last-resort chapter list for a page whose theme selectors did not match.
/// Keeps a specialised adapter useful on redesigned sites.
fn generic_chapters_from_page(doc: &Document) -> Vec<Chapter> {
    let Some(body) = doc.body().or_else(|| doc.document_element()) else {
        return Vec::new();
    };
    extract::collect_chapter_links(doc, &body)
        .into_iter()
        .map(|(url, title)| Chapter {
            url,
            title,
            new_arc: None,
        })
        .collect()
}

fn novel_fire_toc_url(url: &url::Url) -> Result<String> {
    let mut segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    if segments
        .last()
        .map(|last| *last == "chapters")
        .unwrap_or(false)
    {
        return Ok(url.to_string());
    }
    if segments
        .last()
        .map(|last| last.starts_with("chapter"))
        .unwrap_or(false)
    {
        segments.pop();
    }
    if segments.len() < 2 {
        return Err(anyhow!("this does not look like a novel URL: {url}"));
    }
    Ok(format!(
        "{}://{}/{}/chapters",
        url.scheme(),
        url.host_str().unwrap_or_default(),
        segments.join("/")
    ))
}

fn novel_fire_page_chapters(doc: &Document) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for link in doc.select_all("ul.chapter-list a") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(url) = resolve(doc, &href) else {
            continue;
        };
        if !url.contains("/chapter") || !seen.insert(util::chapter_identity(&url)) {
            continue;
        }
        let title = dom::attr(&link, "title")
            .map(|value| util::collapse_whitespace(&value))
            .filter(|value| !value.is_empty())
            .or_else(|| {
                doc.select_first_in(&link, "strong.chapter-title")
                    .map(|node| text_of(&node))
            })
            .unwrap_or_else(|| text_of(&link));
        if title.is_empty() {
            continue;
        }
        out.push(Chapter {
            url,
            title,
            new_arc: None,
        });
    }
    out
}

/// Every page of the chapter list: `?page=2` links and the chapter-range select.
fn novel_fire_page_links(doc: &Document, base: &url::Url) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for link in doc.select_all("a[href]") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        if !href.contains("page=") {
            continue;
        }
        let Some(target) = util::resolve_url(base, &href) else {
            continue;
        };
        if util::host_of(&target) == util::host_of(base) {
            out.push(target.to_string());
        }
    }
    for option in doc.select_all("select option") {
        let Some(value) = dom::attr(&option, "value") else {
            continue;
        };
        if !value.contains("page=") {
            continue;
        }
        if let Some(target) = util::resolve_url(base, &value) {
            if util::host_of(&target) == util::host_of(base) {
                out.push(target.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------------------
// Readwn / WuxiaWorld family (`ul.chapter-list` + `div.chapter-content`)
// ---------------------------------------------------------------------------

pub struct ReadwnAdapter;

const READWN_DOMAINS: &[&str] = &[
    "fannovel.com",
    "fannovels.com",
    "fansmtl.com",
    "fanmtl.com",
    "novelmt.com",
    "novelmtl.com",
    "readwn.com",
    "wuxiabee.com",
    "wuxiabee.net",
    "wuxiabee.org",
    "wuxiafox.com",
    "wuxiago.com",
    "wuxiahere.com",
    "wuxiahub.com",
    "wuxiamtl.com",
    "wuxiaone.com",
    "wuxiap.com",
    "wuxiapub.com",
    "wuxiaspot.com",
    "wuxiar.com",
    "wuxiau.com",
    "wuxiazone.com",
    "wuxiabox.com",
];

impl Adapter for ReadwnAdapter {
    fn id(&self) -> &'static str {
        "readwn"
    }
    fn label(&self) -> &'static str {
        "Readwn / WuxiaWorld"
    }
    fn domains(&self) -> &'static [&'static str] {
        READWN_DOMAINS
    }
    fn detect(&self, doc: &Document) -> bool {
        doc.select_first("figure.cover").is_some()
            && doc.select_first("span[itemprop='author']").is_some()
            && !doc.select_all("ul.chapter-list a").is_empty()
    }
    fn min_delay_ms(&self) -> u64 {
        3000
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let mut chapters = readwn_page_chapters(doc);

        // The theme loads the rest of the list through its AJAX pager:
        // `/e/extend/fy1.php?page=N&wjm=<slug>`.  The pager links carry the
        // page count.
        let mut max_page = 0u64;
        let mut pager: Option<String> = None;
        for link in doc.select_all("a[href]") {
            let Some(href) = dom::attr(&link, "href") else {
                continue;
            };
            let Some(target) = util::resolve_url(url, &href) else {
                continue;
            };
            let path = target.path();
            if path.contains("fy1.php") {
                pager = Some(target.to_string());
                if let Some((_, value)) = target.query_pairs().find(|(key, _)| key == "page") {
                    if let Ok(page) = value.parse::<u64>() {
                        max_page = max_page.max(page);
                    }
                }
            } else if path.contains("/page/") || href.contains("page=") {
                if let Some((_, value)) = target.query_pairs().find(|(key, _)| key == "page") {
                    if let Ok(page) = value.parse::<u64>() {
                        max_page = max_page.max(page);
                    }
                }
            }
        }
        // `ul.pagination` lists every page of the list.
        for link in doc.select_all("ul.pagination a[href]") {
            let Some(href) = dom::attr(&link, "href") else {
                continue;
            };
            if let Some(target) = util::resolve_url(url, &href) {
                if let Some((_, value)) = target.query_pairs().find(|(key, _)| key == "page") {
                    if let Ok(page) = value.parse::<u64>() {
                        max_page = max_page.max(page);
                    }
                }
            }
        }

        if let Some(pager) = pager {
            let base = url::Url::parse(&pager).ok();
            if let Some(base) = base {
                for page in 0..=max_page.min(200) {
                    let mut page_url = base.clone();
                    {
                        let mut query = page_url.query_pairs_mut();
                        query.clear();
                        for (key, value) in base.query_pairs() {
                            if key != "page" {
                                query.append_pair(&key, &value);
                            }
                        }
                        query.append_pair("page", &page.to_string());
                    }
                    let fetched = match ctx.http.fetch_html(page_url.as_str(), Some(url.as_str())) {
                        Ok(fetched) => fetched,
                        Err(err) => {
                            (ctx.log)(&format!("  list page {page} failed: {err}"));
                            continue;
                        }
                    };
                    let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                    chapters.extend(readwn_page_chapters(&page_doc));
                }
            }
        }

        // The pager returns the list newest-first; numbers are unique, so the
        // reading order is ascending.
        let mut seen = HashSet::new();
        chapters.retain(|chapter| seen.insert(util::chapter_identity(&chapter.url)));
        chapters.sort_by(|a, b| {
            let number =
                |chapter: &Chapter| util::chapter_number(&chapter.title).unwrap_or(f64::MAX);
            number(a)
                .partial_cmp(&number(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        (ctx.log)(&format!(
            "  Readwn: {} chapter(s) over {} pager page(s)",
            chapters.len(),
            max_page + 1
        ));
        if chapters.is_empty() {
            (ctx.log)("  Readwn: theme not recognised, using the generic list");
            chapters = generic_chapters_from_page(doc);
        }
        Ok(chapters)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div.chapter-content")
            .or_else(|| doc.select_first("#content"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("h2")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn preprocess(&self, doc: &Document) {
        dom::remove_by(&doc.root(), |node| {
            let classes = dom::attr(node, "class")
                .unwrap_or_default()
                .to_ascii_lowercase();
            classes
                .split_ascii_whitespace()
                .any(|class| class == "adsbox")
        });
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("div.main-head h1")
            .or_else(|| doc.select_first("h1"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if let Some(author) = doc
            .select_first("span[itemprop='author']")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("figure.cover img")
            .and_then(|node| dom::attr(&node, "src").or_else(|| dom::attr(&node, "data-src")))
    }
}

fn readwn_page_chapters(doc: &Document) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = Vec::new();
    // Prefer the real list; the broad fallback catches themes that print plain
    // anchors, but it also matches "Read chapter" buttons, so it goes last.
    let mut links = doc.select_all("ul.chapter-list a");
    if links.is_empty() {
        links = doc.select_all("#chpagedlist a");
    }
    if links.is_empty() {
        links = doc.select_all("a[href*='_']");
    }
    for link in links {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(url) = resolve(doc, &href) else {
            continue;
        };
        let path = url.split('?').next().unwrap_or("");
        let looks_like_chapter = path.contains("/chapter")
            || path
                .rsplit_once('_')
                .map(|(_, tail)| {
                    let tail = tail.trim_end_matches(".html").trim_end_matches('/');
                    !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())
                })
                .unwrap_or(false);
        if !looks_like_chapter {
            continue;
        }
        let number = doc
            .select_first_in(&link, ".chapter-no")
            .map(|node| text_of(&node))
            .unwrap_or_default();
        let name = doc
            .select_first_in(&link, ".chapter-title")
            .map(|node| text_of(&node))
            .unwrap_or_else(|| text_of(&link));
        let title = if number.is_empty() || name.contains(&number) {
            name
        } else {
            format!("{number}: {name}")
        };
        if title.is_empty() {
            continue;
        }
        out.push(Chapter {
            url,
            title,
            new_arc: None,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Noblemtl theme (`div.eplister a` list, `.entry-content` text)
// ---------------------------------------------------------------------------

pub struct NoblemtlAdapter;

const NOBLEMTL_DOMAINS: &[&str] = &[
    "arcanetranslations.com",
    "bookalb.com",
    "daotranslate.com",
    "daotranslate.us",
    "faloomtl.com",
    "genesistls.com",
    "hoxionia.com",
    "jobnib.com",
    "moonlightnovel.com",
    "noblemtl.com",
    "novelcranel.org",
    "novelsparadise.net",
    "readfreebooksonline.org",
    "tamagotl.com",
    "taonovel.com",
    "novelsknight.com",
    "pandamtl.com",
    "universalnovel.com",
];

impl Adapter for NoblemtlAdapter {
    fn id(&self) -> &'static str {
        "noblemtl"
    }
    fn label(&self) -> &'static str {
        "Noblemtl theme"
    }
    fn domains(&self) -> &'static [&'static str] {
        NOBLEMTL_DOMAINS
    }
    fn detect(&self, doc: &Document) -> bool {
        !doc.select_all("div.eplister a").is_empty()
            && (doc.select_first(".thumbook").is_some()
                || doc.select_first(".sertothumb").is_some())
    }
    fn chapters(
        &self,
        _doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let mut page_urls: Vec<String> = vec![url.to_string()];
        let mut seen: HashSet<String> = HashSet::new();
        let mut chapters: Vec<Chapter> = Vec::new();

        while let Some(page_url) = page_urls.pop() {
            if !seen.insert(page_url.clone()) || seen.len() > 200 {
                continue;
            }
            let fetched = match ctx.http.fetch_html(&page_url, Some(url.as_str())) {
                Ok(fetched) => fetched,
                Err(err) => {
                    (ctx.log)(&format!("  {page_url} failed: {err}"));
                    continue;
                }
            };
            let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
            chapters.extend(noblemtl_page_chapters(&page_doc));
            // The list may be paginated with plain page links.
            for link in page_doc.select_all("a[href]") {
                let Some(href) = dom::attr(&link, "href") else {
                    continue;
                };
                if !href.to_ascii_lowercase().contains("/page/") {
                    continue;
                }
                let Some(target) = util::resolve_url(&fetched.final_url, &href) else {
                    continue;
                };
                if util::host_of(&target) == util::host_of(url) {
                    page_urls.push(target.to_string());
                }
            }
        }
        // The list is printed newest-first; reading order is the reverse.
        chapters.reverse();
        (ctx.log)(&format!("  Noblemtl: {} chapter(s)", chapters.len()));
        if chapters.is_empty() {
            (ctx.log)("  Noblemtl: theme not recognised, using the generic list");
            if let Ok(fetched) = ctx.http.fetch_html(url.as_str(), None) {
                let start = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                chapters = generic_chapters_from_page(&start);
            }
        }
        Ok(dedupe_chapters(chapters))
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first(".entry-content")
            .or_else(|| doc.select_first("#content"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("h1.entry-title")
            .or_else(|| doc.select_first("h2"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn preprocess(&self, doc: &Document) {
        dom::remove_by(&doc.root(), |node| {
            if dom::has_tag(node, "p") {
                let style = dom::attr(node, "style").unwrap_or_default();
                return style.replace(' ', "").contains("opacity:0");
            }
            false
        });
    }
    fn book_meta(&self, doc: &Document, url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("h1.entry-title")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if meta.publisher.trim().is_empty() {
            meta.publisher = util::host_of(url);
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first(".thumbook img")
            .or_else(|| doc.select_first(".sertothumb img"))
            .and_then(|node| dom::attr(&node, "src").or_else(|| dom::attr(&node, "data-src")))
    }
}

fn noblemtl_page_chapters(doc: &Document) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = Vec::new();
    for link in doc.select_all("div.eplister a") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(url) = resolve(doc, &href) else {
            continue;
        };
        let number = doc
            .select_first_in(&link, ".chapter_num")
            .or_else(|| doc.select_first_in(&link, ".epl-num"))
            .map(|node| text_of(&node))
            .unwrap_or_default();
        let name = doc
            .select_first_in(&link, ".epl-title")
            .map(|node| text_of(&node))
            .unwrap_or_else(|| text_of(&link));
        let title = match (number.trim().is_empty(), name.trim().is_empty()) {
            (false, false) => format!("{} {}", number.trim(), name.trim()),
            (false, true) => number.trim().to_string(),
            (_, _) => name,
        };
        if title.is_empty() {
            continue;
        }
        out.push(Chapter {
            url,
            title,
            new_arc: None,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// LightNovelWorld / LightNovelPub family
// ---------------------------------------------------------------------------

pub struct LightNovelWorldAdapter;

const LNW_DOMAINS: &[&str] = &[
    "lightnovelworld.com",
    "lightnovelworld.co",
    "lightnovelworld.org",
    "lightnovelcave.com",
    "lightnovelpub.com",
    "lightnovelpub.fan",
    "lightnovelasia.com",
    "lightnovelbastion.com",
    "lightnovelbox.com",
    "lightnovelfr.com",
    "lightnovelread.com",
    "lightnovelreader.org",
    "lightnovels.live",
    "lightnovels.me",
    "lightnovelstranslations.com",
    "lnreader.org",
    "novelpub.com",
    "webnovelpub.com",
    "webnovelpub.pro",
    "pandanovel.co",
    "pandapama.com",
    "novelbob.org",
    "novelfire.docsachhay.net",
    "freelightnovel.net",
    "m.freelightnovel.net",
    "readlightnovel.cc",
    "readlightnovel.me",
    "readlightnovel.meme",
    "readlightnovel.org",
    "readlightnovel.today",
    "readlitenovel.com",
    "whitemoonlightnovels.com",
    "findnovel.net",
    "novelpeak.org",
];

impl Adapter for LightNovelWorldAdapter {
    fn id(&self) -> &'static str {
        "lightnovelworld"
    }
    fn label(&self) -> &'static str {
        "LightNovelWorld / LightNovelPub"
    }
    fn domains(&self) -> &'static [&'static str] {
        LNW_DOMAINS
    }
    fn detect(&self, doc: &Document) -> bool {
        doc.select_first("div.novel-info").is_some()
            && !doc.select_all("ul.chapter-list a").is_empty()
    }
    fn min_delay_ms(&self) -> u64 {
        1000
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let toc_url = novel_root_chapters_url(url);
        let owned_toc: Document;
        let toc_doc: &Document =
            if url.as_str().trim_end_matches('/') == toc_url.trim_end_matches('/') {
                doc
            } else {
                match ctx.http.fetch_html(&toc_url, Some(url.as_str())) {
                    Ok(fetched) => {
                        owned_toc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                        &owned_toc
                    }
                    Err(_) => doc,
                }
            };
        let mut chapters: Vec<Chapter> = lnw_chapters(toc_doc);

        // Pagination.
        let mut max_page = 0i64;
        let mut page_template: Option<url::Url> = None;
        for link in toc_doc.select_all("ul.pagination li a") {
            if let Some(href) = dom::attr(&link, "href") {
                let Some(absolute) = resolve(toc_doc, &href) else {
                    continue;
                };
                if let Ok(candidate) = url::Url::parse(&absolute) {
                    if let Some((_, value)) = candidate.query_pairs().find(|(k, _)| k == "page") {
                        if let Ok(page) = value.parse::<i64>() {
                            if page > max_page {
                                max_page = page;
                                page_template = Some(candidate);
                            }
                        }
                    }
                }
            }
        }
        if max_page > 1 {
            if let Some(mut template) = page_template {
                for page in 2..=max_page.min(100) {
                    {
                        let mut query = template.query_pairs_mut();
                        query.clear();
                        query.append_pair("page", &page.to_string());
                    }
                    if let Ok(fetched) = ctx
                        .http
                        .fetch_html(template.as_str(), Some(toc_url.as_str()))
                    {
                        let page_doc =
                            Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                        chapters.extend(self.page_chapters(&page_doc));
                    }
                }
            }
        }
        if max_page <= 1 {
            if let Ok(toc_parsed) = url::Url::parse(&toc_url) {
                paginate_toc(self, toc_doc, &toc_parsed, ctx, &mut chapters);
            }
        }
        let mut chapters = dedupe_chapters(chapters);
        sort_chapters(&mut chapters);
        Ok(chapters)
    }
    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        lnw_chapters(doc)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div.chapter-content")
            .or_else(|| doc.select_first("div#content"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("span.chapter-title")
            .or_else(|| doc.select_first(".chapter-title"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("div.novel-info h1")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if let Some(author) = doc
            .select_first("span[itemprop='author']")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("meta[property='og:image']")
            .and_then(|node| dom::attr(&node, "content"))
            .or_else(|| {
                doc.select_first("div.header-body img")
                    .and_then(|node| dom::attr(&node, "src"))
            })
    }
}

fn lnw_chapters(doc: &Document) -> Vec<Chapter> {
    doc.select_all("ul.chapter-list a")
        .into_iter()
        .filter_map(|link| {
            let href = dom::attr(&link, "href")?;
            let url = resolve(doc, &href)?;
            let title = doc
                .select_first_in(&link, ".chapter-title")
                .map(|node| text_of(&node))
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| text_of(&link));
            let number = doc
                .select_first_in(&link, ".chapter-no")
                .map(|node| text_of(&node));
            let title = match number {
                Some(number)
                    if !number.is_empty() && !title.to_ascii_lowercase().contains("chapter") =>
                {
                    format!("{number}: {title}")
                }
                _ => title,
            };
            Some(Chapter {
                url,
                title,
                new_arc: None,
            })
        })
        .collect()
}

fn novel_root_chapters_url(url: &url::Url) -> String {
    let path = url.path();
    let root = if let Some(index) = path.find("/novel/") {
        let after = &path[index + "/novel/".len()..];
        let slug = after.split('/').next().unwrap_or("");
        format!("/novel/{slug}")
    } else if let Some(index) = path.find("/book/") {
        let after = &path[index + "/book/".len()..];
        let slug = after.split('/').next().unwrap_or("");
        format!("/book/{slug}")
    } else {
        path.trim_end_matches("/chapters")
            .trim_end_matches('/')
            .to_string()
    };
    format!(
        "{}://{}{}/chapters",
        url.scheme(),
        url.host_str().unwrap_or(""),
        root
    )
}

// ---------------------------------------------------------------------------
// Royal Road
// ---------------------------------------------------------------------------

pub struct RoyalRoadAdapter;

impl Adapter for RoyalRoadAdapter {
    fn id(&self) -> &'static str {
        "royalroad"
    }
    fn label(&self) -> &'static str {
        "Royal Road"
    }
    fn domains(&self) -> &'static [&'static str] {
        &["royalroad.com", "royalroadl.com"]
    }
    fn min_delay_ms(&self) -> u64 {
        800
    }
    fn chapters(
        &self,
        _doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let fiction_url = royalroad_fiction_url(url);
        let fetched = match ctx.http.fetch_html(&fiction_url, Some(url.as_str())) {
            Ok(fetched) => fetched,
            Err(err) => {
                // Fall back to whatever chapter links this page already has.
                (ctx.log)(&format!("  Royal Road fiction page failed: {err}"));
                return Ok(Vec::new());
            }
        };
        let toc_url = fetched.final_url.clone();
        let toc_doc = Document::parse(&fetched.body, Some(toc_url.clone()));

        let mut chapters: Vec<Chapter> =
            royalroad_chapters_from_json(&fetched.body, &toc_url).unwrap_or_default();
        if chapters.is_empty() {
            chapters = links_to_chapters(&toc_doc, "table#chapters a");
        }
        if chapters.is_empty() {
            chapters = links_to_chapters(&toc_doc, "a[href*='/chapter/']");
        }
        let chapters = dedupe_chapters(chapters);
        Ok(chapters)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        if let Some(inner) = doc.select_first("div.chapter-inner") {
            return dom::parent(&inner).or(Some(inner));
        }
        doc.select_first("div.portlet-body")
            .or_else(|| doc.select_first(".page-content-wrapper"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("div.chapter-inner h1")
            .or_else(|| doc.select_first("h1"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty() && text.len() < 200)
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(author) = doc
            .select_first("div.fic-header a[href^='/profile/']")
            .map(|node| text_of(&node))
            .or_else(|| {
                doc.select_first("meta[property='books:author']")
                    .and_then(|node| dom::attr(&node, "content"))
            })
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
        if let Some(description) = doc
            .select_first("meta[property='og:description']")
            .and_then(|node| dom::attr(&node, "content"))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
        let mut tags: Vec<String> = doc
            .select_all("a.fiction-tag, a[href*='tagsAdd=']")
            .iter()
            .map(text_of)
            .filter(|text| !text.is_empty())
            .collect();
        tags = util::unique_preserving_order(tags);
        if !tags.is_empty() {
            meta.subjects = tags;
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("meta[property='og:image']")
            .and_then(|node| dom::attr(&node, "content"))
            .or_else(|| {
                doc.select_first("img.thumbnail, img[data-type='cover']")
                    .and_then(|node| dom::attr(&node, "src"))
            })
    }
}

fn royalroad_fiction_url(url: &url::Url) -> String {
    let path = url.path();
    let mut segments = path.split('/');
    let _ = segments.next();
    let first = segments.next().unwrap_or("");
    let id = segments.next().unwrap_or("");
    if first.eq_ignore_ascii_case("fiction") && !id.is_empty() {
        format!(
            "{}://{}/fiction/{}",
            url.scheme(),
            url.host_str().unwrap_or(""),
            id
        )
    } else {
        url.to_string()
    }
}

fn royalroad_chapters_from_json(html: &str, base: &url::Url) -> Option<Vec<Chapter>> {
    let marker = html.find("window.chapters")?;
    let start = html[marker..].find('[')? + marker;
    let bytes = html.as_bytes();
    let mut depth = 0i64;
    let mut in_string = false;
    let mut escaped = false;
    let mut end = None;
    for (index, byte) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match *byte {
            b'"' => in_string = true,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(index + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let slice = &html[start..end];
    let value: serde_json::Value = serde_json::from_str(slice).ok()?;
    let array = value.as_array()?;
    let mut out = Vec::new();
    for item in array {
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let url = if let Some(raw) = item.get("url").and_then(|v| v.as_str()) {
            util::resolve_url(base, raw)
        } else if let Some(id) = item.get("id").and_then(|v| v.as_i64()) {
            let slug = item.get("slug").and_then(|v| v.as_str()).unwrap_or("");
            let raw = format!(
                "/fiction/{}/{}/chapter/{id}/{}",
                fiction_id(base),
                fiction_slug(base),
                slug
            );
            url::Url::parse(&format!(
                "{}://{}{raw}",
                base.scheme(),
                base.host_str().unwrap_or("")
            ))
            .ok()
        } else {
            None
        };
        if let Some(url) = url {
            out.push(Chapter {
                url: url.to_string(),
                title,
                new_arc: None,
            });
        }
    }
    Some(out)
}

fn fiction_id(base: &url::Url) -> String {
    base.path().split('/').nth(2).unwrap_or("").to_string()
}

fn fiction_slug(base: &url::Url) -> String {
    base.path().split('/').nth(3).unwrap_or("").to_string()
}

// ---------------------------------------------------------------------------
// Scribble Hub
// ---------------------------------------------------------------------------

pub struct ScribbleHubAdapter;

impl Adapter for ScribbleHubAdapter {
    fn id(&self) -> &'static str {
        "scribblehub"
    }
    fn label(&self) -> &'static str {
        "Scribble Hub"
    }
    fn domains(&self) -> &'static [&'static str] {
        &["scribblehub.com"]
    }
    fn detect(&self, doc: &Document) -> bool {
        !doc.select_all("a.toc_a").is_empty()
    }
    fn min_delay_ms(&self) -> u64 {
        5000
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let total = doc
            .select_first("span.cnt_toc")
            .and_then(|node| text_of(&node).parse::<usize>().ok())
            .unwrap_or(0);
        let mut chapters = links_to_chapters(doc, "a.toc_a");
        let mut page = 1usize;
        while chapters.len() < total && page < 200 {
            page += 1;
            let mut page_url = url.clone();
            page_url.set_query(Some(&format!("toc={page}")));
            let referer = url.to_string();
            match ctx.http.fetch_html(page_url.as_str(), Some(&referer)) {
                Ok(fetched) => {
                    let page_doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                    let partial = links_to_chapters(&page_doc, "a.toc_a");
                    if partial.is_empty() {
                        break;
                    }
                    chapters.extend(partial);
                }
                Err(err) => {
                    (ctx.log)(&format!("  Scribble Hub ToC page {page} failed: {err}"));
                    break;
                }
            }
        }
        let mut chapters = dedupe_chapters(chapters);
        sort_chapters(&mut chapters);
        Ok(chapters)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div#chp_raw")
            .or_else(|| doc.select_first("div.fic_row"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("div.chapter-title")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("div.fic_title")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if let Some(author) = doc
            .select_first("span.auth_name_fic")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
        if let Some(description) = doc
            .select_first(".wi_fic_desc")
            .map(|node| util::collapse_whitespace(&dom::text_content(&node)))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
        let tags: Vec<String> = doc
            .select_all("[property='genre'], .stag")
            .iter()
            .map(text_of)
            .filter(|text| !text.is_empty())
            .collect();
        if !tags.is_empty() {
            meta.subjects = util::unique_preserving_order(tags);
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("div.fic_image img")
            .and_then(|node| dom::attr(&node, "src"))
    }
}

// ---------------------------------------------------------------------------
// Archive of Our Own
// ---------------------------------------------------------------------------

pub struct Ao3Adapter;

impl Adapter for Ao3Adapter {
    fn id(&self) -> &'static str {
        "ao3"
    }
    fn label(&self) -> &'static str {
        "Archive of Our Own"
    }
    fn domains(&self) -> &'static [&'static str] {
        &["archiveofourown.org", "archiveofourown.gay"]
    }
    fn min_delay_ms(&self) -> u64 {
        800
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        if url.path().starts_with("/series/") {
            return ao3_series_chapters(doc, url, ctx);
        }
        let Some(work_id) = ao3_work_id(url) else {
            return Ok(Vec::new());
        };
        match ao3_fetch_navigate(ctx, url, &work_id) {
            Ok(chapters) if !chapters.is_empty() => Ok(chapters),
            _ => {
                if doc.select_first("li.chapter").is_some() {
                    Ok(vec![Chapter {
                        url: ao3_chapter_url(url.as_str()),
                        title: ao3_chapter_title(doc).unwrap_or_else(|| "Chapter 1".to_string()),
                        new_arc: None,
                    }])
                } else {
                    Ok(Vec::new())
                }
            }
        }
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div#chapters")
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("h3.title")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
            .or_else(|| ao3_chapter_title(doc))
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("h2.title")
            .or_else(|| doc.select_first("h2.heading"))
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if let Some(author) = doc
            .select_first("a[rel='author']")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
        if let Some(language) = doc
            .select_first("meta[name='language']")
            .and_then(|node| dom::attr(&node, "content"))
            .filter(|text| !text.is_empty())
        {
            meta.language = language;
        }
        if let Some(description) = doc
            .select_first("div.summary blockquote")
            .map(|node| util::collapse_whitespace(&dom::text_content(&node)))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
        let tags: Vec<String> = doc
            .select_all(".meta .tags a, dl.meta a.tag")
            .iter()
            .map(text_of)
            .filter(|text| !text.is_empty())
            .collect();
        if !tags.is_empty() {
            meta.subjects = util::unique_preserving_order(tags);
        }
    }
}

fn ao3_work_id(url: &url::Url) -> Option<String> {
    let path = url.path();
    let index = path.find("/works/")?;
    let after = &path[index + "/works/".len()..];
    let id: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    if id.is_empty() { None } else { Some(id) }
}

fn ao3_fetch_navigate(
    ctx: &mut SiteContext,
    url: &url::Url,
    work_id: &str,
) -> Result<Vec<Chapter>> {
    let navigate = format!(
        "{}://{}/works/{}/navigate?view_adult=true",
        url.scheme(),
        url.host_str().unwrap_or(""),
        work_id
    );
    let fetched = ctx.http.fetch_html(&navigate, Some(url.as_str()))?;
    let doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
    let mut chapters = Vec::new();
    for link in doc.select_all("ol.chapter a") {
        let Some(href) = dom::attr(&link, "href") else {
            continue;
        };
        let Some(target) = resolve(&doc, &href) else {
            continue;
        };
        let target = ao3_chapter_url(&target);
        let title = text_of(&link);
        if title.is_empty() {
            continue;
        }
        chapters.push(Chapter {
            url: target,
            title,
            new_arc: None,
        });
    }
    Ok(chapters)
}

fn ao3_chapter_url(raw: &str) -> String {
    match url::Url::parse(raw) {
        Ok(mut url) => {
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(key, _)| key != "view_adult" && key != "view_full_work")
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect();
            {
                let mut query = url.query_pairs_mut();
                query.clear();
                query.extend_pairs(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
                query.append_pair("view_adult", "true");
                query.append_pair("view_full_work", "false");
            }
            url.to_string()
        }
        Err(_) => raw.to_string(),
    }
}

fn ao3_chapter_title(doc: &Document) -> Option<String> {
    doc.select_first("h2.heading")
        .map(|node| text_of(&node))
        .filter(|text| !text.is_empty())
}

fn ao3_series_chapters(
    doc: &Document,
    url: &url::Url,
    ctx: &mut SiteContext,
) -> Result<Vec<Chapter>> {
    let mut chapters = Vec::new();
    for work in doc.select_all("ul.series.work > li") {
        if chapters.len() > 2000 {
            break;
        }
        let work_link = doc
            .select_first_in(&work, "dd.chapters a")
            .and_then(|node| dom::attr(&node, "href"))
            .or_else(|| {
                doc.select_first_in(&work, "h4.heading a")
                    .and_then(|node| dom::attr(&node, "href"))
            });
        let Some(work_link) = work_link else {
            continue;
        };
        let Some(work_url) = resolve(doc, &work_link) else {
            continue;
        };
        let Ok(work_url) = url::Url::parse(&work_url) else {
            continue;
        };
        if let Some(work_id) = ao3_work_id(&work_url) {
            if let Ok(mut partial) = ao3_fetch_navigate(ctx, &work_url, &work_id) {
                chapters.append(&mut partial);
            }
        }
    }
    let _ = url;
    Ok(dedupe_chapters(chapters))
}

// ---------------------------------------------------------------------------
// FanFiction.net / FictionPress
// ---------------------------------------------------------------------------

pub struct FanFictionAdapter;

impl Adapter for FanFictionAdapter {
    fn id(&self) -> &'static str {
        "fanfiction"
    }
    fn label(&self) -> &'static str {
        "FanFiction.net / FictionPress"
    }
    fn domains(&self) -> &'static [&'static str] {
        &["fanfiction.net", "fictionpress.com"]
    }
    fn min_delay_ms(&self) -> u64 {
        3000
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        _ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let options: Vec<Chapter> = doc
            .select_all("select#chap_select option")
            .into_iter()
            .filter_map(|option| {
                let value = dom::attr(&option, "value")?;
                let title = text_of(&option);
                let select = dom::parent(&option)?;
                let onchange = dom::attr(&select, "onchange")?;
                let parts: Vec<&str> = onchange.split('\'').collect();
                let (prefix, suffix) = match (parts.get(1), parts.get(3)) {
                    (Some(prefix), Some(suffix)) => (*prefix, *suffix),
                    _ => return None,
                };
                let raw = format!(
                    "{}://{}{}{}{}",
                    url.scheme(),
                    url.host_str().unwrap_or(""),
                    prefix,
                    value,
                    suffix
                );
                Some(Chapter {
                    url: raw,
                    title,
                    new_arc: None,
                })
            })
            .collect();
        if options.is_empty() {
            let title = doc
                .select_first("#profile_top b")
                .map(|node| text_of(&node))
                .or_else(|| extract::extract_page_heading(doc))
                .unwrap_or_else(|| "Chapter 1".to_string());
            return Ok(vec![Chapter {
                url: url.to_string(),
                title,
                new_arc: None,
            }]);
        }
        Ok(options)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div.storytext")
            .or_else(|| doc.select_first("#storytext"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        doc.select_first("#profile_top b")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first("#profile_top b")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
        if let Some(author) = doc
            .select_first("#profile_top a")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.author = author;
        }
        if let Some(description) = doc
            .select_first("#profile_top div.xcontrast_txt")
            .map(|node| util::collapse_whitespace(&dom::text_content(&node)))
            .filter(|text| !text.is_empty())
        {
            meta.description = description;
        }
    }
    fn cover(&self, doc: &Document) -> Option<String> {
        doc.select_first("div#img_large img")
            .and_then(|node| dom::attr(&node, "data-original"))
            .map(|value| format!("https://www.fanfiction.net{value}"))
    }
}

// ---------------------------------------------------------------------------
// WTR-Lab (wtr-lab.com): Next.js front end, chapters and text behind a JSON API
// ---------------------------------------------------------------------------

pub struct WtrLabAdapter;

struct WtrPageInfo {
    language: String,
    series_id: String,
    slug: String,
}

/// Ask the account endpoint whether the supplied cookies are signed in and,
/// if so, how many tickets are available.  WTR-Lab answers 401 anonymously, so
/// this is a reliable pre-flight check before a paid unlock.
fn wtr_account_summary(http: &mut HttpClient, referer: &str) -> String {
    if http.cookie_names().is_empty() {
        return "no cookies supplied; only the free preview can be read".to_string();
    }
    match http.fetch_json("https://wtr-lab.com/api/v2/user/balance", Some(referer)) {
        Ok(value) => {
            if value.get("success").and_then(|flag| flag.as_bool()) == Some(false) {
                return "cookies were sent, but the account is not signed in".to_string();
            }
            let gold = value.get("gold").and_then(wtr_i64).unwrap_or(0);
            let silver = value.get("silver").and_then(wtr_i64).unwrap_or(0);
            format!(
                "signed in; ticket balance: {gold} gold + {silver} silver = {} total",
                gold + silver
            )
        }
        Err(err) => {
            let text = format!("{err:#}");
            if text.contains("HTTP 401") || text.contains("HTTP 403") {
                "cookies were sent, but the account is not signed in (HTTP 401)".to_string()
            } else {
                format!("could not check the account ({text})")
            }
        }
    }
}

/// Read the site's batch-unlock prices without spending anything, so the log
/// can show the user what an unlocked download would cost.
fn wtr_unlock_costs(http: &mut HttpClient, referer: &str, raw_id: &str) -> Option<String> {
    let url = format!("https://wtr-lab.com/api/v2/chapter/unlock/batch-info?raw_id={raw_id}");
    let info = http.fetch_json(&url, Some(referer)).ok()?;
    let options = info.get("options").and_then(|value| value.as_array())?;
    let find = |key: &str| {
        options
            .iter()
            .find(|option| option.get("key").and_then(|value| value.as_str()) == Some(key))
    };
    let next = find("next_10");
    let all = find("all");
    let mut parts = Vec::new();
    if let Some(option) = next {
        let cost = option.get("cost").and_then(wtr_i64).unwrap_or(0);
        parts.push(format!("next 10 = {cost} tickets"));
    }
    if let Some(option) = all {
        let cost = option.get("cost").and_then(wtr_i64).unwrap_or(0);
        let count = option.get("count").and_then(wtr_i64).unwrap_or(0);
        parts.push(format!("all remaining ({count}) = {cost} tickets"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("; "))
    }
}

/// Pick the smallest site-provided batch that covers the requested number of
/// chapters.  `all` selects the explicit all-remaining option.
fn wtr_unlock_option(options: &[serde_json::Value], requested: &str) -> Result<serde_json::Value> {
    let requested = requested.trim();
    if requested.eq_ignore_ascii_case("all") {
        return options
            .iter()
            .find(|option| option.get("key").and_then(|key| key.as_str()) == Some("all"))
            .cloned()
            .ok_or_else(|| anyhow!("WTR-Lab did not offer an all-remaining unlock option"));
    }
    let count: i64 = requested.parse().map_err(|_| {
        anyhow!("--unlock expects `all` or a chapter count such as 10, 25, 50 or 100")
    })?;
    if count <= 0 {
        return Err(anyhow!(
            "--unlock must be `all` or a positive chapter count"
        ));
    }
    let mut fixed: Vec<(i64, serde_json::Value)> = options
        .iter()
        .filter(|option| option.get("key").and_then(|key| key.as_str()) != Some("all"))
        .filter_map(|option| {
            option
                .get("count")
                .and_then(wtr_i64)
                .map(|option_count| (option_count, option.clone()))
        })
        .collect();
    fixed.sort_by_key(|(option_count, _)| *option_count);
    fixed
        .into_iter()
        .find(|(option_count, _)| *option_count >= count)
        .map(|(_, option)| option)
        .ok_or_else(|| {
            anyhow!(
                "WTR-Lab has no batch of at least {count} chapters; use `--unlock all` to unlock every remaining chapter"
            )
        })
}

impl Adapter for WtrLabAdapter {
    fn id(&self) -> &'static str {
        "wtrlab"
    }
    fn label(&self) -> &'static str {
        "WTR-Lab"
    }
    fn domains(&self) -> &'static [&'static str] {
        &["wtr-lab.com"]
    }
    fn min_delay_ms(&self) -> u64 {
        1200
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        let info = wtr_page_info(doc, url)?;
        let api = format!("https://wtr-lab.com/api/chapters/{}", info.series_id);
        let json = match ctx.http.fetch_json(&api, Some(url.as_str())) {
            Ok(json) => json,
            // A challenged IP can be blocked even on the listing endpoint.
            // Navigating the browser to the JSON URL renders the same payload,
            // because the browser session already carries the clearance cookie.
            Err(err) if ctx.http.browser_fallback() => {
                (ctx.log)(&format!(
                    "  WTR-Lab: the chapters API was blocked ({err}); reading it through the browser"
                ));
                let json = wtr_api_json_via_browser(ctx.http, &api)?;
                ctx.http.set_browser_mode();
                json
            }
            Err(err) => return Err(err),
        };
        let list = json
            .get("chapters")
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        if list.is_empty() {
            (ctx.log)("  WTR-Lab: the chapters API returned an empty list");
            return Ok(Vec::new());
        }
        let locked_count = list
            .iter()
            .filter(|entry| entry.get("locked").and_then(|flag| flag.as_bool()) == Some(true))
            .count();

        // The API may return newest-first (and may contain duplicate orders
        // from old mirrors).  The site's table of contents is ordered by
        // `order`, so sort explicitly instead of trusting payload order.
        let mut entries: Vec<(i64, serde_json::Value)> = list
            .into_iter()
            .filter_map(|entry| {
                entry
                    .get("order")
                    .and_then(wtr_i64)
                    .map(|order| (order, entry))
            })
            .collect();
        entries.sort_by_key(|(order, _)| *order);

        let mut chapters: Vec<Chapter> = Vec::new();
        let mut seen_orders = HashSet::new();
        for (order, entry) in entries {
            if !seen_orders.insert(order) {
                continue;
            }
            let raw_title = entry
                .get("title")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let mut chapter_url = format!(
                "https://wtr-lab.com/{}/novel/{}/{}/chapter-{}",
                info.language, info.series_id, info.slug, order
            );
            // The reader API is happier with the stable chapter id than with
            // a title/order guess.  Carry it in the URL so the downloader can
            // use it without keeping a second map.
            if let Some(id) = entry.get("id").and_then(wtr_i64) {
                chapter_url.push_str(&format!("?wtr_chapter_id={id}"));
            }
            // Remember that this chapter is paid/locked so the downloader can
            // skip it without spending one HTTP request per locked chapter
            // (which also looks like abusive reading to the site).
            if entry.get("locked").and_then(|flag| flag.as_bool()) == Some(true) {
                let separator = if chapter_url.contains('?') { '&' } else { '?' };
                chapter_url.push_str(&format!("{separator}wtr_locked=1"));
            }
            chapters.push(Chapter {
                url: chapter_url,
                title: wtr_chapter_title(order, raw_title),
                new_arc: None,
            });
        }

        if let Some(expected) =
            wtr_serie_root(doc).and_then(|root| root.get("raw_chapter_count").and_then(wtr_i64))
        {
            if expected as usize != chapters.len() {
                (ctx.log)(&format!(
                    "  WTR-Lab: the API listed {} chapter(s), the story reports {expected}",
                    chapters.len()
                ));
            }
        }
        (ctx.log)(&format!(
            "  WTR-Lab: {} chapter(s) from the API",
            chapters.len()
        ));
        if locked_count > 0 {
            (ctx.log)(&format!(
                "  WTR-Lab: {locked_count} of {} chapter(s) are locked behind the site's ticket system; use --unlock all (or the GUI unlock option) to unlock them (cost and balance are printed before spending)",
                chapters.len()
            ));
            if let Some(costs) = wtr_unlock_costs(ctx.http, url.as_str(), &info.series_id) {
                (ctx.log)(&format!("  WTR-Lab unlock prices: {costs}"));
            }
        }
        (ctx.log)(&format!(
            "  WTR-Lab account: {}",
            wtr_account_summary(ctx.http, url.as_str())
        ));
        if ctx.http.browser_fallback() {
            (ctx.log)(
                "  WTR-Lab: if the site blocks its reader API, chapters are rendered silently in the app's embedded WebView2 window (the security check is solved automatically)",
            );
        }
        Ok(dedupe_chapters(chapters))
    }

    fn chapter_body(&self, url: &url::Url, http: &mut HttpClient) -> Result<Option<String>> {
        let info = wtr_page_info_from_url(url)?;
        if url
            .query_pairs()
            .any(|(key, value)| key == "wtr_locked" && value == "1")
        {
            return Err(anyhow::Error::new(ChapterSkip(
                "locked behind the site's ticket system".to_string(),
            )));
        }
        let chapter_no = wtr_chapter_number(url)
            .ok_or_else(|| anyhow!("the WTR-Lab chapter URL has no chapter number: {url}"))?;
        // Once the browser had to be used for one chapter it is used for the
        // rest of the run: the API keeps answering the same Turnstile request.
        if http.browser_mode() {
            return match wtr_browser_or_error(
                http,
                &info,
                chapter_no,
                "rendering the WTR-Lab chapter in the browser",
            )? {
                Some(html) => Ok(Some(html)),
                // `browser_mode` is only set after a successful render, so a
                // `None` here means the fallback failed and was switched off.
                None => Err(anyhow!(
                    "WTR-Lab: the browser fallback was switched off earlier in this run after it failed ({}). Fix that cause, then start the download again; already-downloaded chapters come from the cache.",
                    http.browser_failure()
                        .unwrap_or("the cause is in the run log and in the .failed.txt report")
                )),
            };
        }
        let chapter_id = wtr_chapter_id_from_url(url);
        let raw_id = info
            .series_id
            .parse::<i64>()
            .map(serde_json::Value::from)
            .unwrap_or_else(|_| serde_json::Value::String(info.series_id.clone()));
        let mut payload = serde_json::json!({
            "translate": "ai",
            "language": info.language.clone(),
            "raw_id": raw_id,
            "chapter_no": chapter_no,
            "retry": false,
            "force_retry": false,
        });
        // The current reader sends chapter_id as well; it avoids ambiguity when
        // a translated title carries an old chapter number.
        if let Some(chapter_id) = chapter_id {
            payload["chapter_id"] = serde_json::Value::from(chapter_id);
        }
        let request = payload.to_string();

        // Newly added chapters are translated on demand: the text may need a
        // few seconds (and a few retries) before it is ready.
        let mut last_error: Option<anyhow::Error> = None;
        for attempt in 0..6 {
            let response = match http.post_json(
                "https://wtr-lab.com/api/reader/get",
                &request,
                Some(url.as_str()),
            ) {
                Ok(response) => response,
                Err(err) => {
                    let text = format!("{err:#}");
                    if text.contains("HTTP 401") || text.contains("HTTP 403") {
                        if let Some(html) = wtr_browser_or_error(
                            http,
                            &info,
                            chapter_no,
                            "the reader request was refused and the browser fallback also failed",
                        )? {
                            return Ok(Some(html));
                        }
                        return Err(anyhow!(
                            "WTR-Lab: the reader request was refused ({text}). Sign in at wtr-lab.com, export the wtr-lab.com cookies (the Better Auth session cookie is usually named `better-auth.session_token` or `__Secure-better-auth.session_token`), then pass the export with --cookies/--cookies-text (or the cookies field in the app) together with the same browser User-Agent"
                        ));
                    }
                    return Err(err);
                }
            };
            if response
                .get("requireTurnstile")
                .and_then(|value| value.as_bool())
                == Some(true)
            {
                let detail = response
                    .get("message")
                    .and_then(|value| value.as_str())
                    .unwrap_or("the site asks for the Cloudflare Turnstile challenge");
                // A one-shot token can clear the challenge; the server then
                // remembers the verified session, so only the first chapter
                // needs it.
                if let Some(token) = http.take_turnstile_token() {
                    let verify = serde_json::json!({ "turnstileToken": token }).to_string();
                    match http.post_json(
                        "https://wtr-lab.com/api/turnstile/verify",
                        &verify,
                        Some(url.as_str()),
                    ) {
                        Ok(verified)
                            if verified.get("success").and_then(|value| value.as_bool())
                                == Some(true) =>
                        {
                            // The verify call marks the session; retry the
                            // reader request without the single-use token.
                            continue;
                        }
                        Ok(verified) => {
                            let message = verified
                                .get("error")
                                .or_else(|| verified.get("message"))
                                .and_then(|value| value.as_str())
                                .unwrap_or("the token was rejected");
                            if let Some(html) = wtr_browser_or_error(
                                http,
                                &info,
                                chapter_no,
                                "the Turnstile token was rejected and the browser fallback also failed",
                            )? {
                                return Ok(Some(html));
                            }
                            return Err(anyhow!(
                                "WTR-Lab: the Turnstile token was rejected ({message}). Solve the challenge in your browser and copy a fresh `turnstileToken` from the POST /api/reader/get request"
                            ));
                        }
                        Err(err) => {
                            if let Some(html) = wtr_browser_or_error(
                                http,
                                &info,
                                chapter_no,
                                "verifying the Turnstile token failed and the browser fallback also failed",
                            )? {
                                return Ok(Some(html));
                            }
                            return Err(err.context("verifying the WTR-Lab Turnstile token"));
                        }
                    }
                }
                // A real browser executes the Turnstile script itself, which is
                // the only way past an interactive challenge.
                if let Some(html) = wtr_browser_or_error(
                    http,
                    &info,
                    chapter_no,
                    "the site asked for a Cloudflare Turnstile challenge and the browser fallback also failed",
                )? {
                    return Ok(Some(html));
                }
                let return_to: String =
                    url::form_urlencoded::byte_serialize(url.as_str().as_bytes()).collect();
                let challenge = format!(
                    "https://wtr-lab.com/{}/profile/challenge?return_url={return_to}",
                    info.language
                );
                return Err(anyhow::Error::new(ChapterAbort(format!(
                    "WTR-Lab: {detail}. This IP was flagged for unusual reading activity. Open {challenge} in the browser you exported the cookies from, sign in, and complete the Cloudflare challenge, then retry the download with the same cookies/User-Agent (the check is remembered for the session). If it still fails, re-export the cookies after solving. Advanced: intercept an unused `turnstileToken` before the browser submits it (pause the POST /api/reader/get or /api/turnstile/verify request in DevTools) and pass it with --turnstile-token (tokens are single-use)"
                ))));
            }
            if response.get("success").and_then(|value| value.as_bool()) != Some(true) {
                let message = response
                    .get("error")
                    .and_then(|value| value.as_str())
                    .unwrap_or("the reader API refused the chapter");
                let code_number = response.get("code").and_then(|value| value.as_i64());
                let code_text = response.get("code").and_then(|value| value.as_str());
                if code_number == Some(1401) {
                    if let Some(html) = wtr_browser_or_error(
                        http,
                        &info,
                        chapter_no,
                        "the reader requires a signed-in session and the browser fallback could not read the chapter",
                    )? {
                        return Ok(Some(html));
                    }
                    return Err(anyhow::Error::new(ChapterAbort(format!(
                        "WTR-Lab: {message}. Sign in at wtr-lab.com, export the wtr-lab.com cookies (the Better Auth session cookie is usually named `better-auth.session_token` or `__Secure-better-auth.session_token`), then pass the export with --cookies/--cookies-text (or the cookies field in the app) together with the same browser User-Agent. Use the in-app «فتح نافذة تسجيل الدخول» button to sign in and capture the cookies automatically."
                    ))));
                }
                if code_text == Some("CHAPTER_LOCKED") {
                    let cost = response.get("cost").and_then(wtr_i64).unwrap_or(0);
                    return Err(anyhow!(
                        "WTR-Lab: this chapter is locked (CHAPTER_LOCKED). It needs {cost} ticket(s) to unlock. This is the site's paid unlock system, not a login or Cloudflare problem. Unlock it on wtr-lab.com, or run with --unlock all (or --unlock 10/25/50/100) to let the app use your account's ticket balance. The app prints the cost and balance before spending."
                    ));
                }
                let locked = response
                    .get("chapter")
                    .and_then(|chapter| chapter.get("locked"))
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                if locked {
                    let cost = response.get("cost").and_then(wtr_i64).unwrap_or(0);
                    return Err(anyhow!(
                        "WTR-Lab: this chapter is locked{}; it needs {cost} ticket(s) to unlock. Unlock it on wtr-lab.com or use --unlock all (or the GUI unlock option).",
                        code_text
                            .map(|code| format!(" ({code})"))
                            .unwrap_or_default()
                    ));
                }
                let code_suffix = code_text
                    .map(|code| format!(" (code {code})"))
                    .or_else(|| code_number.map(|code| format!(" (code {code})")))
                    .unwrap_or_default();
                return Err(anyhow!("WTR-Lab: {message}{code_suffix}"));
            }

            // The reader normally points at a separate content document.
            if let Some(content_url) = response.get("content_url").and_then(|value| value.as_str())
            {
                let absolute = wtr_absolute_url(content_url);
                match http.fetch_json(&absolute, Some(url.as_str())) {
                    Ok(content) => {
                        if let Some(data) = wtr_content_data(&content) {
                            match wtr_data_to_html(data) {
                                Ok(html) if !html.trim().is_empty() => return Ok(Some(html)),
                                Ok(_) => {
                                    last_error = Some(anyhow!(
                                        "WTR-Lab: the reader returned an empty chapter"
                                    ));
                                }
                                Err(err) => {
                                    return Err(err.context(format!(
                                        "decoding the WTR-Lab chapter content from {absolute}"
                                    )));
                                }
                            }
                        } else {
                            last_error = Some(anyhow!(
                                "WTR-Lab: the content document from {absolute} had no chapter data"
                            ));
                        }
                    }
                    Err(err) => {
                        let text = format!("{err:#}");
                        if text.contains("HTTP 401") || text.contains("HTTP 403") {
                            return Err(anyhow!(
                                "WTR-Lab: the chapter content was refused ({text}). Sign in at wtr-lab.com and pass your exported wtr-lab.com cookies (--cookies/--cookies-text or the app's cookies field)"
                            ));
                        }
                        last_error = Some(err.context(format!(
                            "downloading the WTR-Lab chapter content from {absolute}"
                        )));
                    }
                }
            } else if let Some(data) = wtr_content_data(&response) {
                // Newer responses can inline the content instead of pointing
                // at a content document.
                match wtr_data_to_html(data) {
                    Ok(html) if !html.trim().is_empty() => return Ok(Some(html)),
                    Ok(_) => {
                        last_error = Some(anyhow!("WTR-Lab: the reader returned an empty chapter"));
                    }
                    Err(err) => {
                        return Err(err.context("decoding the inline WTR-Lab chapter content"));
                    }
                }
            } else {
                last_error = Some(anyhow!(
                    "WTR-Lab: the reader response had no chapter content"
                ));
            }

            if attempt < 5 {
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("WTR-Lab: no chapter text")))
    }

    fn unlock_chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
        count: &str,
    ) -> Result<()> {
        let info = wtr_page_info(doc, url)?;
        let raw_id = info.series_id;
        let info_url =
            format!("https://wtr-lab.com/api/v2/chapter/unlock/batch-info?raw_id={raw_id}");
        let info_json = ctx
            .http
            .fetch_json(&info_url, Some(url.as_str()))
            .context("reading the WTR-Lab unlock options")?;
        if info_json.get("success").and_then(|flag| flag.as_bool()) != Some(true) {
            let message = info_json
                .get("message")
                .or_else(|| info_json.get("error"))
                .and_then(|value| value.as_str())
                .unwrap_or("the site did not return unlock options");
            return Err(anyhow!("WTR-Lab: {message}"));
        }
        let options = info_json
            .get("options")
            .and_then(|value| value.as_array())
            .cloned()
            .unwrap_or_default();
        if options.is_empty() {
            (ctx.log)("  WTR-Lab unlock: no batch unlock options are available");
            return Ok(());
        }
        let selected = wtr_unlock_option(&options, count)?;
        let label = selected
            .get("label")
            .and_then(|value| value.as_str())
            .unwrap_or("unlock batch");
        let key = selected
            .get("key")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let selected_count = selected.get("count").and_then(wtr_i64).unwrap_or(0);
        let cost = selected.get("cost").and_then(wtr_i64).unwrap_or(0);

        let balance = ctx
            .http
            .fetch_json("https://wtr-lab.com/api/v2/user/balance", Some(url.as_str()))
            .map_err(|err| {
                let text = format!("{err:#}");
                if text.contains("HTTP 401") || text.contains("HTTP 403") {
                    anyhow!(
                        "WTR-Lab: unlocking spends your account's tickets, but the cookies are not signed in (HTTP 401). Sign in and re-export them, then retry `--unlock {count}`"
                    )
                } else {
                    err.context("reading the WTR-Lab ticket balance")
                }
            })?;
        let gold = balance.get("gold").and_then(wtr_i64).unwrap_or(0);
        let silver = balance.get("silver").and_then(wtr_i64).unwrap_or(0);
        (ctx.log)(&format!(
            "  WTR-Lab unlock: {label} (chapters {}, cost {cost} tickets); balance {gold} gold + {silver} silver = {}",
            selected_count,
            gold + silver
        ));
        if gold + silver < cost {
            return Err(anyhow!(
                "WTR-Lab: not enough tickets for {label}: need {cost}, have {}. Nothing was spent. Unlock fewer chapters (--unlock 10/25/50/100) or add tickets on the site.",
                gold + silver
            ));
        }

        let count_value = if key == "all" {
            serde_json::Value::String("all".to_string())
        } else {
            serde_json::Value::from(selected_count)
        };
        let body = serde_json::json!({
            "raw_id": raw_id,
            "count": count_value,
        });
        let result = ctx
            .http
            .post_json(
                "https://wtr-lab.com/api/v2/chapter/unlock/batch",
                &body.to_string(),
                Some(url.as_str()),
            )
            .context("unlocking WTR-Lab chapters")?;
        if result.get("success").and_then(|flag| flag.as_bool()) != Some(true) {
            let message = result
                .get("message")
                .or_else(|| result.get("error"))
                .and_then(|value| value.as_str())
                .unwrap_or("the site refused the unlock request");
            let code = result
                .get("code")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            return Err(anyhow!(
                "WTR-Lab: unlock failed{}{message}",
                if code.is_empty() {
                    ": ".to_string()
                } else {
                    format!(" ({code}): ")
                }
            ));
        }
        let unlocked = result
            .get("unlocked_count")
            .and_then(wtr_i64)
            .unwrap_or(selected_count);
        let spent = result.get("total_cost").and_then(wtr_i64).unwrap_or(cost);
        (ctx.log)(&format!(
            "  WTR-Lab unlock: {unlocked} chapter(s) unlocked, {spent} ticket(s) spent"
        ));
        Ok(())
    }

    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        let Some(serie) = wtr_next_data(doc).and_then(|json| {
            json.get("props")?
                .get("pageProps")?
                .get("serie")?
                .get("serie_data")?
                .get("data")
                .cloned()
        }) else {
            return;
        };
        if let Some(title) = serie.get("title").and_then(|value| value.as_str()) {
            if !title.trim().is_empty() {
                meta.title = util::collapse_whitespace(title);
            }
        }
        if let Some(author) = serie.get("author").and_then(|value| value.as_str()) {
            if !author.trim().is_empty() {
                meta.author = util::collapse_whitespace(author);
            }
        }
        if let Some(description) = serie.get("description").and_then(|value| value.as_str()) {
            if !description.trim().is_empty() {
                meta.description = description.trim().to_string();
            }
        }
        let tags: Vec<String> = wtr_next_data(doc)
            .and_then(|json| json.get("props")?.get("pageProps")?.get("tags").cloned())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|tag| tag.get("title").and_then(|value| value.as_str()))
            .map(|title| util::collapse_whitespace(title))
            .filter(|title| !title.is_empty())
            .collect();
        if !tags.is_empty() {
            meta.subjects = util::unique_preserving_order(tags);
        }
        if meta.publisher.trim().is_empty() {
            meta.publisher = "WTR-Lab".to_string();
        }
        if let Some(root) = wtr_serie_root(doc) {
            meta.status = root
                .get("status")
                .and_then(wtr_i64)
                .map(wtr_status_code)
                .map(str::to_string);
            meta.views = root
                .get("view")
                .and_then(wtr_i64)
                .and_then(|value| u64::try_from(value).ok());
            meta.readers = root
                .get("in_library")
                .and_then(wtr_i64)
                .and_then(|value| u64::try_from(value).ok());
            meta.chars = root
                .get("char_count")
                .and_then(wtr_i64)
                .and_then(|value| u64::try_from(value).ok());
            meta.rating = root.get("rating").and_then(wtr_f64);
            meta.rating_count = root
                .get("total_rate")
                .and_then(wtr_i64)
                .and_then(|value| u64::try_from(value).ok());
        }
    }

    fn cover(&self, doc: &Document) -> Option<String> {
        wtr_serie_data(doc)?
            .get("image")?
            .as_str()
            .map(str::to_string)
    }
}

fn wtr_next_data(doc: &Document) -> Option<serde_json::Value> {
    let script = doc.select_first("script#__NEXT_DATA__")?;
    let text = dom::text_content(&script);
    serde_json::from_str(&text).ok()
}

/// `serie.serie_data` (the story record with id, slug, counts).
fn wtr_serie_root(doc: &Document) -> Option<serde_json::Value> {
    wtr_next_data(doc)?
        .get("props")?
        .get("pageProps")?
        .get("serie")?
        .get("serie_data")
        .cloned()
}

/// `serie.serie_data.data` (title, author, description, cover).
fn wtr_serie_data(doc: &Document) -> Option<serde_json::Value> {
    wtr_serie_root(doc)?.get("data").cloned()
}

/// `/en/novel/26390/<slug>` → language, series id and slug.
fn wtr_page_info_from_url(url: &url::Url) -> Result<WtrPageInfo> {
    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    let index = segments
        .iter()
        .position(|segment| *segment == "novel")
        .ok_or_else(|| anyhow!("this is not a WTR-Lab novel URL: {url}"))?;
    let language = if index > 0 {
        segments[index - 1].to_string()
    } else {
        "en".to_string()
    };
    let series_id = segments
        .get(index + 1)
        .map(|value| value.to_string())
        .ok_or_else(|| anyhow!("the WTR-Lab URL is missing the series id: {url}"))?;
    let slug = segments
        .get(index + 2)
        .filter(|slug| !slug.starts_with("chapter-"))
        .map(|slug| slug.to_string())
        .unwrap_or_default();
    Ok(WtrPageInfo {
        language,
        series_id,
        slug,
    })
}

fn wtr_page_info(doc: &Document, url: &url::Url) -> Result<WtrPageInfo> {
    let mut info = wtr_page_info_from_url(url)?;
    if info.slug.is_empty() {
        // The slug lives on `serie.serie_data.slug`, not inside `data`.
        if let Some(slug) = wtr_serie_root(doc).and_then(|root| {
            root.get("slug")
                .and_then(|value| value.as_str())
                .map(str::to_string)
        }) {
            info.slug = slug;
        }
    }
    if info.slug.is_empty() {
        return Err(anyhow!(
            "could not work out the WTR-Lab story slug from {url}"
        ));
    }
    Ok(info)
}

fn wtr_i64(value: &serde_json::Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

/// WTR-Lab story state as stored in `serie_data.status`.
fn wtr_status_code(value: i64) -> &'static str {
    match value {
        1 => "completed",
        2 => "hiatus",
        3 => "dropped",
        _ => "ongoing",
    }
}

fn wtr_f64(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

fn wtr_chapter_number(url: &url::Url) -> Option<i64> {
    let last = url.path_segments()?.filter(|s| !s.is_empty()).next_back()?;
    let digits: String = last
        .trim_start_matches("chapter-")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn wtr_chapter_id_from_url(url: &url::Url) -> Option<i64> {
    url.query_pairs()
        .find(|(key, _)| key == "wtr_chapter_id")
        .and_then(|(_, value)| value.parse().ok())
}

fn wtr_absolute_url(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.starts_with('/') {
        format!("https://wtr-lab.com{raw}")
    } else {
        format!("https://wtr-lab.com/{raw}")
    }
}

/// Pick the translated-content object out of the reader/content response.
fn wtr_content_data(response: &serde_json::Value) -> Option<&serde_json::Value> {
    let data = response.get("data")?;
    if data.get("body").is_some() {
        Some(data)
    } else if data.get("data").is_some() {
        data.get("data")
    } else {
        Some(data)
    }
}

/// Decrypt (when needed) and convert a content object to chapter HTML.
fn wtr_data_to_html(data: &serde_json::Value) -> Result<String> {
    let mut data = data.clone();
    let encrypted = data
        .get("encrypted")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if let Some(body) = data.get("body") {
        if let Some(text) = body.as_str() {
            if wtr_crypto::is_encrypted(text) {
                let body = match wtr_crypto::decrypt_payload(text)? {
                    Decrypted::Array(items) => serde_json::Value::Array(items),
                    Decrypted::Text(text) => serde_json::Value::Array(
                        text.lines()
                            .map(str::trim_end)
                            .filter(|line| !line.trim().is_empty())
                            .map(|line| serde_json::Value::String(line.to_string()))
                            .collect(),
                    ),
                };
                data["body"] = body;
            }
        } else if encrypted {
            // Some failures set the flag without a usable body; leave it as-is
            // and let the caller report an empty chapter.
        }
    }
    if encrypted {
        if let Some(object) = data.as_object_mut() {
            object.remove("encrypted");
        }
    }
    Ok(wtr_content_html(&data))
}

/// `1150` + `Chapter 863 Bloodbath…` → `Chapter 1150: Bloodbath…`
fn wtr_chapter_title(order: i64, raw_title: &str) -> String {
    static LEADING_MARKER: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)^\s*(?:chapter|ch\.?)\s*#?\s*\d+\s*[:.\-–—]?\s*").unwrap());
    let raw_title = util::collapse_whitespace(raw_title);
    let stripped = LEADING_MARKER.replace(&raw_title, "");
    let stripped = stripped.trim();
    if stripped.is_empty() {
        format!("Chapter {order}")
    } else {
        format!("Chapter {order}: {stripped}")
    }
}

/// Turn the reader API payload into chapter HTML.
fn wtr_content_html(data: &serde_json::Value) -> String {
    let body = match data.get("body") {
        Some(serde_json::Value::Array(list)) => list.clone(),
        Some(serde_json::Value::String(text)) => text
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::Value::String(line.to_string()))
            .collect(),
        _ => Vec::new(),
    };
    let images: Vec<String> = data
        .get("images")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|image| {
                    image.as_str().map(str::to_string).or_else(|| {
                        image
                            .get("src")
                            .or_else(|| image.get("image"))
                            .or_else(|| image.get("url"))
                            .and_then(|value| value.as_str())
                            .map(str::to_string)
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let terms: Vec<(String, String)> = data
        .get("glossary_data")
        .and_then(|value| value.get("terms"))
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|term| {
                    let pair = term.as_array()?;
                    let translation = pair.first()?.as_str()?.to_string();
                    let original = pair
                        .get(1)
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    Some((original, translation))
                })
                .collect()
        })
        .unwrap_or_default();
    let patches: Vec<(String, String)> = data
        .get("patch")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|patch| {
                    let zh = patch.get("zh")?.as_str()?.to_string();
                    let en = patch
                        .get("en")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    Some((zh, en))
                })
                .collect()
        })
        .unwrap_or_default();

    let mut html = String::new();
    let mut image_index = 0usize;
    for element in body {
        let Some(text) = element.as_str() else {
            continue;
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if text == "[image]" {
            if let Some(src) = images.get(image_index) {
                image_index += 1;
                html.push_str(&format!(
                    "<p><img src=\"{}\" alt=\"\"/></p>",
                    dom::escape_xml_attr(src)
                ));
            }
            continue;
        }
        let mut replaced = text.to_string();
        // Inline glossary markers: ※3⛬ / ※3〓 → the chapter's own translation.
        for (index, (_, translation)) in terms.iter().enumerate() {
            if translation.is_empty() {
                continue;
            }
            replaced = replaced.replace(&format!("※{index}⛬"), translation);
            replaced = replaced.replace(&format!("※{index}〓"), translation);
        }
        for (from, to) in &patches {
            if !from.is_empty() {
                replaced = replaced.replace(from, &format!(" {to}"));
            }
        }
        html.push_str(&format!("<p>{}</p>", dom::escape_xml_text(&replaced)));
    }
    html
}

/// Fetch a WTR-Lab JSON endpoint by navigating the installed browser to it.
/// Chromium pretty-prints JSON documents inside a `<pre>` element, and the
/// browser profile's cookies (including `cf_clearance`) travel with it.
fn wtr_api_json_via_browser(http: &HttpClient, api: &str) -> Result<serde_json::Value> {
    let rendered = crate::browser::render_dom(
        api,
        http.cookie_header(api).as_deref(),
        20_000,
        60_000,
        crate::browser::RenderMode::Chapter,
    )
    .context("reading the WTR-Lab chapters API through the browser")?;
    let doc = Document::parse(&rendered, url::Url::parse(api).ok());
    let payload = doc
        .select_first("pre")
        .map(|node| dom::text_content(&node))
        .unwrap_or_else(|| rendered.clone());
    let trimmed = payload.trim();
    let slice = if trimmed.starts_with('{') {
        trimmed
    } else {
        match (trimmed.find('{'), trimmed.rfind('}')) {
            (Some(start), Some(end)) if start < end => &trimmed[start..=end],
            _ => trimmed,
        }
    };
    serde_json::from_str(slice).context(
        "the browser did not return the WTR-Lab chapters JSON; sign in and complete the Cloudflare challenge in the WTR-Lab browser window, then close the window and retry",
    )
}

/// Try the real-browser fallback for one chapter.
///
/// Returns:
/// * `Ok(Some(html))` — the browser rendered the chapter; the HTTP client now
///   stays in browser mode for the rest of the run.
/// * `Ok(None)` — the fallback is disabled, so the caller keeps its own error.
/// * `Err(..)` — the fallback was enabled but failed; the error already carries
///   the reason and is safe to show to the user.
fn wtr_browser_or_error(
    http: &mut HttpClient,
    info: &WtrPageInfo,
    chapter_no: i64,
    context: &str,
) -> Result<Option<String>> {
    if !http.browser_fallback() {
        return Ok(None);
    }
    match wtr_browser_chapter(http, info, chapter_no) {
        Ok(html) => {
            http.set_browser_mode();
            Ok(Some(html))
        }
        Err(err) => {
            let message = format!("{err:#}");
            // A locked chapter is not a broken browser: opening it needs the
            // site's tickets.  Treat it like any other locked chapter so the
            // fallback stays available for the rest of the run.
            if message.contains("locked behind the site's ticket system") {
                return Err(anyhow::Error::new(ChapterSkip(
                    "locked behind the site's ticket system".to_string(),
                )));
            }
            http.mark_browser_failed(&message);
            // The advice has to match the actual failure: a rejected session is
            // fixed by fresh cookies, not by waiting for a puzzle to clear.
            let hint = if message.contains("sign-in") || message.contains("not signed in") {
                "الكوكيز رُفضت أو انتهت صلاحيتها: أعد تسجيل الدخول من زر «فتح نافذة تسجيل الدخول» في الواجهة (أو ألصق كوكيز جديدة) ثم أعد التنزيل."
            } else if message.contains("locked") {
                "الفصل مقفل بنظام التذاكر: افتحه على الموقع أو استخدم خيار الفتح."
            } else if message.contains("security check") || message.contains("Turnstile") {
                "الموقع رفض إتمام فحص الأمان. أعد المحاولة بعد قليل؛ إن تكرر فالأرجح أن الموقع طلب أحجية صور أو حجب عنوان IP مؤقتًا."
            } else {
                "أعد المحاولة بعد قليل؛ إن تكرر فافتح التقرير لمعرفة السبب الدقيق."
            };
            Err(anyhow!("{context}: {err:#}. {hint}"))
        }
    }
}

/// Render one chapter page in the installed Edge/Chrome and read its DOM.
/// The virtual-time budget is raised once: a cold profile has to run the whole
/// Turnstile script before the reader can show the text.
fn wtr_browser_chapter(http: &HttpClient, info: &WtrPageInfo, chapter_no: i64) -> Result<String> {
    let page = if info.slug.is_empty() {
        format!(
            "https://wtr-lab.com/{}/novel/{}/chapter-{}",
            info.language, info.series_id, chapter_no
        )
    } else {
        format!(
            "https://wtr-lab.com/{}/novel/{}/{}/chapter-{}",
            info.language, info.series_id, info.slug, chapter_no
        )
    };
    let mut last_error: Option<anyhow::Error> = None;
    for budget in [25_000u64, 45_000u64] {
        let cookies = http.cookie_header(&page);
        match crate::browser::render_dom(
            &page,
            cookies.as_deref(),
            budget,
            90_000,
            crate::browser::RenderMode::Chapter,
        ) {
            Ok(dom) => match wtr_rendered_html(&dom, &page) {
                Ok(html) => return Ok(html),
                Err(err) => last_error = Some(err),
            },
            Err(err) => last_error = Some(err),
        }
    }
    Err(last_error
        .unwrap_or_else(|| anyhow!("WTR-Lab: the browser did not return the chapter at {page}")))
}

/// Turn a rendered WTR-Lab chapter page into the paragraph HTML the pipeline
/// expects.  The reader prints one paragraph per `.wtr-line` element (with the
/// glossary terms already substituted by the site's own JavaScript).
fn wtr_rendered_html(html: &str, page: &str) -> Result<String> {
    let doc = Document::parse(html, url::Url::parse(page).ok());
    let body = doc
        .select_first(".chapter-body")
        .ok_or_else(|| anyhow!("WTR-Lab: the rendered page has no chapter body"))?;
    let mut output = String::new();
    let mut skipped_heading = false;
    for line in doc.select_all_in(&body, ".wtr-line") {
        let text = dom::text_content(&line);
        let text = text.trim();
        // The first line is the chapter heading the EPUB already carries; the
        // site marks it with data-line="0" and wraps it in <b>.
        let is_heading = dom::attr(&line, "data-line").as_deref() == Some("0")
            && doc.select_first_in(&line, "b").is_some();
        if is_heading && !skipped_heading {
            skipped_heading = true;
            continue;
        }
        if text.is_empty() {
            continue;
        }
        output.push_str(&format!("<p>{}</p>", dom::escape_xml_text(text)));
    }
    for image in doc.select_all_in(&body, "img") {
        let src = dom::attr(&image, "src")
            .or_else(|| dom::attr(&image, "data-src"))
            .filter(|src| !src.trim().is_empty() && !src.trim_start().starts_with("data:"));
        if let Some(src) = src {
            output.push_str(&format!(
                "<p><img src=\"{}\" alt=\"\"/></p>",
                dom::escape_xml_attr(&wtr_absolute_url(src.trim()))
            ));
        }
    }
    if output.trim().is_empty() {
        // Say what is actually on the page instead of guessing: a rejected
        // session and a security check need completely different fixes.
        let text = doc
            .select_first("body")
            .map(|body| dom::text_content(&body))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let reason = if text.contains("unusual reading activity")
            || text.contains("security check")
            || text.contains("verify you are human")
        {
            "the site is still showing its security check (Turnstile) instead of the text"
        } else if text.contains("not logged in")
            || text.contains("not signed in")
            || text.contains("sign in to continue")
            || text.contains("log in to continue")
            || text.contains("please sign in")
            || text.contains("please log in")
        {
            "the browser is not signed in: the site shows its sign-in gate instead of the text, so the session cookies were rejected or expired"
        } else if text.contains("ticket")
            || text.contains("unlock this chapter")
            || text.contains("wtr_locked")
            || text.contains("chapter is locked")
        {
            "the chapter is locked behind the site's ticket system"
        } else {
            "the page rendered but contained no chapter text"
        };
        return Err(anyhow!("WTR-Lab: the rendered chapter was empty ({reason})"));
    }
    Ok(output)
}

// ---------------------------------------------------------------------------
// Generic WordPress
// ---------------------------------------------------------------------------

pub struct WordPressAdapter;

impl Adapter for WordPressAdapter {
    fn id(&self) -> &'static str {
        "wordpress"
    }
    fn label(&self) -> &'static str {
        "WordPress / blog"
    }
    fn domains(&self) -> &'static [&'static str] {
        &[
            "moonbunnycafe.com",
            "crimsonmagic.me",
            "bakapervert.wordpress.com",
            "shalvationtranslations.wordpress.com",
            "frostfire10.wordpress.com",
            "isekaicyborg.wordpress.com",
            "sasakitomyiano.wordpress.com",
            "wanderertl130.id",
            "rainingtl.org",
            "raisingthedead.ninja",
            "skythewoodtl.com",
            "yoraikun.wordpress.com",
        ]
    }
    fn detect(&self, doc: &Document) -> bool {
        doc.select_first("div.entry-content").is_some()
            && (doc.select_first(".entry-title").is_some()
                || doc.select_first(".page-title").is_some()
                || doc.select_first("#chapter-heading").is_some())
    }
    fn chapters(
        &self,
        doc: &Document,
        url: &url::Url,
        ctx: &mut SiteContext,
    ) -> Result<Vec<Chapter>> {
        if let Some(content) = doc.select_first("div.entry-content") {
            let pairs = extract::collect_chapter_links(doc, &content);
            if pairs.len() >= 2 {
                let mut chapters: Vec<Chapter> = pairs
                    .into_iter()
                    .map(|(url, title)| Chapter {
                        url,
                        title,
                        new_arc: None,
                    })
                    .collect();
                paginate_toc(self, doc, url, ctx, &mut chapters);
                sort_chapters(&mut chapters);
                return Ok(dedupe_chapters(chapters));
            }
        }
        GenericAdapter.chapters(doc, url, ctx)
    }
    fn page_chapters(&self, doc: &Document) -> Vec<Chapter> {
        if let Some(content) = doc.select_first("div.entry-content") {
            let pairs = extract::collect_chapter_links(doc, &content);
            if !pairs.is_empty() {
                return pairs
                    .into_iter()
                    .map(|(url, title)| Chapter {
                        url,
                        title,
                        new_arc: None,
                    })
                    .collect();
            }
        }
        generic_page_chapters(doc)
    }
    fn content(&self, doc: &Document) -> Option<Handle> {
        doc.select_first("div.entry-content")
            .or_else(|| doc.select_first("div.post-content"))
            .or_else(|| doc.select_first("article"))
    }
    fn chapter_title(&self, doc: &Document) -> Option<String> {
        [
            ".entry-title",
            ".page-title",
            "#chapter-heading",
            ".post-title",
        ]
        .iter()
        .find_map(|selector| {
            doc.select_first(selector)
                .map(|node| text_of(&node))
                .filter(|text| !text.is_empty() && text.len() < 200)
        })
    }
    fn book_meta(&self, doc: &Document, _url: &url::Url, meta: &mut BookMeta) {
        if let Some(title) = doc
            .select_first(".entry-title")
            .map(|node| text_of(&node))
            .filter(|text| !text.is_empty())
        {
            meta.title = title;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(html: &str, url: &str) -> Document {
        Document::parse(html, Some(url::Url::parse(url).unwrap()))
    }

    #[test]
    fn detects_query_pagination() {
        let d = doc(
            r#"<body><div class="entry-content"><a href="/chapter/1">Chapter 1</a></div>
            <nav class="pagination"><a href="?page=2">2</a><a href="?page=3">3</a></nav></body>"#,
            "https://example.com/novel/x",
        );
        let base = d.url.clone().unwrap();
        let plan = detect_pagination_plan(&d, &base).expect("plan");
        assert_eq!(plan.max_page, 3);
        assert!(plan.url_for(2).unwrap().ends_with("?page=2"));
        assert!(plan.url_for(3).unwrap().ends_with("?page=3"));
    }

    #[test]
    fn detects_path_pagination() {
        let d = doc(
            r#"<body><nav class="pagination">
                <a href="/novel/x/page/2/">2</a><a href="/novel/x/page/3/">3</a>
            </nav></body>"#,
            "https://example.com/novel/x",
        );
        let base = d.url.clone().unwrap();
        let plan = detect_pagination_plan(&d, &base).expect("plan");
        assert_eq!(plan.max_page, 3);
        assert_eq!(
            plan.url_for(2).unwrap(),
            "https://example.com/novel/x/page/2/"
        );
    }

    #[test]
    fn detects_select_pagination() {
        let d = doc(
            r#"<body><select id="indexselect">
                <option value="1" data-url="/novel/x?page=1">1</option>
                <option value="2" data-url="/novel/x?page=2">2</option>
                <option value="3" data-url="/novel/x?page=3">3</option>
            </select></body>"#,
            "https://example.com/novel/x",
        );
        let base = d.url.clone().unwrap();
        let plan = detect_pagination_plan(&d, &base).expect("plan");
        assert_eq!(plan.max_page, 3);
        assert!(plan.url_for(2).unwrap().ends_with("?page=2"));
    }

    #[test]
    fn detects_last_numeric_path_pagination() {
        let d = doc(
            r#"<body><nav class="pagination">
                <a href="/novel/x/2/">2</a><a href="/novel/x/3/">3</a>
            </nav></body>"#,
            "https://example.com/novel/x",
        );
        let base = d.url.clone().unwrap();
        let plan = detect_pagination_plan(&d, &base).expect("plan");
        assert_eq!(plan.max_page, 3);
        assert_eq!(plan.url_for(2).unwrap(), "https://example.com/novel/x/2/");
    }

    #[test]
    fn follows_next_only_pagination() {
        let d = doc(
            r#"<body><nav class="pagination"><a rel="next" href="?page=2">Next</a></nav></body>"#,
            "https://example.com/novel/x",
        );
        let base = d.url.clone().unwrap();
        assert_eq!(
            next_page_url(&d, &base),
            Some("https://example.com/novel/x?page=2".to_string())
        );
    }
    #[test]
    fn recognises_catalog_pages() {
        let html = r#"<body><h1>Latest Release Novels</h1>
            <a href="/novel/a">A</a><a href="/novel/b">B</a><a href="/novel/c">C</a>
            <a href="/novel/d">D</a><a href="/novel/e">E</a><a href="/novel/f">F</a>
        </body>"#;
        let d = doc(
            html,
            "https://example.com/sort/latest-release/chinese-novel",
        );
        let base = d.url.clone().unwrap();
        assert!(looks_like_catalog_page(&d, &base));

        let toc = doc(
            r#"<body><a href="/novel/x/chapter-1">Chapter 1</a>
                <a href="/novel/x/chapter-2">Chapter 2</a></body>"#,
            "https://example.com/novel/x",
        );
        assert!(!looks_like_catalog_page(&toc, &toc.url.as_ref().unwrap()));
    }

    fn chapter(url: &str) -> Chapter {
        Chapter {
            url: url.to_string(),
            title: String::new(),
            new_arc: None,
        }
    }

    #[test]
    fn novel_prefix_is_the_novel_page_path() {
        let url = url::Url::parse(
            "https://freewebnovel.com/novel/longevity-by-picking-up-attributes-in-the-battlefield",
        )
        .unwrap();
        assert_eq!(
            novel_chapter_prefix(&url).as_deref(),
            Some("/novel/longevity-by-picking-up-attributes-in-the-battlefield/")
        );
    }

    #[test]
    fn filter_keeps_only_this_novels_chapters_once() {
        let page = url::Url::parse("https://freewebnovel.com/novel/some-novel").unwrap();
        let mut filter = NovelChapterFilter::new(&page);

        assert!(filter.accept(&chapter(
            "https://freewebnovel.com/novel/some-novel/chapter-41"
        )));
        // Same chapter, decorated URL: already counted.
        assert!(!filter.accept(&chapter(
            "https://freewebnovel.com/novel/some-novel/chapter-41?page=2"
        )));
        // Same chapter on the www host: still the same chapter.
        assert!(!filter.accept(&chapter(
            "https://www.freewebnovel.com/novel/some-novel/chapter-41/"
        )));
        // Another novel's chapter: never part of this book.
        assert!(!filter.accept(&chapter(
            "https://freewebnovel.com/novel/other-novel/chapter-41"
        )));
        // The novel page itself is not a chapter.
        assert!(!filter.accept(&chapter("https://freewebnovel.com/novel/some-novel")));
        // The next chapter is kept.
        assert!(filter.accept(&chapter(
            "https://freewebnovel.com/novel/some-novel/chapter-42"
        )));
    }

    #[test]
    fn filter_accepts_a_non_numeric_chapter_once() {
        let page = url::Url::parse("https://freewebnovel.com/novel/some-novel").unwrap();
        let mut filter = NovelChapterFilter::new(&page);
        assert!(filter.accept(&chapter(
            "https://freewebnovel.com/novel/some-novel/chapter-preview"
        )));
        assert!(!filter.accept(&chapter(
            "https://freewebnovel.com/novel/some-novel/chapter-preview"
        )));
    }

    #[test]
    fn generic_keeps_the_novels_own_chapters_only() {
        let page = url::Url::parse("https://example.com/novel/x").unwrap();
        let pairs = vec![
            (
                "https://example.com/novel/x/chapter-1".to_string(),
                "Chapter 1".to_string(),
            ),
            (
                // Another book advertised in the "latest chapters" box.
                "https://example.com/novel/other-book/chapter-9".to_string(),
                "Chapter 9".to_string(),
            ),
            (
                // Chapters hosted outside the novel path stay.
                "https://example.com/chapter/12".to_string(),
                "Chapter 12".to_string(),
            ),
        ];
        let kept = keep_own_novel(pairs, &page);
        assert_eq!(kept.len(), 2, "kept: {kept:?}");
    }

    #[test]
    fn novelping_archive_is_read_from_the_template() {
        let html = include_str!("../tests/fixtures/novelping/chapter-archive.html");
        let base = url::Url::parse(
            "https://novelping.com/ajax/chapter-archive?novelId=my-maids-are-all-antagonists",
        )
        .unwrap();
        let chapters = archive_chapters_html(html, &base);
        assert_eq!(chapters.len(), 160, "archive chapters: {}", chapters.len());
        assert_eq!(chapters[0].title, "Chapter 1");
        assert!(chapters[0].url.ends_with("/chapter-1"));
    }

    #[test]
    fn novelphoenix_and_novelfire_toc_pages() {
        let phoenix = include_str!("../tests/fixtures/novelfire/chapters-phoenix.html");
        let base =
            url::Url::parse("https://novelphoenix.com/novel/my-maids-are-all-antagonists/chapters")
                .unwrap();
        let doc = Document::parse(phoenix, Some(base.clone()));
        let chapters = novel_fire_page_chapters(&doc);
        assert_eq!(chapters.len(), 100, "phoenix page 1: {}", chapters.len());
        let pages = novel_fire_page_links(&doc, &base);
        assert!(
            pages.iter().any(|page| page.contains("?page=2")),
            "phoenix pagination: {pages:?}"
        );

        let fire = include_str!("../tests/fixtures/novelfire/chapters.html");
        let base =
            url::Url::parse("https://novelfire.net/book/my-maids-are-all-antagonists/chapters")
                .unwrap();
        let doc = Document::parse(fire, Some(base.clone()));
        let chapters = novel_fire_page_chapters(&doc);
        assert_eq!(chapters.len(), 100, "novelfire page 1: {}", chapters.len());
        assert!(
            novel_fire_page_links(&doc, &base)
                .iter()
                .any(|page| page.contains("?page=2"))
        );
    }

    #[test]
    fn novel_fire_toc_urls() {
        for (input, expected) in [
            (
                "https://novelfire.net/book/my-maids-are-all-antagonists",
                "https://novelfire.net/book/my-maids-are-all-antagonists/chapters",
            ),
            (
                "https://novelphoenix.com/novel/my-maids-are-all-antagonists/chapter-5",
                "https://novelphoenix.com/novel/my-maids-are-all-antagonists/chapters",
            ),
            (
                "https://novelfire.net/book/my-maids-are-all-antagonists/chapters?page=2",
                "https://novelfire.net/book/my-maids-are-all-antagonists/chapters?page=2",
            ),
        ] {
            let url = url::Url::parse(input).unwrap();
            assert_eq!(novel_fire_toc_url(&url).unwrap(), expected);
        }
    }

    #[test]
    fn wtr_lab_parses_page_and_chapter_urls() {
        let novel = url::Url::parse(
            "https://wtr-lab.com/en/novel/26390/martial-arts-points-perfection-in-one-second",
        )
        .unwrap();
        let info = wtr_page_info_from_url(&novel).unwrap();
        assert_eq!(info.language, "en");
        assert_eq!(info.series_id, "26390");
        assert_eq!(info.slug, "martial-arts-points-perfection-in-one-second");

        let chapter = url::Url::parse(
            "https://wtr-lab.com/en/novel/26390/martial-arts-points-perfection-in-one-second/chapter-42",
        )
        .unwrap();
        // The slug is part of chapter URLs, so it survives on its own.
        assert_eq!(
            wtr_page_info_from_url(&chapter).unwrap().slug,
            "martial-arts-points-perfection-in-one-second"
        );
        assert_eq!(wtr_chapter_number(&chapter), Some(42));

        // A slug-less chapter URL is recovered from the page payload instead.
        let slugless = url::Url::parse("https://wtr-lab.com/en/novel/26390/chapter-42").unwrap();
        assert_eq!(wtr_page_info_from_url(&slugless).unwrap().slug, "");
        assert_eq!(wtr_chapter_number(&slugless), Some(42));
        assert_eq!(wtr_chapter_id_from_url(&slugless), None);

        let with_id = url::Url::parse(
            "https://wtr-lab.com/en/novel/26390/some-story/chapter-42?wtr_chapter_id=60851440",
        )
        .unwrap();
        assert_eq!(wtr_chapter_id_from_url(&with_id), Some(60851440));
        assert_eq!(wtr_chapter_number(&with_id), Some(42));
    }

    #[test]
    fn wtr_lab_accepts_numeric_strings() {
        assert_eq!(wtr_i64(&serde_json::json!(5)), Some(5));
        assert_eq!(wtr_i64(&serde_json::json!("5")), Some(5));
        assert_eq!(wtr_i64(&serde_json::json!(" 42 ")), Some(42));
        assert_eq!(wtr_i64(&serde_json::json!("chapter")), None);
    }

    #[test]
    fn wtr_lab_builds_absolute_content_urls() {
        assert_eq!(
            wtr_absolute_url("/api/v2/reader/content/abc"),
            "https://wtr-lab.com/api/v2/reader/content/abc"
        );
        assert_eq!(
            wtr_absolute_url("https://cdn.wtr-lab.com/content/abc"),
            "https://cdn.wtr-lab.com/content/abc"
        );
        assert_eq!(
            wtr_absolute_url("api/v2/reader/content/abc"),
            "https://wtr-lab.com/api/v2/reader/content/abc"
        );
    }

    #[test]
    fn wtr_lab_titles_follow_the_site_order() {
        assert_eq!(
            wtr_chapter_title(1, "Points, cheats!"),
            "Chapter 1: Points, cheats!"
        );
        // The translated title repeats an older chapter number: drop it.
        assert_eq!(
            wtr_chapter_title(876, "Chapter 863 Bloodbath of the Remnants!"),
            "Chapter 876: Bloodbath of the Remnants!"
        );
        assert_eq!(wtr_chapter_title(5, ""), "Chapter 5");
    }

    #[test]
    fn wtr_lab_decrypts_encrypted_bodies() {
        let payload = crate::wtr_crypto::encrypt_for_test(
            "arr",
            r#"["First paragraph.","Second paragraph."]"#,
            [9u8; 12],
        );
        let data = serde_json::json!({ "body": payload, "encrypted": true });
        let html = wtr_data_to_html(&data).unwrap();
        assert!(html.contains("First paragraph."), "html: {html}");
        assert!(html.contains("Second paragraph."), "html: {html}");

        let payload = crate::wtr_crypto::encrypt_for_test("str", "one\ntwo", [4u8; 12]);
        let data = serde_json::json!({ "body": payload, "encrypted": true });
        let html = wtr_data_to_html(&data).unwrap();
        assert!(html.contains("one"), "html: {html}");
        assert!(html.contains("two"), "html: {html}");
    }

    #[test]
    fn wtr_lab_turns_api_payload_into_html() {
        let payload: serde_json::Value = serde_json::from_str(
            r#"{
                "title": "Chapter 1",
                "body": ["※0⛬ walked along the road.", "[image]", "Next line."],
                "images": ["https://img.example/a.jpg"],
                "glossary_data": {"terms": [["Dongfang Yueming", "东方月明"]]},
                "patch": []
            }"#,
        )
        .unwrap();
        let html = wtr_content_html(&payload);
        assert!(html.contains("Dongfang Yueming walked"), "html: {html}");
        assert!(
            html.contains("<img src=\"https://img.example/a.jpg\""),
            "html: {html}"
        );
        assert!(html.contains("Next line."), "html: {html}");
        assert!(!html.contains("※"), "placeholders must be replaced: {html}");
    }

    #[test]
    fn wtr_lab_reads_the_rendered_browser_page() {
        // The headless browser returns the site's own rendered DOM: one
        // `.wtr-line` per paragraph, with glossary terms already substituted.
        let rendered = r#"<!DOCTYPE html><html><body>
            <div class="chapter-body menu-target" data-chapter-id="65472">
                <div data-line="0" class="wtr-line"><b>Chapter 1: The Sweeping Servant Boy</b></div>
                <div data-line="1" class="wtr-line">At dawn, Yang Kai woke up.</div>
                <div data-line="2" class="wtr-line"></div>
                <div data-line="3" class="wtr-line">He picked up the broom.</div>
                <div data-line="4" class="wtr-line"><img src="https://img.example/a.jpg"/></div>
            </div>
        </body></html>"#;
        let html = wtr_rendered_html(rendered, "https://wtr-lab.com/en/novel/33/x/chapter-1")
            .unwrap();
        assert!(html.contains("At dawn, Yang Kai woke up."), "html: {html}");
        assert!(html.contains("He picked up the broom."), "html: {html}");
        assert!(
            !html.contains("Sweeping Servant Boy"),
            "the chapter heading is added by the EPUB builder, not twice: {html}"
        );
        assert!(
            html.contains("<img src=\"https://img.example/a.jpg\""),
            "html: {html}"
        );

        // A page that never revealed its text (challenge / signed-out) must be
        // reported instead of producing an empty chapter.
        let gate = r#"<html><body><div class="chapter-body"></div></body></html>"#;
        assert!(wtr_rendered_html(gate, "https://wtr-lab.com/en/novel/1/x/chapter-2").is_err());
        assert!(wtr_rendered_html("<html></html>", "https://wtr-lab.com/").is_err());
    }

    #[test]
    fn wtr_lab_picks_the_smallest_unlock_batch() {
        let options = vec![
            serde_json::json!({"key":"next_10","count":10,"cost":3461}),
            serde_json::json!({"key":"next_25","count":25,"cost":8344}),
            serde_json::json!({"key":"next_50","count":50,"cost":16800}),
            serde_json::json!({"key":"all","count":514,"cost":155730}),
        ];
        assert_eq!(wtr_unlock_option(&options, "10").unwrap()["key"], "next_10");
        assert_eq!(wtr_unlock_option(&options, "26").unwrap()["key"], "next_50");
        assert_eq!(wtr_unlock_option(&options, "all").unwrap()["key"], "all");
        // Never silently upgrade a request larger than the fixed batches to
        // "all"; that would spend far more tickets than the user asked for.
        assert!(wtr_unlock_option(&options, "500").is_err());
        assert!(wtr_unlock_option(&options, "0").is_err());
        assert!(wtr_unlock_option(&options, "lots").is_err());
    }
}
