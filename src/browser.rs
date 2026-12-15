//! Silent renderer for sites that only reveal their text after their own
//! JavaScript (Cloudflare Turnstile, client rendering) has run.
//!
//! A plain HTTP client cannot execute the challenge script, so WTR-Lab answers
//! `requireTurnstile` forever.  The app therefore renders the chapter page in
//! its **own embedded WebView2 engine** -- the same engine that draws the Tauri
//! UI -- on a second, invisible window.  Nothing else is installed or started:
//! no Edge, no Chrome, no Playwright, no Node.
//!
//! A persistent profile keeps the WTR-Lab session (and its `cf_clearance`
//! cookie) between runs, so the challenge is solved once, not for every
//! chapter.
//!
//! The page is driven over the DevTools protocol by a small built-in
//! WebSocket client, which gives the renderer two things a one-shot
//! `--dump-dom` cannot:
//!
//! * the account cookies pasted into the app are injected before every
//!   navigation, so the renderer reads the same signed-in session as the HTTP
//!   client instead of an anonymous page;
//! * one warm window serves the whole run, so a chapter costs a navigation
//!   rather than a renderer start.
//!
//! The security check is also handled here without asking the user anything:
//! the window sits outside every monitor (so its fingerprint is a real,
//! GPU-backed browser's, but no window is ever shown), the Turnstile widget is
//! clicked through the DevTools input pipeline when it appears, and the
//! resulting cookie stays in the profile for later chapters and later runs.
//!
//! `browser-session` / `browser-login` are the old external-browser profiles and
//! are only used when the opt-in `NOVELHUNTER_BROWSER=external` mode is on; the
//! normal path uses `embedded-session`.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

/// Name of the folder inside `%LOCALAPPDATA%` that holds the browser profile.
const PROFILE_FOLDER: &str = "NovelHunter";
const PROFILE_NAME: &str = "browser-profile";

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|value| !value.as_os_str().is_empty())
}

