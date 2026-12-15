//! End-to-end conversion pipeline shared by the CLI and the GUI.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};

use crate::adapters::{self, SiteContext};
use crate::chapter_title;
use crate::dom::{self, Document};
use crate::epub::{self, Book, EpubChapter};
use crate::extract::{self, CleanOptions};
use crate::http::HttpClient;
use crate::images::ImageStore;
use crate::meta;
use crate::util;

#[derive(Debug, Clone)]
pub struct ChapterInfo {
    /// 1-based position in reading order.
    pub index: usize,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Epub,
    Txt,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub url: String,
    /// Optional separate table-of-contents URL.
    pub toc_url: Option<String>,
    pub output: Option<PathBuf>,
    /// 1-based range selection: "1-20,25".
    pub chapters_spec: Option<String>,
    pub start: Option<usize>,
    pub end: Option<usize>,
    /// Keep only the last N chapters.
    pub latest: Option<usize>,
    pub max_chapters: Option<usize>,
    /// `None` lets the adapter pick its polite minimum.
    pub delay_ms: Option<u64>,
    pub no_images: bool,
    pub remove_author_notes: bool,
    pub cover: Option<String>,
    pub adapter: Option<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub language: Option<String>,
    pub include_info_page: bool,
    pub verbose: bool,
    /// Only discover metadata/chapters; do not download chapters.
    pub list_only: bool,
    /// Reuse a previously discovered chapter list (GUI flow).
    pub chapter_override: Option<Vec<ChapterInfo>>,
    /// Netscape cookies.txt file exported from a browser.
    pub cookies_file: Option<PathBuf>,
    /// Cookies pasted into the app: a browser export (Netscape) or a raw
    /// `Cookie:` header value.
    pub cookies_text: Option<String>,
    /// Raw `Cookie:` header value (e.g. `cf_clearance=...; session=...`).
    pub cookie_header: Option<String>,
    /// Directory where finished chapters are cached so a long download can be
    /// resumed after a site block (WTR-Lab quota) without losing progress.
    pub cache_dir: Option<PathBuf>,
    /// Override the User-Agent (should match the browser the cookies came from).
    pub user_agent: Option<String>,
    /// One-shot Cloudflare Turnstile token (WTR-Lab asks for it when it flags
    /// the IP for unusual reading activity).
    pub turnstile_token: Option<String>,
    /// Render a challenged chapter in the app's embedded WebView2 engine and
    /// read the rendered DOM.  This is the only way past a Cloudflare Turnstile
    /// that a plain HTTP client cannot execute.
    pub browser_fallback: bool,
    /// WTR-Lab: unlock paywalled chapters with the account's own tickets
    /// before downloading.  `all` or a chapter count such as `10`/`25`/`50`/`100`.
    /// This spends real tickets, so it is opt-in.
    pub unlock: Option<String>,
    /// EPUB (default) or plain text.
    pub format: OutputFormat,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: String::new(),
            toc_url: None,
            output: None,
            chapters_spec: None,
            start: None,
            end: None,
            latest: None,
            max_chapters: None,
            delay_ms: None,
            no_images: false,
            remove_author_notes: false,
            cover: None,
            adapter: None,
            title: None,
            author: None,
            language: None,
            include_info_page: true,
            verbose: false,
            list_only: false,
            chapter_override: None,
            cookies_file: None,
            cookies_text: None,
            cookie_header: None,
            cache_dir: None,
            user_agent: None,
            turnstile_token: None,
            browser_fallback: true,
            unlock: None,
            format: OutputFormat::Epub,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Summary {
    pub adapter: String,
    pub title: String,
    pub author: String,
    pub chapters: usize,
    pub images: usize,
    pub path: Option<PathBuf>,
    pub elapsed_ms: u128,
    /// Chapters that could not be downloaded.  They are left out of the book
    /// (a placeholder must never look like real text) and listed in `report`.
    pub failed: Vec<FailedChapter>,
    /// Chapters that were left out on purpose: locked behind the site's
    /// tickets, or skipped by the site itself.
    pub skipped: Vec<FailedChapter>,
    /// Text file next to the book that lists every failed chapter, if any.
    pub report: Option<PathBuf>,
}

/// One chapter that could not be downloaded, kept for the run report so the
/// user can see exactly what is missing instead of a placeholder in the book.
#[derive(Debug, Clone)]
pub struct FailedChapter {
    pub index: usize,
    pub title: String,
    pub url: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum Progress {
    Log(String),
    Loaded {
        adapter: String,
        title: String,
        author: String,
        language: String,
        publisher: String,
        description: String,
        subjects: Vec<String>,
        cover_url: Option<String>,
        status: Option<String>,
        views: Option<u64>,
        readers: Option<u64>,
        chars: Option<u64>,
        rating: Option<f64>,
        rating_count: Option<u64>,
        chapters: Vec<ChapterInfo>,
    },
    ChapterStarted {
        index: usize,
        total: usize,
        title: String,
    },
    ChapterDone {
        index: usize,
        total: usize,
        ok: bool,
        message: String,
    },
    Finished(Summary),
}

pub type ProgressFn<'a> = &'a mut dyn FnMut(Progress);

pub fn adapter_catalog() -> Vec<(&'static str, &'static str)> {
    adapters::adapter_catalog()
}

pub fn run(config: &Config, progress: ProgressFn) -> Result<Summary> {
    let started = Instant::now();
    let url = normalize_start_url(&config.url)?;
    let mut cookies = if let Some(path) = &config.cookies_file {
        match crate::http::load_cookies_file(path) {
            Ok(cookies) => {
                progress(Progress::Log(format!(
                    "Loaded {} browser cookies from {}",
                    cookies.len(),
                    path.display()
                )));
                cookies
            }
            Err(err) => {
                progress(Progress::Log(format!("Could not read cookies file: {err}")));
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    // Raw `Cookie:` headers (CLI --cookie / GUI field), normalised so a pasted
    // `Cookie: ...` prefix or a multiline export still becomes a valid header.
    let mut cookie_header = config
        .cookie_header
        .as_deref()
        .and_then(crate::http::normalize_cookie_header);
    if let Some(raw) = &config.cookie_header {
        let raw = raw.trim();
        if crate::http::looks_like_json_cookies(raw) || crate::http::looks_like_netscape(raw) {
            let parsed = crate::http::parse_cookie_export(raw);
            progress(Progress::Log(format!(
                "Loaded {} cookies from the cookie header field",
                parsed.len()
            )));
            cookies.extend(parsed);
            cookie_header = None;
        }
    }

    // Cookies pasted into the app: a browser export (Netscape or JSON) or a
    // ready-made `Cookie:` header.
    if let Some(text) = &config.cookies_text {
        let text = text.trim();
        if !text.is_empty() {
            let json_like = text.starts_with('[') || text.starts_with('{');
            if crate::http::looks_like_netscape(text) {
                let parsed = crate::http::parse_cookie_export(text);
                progress(Progress::Log(format!(
                    "Loaded {} pasted browser cookies",
                    parsed.len()
                )));
                cookies.extend(parsed);
            } else if json_like {
                // Do not fall back to a raw header here: a broken JSON export
                // would otherwise be sent verbatim as `Cookie:`.
                if crate::http::looks_like_json_cookies(text) {
                    let parsed = crate::http::parse_cookie_export(text);
                    progress(Progress::Log(format!(
                        "Loaded {} pasted browser cookies",
                        parsed.len()
                    )));
                    cookies.extend(parsed);
                } else {
                    progress(Progress::Log(
                        "The pasted cookies start with JSON but could not be parsed; make sure the quotes and brackets are intact".to_string(),
                    ));
                }
            } else if let Some(header) = crate::http::normalize_cookie_header(text) {
                progress(Progress::Log("Using the pasted cookie header".to_string()));
                cookie_header = Some(match cookie_header {
                    Some(existing) if !existing.trim().is_empty() => {
                        format!("{}; {}", existing.trim_end_matches(';'), header)
                    }
                    _ => header,
                });
            }
        }
    }
    let mut client = HttpClient::with_options(
        config.delay_ms.unwrap_or(800),
        config
            .user_agent
            .as_deref()
            .unwrap_or(crate::http::USER_AGENT),
        cookies,
        cookie_header,
    )?;
    client.set_turnstile_token(config.turnstile_token.clone());
    client.set_browser_fallback(config.browser_fallback);
    if !client.cookie_names().is_empty() {
        progress(Progress::Log(format!(
            "Cookie names sent to the story host: {}",
            client.cookie_names().join(", ")
        )));
    }
    if config.user_agent.is_none()
        && client
            .cookie_names()
            .iter()
            .any(|name| name.eq_ignore_ascii_case("cf_clearance"))
    {
        progress(Progress::Log(
            "Warning: cf_clearance is tied to the browser's User-Agent. Set the User-Agent field (or --user-agent) to the exact UA of the browser you exported the cookies from, otherwise Cloudflare may challenge the download.".to_string(),
        ));
    }
    // Keep a pasted `Cookie:` header on the story's host instead of leaking it
    // to image CDNs and other third-party requests.
    client.set_cookie_scope(url.host_str());

    progress(Progress::Log(format!("Fetching {url}")));
    progress(Progress::Log(format!(
        "  Novel Hunter v{}",
        env!("CARGO_PKG_VERSION")
    )));
    let first = client
        .fetch_html(url.as_str(), None)
        .with_context(|| format!("downloading {url}"))?;
    let first_doc = Document::parse(&first.body, Some(first.final_url.clone()));
    let base = first_doc
        .base_url()
        .unwrap_or_else(|| first.final_url.clone());

    let adapter = adapters::select(&first.final_url, &first_doc, config.adapter.as_deref());
    let delay = config.delay_ms.unwrap_or(800).max(adapter.min_delay_ms());
    client.set_delay(delay);
    progress(Progress::Log(format!(
        "Using adapter: {} (delay {} ms)",
        adapter.label(),
        delay
    )));

    // Paid chapter unlocks are opt-in and must happen before the download loop.
    let mut did_unlock = false;
    if !config.list_only {
        if let Some(count) = config
            .unlock
            .as_deref()
            .map(str::trim)
            .filter(|count| !count.is_empty())
        {
            let mut log_messages: Vec<String> = Vec::new();
            let result = {
                let mut logger = |message: &str| log_messages.push(message.to_string());
                let mut ctx = SiteContext {
                    http: &mut client,
                    log: &mut logger,
                };
                adapter.unlock_chapters(&first_doc, &first.final_url, &mut ctx, count)
            };
            for message in log_messages.drain(..) {
                progress(Progress::Log(message));
            }
            result?;
            did_unlock = true;
        }
    }

    // Metadata comes from the starting page; the chapter list may come from a
    // separate ToC page (or from a previously loaded list in the GUI).
    let mut book_meta = meta::from_document(&first_doc, &first.final_url);
    adapter.book_meta(&first_doc, &first.final_url, &mut book_meta);
    if let Some(title) = &config.title {
        book_meta.title = title.clone();
    }
    if let Some(author) = &config.author {
        book_meta.author = author.clone();
    }
    if let Some(language) = &config.language {
        book_meta.language = language.clone();
    }
    if book_meta.publisher.trim().is_empty() {
        book_meta.publisher = util::host_of(&first.final_url);
    }

    let mut chapters: Vec<ChapterInfo> = if let Some(override_list) = &config.chapter_override {
        let mut list = override_list.clone();
        if did_unlock {
            // The GUI loaded this list before the unlock; clear the stale
            // "locked" marker so the freshly paid chapters are downloaded.
            for chapter in &mut list {
                chapter.url = chapter
                    .url
                    .replace("&wtr_locked=1", "")
                    .replace("?wtr_locked=1", "");
            }
        }
        list
    } else {
        let mut toc_url_used = first.final_url.clone();
        let toc_doc_storage;
        let toc_doc: &Document = if let Some(toc_url) = &config.toc_url {
            if !toc_url.trim().is_empty() {
                let parsed = normalize_start_url(toc_url)?;
                if parsed != first.final_url {
                    progress(Progress::Log(format!(
                        "Fetching table of contents: {parsed}"
                    )));
                    let fetched =
                        client.fetch_html(parsed.as_str(), Some(first.final_url.as_str()))?;
                    toc_doc_storage =
                        Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                    toc_url_used = fetched.final_url;
                    &toc_doc_storage
                } else {
                    &first_doc
                }
            } else {
                &first_doc
            }
        } else {
            &first_doc
        };

        let mut log_messages: Vec<String> = Vec::new();
        let result = {
            let mut logger = |message: &str| log_messages.push(message.to_string());
            let mut ctx = SiteContext {
                http: &mut client,
                log: &mut logger,
            };
            adapter.chapters(toc_doc, &toc_url_used, &mut ctx)
        };
        for message in log_messages.drain(..) {
            progress(Progress::Log(message));
        }
        let chapters = match result {
            Ok(chapters) => chapters,
            Err(err) => {
                progress(Progress::Log(format!(
                    "Adapter could not list chapters: {err:#}"
                )));
                return Err(err);
            }
        };
        if chapters.is_empty() {
            if config.toc_url.is_some() {
                return Err(anyhow!(
                    "no chapters were found at the provided table of contents"
                ));
            }
            progress(Progress::Log(
                "No chapter list found; treating the page as a single chapter.".to_string(),
            ));
            vec![ChapterInfo {
                index: 1,
                url: first.final_url.to_string(),
                title: extract::extract_page_heading(&first_doc)
                    .unwrap_or_else(|| book_meta.title.clone()),
            }]
        } else {
            chapters
                .into_iter()
                .enumerate()
                .map(|(index, chapter)| ChapterInfo {
                    index: index + 1,
                    url: chapter.url,
                    title: if chapter.title.trim().is_empty() {
                        format!("Chapter {}", index + 1)
                    } else {
                        chapter.title.trim().to_string()
                    },
                })
                .collect()
        }
    };

    // De-duplicate and apply the requested selection.
    let before_dedupe = chapters.len();
    chapters = dedupe_chapter_infos(chapters);
    if chapters.len() < before_dedupe {
        progress(Progress::Log(format!(
            "Removed {} duplicate chapter link(s): {} distinct chapters",
            before_dedupe - chapters.len(),
            chapters.len()
        )));
    }
    // The chapter order stays exactly as the site lists it; only the numbering
    // inside the titles is cleaned up.
    let before_titles = chapters
        .iter()
        .map(|chapter| chapter.title.clone())
        .collect::<Vec<_>>();
    normalize_chapter_titles(&mut chapters);
    if chapters
        .iter()
        .zip(before_titles.iter())
        .any(|(chapter, before)| chapter.title != *before)
    {
        progress(Progress::Log(
            "Chapter titles normalised (site order kept)".to_string(),
        ));
    }
    let total_found = chapters.len();
    let selected = select_chapters(&chapters, config)?;
    if selected.is_empty() {
        return Err(anyhow!("the chapter selection is empty"));
    }
    if config.verbose {
        progress(Progress::Log(format!(
            "Found {total_found} chapters; downloading {}",
            selected.len()
        )));
    }

    let mut chapter_infos: Vec<ChapterInfo> = selected
        .iter()
        .enumerate()
        .map(|(index, chapter)| ChapterInfo {
            index: index + 1,
            url: chapter.url.clone(),
            title: chapter.title.clone(),
        })
        .collect();

    progress(Progress::Loaded {
        adapter: adapter.label().to_string(),
        title: book_meta.title.clone(),
        author: book_meta.author.clone(),
        language: book_meta.language.clone(),
        publisher: book_meta.publisher.clone(),
        description: book_meta.description.clone(),
        subjects: book_meta.subjects.clone(),
        cover_url: book_meta.cover_url.clone(),
        status: book_meta.status.clone(),
        views: book_meta.views,
        readers: book_meta.readers,
        chars: book_meta.chars,
        rating: book_meta.rating,
        rating_count: book_meta.rating_count,
        chapters: chapter_infos.clone(),
    });

    if config.list_only {
        let summary = Summary {
            adapter: adapter.label().to_string(),
            title: book_meta.title,
            author: book_meta.author,
            chapters: chapter_infos.len(),
            images: 0,
            path: None,
            elapsed_ms: started.elapsed().as_millis(),
            failed: Vec::new(),
            skipped: Vec::new(),
            report: None,
        };
        progress(Progress::Finished(summary.clone()));
        return Ok(summary);
    }

    // Locked chapters cannot be fetched without spending the site's tickets;
    // skip them up front instead of sending one doomed request per chapter.
    if !did_unlock {
        let locked_before = chapter_infos.len();
        chapter_infos.retain(|chapter| !chapter_is_locked(&chapter.url));
        let locked_removed = locked_before - chapter_infos.len();
        if locked_removed > 0 {
            progress(Progress::Log(format!(
                "Skipping {locked_removed} locked chapter(s). Unlock them on the site or use --unlock all / --unlock 10/25/50/100 (spends your tickets)."
            )));
        }
        if chapter_infos.is_empty() {
            return Err(anyhow!(
                "all selected chapters are locked behind the site's ticket system. Unlock them on wtr-lab.com or use --unlock all / --unlock 10/25/50/100 (the app prints the cost and your balance first)."
            ));
        }
    }

    let is_txt = config.format == OutputFormat::Txt;

    // Cover selection: explicit flag > adapter cover > OpenGraph image.
    let cover_url = config
        .cover
        .clone()
        .or_else(|| {
            adapter
                .cover(&first_doc)
                .and_then(|href| util::resolve_url(&base, &href).map(|u| u.to_string()))
        })
        .or_else(|| book_meta.cover_url.clone())
        .or_else(|| {
            doc_cover_candidate(&first_doc)
                .and_then(|href| util::resolve_url(&base, &href).map(|u| u.to_string()))
        });

    let mut store = ImageStore::new();
    let mut cover_href: Option<String> = None;
    if !is_txt && !config.no_images {
        if let Some(cover_url) = cover_url.as_deref() {
            progress(Progress::Log(format!("Downloading cover: {cover_url}")));
            cover_href = store.download_cover(
                &mut client,
                cover_url,
                Some(first.final_url.as_str()),
                |message| progress(Progress::Log(message.to_string())),
            );
        }
    }

    // Internal chapter-to-chapter link targets (relative to Text/).
    let mut chapter_links: HashMap<String, String> = HashMap::new();
    for (index, chapter) in chapter_infos.iter().enumerate() {
        chapter_links.insert(
            util::normalize_url_for_compare(&chapter.url),
            format!("chapter_{:04}.xhtml", index + 1),
        );
    }

    let mut epub_chapters: Vec<EpubChapter> = Vec::new();
    let mut failures: Vec<FailedChapter> = Vec::new();
    let mut skipped_chapters: Vec<FailedChapter> = Vec::new();
    let total = chapter_infos.len();
    let mut failed = 0usize;
    let mut skipped = 0usize;
    let mut downloaded = 0usize;
    let mut chapter_config = config.clone();
    if is_txt {
        chapter_config.no_images = true;
    }
    for (index, chapter) in chapter_infos.iter().enumerate() {
        progress(Progress::ChapterStarted {
            index: index + 1,
            total,
            title: chapter.title.clone(),
        });
        let mut ok = true;
        let mut message = String::new();

        match process_chapter(
            &mut client,
            &adapter,
            chapter,
            &first.final_url,
            &chapter_links,
            &mut store,
            &chapter_config,
            &mut *progress,
        ) {
            Ok((title, body, warnings)) => {
                downloaded += 1;
                if !warnings.is_empty() {
                    message = warnings.join("; ");
                }
                epub_chapters.push(EpubChapter {
                    id: format!("chapter_{:04}", index + 1),
                    href: format!("Text/chapter_{:04}.xhtml", index + 1),
                    title,
                    source_url: chapter.url.clone(),
                    body,
                });
            }
            Err(err) => {
                // A single chapter that is intentionally skipped (paid/locked)
                // must not become an error placeholder in the book.
                if let Some(skip) = err.downcast_ref::<adapters::ChapterSkip>() {
                    skipped += 1;
                    let message = format!("skipped: {skip}");
                    progress(Progress::Log(format!(
                        "Chapter {} skipped: {skip}",
                        index + 1
                    )));
                    progress(Progress::ChapterDone {
                        index: index + 1,
                        total,
                        ok: false,
                        message,
                    });
                    skipped_chapters.push(FailedChapter {
                        index: index + 1,
                        title: chapter.title.clone(),
                        url: chapter.url.clone(),
                        message: skip.to_string(),
                    });
                    continue;
                }
                // A site-wide block (challenge, quota) makes the rest of the
                // run pointless: stop now instead of writing an empty book.
                if let Some(abort) = err.downcast_ref::<adapters::ChapterAbort>() {
                    progress(Progress::Log(format!(
                        "Stopping: the rest of the chapters cannot be downloaded - {abort}"
                    )));
                    if downloaded == 0 {
                        return Err(anyhow!("{abort}"));
                    }
                    progress(Progress::Log(format!(
                        "Writing the {downloaded} chapter(s) downloaded so far; resume later with --cache (the GUI resume option)."
                    )));
                    break;
                }
                failed += 1;
                ok = false;
                message = err.to_string();
                progress(Progress::Log(format!(
                    "Chapter {} failed: {err}",
                    index + 1
                )));
                // Nothing is written into the book for this chapter: a
                // "could not be downloaded" paragraph inside the EPUB reads
                // like story text and hides the gap.  The chapter stays out of
                // the book and is listed in the run report instead.
                failures.push(FailedChapter {
                    index: index + 1,
                    title: chapter.title.clone(),
                    url: chapter.url.clone(),
                    message: err.to_string(),
                });
            }
        }

        progress(Progress::ChapterDone {
            index: index + 1,
            total,
            ok,
            message,
        });
    }

    if failed + skipped == total {
        return Err(anyhow!(
            "none of the {total} chapter(s) could be downloaded, so no book was written. Check the chapter error above."
        ));
    }
    if skipped > 0 {
        progress(Progress::Log(format!(
            "{skipped} of {total} chapter(s) were skipped (locked)"
        )));
    }

    let default_extension = if is_txt { "txt" } else { "epub" };
    let output = config.output.clone().unwrap_or_else(|| {
        PathBuf::from(format!(
            "{}.{}",
            util::safe_file_name(&book_meta.title, 80),
            default_extension
        ))
    });

    // Every failed or skipped chapter is listed in a text file beside the book,
    // so the book itself contains only real text and the gap is still traceable.
    let report = if failures.is_empty() && skipped_chapters.is_empty() {
        None
    } else {
        Some(write_failure_report(
            &output,
            &book_meta.title,
            &failures,
            &skipped_chapters,
        )?)
    };
    if let Some(report) = &report {
        progress(Progress::Log(format!(
            "{failed} chapter(s) could not be downloaded and were left OUT of the book: {}",
            report.display()
        )));
        for failure in &failures {
            progress(Progress::Log(format!(
                "  missing chapter {}: {}",
                failure.index, failure.title
            )));
        }
        for skip in &skipped_chapters {
            progress(Progress::Log(format!(
                "  skipped chapter {}: {} ({})",
                skip.index, skip.title, skip.message
            )));
        }
    }

    if is_txt {
        progress(Progress::Log(format!("Writing TXT: {}", output.display())));
        write_txt_book(&output, &epub_chapters)?;
        let summary = Summary {
            adapter: adapter.label().to_string(),
            title: book_meta.title,
            author: book_meta.author,
            chapters: epub_chapters.len(),
            images: 0,
            path: Some(output),
            elapsed_ms: started.elapsed().as_millis(),
            failed: failures.clone(),
            skipped: skipped_chapters.clone(),
            report: report.clone(),
        };
        progress(Progress::Finished(summary.clone()));
        return Ok(summary);
    }

    let include_info_page = config.include_info_page
        && (!book_meta.description.trim().is_empty() || !book_meta.subjects.is_empty());

    let chapter_count = epub_chapters.len();
    let book = Book {
        meta: book_meta.clone(),
        chapters: epub_chapters,
        images: store.images,
        cover_href,
        include_info_page,
        uuid: format!("urn:uuid:{}", uuid::Uuid::new_v4()),
    };
    progress(Progress::Log(format!("Writing EPUB: {}", output.display())));
    epub::write_book(&output, &book)?;

    let summary = Summary {
        adapter: adapter.label().to_string(),
        title: book_meta.title,
        author: book_meta.author,
        chapters: chapter_count,
        images: book.images.len(),
        path: Some(output),
        elapsed_ms: started.elapsed().as_millis(),
        failed: failures,
        skipped: skipped_chapters,
        report,
    };
    progress(Progress::Finished(summary.clone()));
    Ok(summary)
}

/// Write the list of chapters that could not be downloaded next to the book.
///
/// The book itself stays clean (real text only), while this file answers "what
/// is missing and why" without opening the program's console output.
fn write_failure_report(
    output: &Path,
    book_title: &str,
    failures: &[FailedChapter],
    skipped: &[FailedChapter],
) -> Result<PathBuf> {
    // `Book.epub` → `Book.failed.txt`.
    let path = output.with_extension("failed.txt");
    let mut text = String::new();
    text.push_str("Novel Hunter - الفصول التي لم تُنزَّل\n");
    text.push_str(&format!("الرواية: {book_title}\n"));
    text.push_str(&format!("عدد الفصول الناقصة: {}\n", failures.len()));
    text.push_str(&format!("عدد الفصول المتخطّاة: {}\n", skipped.len()));
    text.push_str("لم تُدرج هذه الفصول في الملف إطلاقًا (لا نصوص بديلة).\n\n");
    for failure in failures {
        text.push_str(&format!(
            "الفصل {}: {}\n  الرابط: {}\n  السبب: {}\n\n",
            failure.index,
            failure.title.trim(),
            failure.url.trim(),
            util::collapse_whitespace(&failure.message)
        ));
    }
    if !skipped.is_empty() {
        text.push_str("--- فصول متخطّاة (مقفلة أو مستثناة من الموقع) ---\n\n");
        for skip in skipped {
            text.push_str(&format!(
                "الفصل {}: {}\n  الرابط: {}\n  السبب: {}\n\n",
                skip.index,
                skip.title.trim(),
                skip.url.trim(),
                util::collapse_whitespace(&skip.message)
            ));
        }
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }
    // UTF-8 with BOM so older Windows editors detect the encoding correctly.
    std::fs::write(&path, format!("\u{FEFF}{}", text.replace('\n', "\r\n")))
        .with_context(|| format!("writing the failure report to {}", path.display()))?;
    Ok(path)
}

/// Plain-text book: the chapters themselves, each under its own real title.
///
/// No book-introduction block (title, author, blurb, tags, source) and no
/// program-generated numbering: the file starts with the first chapter and the
/// only number a reader sees is the chapter's own.
fn write_txt_book(path: &Path, chapters: &[EpubChapter]) -> Result<()> {
    let mut text = String::new();
    for chapter in chapters {
        text.push_str(chapter.title.trim());
        text.push_str("\n\n");
        let body = body_to_plain_text(&chapter.body, &chapter.title);
        text.push_str(body.trim());
        text.push_str("\n\n\n");
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }
    // UTF-8 with BOM so older Windows editors detect the encoding correctly.
    let data = format!("\u{FEFF}{}", text.replace('\n', "\r\n"));
    std::fs::write(path, data.as_bytes()).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn body_to_plain_text(html: &str, title: &str) -> String {
    let doc = Document::parse(&format!("<html><body>{html}</body></html>"), None);
    let Some(body) = doc.body() else {
        return String::new();
    };
    let first_element = dom::children(&body).into_iter().find(dom::is_element);
    if let Some(node) = first_element {
        if let Some(tag) = dom::tag_name(&node) {
            let is_heading = matches!(tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
            if is_heading
                && util::collapse_whitespace(&dom::text_content(&node))
                    .eq_ignore_ascii_case(&util::collapse_whitespace(title))
            {
                dom::remove(&node);
            }
        }
    }
    dom::to_plain_text(&body)
}

fn process_chapter(
    client: &mut HttpClient,
    adapter: &Box<dyn adapters::Adapter>,
    chapter: &ChapterInfo,
    referer: &url::Url,
    chapter_links: &HashMap<String, String>,
    store: &mut ImageStore,
    config: &Config,
    progress: ProgressFn,
) -> Result<(String, String, Vec<String>)> {
    let mut warnings = Vec::new();
    let images_before = store.images.len();
    // A previous run may already have this chapter (resume after a site block).
    if let Some(dir) = &config.cache_dir {
        if let Some(cached) = load_cached_chapter(dir, chapter, store, config) {
            progress(Progress::Log(format!("  (cached) {}", chapter.title)));
            return Ok(cached);
        }
    }
    // API-backed sites (e.g. WTR-Lab) have no text in the page itself.
    let chapter_url = url::Url::parse(&chapter.url).ok();
    let api_body = match chapter_url.as_ref() {
        Some(url) => adapter.chapter_body(url, client)?,
        None => None,
    };
    // Some sites answer a fast request with a stripped page (challenge or
    // throttling): a nearly empty chapter is retried instead of being kept.
    let mut retries = 0u32;
    let (doc, base, content) = loop {
        let (doc, base) = match &api_body {
            Some(html) => {
                let wrapped =
                    format!("<html><body><div id=\"chapter-content\">{html}</div></body></html>");
                let doc = Document::parse(&wrapped, chapter_url.clone());
                let base = doc
                    .base_url()
                    .or_else(|| chapter_url.clone())
                    .unwrap_or_else(|| referer.clone());
                (doc, base)
            }
            None => match client.fetch_html(&chapter.url, Some(referer.as_str())) {
                Ok(fetched) => {
                    let doc = Document::parse(&fetched.body, Some(fetched.final_url.clone()));
                    let base = doc.base_url().unwrap_or(fetched.final_url);
                    (doc, base)
                }
                Err(err) => {
                    // A transient HTTP failure should not lose the chapter.
                    if retries < 3 {
                        retries += 1;
                        let wait = 2000 * retries as u64;
                        progress(Progress::Log(format!(
                            "  {} failed ({err}); retrying in {wait} ms ({retries}/4)",
                            chapter.url
                        )));
                        std::thread::sleep(std::time::Duration::from_millis(wait));
                        continue;
                    }
                    return Err(err).with_context(|| format!("downloading {}", chapter.url));
                }
            },
        };

        adapter.preprocess(&doc);

        let content = adapter
            .content(&doc)
            .or_else(|| extract::find_content(&doc))
            .ok_or_else(|| anyhow!("no chapter content found at {}", chapter.url))?;

        let text_len = dom::text_content(&content).trim().chars().count();
        // `Loading...` shells and stripped pages are shorter than any real
        // chapter.  A missing heading is normal (many sites only print one on
        // the first chapters), so it must not count as a failed page.
        let degraded = text_len < 400;
        if !degraded || api_body.is_some() || retries >= 4 {
            break (doc, base, content);
        }
        retries += 1;
        let wait = 2000 * retries as u64;
        progress(Progress::Log(format!(
            "  {} came back incomplete; retrying in {wait} ms ({retries}/4)",
            chapter.url
        )));
        std::thread::sleep(std::time::Duration::from_millis(wait));
    };

    // After the retries, a page that is still empty or says "Loading..." is a
    // site failure, not a one-word chapter: report it instead of keeping it.
    if api_body.is_none() && dom::text_content(&content).trim().chars().count() < 200 {
        return Err(anyhow!(
            "the site kept returning an empty or 'loading' page for this chapter ({} attempts)",
            retries + 1
        ));
    }

    let clean_options = CleanOptions {
        keep_images: !config.no_images,
        remove_author_notes: config.remove_author_notes,
        chapter_links,
    };
    extract::clean_content(&doc, &content, &base, &clean_options);

    if dom::text_content(&content).trim().is_empty()
        && dom::descendants(&content)
            .iter()
            .all(|node| !dom::has_tag(node, "img"))
    {
        warnings.push("chapter appears to be empty".to_string());
    }

    let mut title = if chapter.title.trim().is_empty() || chapter.title == "[placeholder]" {
        adapter
            .chapter_title(&doc)
            .or_else(|| extract::extract_page_heading(&doc))
            .unwrap_or_else(|| chapter.title.clone())
    } else {
        chapter.title.trim().to_string()
    };
    // A page often prints a fuller title than its table of contents.
    if let Some(richer) = extract::richer_page_title(&doc, &content, &title) {
        title = richer;
    }
    extract::drop_duplicate_title_paragraphs(&content, &title);
    // Surface site misalignment instead of silently mixing chapters.
    if let Some(heading) = extract::first_heading_text(&doc, &content) {
        if let (Some(page_number), Some(list_number)) =
            (util::chapter_number(&heading), util::chapter_number(&title))
        {
            if (page_number - list_number).abs() > 0.5 {
                warnings.push(format!(
                    "page heading '{heading}' does not match the chapter list '{title}'"
                ));
            }
        }
    }
    extract::sync_chapter_heading(&doc, &content, &title);
    extract::add_title_to_content(&doc, &content, &title);

    if !config.no_images {
        let mut messages = Vec::new();
        store.rewrite_images(client, &content, &base, Some(&chapter.url), |message| {
            messages.push(message.to_string())
        });
        for message in messages {
            progress(Progress::Log(message.clone()));
            warnings.push(message);
        }
    }

    let body = dom::serialize_children_xhtml(&content);
    if let Some(dir) = &config.cache_dir {
        save_cached_chapter(dir, chapter, &title, &body, store, images_before, config);
    }
    Ok((title, body, warnings))
}

/// Cache key for one chapter: stable across runs, safe as a file name.
fn chapter_cache_key(chapter: &ChapterInfo) -> String {
    util::stable_hash(&chapter.url)
}

fn load_cached_chapter(
    dir: &Path,
    chapter: &ChapterInfo,
    store: &mut ImageStore,
    config: &Config,
) -> Option<(String, String, Vec<String>)> {
    let path = dir.join(format!("{}.json", chapter_cache_key(chapter)));
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if let Some(source_url) = value.get("source_url").and_then(|value| value.as_str()) {
        // A cache built for another site/chapter must not be reused just
        // because a hash collided or an output path was reused.
        if !util::same_url(source_url, &chapter.url) {
            return None;
        }
    }
    // The cached body was already cleaned with these two options applied.
    // Reusing it under different options would leak images or author notes.
    let cached_no_images = value
        .get("no_images")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let cached_notes = value
        .get("remove_author_notes")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if cached_no_images != config.no_images || cached_notes != config.remove_author_notes {
        return None;
    }
    let title = value.get("title")?.as_str()?.to_string();
    let body = value.get("body")?.as_str()?.to_string();
    if title.trim().is_empty() || body.trim().is_empty() {
        return None;
    }
    if let Some(images) = value.get("images").and_then(|images| images.as_array()) {
        for image in images {
            let (Some(href), Some(file)) = (
                image.get("href").and_then(|value| value.as_str()),
                image.get("file").and_then(|value| value.as_str()),
            ) else {
                continue;
            };
            let media_type = image
                .get("media_type")
                .and_then(|value| value.as_str())
                .unwrap_or("image/jpeg");
            if let Ok(data) = std::fs::read(dir.join(file)) {
                store.restore(href, media_type, data);
            }
        }
    }
    Some((title, body, Vec::new()))
}

fn save_cached_chapter(
    dir: &Path,
    chapter: &ChapterInfo,
    title: &str,
    body: &str,
    store: &ImageStore,
    images_before: usize,
    config: &Config,
) {
    let key = chapter_cache_key(chapter);
    let _ = std::fs::create_dir_all(dir);
    let mut images: Vec<serde_json::Value> = Vec::new();
    for (index, image) in store.images.iter().skip(images_before).enumerate() {
        let file = format!("{key}-{index}.dat");
        if std::fs::write(dir.join(&file), &image.data).is_err() {
            continue;
        }
        images.push(serde_json::json!({
            "href": image.href,
            "media_type": image.media_type,
            "file": file,
        }));
    }
    let payload = serde_json::json!({
        "title": title,
        "body": body,
        "source_url": chapter.url,
        "images": images,
        "no_images": config.no_images,
        "remove_author_notes": config.remove_author_notes,
    });
    // Write-then-rename: an interrupted run leaves the old valid entry (or no
    // entry at all) instead of a half-written JSON file that is never reused.
    let final_path = dir.join(format!("{key}.json"));
    let temp_path = dir.join(format!("{key}.json.tmp"));
    if std::fs::write(&temp_path, payload.to_string()).is_ok() {
        let _ = std::fs::rename(&temp_path, &final_path);
    }
}

fn dedupe_chapter_infos(chapters: Vec<ChapterInfo>) -> Vec<ChapterInfo> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for mut chapter in chapters {
        // Identity, not the raw URL: the same chapter may be linked with
        // `?page=2`, `www.`, `.html`, a trailing slash or a mirror host.
        let key = util::chapter_identity(&chapter.url);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        chapter.title = util::collapse_whitespace(&chapter.title);
        if chapter.title.is_empty() {
            chapter.title = format!("Chapter {}", out.len() + 1);
        }
        out.push(chapter);
    }
    for (index, chapter) in out.iter_mut().enumerate() {
        chapter.index = index + 1;
    }
    out
}

/// Give every chapter a title whose number belongs to that chapter.
///
/// Sites frequently repeat the chapter number inside the title
/// (`Chapter 1430 - 630: ...`, `Chapter 1429: Chapter 630: ...`).  The parser
/// keeps the chapter's own number, drops the stray duplicate, and continues the
/// sequence (`previous + 1`) for titles that carry no number at all.
fn normalize_chapter_titles(chapters: &mut [ChapterInfo]) {
    let mut previous: Option<f64> = None;
    for chapter in chapters.iter_mut() {
        let parsed = chapter_title::normalize_title(&chapter.title, previous);
        if let Some(number) = parsed.number {
            previous = Some(number);
        }
        chapter.title = parsed.title;
    }
}

/// WTR-Lab chapters behind the ticket system carry this marker in their URL so
/// the downloader can skip them without one doomed HTTP request per chapter.
fn chapter_is_locked(url: &str) -> bool {
    url.contains("wtr_locked=1")
}

fn select_chapters(chapters: &[ChapterInfo], config: &Config) -> Result<Vec<ChapterInfo>> {
    let mut selected: Vec<ChapterInfo> = chapters.to_vec();
    if let Some(latest) = config.latest {
        if latest > 0 && latest < selected.len() {
            selected = selected.split_off(selected.len() - latest);
        }
    }
    if let Some(spec) = &config.chapters_spec {
        let wanted: HashSet<usize> = util::parse_chapter_selection(spec).into_iter().collect();
        if !wanted.is_empty() {
            selected.retain(|chapter| wanted.contains(&chapter.index));
        }
    }
    if let Some(start) = config.start {
        selected.retain(|chapter| chapter.index >= start);
    }
    if let Some(end) = config.end {
        selected.retain(|chapter| chapter.index <= end);
    }
    if let Some(max) = config.max_chapters {
        selected.truncate(max);
    }
    if selected.is_empty() {
        return Err(anyhow!("no chapters matched the requested selection"));
    }
    Ok(selected)
}

fn normalize_start_url(input: &str) -> Result<url::Url> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("no URL given"));
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = url::Url::parse(&candidate).with_context(|| format!("invalid URL: {input}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(anyhow!("only http/https URLs are supported"));
    }
    Ok(url)
}

fn doc_cover_candidate(doc: &Document) -> Option<String> {
    for selector in [
        "div.summary_image img",
        "div.fic_image img",
        "div.book img",
        "div#img_large img",
        "div.cover img",
        "img.cover",
        "article img",
    ] {
        if let Some(node) = doc.select_first(selector) {
            if let Some(src) = dom::attr(&node, "src").or_else(|| dom::attr(&node, "data-src")) {
                if !src.trim().is_empty() {
                    return Some(src);
                }
            }
        }
    }
    None
}

/// Convenience wrapper used by tests and the GUI: discover the chapter list only.
pub fn discover(config: &Config, progress: ProgressFn) -> Result<Vec<ChapterInfo>> {
    let mut collected: Vec<ChapterInfo> = Vec::new();
    let mut inner = |event: Progress| {
        if let Progress::Loaded { chapters, .. } = &event {
            collected = chapters.clone();
        }
        progress(event);
    };
    let mut list_config = config.clone();
    list_config.list_only = true;
    run(&list_config, &mut inner)?;
    Ok(collected)
}

/// Used by the GUI to build a new `Config` without touching the fields it does
/// not care about.
pub fn chapters_from_pairs(pairs: Vec<(String, String)>) -> Vec<ChapterInfo> {
    pairs
        .into_iter()
        .enumerate()
        .map(|(index, (url, title))| ChapterInfo {
            index: index + 1,
            url,
            title,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(title: &str, body: &str) -> EpubChapter {
        EpubChapter {
            id: "chapter_0001".into(),
            href: "Text/chapter_0001.xhtml".into(),
            title: title.into(),
            source_url: "https://example.com/novel/x/chapter-1150".into(),
            body: body.into(),
        }
    }

    #[test]
    fn locked_chapter_marker_is_detected() {
        assert!(chapter_is_locked(
            "https://wtr-lab.com/en/novel/1/x/chapter-51?wtr_chapter_id=9&wtr_locked=1"
        ));
        assert!(!chapter_is_locked(
            "https://wtr-lab.com/en/novel/1/x/chapter-1?wtr_chapter_id=1"
        ));
    }

    #[test]
    fn txt_starts_with_the_first_chapter_and_keeps_real_numbers() {
        let dir = std::env::temp_dir().join(format!("webtoepub-txt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.txt");
        let chapters = vec![chapter(
            "Chapter 1150: Complete Control of the Northern Territory! (2)",
            "<h4>Chapter 1150: Complete Control of the Northern Territory! (2)</h4><p>Body.</p>",
        )];
        write_txt_book(&path, &chapters).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.trim_start_matches('\u{FEFF}');

        assert!(
            text.starts_with("Chapter 1150: Complete Control"),
            "the book must start with its first chapter: {text:?}"
        );
        assert!(
            !text.contains("1. Chapter"),
            "no program numbering: {text:?}"
        );
        assert!(!text.contains("Source:"), "no book blurb block: {text:?}");
        assert!(!text.contains("Tags:"), "no tags block: {text:?}");
        assert_eq!(
            text.matches("Chapter 1150:").count(),
            1,
            "the title must appear once: {text:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn failure_report_lists_the_missing_chapters_beside_the_book() {
        let dir = std::env::temp_dir().join(format!("webtoepub-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let book = dir.join("Book.epub");
        let failures = vec![
            FailedChapter {
                index: 192,
                title: "Chapter 192: Death of Taotian League elder".into(),
                url: "https://wtr-lab.com/en/novel/1/x/chapter-192".into(),
                message: "the rendered chapter was empty".into(),
            },
            FailedChapter {
                index: 193,
                title: "Chapter 193: Undercurrent".into(),
                url: "https://wtr-lab.com/en/novel/1/x/chapter-193".into(),
                message: "the site's security check".into(),
            },
        ];
        let skipped = vec![FailedChapter {
            index: 200,
            title: "Chapter 200: Locked".into(),
            url: "https://wtr-lab.com/en/novel/1/x/chapter-200".into(),
            message: "locked behind the site's ticket system".into(),
        }];

        let report = write_failure_report(&book, "Book", &failures, &skipped).unwrap();

        // Beside the book, not inside it.
        assert_eq!(report, dir.join("Book.failed.txt"));
        let text = std::fs::read_to_string(&report).unwrap();
        let text = text.trim_start_matches('\u{FEFF}');
        assert!(text.contains("عدد الفصول الناقصة: 2"));
        assert!(text.contains("عدد الفصول المتخطّاة: 1"));
        assert!(text.contains("الفصل 192: Chapter 192: Death of Taotian League elder"));
        assert!(text.contains("chapter-193"));
        assert!(text.contains("the site's security check"));
        assert!(text.contains("الفصل 200: Chapter 200: Locked"));
        // A placeholder sentence must never be written into the book itself.
        assert!(!text.contains("This chapter could not be downloaded"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cache_entries_respect_cleaning_options() {
        let dir = std::env::temp_dir().join(format!("webtoepub-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chapter = ChapterInfo {
            index: 1,
            url: "https://example.com/novel/x/chapter-1".into(),
            title: "Chapter 1".into(),
        };
        let store = ImageStore::new();
        let mut config = Config::default();
        config.cache_dir = Some(dir.clone());
        save_cached_chapter(
            &dir,
            &chapter,
            "Chapter 1",
            "<p>Body.</p>",
            &store,
            0,
            &config,
        );

        let mut loaded = ImageStore::new();
        assert!(load_cached_chapter(&dir, &chapter, &mut loaded, &config).is_some());

        // Resuming with a different image setting must re-download instead of
        // reusing a body cleaned under the old setting.
        config.no_images = true;
        assert!(load_cached_chapter(&dir, &chapter, &mut loaded, &config).is_none());

        config.no_images = false;
        config.remove_author_notes = true;
        assert!(load_cached_chapter(&dir, &chapter, &mut loaded, &config).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
