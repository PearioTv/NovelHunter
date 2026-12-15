#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use webtoepub::pipeline::{self, ChapterInfo, Config, OutputFormat, Progress, Summary};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterDto {
    index: usize,
    title: String,
    url: String,
}

impl From<&ChapterInfo> for ChapterDto {
    fn from(chapter: &ChapterInfo) -> Self {
        Self {
            index: chapter.index,
            title: chapter.title.clone(),
            url: chapter.url.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoadRequest {
    url: String,
    toc: Option<String>,
    parser: Option<String>,
    delay: Option<u64>,
    cookies_file: Option<String>,
    cookies_text: Option<String>,
    cookie_header: Option<String>,
    user_agent: Option<String>,
    turnstile_token: Option<String>,
    /// Render challenged pages in the app's embedded WebView2 engine.
    browser_fallback: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadResult {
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
    chapters: Vec<ChapterDto>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildRequest {
    url: String,
    toc: Option<String>,
    parser: Option<String>,
    delay: Option<u64>,
    output: String,
    title: String,
    author: String,
    language: String,
    chapters: Vec<ChapterDto>,
    no_images: bool,
    remove_author_notes: bool,
    /// "epub" (default) or "txt".
    format: String,
    /// Keep finished chapters next to the output so a rerun resumes.
    resume: Option<bool>,
    cookies_file: Option<String>,
    cookies_text: Option<String>,
    cookie_header: Option<String>,
    user_agent: Option<String>,
    turnstile_token: Option<String>,
    /// Render challenged pages in the app's embedded WebView2 engine.
    browser_fallback: Option<bool>,
    /// WTR-Lab: "all" or a chapter count; spends the account's tickets.
    unlock: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildResult {
    path: String,
    chapters: usize,
    images: usize,
    seconds: f64,
    title: String,
    /// Chapters that were left out of the book because they failed.
    failed: Vec<FailedChapterDto>,
    /// Text file listing them, when there are any.
    report: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FailedChapterDto {
    index: usize,
    title: String,
    url: String,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AdapterDto {
    id: &'static str,
    label: &'static str,
}

#[tauri::command]
fn list_adapters() -> Vec<AdapterDto> {
    pipeline::adapter_catalog()
        .into_iter()
        .map(|(id, label)| AdapterDto { id, label })
        .collect()
}

#[tauri::command]
async fn load_chapters(app: AppHandle, req: LoadRequest) -> Result<LoadResult, String> {
    let handle = tauri::async_runtime::spawn_blocking(move || -> Result<LoadResult, String> {
        let mut loaded: Option<LoadResult> = None;
        let event_app = app.clone();
        let config = Config {
            url: req.url,
            toc_url: req.toc,
            adapter: req.parser,
            delay_ms: req.delay,
            list_only: true,
            cookies_file: req.cookies_file.map(std::path::PathBuf::from),
            cookies_text: req.cookies_text,
            cookie_header: req.cookie_header,
            user_agent: req.user_agent,
            turnstile_token: req.turnstile_token,
            browser_fallback: req.browser_fallback.unwrap_or(true),
            ..Default::default()
        };
        let mut on_progress = |event: Progress| {
            if let Some(payload) = progress_payload(&event) {
                let _ = event_app.emit("progress", payload);
            }
            if let Progress::Loaded {
                adapter,
                title,
                author,
                language,
                publisher,
                description,
                subjects,
                cover_url,
                status,
                views,
                readers,
                chars,
                rating,
                rating_count,
                chapters,
            } = event
            {
                loaded = Some(LoadResult {
                    adapter,
                    title,
                    author,
                    language,
                    publisher,
                    description,
                    subjects,
                    cover_url,
                    status,
                    views,
                    readers,
                    chars,
                    rating,
                    rating_count,
                    chapters: chapters.iter().map(ChapterDto::from).collect(),
                });
            }
        };
        pipeline::run(&config, &mut on_progress).map_err(|err| format!("{err:#}"))?;
        loaded.ok_or_else(|| "لم يتم العثور على فصول في هذه الصفحة.".to_string())
    });
    handle.await.map_err(|err| err.to_string())?
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CoverRequest {
    url: String,
    output: String,
    referer: Option<String>,
    cookies_file: Option<String>,
    cookies_text: Option<String>,
    cookie_header: Option<String>,
    user_agent: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CoverFetchRequest {
    url: String,
    referer: Option<String>,
    cookies_file: Option<String>,
    cookies_text: Option<String>,
    cookie_header: Option<String>,
    user_agent: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CoverData {
    data_url: String,
    mime: String,
    bytes: usize,
}

fn fetch_cover_bytes(
    url: &str,
    referer: Option<&str>,
    cookies_file: Option<&str>,
    cookies_text: Option<&str>,
    cookie_header: Option<&str>,
    user_agent: Option<&str>,
) -> Result<(Vec<u8>, String), String> {
    let mut client = webtoepub::http::HttpClient::client_from_sources(
        0,
        user_agent,
        cookies_file.map(std::path::Path::new),
        cookies_text,
        cookie_header,
    )
    .map_err(|err| format!("{err:#}"))?;
    let (bytes, reported) = client
        .fetch_bytes(url, referer)
        .map_err(|err| format!("{err:#}"))?;
    let mime = image_mime(&bytes, reported.as_deref());
    Ok((bytes, mime))
}

/// Trust the server's image content type, otherwise sniff the first bytes.
fn image_mime(bytes: &[u8], reported: Option<&str>) -> String {
    if let Some(reported) = reported {
        let mime = reported.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        if mime.starts_with("image/") {
            return mime;
        }
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg".to_string()
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png".to_string()
    } else if bytes.starts_with(b"GIF8") {
        "image/gif".to_string()
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp".to_string()
    } else {
        "image/jpeg".to_string()
    }
}

/// Fetch the cover once for display in the app (data URL, no remote hotlink).
#[tauri::command]
async fn fetch_cover(req: CoverFetchRequest) -> Result<CoverData, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<CoverData, String> {
        let (bytes, mime) = fetch_cover_bytes(
            &req.url,
            req.referer.as_deref(),
            req.cookies_file.as_deref(),
            req.cookies_text.as_deref(),
            req.cookie_header.as_deref(),
            req.user_agent.as_deref(),
        )?;
        let encoded = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        };
        Ok(CoverData {
            data_url: format!("data:{mime};base64,{encoded}"),
            mime,
            bytes: bytes.len(),
        })
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Download the story cover and write it to the path chosen in the save dialog.
#[tauri::command]
async fn save_cover(req: CoverRequest) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        let (bytes, _) = fetch_cover_bytes(
            &req.url,
            req.referer.as_deref(),
            req.cookies_file.as_deref(),
            req.cookies_text.as_deref(),
            req.cookie_header.as_deref(),
            req.user_agent.as_deref(),
        )?;
        if let Some(parent) = std::path::Path::new(&req.output).parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        std::fs::write(&req.output, bytes).map_err(|err| err.to_string())?;
        Ok(req.output)
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
async fn build_epub(app: AppHandle, req: BuildRequest) -> Result<BuildResult, String> {
    let handle = tauri::async_runtime::spawn_blocking(move || -> Result<BuildResult, String> {
        let chapters: Vec<ChapterInfo> = req
            .chapters
            .iter()
            .map(|chapter| ChapterInfo {
                index: chapter.index,
                url: chapter.url.clone(),
                title: chapter.title.clone(),
            })
            .collect();
        let config = Config {
            url: req.url,
            toc_url: req.toc,
            adapter: req.parser,
            delay_ms: req.delay,
            output: Some(std::path::PathBuf::from(&req.output)),
            title: Some(req.title.clone()),
            author: Some(req.author.clone()),
            language: Some(req.language.clone()),
            chapter_override: Some(chapters),
            no_images: req.no_images,
            remove_author_notes: req.remove_author_notes,
            format: output_format_from_str(&req.format),
            cache_dir: if req.resume.unwrap_or(false) {
                Some(std::path::PathBuf::from(&req.output).with_extension("cache"))
            } else {
                None
            },
            cookies_file: req.cookies_file.map(std::path::PathBuf::from),
            cookies_text: req.cookies_text,
            cookie_header: req.cookie_header,
            user_agent: req.user_agent,
            turnstile_token: req.turnstile_token,
            browser_fallback: req.browser_fallback.unwrap_or(true),
            unlock: req.unlock.and_then(|value| {
                let value = value.trim().to_string();
                if value.is_empty() || value.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(value)
                }
            }),
            ..Default::default()
        };
        let event_app = app.clone();
        let mut on_progress = |event: Progress| {
            if let Some(payload) = progress_payload(&event) {
                let _ = event_app.emit("progress", payload);
            }
        };
        let summary: Summary =
            pipeline::run(&config, &mut on_progress).map_err(|err| format!("{err:#}"))?;
        Ok(BuildResult {
            path: summary
                .path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            chapters: summary.chapters,
            images: summary.images,
            seconds: summary.elapsed_ms as f64 / 1000.0,
            title: summary.title,
            failed: summary
                .failed
                .iter()
                .chain(summary.skipped.iter())
                .map(|failure| FailedChapterDto {
                    index: failure.index,
                    title: failure.title.clone(),
                    url: failure.url.clone(),
                    message: failure.message.clone(),
                })
                .collect(),
            report: summary
                .report
                .as_ref()
                .map(|path| path.display().to_string()),
        })
    });
    handle.await.map_err(|err| err.to_string())?
}

fn progress_payload(event: &Progress) -> Option<serde_json::Value> {
    match event {
        Progress::Log(message) => Some(serde_json::json!({
            "kind": "log",
            "message": message,
        })),
        Progress::ChapterStarted {
            index,
            total,
            title,
        } => Some(serde_json::json!({
            "kind": "chapterStarted",
            "index": index,
            "total": total,
            "title": title,
        })),
        Progress::ChapterDone {
            index,
            total,
            ok,
            message,
        } => Some(serde_json::json!({
            "kind": "chapterDone",
            "index": index,
            "total": total,
            "ok": ok,
            "message": message,
        })),
        Progress::Finished(summary) => Some(serde_json::json!({
            "kind": "finished",
            "path": summary.path.as_ref().map(|path| path.display().to_string()),
            "chapters": summary.chapters,
            "images": summary.images,
            "seconds": summary.elapsed_ms as f64 / 1000.0,
            "failed": summary.failed.len(),
            "report": summary.report.as_ref().map(|path| path.display().to_string()),
        })),
        Progress::Loaded { .. } => None,
    }
}

#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
    let path = std::path::PathBuf::from(path);
    let folder = path
        .parent()
        .map(|parent| parent.to_path_buf())
        .unwrap_or(path.clone());
    std::process::Command::new("explorer")
        .arg(folder.as_os_str())
        .spawn()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

const WTR_LOGIN_LABEL: &str = "wtr-login";

/// Open the real WTR-Lab sign-in or challenge page inside the app.  The window
/// uses the same User-Agent as the downloader, so any `cf_clearance` cookie
/// created by Cloudflare is tied to the exact UA the downloader will send.
#[tauri::command]
async fn open_wtr_login(app: AppHandle, url: Option<String>) -> Result<(), String> {
    let target = match url {
        Some(raw) => {
            let parsed = tauri::Url::parse(raw.trim()).map_err(|err| err.to_string())?;
            let host = parsed.host_str().unwrap_or_default();
            let allowed = host == "wtr-lab.com" || host.ends_with(".wtr-lab.com");
            if parsed.scheme() != "https" || !allowed {
                return Err("only https://wtr-lab.com pages can be opened here".to_string());
            }
            parsed
        }
        None => {
            tauri::Url::parse("https://wtr-lab.com/en/auth/login").map_err(|err| err.to_string())?
        }
    };

    if let Some(window) = app.get_webview_window(WTR_LOGIN_LABEL) {
        let _ = window.show();
        let _ = window.set_focus();
        let nav_window = window.clone();
        std::thread::spawn(move || {
            let _ = nav_window.navigate(target);
        });
        return Ok(());
    }

    let window = tauri::WebviewWindowBuilder::new(
        &app,
        WTR_LOGIN_LABEL,
        tauri::WebviewUrl::App("login.html".into()),
    )
    .title("WTR-Lab — تسجيل الدخول")
    .inner_size(1000.0, 780.0)
    .user_agent(webtoepub::http::USER_AGENT)
    .build()
    .map_err(|err| err.to_string())?;
    // Start with a tiny local page (so the window opens instantly and the UI
    // does not hang), then navigate to the requested WTR-Lab page.
    let nav_window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let _ = nav_window.navigate(target);
    });
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WtrLoginCookies {
    cookie: String,
    cookie_names: Vec<String>,
    signed_in: bool,
}

/// Read the cookies of the in-app WTR-Lab window, including HttpOnly session
/// cookies.  Called repeatedly by the UI while the user signs in; once the
/// session cookie appears the UI fills the cookie field automatically.
#[tauri::command]
async fn capture_wtr_cookies(app: AppHandle) -> Result<WtrLoginCookies, String> {
    let window = app
        .get_webview_window(WTR_LOGIN_LABEL)
        .ok_or_else(|| "نافذة تسجيل الدخول غير مفتوحة.".to_string())?;
    let url = tauri::Url::parse("https://wtr-lab.com/").map_err(|err| err.to_string())?;
    let cookies = window.cookies_for_url(url).map_err(|err| err.to_string())?;
    let mut parts: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut signed_in = false;
    for cookie in &cookies {
        let name = cookie.name().to_string();
        if name.is_empty() {
            continue;
        }
        if name.to_ascii_lowercase().contains("session_token")
            || name.to_ascii_lowercase().contains("better-auth")
        {
            signed_in = true;
        }
        names.push(name.clone());
        parts.push(format!("{}={}", name, cookie.value()));
    }
    Ok(WtrLoginCookies {
        cookie: parts.join("; "),
        cookie_names: names,
        signed_in,
    })
}

#[tauri::command]
fn open_browser(url: String) -> Result<(), String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http(s) links can be opened".to_string());
    }
    #[cfg(windows)]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    command.spawn().map(|_| ()).map_err(|err| err.to_string())
}

#[tauri::command]
fn open_file(path: String) -> Result<(), String> {
    std::process::Command::new("cmd")
        .args(["/C", "start", "", &path])
        .spawn()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

fn output_format_from_str(value: &str) -> OutputFormat {
    if value.eq_ignore_ascii_case("txt") {
        OutputFormat::Txt
    } else {
        OutputFormat::Epub
    }
}

fn main() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // The downloader renders inside the app's own WebView2: a second,
        // off-screen WebView2 window driven over DevTools.  No Edge or Chrome
        // window is ever started.
        .setup(|app| {
            if let Err(err) = webtoepub::embedded::start_renderer(app.handle(), "embedded-session") {
                eprintln!("embedded renderer: {err}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_adapters,
            load_chapters,
            fetch_cover,
            save_cover,
            build_epub,
            reveal_path,
            open_file,
            open_browser,
            open_wtr_login,
            capture_wtr_cookies
        ])
        .run(tauri::generate_context!());
    // The embedded renderer belongs to the app window and closes with it; this
    // only detaches the DevTools session.
    webtoepub::browser::shutdown();
    result.expect("error while running Novel Hunter");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_output_format() {
        assert_eq!(output_format_from_str("txt"), OutputFormat::Txt);
        assert_eq!(output_format_from_str("TXT"), OutputFormat::Txt);
        assert_eq!(output_format_from_str("epub"), OutputFormat::Epub);
        assert_eq!(output_format_from_str(""), OutputFormat::Epub);
    }
}