/// Candidate Chromium executables, most preferred first.  Edge is present on
/// every supported Windows install; Chrome is accepted for users who removed it.
fn browser_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if cfg!(windows) {
        for base in [
            env_path("ProgramFiles(x86)"),
            env_path("ProgramFiles"),
            env_path("LOCALAPPDATA"),
        ]
        .into_iter()
        .flatten()
        {
            candidates.push(
                base.join("Microsoft")
                    .join("Edge")
                    .join("Application")
                    .join("msedge.exe"),
            );
            candidates.push(
                base.join("Google")
                    .join("Chrome")
                    .join("Application")
                    .join("chrome.exe"),
            );
        }
    } else {
        for path in [
            "/usr/bin/microsoft-edge",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ] {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates
}

/// The browser executable used for the fallback, if one is installed.
pub fn browser_executable() -> Option<PathBuf> {
    browser_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// Folder of the persistent profile shared by the sign-in window and the
/// headless downloads.  Keeping it outside the app's bundle lets the user
/// inspect or delete the session like any other browser profile.
pub fn profile_dir() -> Result<PathBuf> {
    let base = env_path("LOCALAPPDATA")
        .or_else(|| env_path("XDG_DATA_HOME"))
        .or_else(|| env_path("HOME").map(|home| home.join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(PROFILE_FOLDER).join(PROFILE_NAME);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating the browser profile at {}", dir.display()))?;
    Ok(dir)
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW: do not flash a console when the headless browser runs.
    command.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

/// Keep the off-screen window out of the taskbar.
///
/// A real (non-headless) window is what makes the site's checker pass, but a
/// visible taskbar button would still tell the user that a browser is running.
/// Marking a top-level window as a tool window removes it from the taskbar, so
/// the download is completely invisible.  Best effort: if the window has not
/// been created yet, the caller retries; any failure is ignored.
#[cfg(windows)]
fn hide_from_taskbar(pid: u32) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, SW_HIDE,
        SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    struct Search {
        pid: u32,
        found: u32,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut owner = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, std::ptr::addr_of_mut!(owner)) };
        if owner != search.pid {
            return 1;
        }
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let style = (style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style as isize);
            // Windows only re-reads the style when it (re)shows the window.
            ShowWindow(hwnd, SW_HIDE);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        search.found += 1;
        1
    }

    for _ in 0..60 {
        let mut search = Search { pid, found: 0 };
        unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
        if search.found > 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(not(windows))]
fn hide_from_taskbar(_pid: u32) {}

/// Open the sign-in profile in a visible window so the user can sign in or
/// solve a Cloudflare challenge once.  The window is seeded with the account
/// cookies the app already holds, so it opens already signed in.
pub fn open_profile_window(url: &str, cookie_header: Option<&str>) -> Result<()> {
    let profile = login_profile_dir()?;
    let mut live = Live::start(&profile, WindowMode::Visible)?;
    live.set_cookies(url, cookie_header)?;
    live.call("Page.navigate", json!({ "url": url }))?;
    // Closing the DevTools socket leaves the window open: the user signs in or
    // clicks the challenge and closes it when done.  (A forgotten `Live` must
    // not run its `Drop`, which would terminate the browser.)
    std::mem::forget(live);
    Ok(())
}

/// What the caller is waiting for on the rendered page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    /// A reader page: wait until the site's own script has printed the text.
    Chapter,
    /// Any other document (a novel page, a JSON endpoint): wait until it has
    /// loaded.  The document URL is part of the check so the previous page's
    /// "complete" state is never mistaken for the new one.
    Document,
}

/// Port of the app's own embedded WebView2 renderer.
///
/// When the desktop app hosts a hidden WebView2 window, the fallback drives
/// *that* browser instead of starting Edge/Chrome: same engine, but no separate
/// browser, no extra process of its own and nothing outside the app.
static EMBEDDED_PORT: Mutex<Option<u16>> = Mutex::new(None);

/// Use the embedded WebView2 on `port` for every later render.
///
/// The app calls this once the hidden window is up; the renderer then never
/// launches an external browser.
pub fn use_embedded_renderer(port: u16) {
    let mut guard = EMBEDDED_PORT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(port);
}

/// The embedded renderer's port, if the app registered one.
pub fn embedded_renderer() -> Option<u16> {
    *EMBEDDED_PORT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// True when an external Edge/Chrome window is allowed (opt-in only).
fn external_browser_allowed() -> bool {
    matches!(
        std::env::var("NOVELHUNTER_BROWSER").as_deref(),
        Ok("external") | Ok("edge") | Ok("chrome")
    )
}

/// Render `url` and return the final DOM as HTML.
///
/// The browser is driven over the DevTools protocol instead of `--dump-dom`
/// for two reasons:
///
/// * the account cookies the user pasted into the app are injected into the
///   browser before every navigation, so the fallback reads exactly the same
///   signed-in session as the HTTP client (an anonymous window only ever shows
///   the sign-in page);
/// * one warm browser is reused for the whole run, so a chapter costs a
///   navigation instead of a full browser start.
///
/// The browser is the app's own embedded WebView2 when one was registered
/// (see [`use_embedded_renderer`]); an external Edge/Chrome is only started
/// when the caller explicitly opts in.
///
/// `budget_ms` is how long to wait for the page to render its content.
/// `timeout_ms` is the hard wall-clock limit for the whole render.
pub fn render_dom(
    url: &str,
    cookie_header: Option<&str>,
    budget_ms: u64,
    timeout_ms: u64,
    mode: RenderMode,
) -> Result<String> {
    let budget = budget_ms.min(timeout_ms);
    let mut guard = LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        let started = match embedded_renderer() {
            Some(port) => Live::attach_embedded(port),
            None if external_browser_allowed() => Live::launch(),
            None => Err(anyhow!(
                "the embedded WebView2 renderer is not running; the desktop app (or the command-line host) has to start it first"
            )),
        };
        match started {
            Ok(live) => *guard = Some(live),
            Err(err) => {
                // The DevTools session could not start (rare: a locked profile
                // or a browser build without remote debugging).  Fall back to a
                // one-shot `--dump-dom`, which needs no protocol at all.
                if std::env::var_os("NOVELHUNTER_BROWSER_DEBUG").is_some() {
                    eprintln!("  browser session unavailable: {err:#}");
                }
                if external_browser_allowed() {
                    return dump_dom(url, &err, budget, timeout_ms);
                }
                return Err(err);
            }
        }
    }
    let mut live = guard.take().expect("session was just created");
    match live.render(url, cookie_header, budget, timeout_ms, mode) {
        Ok(dom) => {
            *guard = Some(live);
            Ok(dom)
        }
        Err(err) => {
            // The session may be wedged (crashed tab, closed window, stalled
            // frame).  Drop it so the next chapter starts from a clean browser.
            *guard = None;
            Err(err)
        }
    }
}

/// Close the warm browser session, if one is running.
///
/// The session lives in a `static`, and Rust never runs destructors for
/// statics, so without this call the off-screen browser would keep running (and
/// keep the profile locked) after the app has exited.
pub fn shutdown() {
    let mut guard = LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    drop(guard.take());
}

/// Last-resort renderer that needs no DevTools: a single headless process that
/// prints the DOM.  It cannot carry the account cookies, which is why it is
/// only used when the protocol session cannot start at all.
fn dump_dom(url: &str, cause: &anyhow::Error, budget_ms: u64, timeout_ms: u64) -> Result<String> {
    let executable = browser_executable()
        .ok_or_else(|| anyhow!("no Microsoft Edge or Google Chrome installation was found"))?;
    let profile = profile_dir()?;
    if let Some(dom) = launch_and_dump(&executable, &profile, url, budget_ms, timeout_ms)? {
        return Ok(dom);
    }
    // No output at all means another Edge process already owns this profile:
    // the new process handed the URL to that window and exited.  Copy the
    // session into a snapshot and render from that, so an open WTR-Lab window
    // never stops a download.
    let snapshot = refresh_snapshot(&profile)?;
    if let Some(dom) = launch_and_dump(&executable, &snapshot, url, budget_ms, timeout_ms)? {
        return Ok(dom);
    }
    Err(anyhow!(
        "the browser returned an empty page for {url}; the DevTools session also failed to start ({cause:#}). Close every WTR-Lab browser window opened from the app and retry."
    ))
}

// ---------------------------------------------------------------------------
// DevTools session
// ---------------------------------------------------------------------------

/// Folder of the profile the headless session runs in.  It is separate from the
/// sign-in profile: the session takes its cookies from the app, so it never
/// needs to be logged in by hand.
const SESSION_PROFILE_NAME: &str = "browser-session";

/// The single warm browser shared by every render of this run.
static LIVE: Mutex<Option<Live>> = Mutex::new(None);

fn session_profile_dir() -> Result<PathBuf> {
    app_profile_dir(SESSION_PROFILE_NAME)
}

/// Profile of the visible sign-in window.  Separate from the session profile so
/// the window can stay open while the download keeps rendering in the
/// background session.
const LOGIN_PROFILE_NAME: &str = "browser-login";

fn login_profile_dir() -> Result<PathBuf> {
    app_profile_dir(LOGIN_PROFILE_NAME)
}

fn app_profile_dir(name: &str) -> Result<PathBuf> {
    let base = env_path("LOCALAPPDATA")
        .or_else(|| env_path("XDG_DATA_HOME"))
        .or_else(|| env_path("HOME").map(|home| home.join(".local").join("share")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(PROFILE_FOLDER).join(name);
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("creating the browser profile at {}", dir.display()))?;
    Ok(dir)
}

/// WebView2 keeps its own profile format, so the embedded renderer never
/// reuses the Edge/Chrome folder: `browser-session` belongs to the old
/// external browser and would only confuse the embedded engine.
pub fn renderer_data_dir(name: &str) -> Result<PathBuf> {
    app_profile_dir(name)
}

/// Switches the embedded WebView2 needs to behave like a real, visible
/// Chromium while it sits outside every monitor.
///
/// `--remote-debugging-port` is how a second WebView2 (inside the same app)
/// hands the hidden page to the downloader without any browser window.
pub fn renderer_browser_args(port: u16) -> String {
    format!(
        "--remote-debugging-port={port} \
         --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --disable-background-timer-throttling \
         --disable-renderer-backgrounding \
         --disable-backgrounding-occluded-windows \
         --disable-blink-features=AutomationControlled \
         --mute-audio"
    )
}

/// A localhost port that is free right now, used for the embedded renderer's
/// DevTools endpoint.
pub fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .context("reserving a port for the embedded renderer")?;
    let port = listener
        .local_addr()
        .context("reading the reserved port")?
        .port();
    drop(listener);
    Ok(port)
}

struct Live {
    /// The browser process this session started, when it started one.  The
    /// embedded WebView2 renderer belongs to the app, so it is never killed
    /// here: closing it would remove the app's own window.
    child: Option<Child>,
    ws: Ws,
    /// DevTools session of the page this client drives (flattened target).
    session: String,
    id: u64,
    /// How many times the security widget was clicked in this session.
    clicks: u32,
    /// When the widget was last clicked, for throttling.
    last_click: Option<Instant>,
}

/// How the browser window is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowMode {
    /// A genuine, GPU-backed window placed outside every monitor.  The site
    /// sees a normal browser (which is what its check is looking for) while the
    /// user sees nothing at all.
    Offscreen,
    /// A normal window, used only by the manual "open WTR-Lab browser" button.
    Visible,
}

/// The site answered with its own anti-bot check instead of the chapter.  The
/// check is normally driven to completion inside the browser; this error only
/// remains for the rare case where the widget demands a visual puzzle.
#[derive(Debug)]
struct ChallengeRequired;

impl std::fmt::Display for ChallengeRequired {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the site is asking for its security check")
    }
}

impl std::error::Error for ChallengeRequired {}

impl Drop for Live {
    fn drop(&mut self) {
        // The embedded renderer is the app's own window: detaching is enough.
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = cdp_request(&mut self.ws, 0, None, "Browser.close", json!({}));
        for _ in 0..30 {
            match child.try_wait() {
                Ok(Some(_)) => return,
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Live {
    fn launch() -> Result<Live> {
        let profile = session_profile_dir()?;
        Self::start(&profile, WindowMode::Offscreen)
    }

    /// Attach to the app's hidden WebView2 window instead of starting a browser.
    fn attach_embedded(port: u16) -> Result<Live> {
        let (ws, session) = attach_embedded_page(port)?;
        Ok(Live {
            child: None,
            ws,
            session,
            id: 10,
            clicks: 0,
            last_click: None,
        })
    }

    fn start(profile: &Path, mode: WindowMode) -> Result<Live> {
        let executable = browser_executable()
            .ok_or_else(|| anyhow!("no Microsoft Edge or Google Chrome installation was found"))?;
        // A lock left by a crashed run would make the new process hand the
        // navigation to the dead instance and never open a DevTools port.
        for name in [
            "SingletonLock",
            "SingletonCookie",
            "SingletonSocket",
            "lockfile",
            "DevToolsActivePort",
        ] {
            let _ = std::fs::remove_file(profile.join(name));
        }
        let mut command = Command::new(&executable);
        command
            .arg("--disable-extensions")
            .arg("--disable-background-networking")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-search-engine-choice-screen")
            // A real browser session is the whole point of the fallback.
            .arg("--disable-blink-features=AutomationControlled")
            .arg("--remote-debugging-port=0")
            .arg("--remote-allow-origins=*")
            .arg("--window-size=1280,900")
            .arg("--disk-cache-size=1048576")
            .arg("--mute-audio")
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match mode {
            // `-32000` is Chromium's own "nowhere" position: the window is a
            // fully realised, visible-to-the-page browser that no monitor ever
            // shows.
            WindowMode::Offscreen => {
                command.arg("--window-position=-32000,-32000");
            }
            WindowMode::Visible => {}
        }
        hide_console(&mut command);
        let mut child = command
            .spawn()
            .with_context(|| format!("launching {}", executable.display()))?;
        if mode == WindowMode::Offscreen {
            // A real window is required for the site's checker, but it must not
            // leave a taskbar button behind.
            hide_from_taskbar(child.id());
        }

        // Any failure between the spawn and a usable session must not leave an
        // orphan browser behind: it would keep the profile locked and every
        // later attempt would silently hand its navigation to the dead window.
        let attached = wait_for_devtools_port(profile, child.id()).and_then(attach);
        let (ws, session) = match attached {
            Ok(attached) => attached,
            Err(err) => {
                if child.try_wait().ok().flatten().is_none() {
                    let _ = child.kill();
                }
                let _ = child.wait();
                return Err(err);
            }
        };
        Ok(Live {
            child: Some(child),
            ws,
            session,
            id: 10,
            clicks: 0,
            last_click: None,
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let id = self.id;
        // A page-level DevTools socket (the embedded renderer) has no flattened
        // session: its commands address the page directly.
        let session = if self.session.is_empty() {
            None
        } else {
            Some(self.session.clone())
        };
        cdp_request(&mut self.ws, id, session.as_deref(), method, params)
    }

    /// Run an expression in the page and return its value.
    fn evaluate(&mut self, expression: &str) -> Result<Value> {
        let result = self.call(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
        )?;
        if let Some(exception) = result.get("exceptionDetails") {
            let text = exception
                .get("exception")
                .and_then(|value| value.get("description"))
                .and_then(Value::as_str)
                .or_else(|| exception.get("text").and_then(Value::as_str))
                .unwrap_or("the page script failed");
            bail!("the page script failed: {text}");
        }
        Ok(result
            .get("result")
            .and_then(|value| value.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// Copy the app's `Cookie:` header into the browser for `url`'s host.
    fn set_cookies(&mut self, url: &str, cookie_header: Option<&str>) -> Result<()> {
        let header = match cookie_header {
            Some(header) if !header.trim().is_empty() => header,
            _ => return Ok(()),
        };
        let origin = match url::Url::parse(url) {
            Ok(parsed) => format!("{}://{}/", parsed.scheme(), parsed.host_str().unwrap_or("")),
            Err(_) => "https://wtr-lab.com/".to_string(),
        };
        let mut cookies = Vec::new();
        for part in header.split(';') {
            let part = part.trim();
            let (name, value) = match part.split_once('=') {
                Some(pair) => pair,
                None => continue,
            };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            // Cloudflare's own cookies belong to the browser that earned them:
            // re-injecting a stale `cf_clearance` would invalidate the browser's
            // fresh one.
            if name.eq_ignore_ascii_case("cf_clearance")
                || name.eq_ignore_ascii_case("__cf_bm")
                || name.eq_ignore_ascii_case("cf_chl_2")
            {
                continue;
            }
            cookies.push(json!({
                "name": name,
                "value": value,
                "url": origin,
                "path": "/",
                "secure": true,
                "sameSite": "None",
            }));
        }
        if cookies.is_empty() {
            return Ok(());
        }
        self.call("Network.setCookies", json!({ "cookies": cookies }))?;
        Ok(())
    }

    fn render(
        &mut self,
        url: &str,
        cookie_header: Option<&str>,
        budget_ms: u64,
        timeout_ms: u64,
        mode: RenderMode,
    ) -> Result<String> {
        let started = Instant::now();
        // Everything below shares one deadline, so a stubborn security check
        // can never stretch a single chapter past the caller's budget.
        let deadline = started + Duration::from_millis(timeout_ms.max(budget_ms));
        self.set_cookies(url, cookie_header)
            .context("injecting the account cookies into the browser")?;
        self.call("Page.navigate", json!({ "url": url }))?;

        // The reader page fetches its text after its own scripts (and possibly a
        // security check) have run, so poll instead of guessing a delay: a warm
        // browser is usually done in well under a second.
        let span = left(deadline).min(Duration::from_millis(budget_ms.max(5_000)));
        let mut last = self.poll(span, url, mode)?;

        if !last.ready(url, mode) && last.blocked() {
            // The site's "unusual reading activity" gate.  Passing it is done
            // entirely from inside the page: wait for the Turnstile widget to
            // mount, click it like a person would, and let the site verify.
            // No window is shown and nobody is asked for anything.
            if std::env::var_os("NOVELHUNTER_BROWSER_DEBUG").is_some() {
                eprintln!("  the site asks for its security check; solving it inside the browser");
            }
            self.pass_challenge(url, cookie_header, deadline)?;
            let span = left(deadline).min(Duration::from_secs(15));
            last = self.poll(span, url, mode)?;
        }

        if !last.ready(url, mode) {
            if last.blocked() {
                return Err(anyhow::Error::new(ChallengeRequired)).with_context(|| {
                    format!("WTR-Lab: {url} answered with its security check: {}", last.text)
                });
            }
            let detail = if last.text.is_empty() {
                "the page is still loading".to_string()
            } else {
                format!("the page says: {}", last.text)
            };
            bail!(
                "WTR-Lab: the browser did not render {url} within {} ms ({detail})",
                started.elapsed().as_millis()
            );
        }

        let html = self
            .evaluate("document.documentElement.outerHTML")?
            .as_str()
            .map(str::to_owned)
            .unwrap_or_default();
        if let Some(path) = std::env::var_os("NOVELHUNTER_BROWSER_DUMP") {
            let _ = std::fs::write(path, &html);
        }
        if html.trim().is_empty() {
            bail!("the browser returned an empty page for {url}");
        }
        Ok(html)
    }

    /// Poll the page until it shows content or `span` runs out.  While the site
    /// is showing its check, the widget is clicked whenever it appears.
    fn poll(&mut self, span: Duration, url: &str, mode: RenderMode) -> Result<PageState> {
        let deadline = Instant::now() + span;
        let mut last = self.page_state()?;
        while !last.ready(url, mode) {
            if Instant::now() >= deadline {
                break;
            }
            if last.blocked() {
                self.click_security_widget()?;
            }
            std::thread::sleep(Duration::from_millis(200));
            last = self.page_state()?;
        }
        Ok(last)
    }

    /// Click the Turnstile checkbox when it is on screen.  Chromium hit-tests
    /// the coordinates, so the click reaches the cross-origin widget exactly as
    /// a user's mouse would.  Clicks are throttled so a slow widget is not
    /// hammered.
    fn click_security_widget(&mut self) -> Result<()> {
        if let Some(at) = self.last_click
            && at.elapsed() < Duration::from_millis(2_500)
        {
            return Ok(());
        }
        let raw = self
            .evaluate(
                r#"(() => {
                    // The widget may be injected inside a shadow root, so walk
                    // those too instead of only the light DOM.
                    const all = [];
                    const walk = (root) => {
                        for (const el of root.querySelectorAll('*')) {
                            if (el.shadowRoot) walk(el.shadowRoot);
                            all.push(el);
                        }
                    };
                    walk(document);
                    let token = null;
                    let rect = null;
                    for (const el of all) {
                        if (el.tagName === 'INPUT' && el.name === 'cf-turnstile-response') token = el;
                        if (el.tagName !== 'IFRAME' || rect) continue;
                        const src = el.getAttribute('src') || '';
                        if (!src.includes('challenges.cloudflare.com')) continue;
                        const r = el.getBoundingClientRect();
                        if (r.width < 60 || r.height < 24) continue;
                        rect = { x: r.left, y: r.top, w: r.width, h: r.height };
                    }
                    const value = token && typeof token.value === 'string' ? token.value : '';
                    return JSON.stringify({ token: value.length, rect });
                })()"#,
            )?
            .as_str()
            .map(str::to_owned)
            .unwrap_or_default();
        let probe: WidgetProbe = serde_json::from_str(&raw).unwrap_or_default();
        // A non-empty token means Turnstile already verified; the site only has
        // to finish its own request.
        if probe.token > 20 {
            self.last_click = Some(Instant::now());
            return Ok(());
        }
        let Some(rect) = probe.rect.filter(|rect| rect.w > 60.0 && rect.h > 24.0) else {
            return Ok(());
        };
        // The checkbox sits at the left of the widget; later attempts try the
        // middle in case the layout is the compact one.
        let (x, y) = if self.clicks % 2 == 0 {
            (
                rect.x + (rect.w * 0.1).clamp(18.0, 40.0),
                rect.y + rect.h / 2.0,
            )
        } else {
            (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
        };
        self.clicks += 1;
        self.last_click = Some(Instant::now());
        if std::env::var_os("NOVELHUNTER_BROWSER_DEBUG").is_some() {
            eprintln!(
                "    clicking the security widget at ({x:.0}, {y:.0}) inside a {:.0}x{:.0} frame",
                rect.w, rect.h
            );
        }
        // Approach the box with a small movement first: a press out of nowhere
        // is what a bot looks like.
        self.call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x - 18.0, "y": y - 9.0, "button": "none", "buttons": 0 }),
        )?;
        self.call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0 }),
        )?;
        self.call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1 }),
        )?;
        std::thread::sleep(Duration::from_millis(70));
        self.call(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1 }),
        )?;
        Ok(())
    }

    /// Drive the site's security gate to completion: first inline, then on its
    /// own challenge page (the link the dialog offers), and finally back on the
    /// chapter, which by then loads because the browser earned the cookie.
    fn pass_challenge(
        &mut self,
        url: &str,
        cookie_header: Option<&str>,
        deadline: Instant,
    ) -> Result<()> {
        if !self
            .wait_out_challenge(left(deadline).min(Duration::from_secs(30)))?
            .blocked()
        {
            return Ok(());
        }
        if let Some(href) = self.challenge_href()? {
            if std::env::var_os("NOVELHUNTER_BROWSER_DEBUG").is_some() {
                eprintln!("    opening the site's challenge page: {href}");
            }
            self.call("Page.navigate", json!({ "url": href }))?;
            let _ = self.wait_out_challenge(left(deadline))?;
        }
        // Whether or not the challenge page redirected by itself, return to the
        // chapter with the cookies the browser now holds.
        let _ = self.set_cookies(url, cookie_header);
        self.call("Page.navigate", json!({ "url": url }))?;
        Ok(())
    }

    /// Stay on the page while it shows the check, clicking the widget, and
    /// return as soon as the check is gone (or `span` runs out).
    fn wait_out_challenge(&mut self, span: Duration) -> Result<PageState> {
        let deadline = Instant::now() + span;
        let mut last = self.page_state()?;
        while last.blocked() {
            if Instant::now() >= deadline {
                break;
            }
            self.click_security_widget()?;
            std::thread::sleep(Duration::from_millis(200));
            last = self.page_state()?;
        }
        Ok(last)
    }

    /// Resolve the dialog's "open the challenge in a new page" link, if shown.
    fn challenge_href(&mut self) -> Result<Option<String>> {
        let value = self.evaluate(
            r#"(() => {
                const link = document.querySelector('a[href*="/profile/challenge"]');
                if (!link) return null;
                try { return new URL(link.getAttribute('href'), location.href).href; }
                catch (error) { return null; }
            })()"#,
        )?;
        Ok(value.as_str().map(str::to_owned))
    }

    fn page_state(&mut self) -> Result<PageState> {
        let raw = self
            .evaluate(
                r#"(() => {
                    const body = document.body;
                    const text = body ? body.innerText : '';
                    return JSON.stringify({
                        lines: document.querySelectorAll('.chapter-body .wtr-line').length,
                        pre: document.querySelector('pre') !== null,
                        ready: document.readyState,
                        // Only the gate's own wording is matched: a wider
                        // pattern would fire on a novel's prose ("sign in")
                        // that merely happens to be on the page.
                        blocked: /security check required|unusual reading activity|loading security challenge|complete the security check|verify you are human/i.test(text),
                        href: location.href,
                        text: text.replace(/\s+/g, ' ').trim().slice(0, 240),
                    });
                })()"#,
            )?
            .as_str()
            .map(str::to_owned)
            .unwrap_or_default();
        Ok(serde_json::from_str::<PageState>(&raw).unwrap_or_default())
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct PageState {
    #[serde(default)]
    lines: u64,
    #[serde(default)]
    pre: bool,
    #[serde(default)]
    ready: String,
    #[serde(default)]
    blocked: bool,
    #[serde(default)]
    href: String,
    #[serde(default)]
    text: String,
}

impl PageState {
    /// True once the page has settled with what the caller asked for.  A page
    /// that is showing the site's security check is never "ready", even if it
    /// has settled.
    fn ready(&self, url: &str, mode: RenderMode) -> bool {
        match mode {
            RenderMode::Chapter => {
                self.lines > 0 || (self.pre && self.settled_at(url) && !self.blocked())
            }
            RenderMode::Document => self.settled_at(url) && !self.blocked(),
        }
    }

    /// The new document has committed (the URL belongs to the requested site)
    /// and finished loading.  Without the URL check, the previous page's
    /// "complete" state would be returned right after `Page.navigate`.
    fn settled_at(&self, url: &str) -> bool {
        self.ready == "complete" && same_site(&self.href, url)
    }

    /// True when the page is the site's own anti-bot check rather than the
    /// chapter.  It can clear by itself (an interactive Turnstile usually
    /// verifies without a click in a real browser), so the caller keeps
    /// polling until the budget is spent.
    fn blocked(&self) -> bool {
        self.blocked
    }
}

/// Time still available before `deadline`, never negative.
fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

/// Whether two URLs are the same site (host), tolerating a `www.` prefix and
/// in-site redirects.
fn same_site(href: &str, target: &str) -> bool {
    let host = |value: &str| {
        value
            .trim()
            .to_ascii_lowercase()
            .trim_start_matches("www.")
            .to_string()
    };
    let (Ok(rendered), Ok(wanted)) = (url::Url::parse(href), url::Url::parse(target)) else {
        return false;
    };
    match (rendered.host_str(), wanted.host_str()) {
        (Some(left), Some(right)) => host(left) == host(right),
        _ => false,
    }
}

/// Geometry and state of the site's security widget.
#[derive(Debug, Default, serde::Deserialize)]
struct WidgetProbe {
    /// Length of the Turnstile response token (0 when not verified yet).
    #[serde(default)]
    token: u64,
    #[serde(default)]
    rect: Option<WidgetRect>,
}

#[derive(Debug, serde::Deserialize)]
struct WidgetRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Attach to the app's embedded WebView2 renderer.
///
/// Unlike a browser started for the fallback, the embedded window already owns
/// its page.  So the session either drives that page directly through its
/// DevTools URL, or attaches to it through the browser-level endpoint; no tab
/// is ever created (`Target.createTarget` is not part of WebView2's subset and
/// would open an unwanted window).
fn attach_embedded_page(port: u16) -> Result<(Ws, String)> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .context("building the DevTools client")?;
    let list_url = format!("http://127.0.0.1:{port}/json/list");
    let version_url = format!("http://127.0.0.1:{port}/json/version");
    // WebView2 creates its environment and controller asynchronously; the port
    // can take several seconds to answer on a cold start.
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut last_error: Option<anyhow::Error> = None;
    loop {
        let page_ws = client
            .get(&list_url)
            .send()
            .and_then(|response| response.text())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|targets| {
                targets
                    .as_array()?
                    .iter()
                    .find(|target| target.get("type").and_then(Value::as_str) == Some("page"))?
                    .get("webSocketDebuggerUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        if let Some(page_ws) = page_ws {
            match attach_page_socket(&page_ws) {
                Ok(attached) => return Ok(attached),
                Err(err) => last_error = Some(err),
            }
        }
        let browser_ws = client
            .get(&version_url)
            .send()
            .and_then(|response| response.text())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("webSocketDebuggerUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        if let Some(browser_ws) = browser_ws {
            match attach_embedded_target(&browser_ws) {
                Ok(attached) => return Ok(attached),
                Err(err) => last_error = Some(err),
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(last_error.unwrap_or_else(|| {
        anyhow!("the embedded WebView2 renderer did not open its DevTools port ({port})")
    }))
}

/// Drive a single page through its own DevTools URL (no flattened session).
fn attach_page_socket(ws_url: &str) -> Result<(Ws, String)> {
    let mut ws = Ws::connect(ws_url)?;
    std::thread::sleep(Duration::from_millis(150));
    cdp_request(&mut ws, 1, None, "Page.enable", json!({}))?;
    cdp_request(&mut ws, 2, None, "Network.enable", json!({}))?;
    Ok((ws, String::new()))
}

/// Attach to the page that already exists in the embedded browser.  Creating a
/// target is only attempted when the browser reports no page at all.
fn attach_embedded_target(ws_url: &str) -> Result<(Ws, String)> {
    let mut ws = Ws::connect(ws_url)?;
    std::thread::sleep(Duration::from_millis(150));
    let targets = cdp_request(&mut ws, 1, None, "Target.getTargets", json!({}))?;
    let existing = targets
        .get("targetInfos")
        .and_then(Value::as_array)
        .and_then(|infos| {
            infos
                .iter()
                .find(|info| info.get("type").and_then(Value::as_str) == Some("page"))
        })
        .and_then(|info| info.get("targetId").and_then(Value::as_str))
        .map(str::to_owned);
    let target_id = match existing {
        Some(id) => id,
        None => {
            let created = cdp_request(
                &mut ws,
                2,
                None,
                "Target.createTarget",
                json!({ "url": "about:blank" }),
            )?;
            created
                .get("targetId")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("the embedded browser created no page to drive"))?
                .to_string()
        }
    };
    let attached = cdp_request(
        &mut ws,
        3,
        None,
        "Target.attachToTarget",
        json!({ "targetId": target_id, "flatten": true }),
    )?;
    let session = attached
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the embedded browser refused to attach to its page"))?
        .to_string();
    cdp_request(&mut ws, 4, Some(&session), "Page.enable", json!({}))?;
    cdp_request(&mut ws, 5, Some(&session), "Network.enable", json!({}))?;
    Ok((ws, session))
}

/// Connect to the browser's DevTools endpoint and attach to a page.
/// Chromium accepts the WebSocket as soon as its port is up -- before it has
/// registered a tab to drive -- so this retries until the browser is ready.
fn attach(port: u16) -> Result<(Ws, String)> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .context("building the DevTools client")?;
    let version_url = format!("http://127.0.0.1:{port}/json/version");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut last_error: Option<anyhow::Error> = None;
    loop {
        let ws_url = client
            .get(&version_url)
            .send()
            .and_then(|response| response.text())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("webSocketDebuggerUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        if let Some(ws_url) = ws_url {
            match attach_browser(&ws_url) {
                Ok(attached) => return Ok(attached),
                Err(err) => last_error = Some(err),
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(last_error.unwrap_or_else(|| anyhow!("the browser did not accept a DevTools connection")))
}

/// Create a tab through the browser-level connection and return the socket plus
/// the flattened session that drives that tab.
fn attach_browser(ws_url: &str) -> Result<(Ws, String)> {
    let mut ws = Ws::connect(ws_url)?;
    std::thread::sleep(Duration::from_millis(200));
    let target = cdp_request(
        &mut ws,
        1,
        None,
        "Target.createTarget",
        json!({ "url": "about:blank" }),
    )?;
    let target_id = target
        .get("targetId")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the browser created no tab to drive"))?;
    let attached = cdp_request(
        &mut ws,
        2,
        None,
        "Target.attachToTarget",
        json!({ "targetId": target_id, "flatten": true }),
    )?;
    let session = attached
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the browser refused to attach to its tab"))?
        .to_string();
    cdp_request(&mut ws, 3, Some(&session), "Page.enable", json!({}))?;
    cdp_request(&mut ws, 4, Some(&session), "Network.enable", json!({}))?;
    Ok((ws, session))
}

/// One request/response round trip on an open DevTools socket.  `session`
/// selects the tab; `None` addresses the browser itself.
fn cdp_request(
    ws: &mut Ws,
    id: u64,
    session: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value> {
    let mut message = json!({ "id": id, "method": method, "params": params });
    if let Some(session) = session {
        message["sessionId"] = Value::from(session);
    }
    ws.send(&message)?;
    loop {
        let reply = ws.recv()?;
        if reply.get("id").and_then(Value::as_u64) == Some(id) {
            if let Some(error) = reply.get("error") {
                bail!(
                    "the browser rejected {method}: {}",
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                );
            }
            return Ok(reply.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// Wait for Chromium to write the port it picked into `DevToolsActivePort`.
fn wait_for_devtools_port(profile: &Path, pid: u32) -> Result<u16> {
    let file = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(text) = std::fs::read_to_string(&file)
            && let Some(port) = text.lines().next().and_then(|line| line.trim().parse().ok())
        {
            return Ok(port);
        }
        if Instant::now() >= deadline {
            bail!("the browser did not open its DevTools port (process {pid})");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}


// ---------------------------------------------------------------------------
// Minimal WebSocket client (the DevTools protocol transport)
// ---------------------------------------------------------------------------

/// A blocking RFC 6455 client: one text message at a time, no extensions.
/// The DevTools protocol only needs text frames, so this stays small and keeps
/// the app free of an extra dependency.
struct Ws {
    stream: TcpStream,
}

impl Ws {
    fn connect(ws_url: &str) -> Result<Ws> {
        let parsed = url::Url::parse(ws_url)
            .with_context(|| format!("parsing the DevTools URL {ws_url}"))?;
        let host = parsed.host_str().unwrap_or("127.0.0.1").to_string();
        let port = parsed.port().unwrap_or(80);
        let path = if parsed.path().is_empty() {
            "/"
        } else {
            parsed.path()
        }
        .to_string();
        let stream = TcpStream::connect((host.as_str(), port))
            .with_context(|| format!("connecting to the browser at {host}:{port}"))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(90)))
            .context("setting the DevTools read timeout")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(30)))
            .context("setting the DevTools write timeout")?;
        stream
            .set_nodelay(true)
            .context("configuring the DevTools socket")?;
        let mut ws = Ws { stream };
        ws.handshake(&host, port, &path)?;
        Ok(ws)
    }

    fn handshake(&mut self, host: &str, port: u16, path: &str) -> Result<()> {
        use base64::Engine as _;
        let key = base64::engine::general_purpose::STANDARD
            .encode(uuid::Uuid::new_v4().as_bytes());
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        self.stream
            .write_all(request.as_bytes())
            .context("sending the DevTools handshake")?;
        if std::env::var_os("NOVELHUNTER_BROWSER_DEBUG").is_some() {
            eprintln!("    ws request: {request:?}");
        }
        let mut response = Vec::new();
        let mut byte = [0u8; 1];
        while response.len() < 8192 {
            self.stream
                .read_exact(&mut byte)
                .context("reading the DevTools handshake")?;
            response.push(byte[0]);
            if response.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let head = String::from_utf8_lossy(&response);
        if std::env::var_os("NOVELHUNTER_BROWSER_DEBUG").is_some() {
            eprintln!("    ws response: {head:?}");
        }
        if !head.starts_with("HTTP/1.1 101") {
            bail!(
                "the browser refused the DevTools connection: {}",
                head.lines().next().unwrap_or("no status line")
            );
        }
        Ok(())
    }

    fn send(&mut self, value: &Value) -> Result<()> {
        let text = serde_json::to_vec(value).context("encoding a DevTools message")?;
        self.write_frame(0x1, &text)
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        // Client frames are always masked, so the mask bit is part of the
        // length field.
        let length = payload.len();
        if length < 126 {
            frame.push(0x80 | length as u8);
        } else if length <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
        let mask = uuid::Uuid::new_v4().into_bytes();
        frame.extend_from_slice(&mask[..4]);
        for (index, byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[index % 4]);
        }
        self.stream
            .write_all(&frame)
            .context("sending a DevTools frame")
    }

    /// Read the next complete text message.  Control frames are answered or
    /// skipped; a close frame ends the session.
    fn recv(&mut self) -> Result<Value> {
        let mut message = Vec::new();
        loop {
            let (fin, opcode, payload) = self.read_frame()?;
            match opcode {
                0x1 | 0x0 => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return serde_json::from_slice(&message)
                            .context("decoding a DevTools message");
                    }
                }
                0x8 => bail!("the browser closed the DevTools connection"),
                0x9 => self.write_frame(0xA, &payload)?,
                // Pong and anything unknown: ignore.
                _ => {}
            }
        }
    }

    fn read_frame(&mut self) -> Result<(bool, u8, Vec<u8>)> {
        let mut header = [0u8; 2];
        self.stream
            .read_exact(&mut header)
            .context("reading a DevTools frame header")?;
        let fin = header[0] & 0x80 != 0;
        let opcode = header[0] & 0x0f;
        let masked = header[1] & 0x80 != 0;
        let mut length = u64::from(header[1] & 0x7f);
        if length == 126 {
            let mut extended = [0u8; 2];
            self.stream
                .read_exact(&mut extended)
                .context("reading a DevTools frame length")?;
            length = u64::from(u16::from_be_bytes(extended));
        } else if length == 127 {
            let mut extended = [0u8; 8];
            self.stream
                .read_exact(&mut extended)
                .context("reading a DevTools frame length")?;
            length = u64::from_be_bytes(extended);
        }
        // A rendered page can be large, but a single frame of hundreds of
        // megabytes means the stream is out of sync.
        if length > 256 * 1024 * 1024 {
            bail!("the browser announced an impossible frame ({length} bytes)");
        }
        let mut mask = [0u8; 4];
        if masked {
            self.stream
                .read_exact(&mut mask)
                .context("reading a DevTools frame mask")?;
        }
        let mut payload = vec![0u8; length as usize];
        self.stream
            .read_exact(&mut payload)
            .context("reading a DevTools frame body")?;
        if masked {
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[index % 4];
            }
        }
        Ok((fin, opcode, payload))
    }
}

/// Name of the profile copy used when the main profile is already open.
const SNAPSHOT_NAME: &str = "browser-profile-snapshot";
fn copy_if_exists(from: &Path, to: &Path) {
    if from.is_file() {
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::copy(from, to);
    }
}

/// Copy the parts of the main profile that carry the WTR-Lab session into a
/// separate directory.  Chromium refuses to share one `--user-data-dir`
/// between two processes, but the cookies (and the key that decrypts them) can
/// simply be duplicated.
fn refresh_snapshot(profile: &Path) -> Result<PathBuf> {
    let dest = profile.with_file_name(SNAPSHOT_NAME);
    std::fs::create_dir_all(dest.join("Default").join("Network"))
        .with_context(|| format!("creating the browser snapshot at {}", dest.display()))?;
    // A stale singleton/lock from an earlier run would make Edge hand the
    // navigation to that dead instance and print nothing.
    for name in ["SingletonLock", "SingletonCookie", "SingletonSocket", "lockfile"] {
        let _ = std::fs::remove_file(dest.join(name));
    }
    // `Local State` holds the DPAPI-wrapped key Chromium uses to decrypt the
    // cookie database, so it must be copied together with the cookies.
    copy_if_exists(&profile.join("Local State"), &dest.join("Local State"));
    for name in ["Preferences", "Secure Preferences"] {
        copy_if_exists(
            &profile.join("Default").join(name),
            &dest.join("Default").join(name),
        );
    }
    // Cookies live in Default\Network on current Edge; older builds use
    // Default directly.  Drop the previous copy first so a stale WAL cannot
    // corrupt the new database.
    for sub in [Some("Network"), None] {
        let src = match sub {
            Some(sub) => profile.join("Default").join(sub),
            None => profile.join("Default"),
        };
        let out = match sub {
            Some(sub) => dest.join("Default").join(sub),
            None => dest.join("Default"),
        };
        for name in ["Cookies", "Cookies-journal", "Cookies-wal"] {
            let _ = std::fs::remove_file(out.join(name));
            copy_if_exists(&src.join(name), &out.join(name));
        }
    }
    Ok(dest)
}

/// Launch the browser once and return its dumped DOM.  `None` means the
/// process printed nothing, which is what Chromium does when it hands the
/// navigation to an instance that already owns the profile.
fn launch_and_dump(
    executable: &Path,
    profile: &Path,
    url: &str,
    budget_ms: u64,
    timeout_ms: u64,
) -> Result<Option<String>> {
    let mut command = Command::new(executable);
    command
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--disable-extensions")
        .arg("--disable-background-networking")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-search-engine-choice-screen")
        // Do not advertise the automation flag: a real browser session is the
        // whole point of this fallback.
        .arg("--disable-blink-features=AutomationControlled")
        // Snapshots are reused for every chapter; keep them from growing.
        .arg("--disk-cache-size=1048576")
        .arg(format!("--user-data-dir={}", profile.display()))
        // Cloudflare binds `cf_clearance` to the User-Agent, so the headless
        // browser must present exactly the same UA as the downloader.
        .arg(format!("--user-agent={}", crate::http::USER_AGENT))
        .arg(format!("--virtual-time-budget={budget_ms}"))
        .arg("--dump-dom")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    hide_console(&mut command);

    let mut child = command
        .spawn()
        .with_context(|| format!("launching {}", executable.display()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("the browser produced no stdout pipe"))?;
    // Read concurrently: a rendered page is far larger than a pipe buffer, so
    // the browser would block forever if we waited before draining stdout.
    let reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        buffer
    });

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                bail!("the browser did not finish rendering {url} within {timeout_ms} ms");
            }
            Err(err) => {
                let _ = child.kill();
                let _ = reader.join();
                return Err(err).context("waiting for the browser");
            }
        }
    }

    let bytes = reader
        .join()
        .map_err(|_| anyhow!("the browser output reader panicked"))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}
