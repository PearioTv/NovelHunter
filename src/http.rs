//! HTTP layer: one blocking client with cookies, a browser-like User-Agent,
//! retries, polite throttling and charset-aware HTML decoding.

use std::path::Path;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use reqwest::cookie::{CookieStore, Jar};
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE, COOKIE, REFERER};

pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct CookieEntry {
    pub domain: String,
    pub path: String,
    pub name: String,
    pub value: String,
    #[allow(dead_code)]
    pub secure: bool,
}

pub struct HttpClient {
    client: Client,
    delay: Duration,
    last_request: Instant,
    cookies: Vec<CookieEntry>,
    cookie_header: Option<String>,
    /// Hosts the raw `Cookie:` header is allowed to travel to.  Parsed
    /// cookies are scoped by their own domain; a pasted header has no domain,
    /// so without this it would be sent to every image CDN as well.
    cookie_header_scope: Option<String>,
    /// Cookies set by the server (Set-Cookie), including any verification
    /// cookie.  Merged into the manually built header so they survive even
    /// though we send our own `Cookie:` header.
    cookie_jar: Arc<Jar>,
    /// One-shot Cloudflare Turnstile token supplied by the user.  Sites that
    /// require a challenge accept it once, then remember the session.
    turnstile_token: Option<String>,
    /// Allow the WTR-Lab adapter to render challenged chapters in a real
    /// (headless) browser instead of giving up.
    browser_fallback: bool,
    /// Set once the browser fallback has proven necessary for this run, so the
    /// remaining chapters skip the doomed API request entirely.
    browser_mode: bool,
    /// Set after the browser was tried and could not read a chapter.  Launching
    /// it again for every remaining chapter would add minutes per chapter
    /// without ever succeeding, so the run stops trying.
    browser_failed: bool,
    /// The reason the browser fallback was switched off, shown to every later
    /// chapter so the user sees one clear cause instead of "it was disabled".
    browser_failure: Option<String>,
}

pub struct Fetched {
    pub body: String,
    pub final_url: url::Url,
}

impl HttpClient {
    pub fn new(delay_ms: u64) -> Result<Self> {
        Self::with_options(delay_ms, USER_AGENT, Vec::new(), None)
    }

    pub fn with_options(
        delay_ms: u64,
        user_agent: &str,
        cookies: Vec<CookieEntry>,
        cookie_header: Option<String>,
    ) -> Result<Self> {
        let cookie_jar = Arc::new(Jar::default());
        let client = Client::builder()
            .user_agent(user_agent)
            .cookie_provider(cookie_jar.clone())
            .redirect(reqwest::redirect::Policy::limited(10))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .gzip(true)
            .brotli(true)
            .deflate(true)
            .build()
            .context("building HTTP client")?;
        Ok(Self {
            client,
            delay: Duration::from_millis(delay_ms),
            last_request: Instant::now() - Duration::from_secs(3600),
            cookies,
            cookie_header,
            cookie_header_scope: None,
            cookie_jar,
            turnstile_token: None,
            browser_fallback: true,
            // Debugging aid: force the browser path from the first chapter, so
            // the rendering code can be exercised without waiting for a
            // challenge (set NOVELHUNTER_FORCE_BROWSER=1).
            browser_mode: std::env::var_os("NOVELHUNTER_FORCE_BROWSER").is_some(),
            browser_failed: false,
            browser_failure: None,
        })
    }

    /// Build a client from the same cookie sources the GUI submits (cookie
    /// file, pasted export, raw header).  Used for one-off requests such as
    /// saving the cover image without running the whole pipeline.
    pub fn client_from_sources(
        delay_ms: u64,
        user_agent: Option<&str>,
        cookies_file: Option<&Path>,
        cookies_text: Option<&str>,
        cookie_header: Option<&str>,
    ) -> Result<HttpClient> {
        let mut cookies = match cookies_file {
            Some(path) => load_cookies_file(path)?,
            None => Vec::new(),
        };
        let mut header = cookie_header.and_then(normalize_cookie_header);

        if let Some(raw) = cookie_header {
            let raw = raw.trim();
            if looks_like_json_cookies(raw) || looks_like_netscape(raw) {
                cookies.extend(parse_cookie_export(raw));
                header = None;
            }
        }

        if let Some(text) = cookies_text {
            let text = text.trim();
            if !text.is_empty() {
                if looks_like_netscape(text) || looks_like_json_cookies(text) {
                    cookies.extend(parse_cookie_export(text));
                } else if let Some(parsed) = normalize_cookie_header(text) {
                    header = Some(match header {
                        Some(existing) if !existing.trim().is_empty() => {
                            format!("{}; {}", existing.trim_end_matches(';'), parsed)
                        }
                        _ => parsed,
                    });
                }
            }
        }

        HttpClient::with_options(
            delay_ms,
            user_agent.unwrap_or(USER_AGENT),
            cookies,
            header,
        )
    }

    /// Enable or disable the real-browser fallback (enabled by default).
    pub fn set_browser_fallback(&mut self, enabled: bool) {
        self.browser_fallback = enabled;
    }

    pub fn browser_fallback(&self) -> bool {
        self.browser_fallback && !self.browser_failed
    }

    /// Remember that the browser could not read a chapter, so the rest of this
    /// run does not spend up to two minutes per chapter retrying it.  The
    /// reason is kept so every later chapter reports the real cause instead of
    /// a generic "the fallback was switched off".
    pub fn mark_browser_failed(&mut self, reason: &str) {
        self.browser_failed = true;
        if self.browser_failure.is_none() {
            // One short line, so every later chapter can quote it without
            // turning its own error into a page of text.
            let line = reason.lines().next().unwrap_or(reason).trim();
            let mut short: String = line.chars().take(240).collect();
            if short.len() < line.len() {
                short.push('…');
            }
            self.browser_failure = Some(short);
        }
    }

    /// Why the browser fallback was switched off during this run, if it was.
    pub fn browser_failure(&self) -> Option<&str> {
        self.browser_failure.as_deref()
    }

    /// True once a chapter had to be rendered in the browser.  The WTR-Lab
    /// adapter then stops asking the API, which would keep answering with the
    /// same challenge for every chapter.
    pub fn browser_mode(&self) -> bool {
        self.browser_mode
    }

    pub fn set_browser_mode(&mut self) {
        self.browser_mode = true;
    }

    /// Store a Turnstile token that an adapter may consume once.
    pub fn set_turnstile_token(&mut self, token: Option<String>) {
        self.turnstile_token = token
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty());
    }

    /// Take the user-supplied Turnstile token.  Tokens are single-use, so the
    /// caller consumes it rather than sending it with every request.
    pub fn take_turnstile_token(&mut self) -> Option<String> {
        self.turnstile_token.take()
    }

    /// Cookie names available for diagnostics (never their values).
    pub fn cookie_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .cookies
            .iter()
            .map(|cookie| cookie.name.clone())
            .collect();
        if let Some(header) = &self.cookie_header {
            names.extend(
                header
                    .split(';')
                    .filter_map(|pair| pair.split('=').next())
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string),
            );
        }
        names.sort();
        names.dedup();
        names
    }

    /// The exact `Cookie:` value the HTTP client would send to `url`.  The
    /// browser fallback injects it, so the browser sees the same signed-in
    /// session as the HTTP requests.
    pub fn cookie_header(&self, url: &str) -> Option<String> {
        self.cookie_header_for(url)
    }

    /// Restrict the raw `Cookie:` header to one host and its subdomains.
    /// Called by the pipeline with the story page's host.
    pub fn set_cookie_scope(&mut self, scope: Option<&str>) {
        self.cookie_header_scope = scope
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(|scope| scope.trim_start_matches('.').to_ascii_lowercase());
    }

    fn cookie_header_for(&self, raw_url: &str) -> Option<String> {
        let parsed = url::Url::parse(raw_url).ok()?;
        let host = parsed.host_str()?.to_ascii_lowercase();
        let is_https = parsed.scheme() == "https";
        let path = parsed.path();
        let mut pairs: Vec<(String, String)> = Vec::new();
        for cookie in &self.cookies {
            let domain = cookie.domain.trim_start_matches('.').to_ascii_lowercase();
            if domain.is_empty() {
                // A raw-header file has no domain; keep it on the story host
                // instead of every image CDN we touch.
                if let Some(scope) = &self.cookie_header_scope {
                    if !host_matches(&host, scope) {
                        continue;
                    }
                }
            } else if !host_matches(&host, &domain) {
                continue;
            }
            if cookie.secure && !is_https {
                continue;
            }
            if !cookie_path_matches(path, &cookie.path) {
                continue;
            }
            // Browsers may export the same cookie from several paths.  Keep
            // one value per name, with the later (usually more specific)
            // entry winning instead of sending duplicate names.
            if let Some(existing) = pairs.iter_mut().find(|(name, _)| *name == cookie.name) {
                existing.1 = cookie.value.clone();
            } else {
                pairs.push((cookie.name.clone(), cookie.value.clone()));
            }
        }
        if let Some(extra) = &self.cookie_header {
            let allowed = match &self.cookie_header_scope {
                Some(scope) => host_matches(&host, scope),
                None => true,
            };
            if allowed {
                merge_cookie_pairs(&mut pairs, extra);
            }
        }
        // `Set-Cookie` values stored by reqwest (e.g. a Turnstile verification
        // cookie) win over the exported snapshot, which may be stale.
        if let Some(header) = self.cookie_jar.cookies(&parsed) {
            if let Ok(text) = header.to_str() {
                merge_cookie_pairs(&mut pairs, text);
            }
        }
        if pairs.is_empty() {
            None
        } else {
            Some(
                pairs
                    .into_iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        }
    }

    pub fn set_delay(&mut self, delay_ms: u64) {
        self.delay = Duration::from_millis(delay_ms);
    }

    pub fn delay_ms(&self) -> u64 {
        self.delay.as_millis() as u64
    }

    fn throttle(&mut self) {
        let elapsed = self.last_request.elapsed();
        if elapsed < self.delay {
            sleep(self.delay - elapsed);
        }
        self.last_request = Instant::now();
    }

    fn send(&mut self, url: &str, referer: Option<&str>) -> Result<Response> {
        let mut last_error: Option<anyhow::Error> = None;
        for attempt in 0..3 {
            self.throttle();
            let mut request = self
                .client
                .get(url)
                .header(ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8")
                .header(ACCEPT_LANGUAGE, "en-US,en;q=0.9");
            // Some WAFs answer 403 to a Referer that is not the page itself, or
            // to browser hints that do not match their idea of a navigation.
            // Each retry sends fewer of those headers.
            match attempt {
                0 => {
                    request = request
                        .header("Sec-Fetch-Dest", "document")
                        .header("Sec-Fetch-Mode", "navigate")
                        .header("Sec-Fetch-Site", "same-origin")
                        .header("Upgrade-Insecure-Requests", "1");
                    if let Some(referer) = referer {
                        request = request.header(REFERER, referer);
                    }
                }
                1 => {
                    request = request
                        .header("Sec-Fetch-Dest", "document")
                        .header("Sec-Fetch-Mode", "navigate")
                        .header("Sec-Fetch-Site", "none")
                        .header("Upgrade-Insecure-Requests", "1");
                }
                _ => {}
            }
            if let Some(cookies) = self.cookie_header_for(url) {
                request = request.header(COOKIE, cookies);
            }
            match request.send() {
                Ok(response) => {
                    let status = response.status();
                    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                        last_error = Some(anyhow!("HTTP {status} for {url}"));
                        if attempt < 2 {
                            sleep(Duration::from_secs(2 + attempt as u64 * 2));
                            continue;
                        }
                    }
                    // Cloudflare often answers 403 for a few seconds while it
                    // throttles a client; the header-slimming retries above
                    // usually clear it.
                    if status == StatusCode::FORBIDDEN && attempt < 2 {
                        last_error = Some(anyhow!("HTTP {status} for {url}"));
                        sleep(Duration::from_secs(2 + attempt as u64 * 2));
                        continue;
                    }
                    return Ok(response);
                }
                Err(err) => {
                    last_error = Some(anyhow!(err).context(format!("requesting {url}")));
                    if attempt < 2 {
                        sleep(Duration::from_secs(2 + attempt as u64 * 2));
                        continue;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("requesting {url} failed")))
    }

    pub fn fetch_html(&mut self, url: &str, referer: Option<&str>) -> Result<Fetched> {
        match self.fetch_html_http(url, referer) {
            Ok(fetched) => Ok(fetched),
            Err(err) => self.fetch_html_in_browser(url, err),
        }
    }

    fn fetch_html_http(&mut self, url: &str, referer: Option<&str>) -> Result<Fetched> {
        let response = self.send(url, referer)?;
        if !response.status().is_success() {
            let status = response.status();
            if status == StatusCode::FORBIDDEN {
                bail!(
                    "HTTP 403 for {url} — the site is blocking automated clients; export your browser cookies and pass them with the cookies option"
                );
            }
            bail!("HTTP {status} for {url}");
        }
        let final_url = response.url().clone();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = response.bytes().context("reading response body")?;
        if bytes.is_empty() {
            bail!("empty response body for {url}");
        }
        let body = decode_html(&bytes, &content_type);
        if looks_like_challenge(&body) {
            bail!(
                "the site returned an anti-bot challenge page for {url} (try again later, or use a different source)"
            );
        }
        Ok(Fetched { body, final_url })
    }

    /// Render a page in the installed browser when plain HTTP cannot get it.
    ///
    /// Some Cloudflare setups drop or challenge non-browser TLS connections for
    /// hours at a time.  The same URL loads normally in the real browser the
    /// downloader already drives, so a connect timeout or a challenge is not a
    /// dead end: the DOM is fetched through that browser and the run continues.
    fn fetch_html_in_browser(&mut self, url: &str, cause: anyhow::Error) -> Result<Fetched> {
        if !self.browser_fallback() {
            return Err(cause);
        }
        let message = format!("{cause:#}");
        // The server answered with a plain client error: there is no page to
        // render.
        if message.contains("HTTP 404") || message.contains("HTTP 410") {
            return Err(cause);
        }
        let cookies = self.cookie_header(url);
        match crate::browser::render_dom(
            url,
            cookies.as_deref(),
            25_000,
            90_000,
            crate::browser::RenderMode::Document,
        ) {
            Ok(body) => {
                // The browser proved to be the only working transport, so stop
                // wasting time on HTTP for the rest of the run.
                self.set_browser_mode();
                let final_url = url::Url::parse(url)
                    .with_context(|| format!("parsing the page URL {url}"))?;
                Ok(Fetched { body, final_url })
            }
            Err(browser_err) => Err(cause.context(format!(
                "and the browser fallback could not render it either: {browser_err:#}"
            ))),
        }
    }

    pub fn fetch_json(&mut self, url: &str, referer: Option<&str>) -> Result<serde_json::Value> {
        let fetched = self.fetch_html(url, referer)?;
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&fetched.body) {
            return Ok(value);
        }
        // A JSON endpoint rendered in the browser arrives as an HTML document
        // whose payload sits in a <pre>.
        if let Some(text) = pre_text(&fetched.body)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        {
            return Ok(value);
        }
        Err(anyhow!(
            "parsing JSON from {url}: the response is not JSON (the browser rendered an HTML page)"
        ))
    }

    /// POST a JSON body and parse the JSON response (some sites only expose
    /// their chapter text through an API endpoint).
    pub fn post_json(
        &mut self,
        url: &str,
        body: &str,
        referer: Option<&str>,
    ) -> Result<serde_json::Value> {
        let mut last_error: Option<anyhow::Error> = None;
        for attempt in 0..3 {
            self.throttle();
            let mut request = self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/json;charset=UTF-8")
                .header(ACCEPT, "application/json, text/plain, */*")
                .header(ACCEPT_LANGUAGE, "en-US,en;q=0.9")
                .header("Sec-Fetch-Dest", "empty")
                .header("Sec-Fetch-Mode", "cors")
                .header("Sec-Fetch-Site", "same-origin")
                .body(body.to_string());
            // Browsers send Origin on cross-origin-capable POSTs, and some
            // sites (including WTR-Lab's reader API) validate it.
            if let Some(origin) = origin_of(url) {
                request = request.header("Origin", origin);
            }
            if let Some(referer) = referer {
                request = request.header(REFERER, referer);
            }
            if let Some(cookies) = self.cookie_header_for(url) {
                request = request.header(COOKIE, cookies);
            }
            match request.send() {
                Ok(response) => {
                    let status = response.status();
                    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                        last_error = Some(anyhow!("HTTP {status} for {url}"));
                        if attempt < 2 {
                            sleep(Duration::from_secs(2 + attempt as u64 * 2));
                            continue;
                        }
                    }
                    if !status.is_success() {
                        bail!("HTTP {status} for {url}");
                    }
                    let bytes = response.bytes().context("reading response body")?;
                    if bytes.is_empty() {
                        bail!("empty response body for {url}");
                    }
                    let text = String::from_utf8_lossy(&bytes);
                    return serde_json::from_str(&text)
                        .with_context(|| format!("parsing JSON from {url}"));
                }
                Err(err) => {
                    last_error = Some(anyhow!(err).context(format!("requesting {url}")));
                    if attempt < 2 {
                        sleep(Duration::from_secs(2 + attempt as u64 * 2));
                        continue;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("requesting {url} failed")))
    }

    pub fn fetch_bytes(
        &mut self,
        url: &str,
        referer: Option<&str>,
    ) -> Result<(Vec<u8>, Option<String>)> {
        self.throttle();
        // Ask for formats EPUB can carry; content negotiation otherwise hands
        // back AVIF, which readers (and EPUBCheck) reject.
        let mut request = self.client.get(url).header(
            ACCEPT,
            "image/png,image/jpeg,image/webp,image/gif,image/*;q=0.8",
        );
        if let Some(referer) = referer {
            request = request.header(REFERER, referer);
        }
        if let Some(cookies) = self.cookie_header_for(url) {
            request = request.header(COOKIE, cookies);
        }
        let response = request.send().context(format!("requesting {url}"))?;
        if !response.status().is_success() {
            bail!("HTTP {} for image {url}", response.status());
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = response.bytes().context("reading image body")?.to_vec();
        if bytes.is_empty() {
            bail!("empty image body for {url}");
        }
        Ok((bytes, content_type))
    }
}

pub fn decode_html(bytes: &[u8], content_type: &str) -> String {
    let mut label: Option<String> = content_type
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("charset="))
        .map(|value| value.trim().trim_matches('"').to_string())
        .find(|value| !value.is_empty());

    if label.is_none() {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
        if let Some(idx) = head.find("charset=") {
            let tail = head[idx + 8..].trim_start_matches(['"', '\'', ' ']);
            let candidate: String = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if !candidate.is_empty() {
                label = Some(candidate);
            }
        }
    }

    let encoding = label
        .as_deref()
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    let (text, _, _) = encoding.decode(bytes);
    text.into_owned()
}

fn looks_like_challenge(body: &str) -> bool {
    // Slice on a character boundary: the first 4000 *bytes* may cut through a
    // multi-byte character (CJK pages do this all the time).
    let mut end = body.len().min(4000);
    while end > 0 && !body.is_char_boundary(end) {
        end -= 1;
    }
    let head = body[..end].to_ascii_lowercase();
    (head.contains("<title>just a moment") || head.contains("<title>making sure you're not a bot"))
        && !head.contains("chapter")
}

/// Parse a Netscape `cookies.txt` file (as exported by browser extensions).
/// True when the text looks like a browser cookie export (Netscape format).
/// Extract the text of the first `<pre>` element, undoing the minimal HTML
/// escaping a browser applies to it.  Used to read a JSON endpoint that was
/// rendered in the browser instead of fetched.
fn pre_text(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<pre")?;
    let start = lower[open..].find('>')? + open + 1;
    let end = lower[start..].find("</pre>")? + start;
    let raw = &html[start..end];
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&apos;", "'")
            .replace("&nbsp;", " ")
            .replace("&amp;", "&"),
    )
}

pub fn looks_like_netscape(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start_matches("#HttpOnly_");
        if line.starts_with('#') || line.trim().is_empty() {
            return false;
        }
        line.split('\t').count() >= 6
    })
}

/// True when the text is a JSON cookie export (Cookie-Editor, Chrome's
/// DevTools, Playwright, and most browser extensions use this shape).
pub fn looks_like_json_cookies(text: &str) -> bool {
    let text = strip_bom(text).trim_start();
    (text.starts_with('[') || text.starts_with('{'))
        && serde_json::from_str::<serde_json::Value>(text).is_ok()
}

fn strip_bom(text: &str) -> &str {
    text.trim_start_matches('\u{feff}')
}

/// Parse a Netscape `cookies.txt` export that was pasted as text.
pub fn parse_netscape_cookies(text: &str) -> Vec<CookieEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let raw = if let Some(rest) = line.strip_prefix("#HttpOnly_") {
            rest
        } else if line.starts_with('#') {
            continue;
        } else {
            line
        };
        let fields: Vec<&str> = raw.split('\t').collect();
        if fields.len() < 7 {
            continue;
        }
        let name = fields[5].trim();
        if name.is_empty() {
            continue;
        }
        out.push(CookieEntry {
            domain: fields[0].trim().to_string(),
            path: fields[2].trim().to_string(),
            name: name.to_string(),
            value: fields[6].trim().to_string(),
            secure: fields[3].trim().eq_ignore_ascii_case("TRUE"),
        });
    }
    out
}

/// Parse the JSON shapes used by browser cookie exporters.
///
/// Accepted forms include a bare array of cookie objects, `{ "cookies": [...] }`,
/// a single cookie object, and a `name: value` map.
pub fn parse_json_cookies(text: &str) -> Vec<CookieEntry> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(strip_bom(text).trim()) else {
        return Vec::new();
    };

    if let Some(array) = value.as_array() {
        return array.iter().filter_map(json_cookie_entry).collect();
    }
    if let Some(array) = value.get("cookies").and_then(|value| value.as_array()) {
        return array.iter().filter_map(json_cookie_entry).collect();
    }
    let looks_like_cookie_object = ["name", "domain", "host", "path"]
        .iter()
        .any(|field| value.get(*field).is_some());
    if looks_like_cookie_object {
        return json_cookie_entry(&value).into_iter().collect();
    }
    // `{ "session": "abc", "cf_clearance": "xyz" }` and
    // `{ "cookies": { "session": "abc" } }` exports.
    if let Some(map) = value.get("cookies").filter(|value| value.is_object()) {
        return json_cookie_map(map);
    }
    json_cookie_map(&value)
}

fn json_cookie_map(map: &serde_json::Value) -> Vec<CookieEntry> {
    let Some(object) = map.as_object() else {
        return Vec::new();
    };
    object
        .iter()
        .filter_map(|(name, value)| {
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            let (cookie_value, secure) = match value {
                serde_json::Value::String(text) => (text.clone(), false),
                serde_json::Value::Null => return None,
                serde_json::Value::Object(_) => {
                    let text = match value.get("value")? {
                        serde_json::Value::String(text) => text.clone(),
                        serde_json::Value::Null => return None,
                        other => other.to_string(),
                    };
                    let secure = value
                        .get("secure")
                        .and_then(|value| value.as_bool())
                        .unwrap_or(false);
                    (text, secure)
                }
                other => (other.to_string(), false),
            };
            Some(CookieEntry {
                domain: String::new(),
                path: "/".to_string(),
                name: name.to_string(),
                value: cookie_value,
                secure,
            })
        })
        .collect()
}

fn json_cookie_entry(value: &serde_json::Value) -> Option<CookieEntry> {
    let name = value.get("name").and_then(|value| value.as_str())?.trim();
    if name.is_empty() {
        return None;
    }
    let cookie_value = match value.get("value")? {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Null => return None,
        other => other.to_string(),
    };
    let domain = value
        .get("domain")
        .or_else(|| value.get("host"))
        .or_else(|| value.get("url"))
        .and_then(|value| value.as_str())
        .map(normalize_cookie_domain)
        .unwrap_or_default();
    let path = value
        .get("path")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .unwrap_or("/")
        .to_string();
    let secure = match value.get("secure") {
        Some(serde_json::Value::Bool(secure)) => *secure,
        Some(serde_json::Value::String(secure)) => secure.eq_ignore_ascii_case("true"),
        _ => false,
    };
    Some(CookieEntry {
        domain,
        path,
        name: name.to_string(),
        value: cookie_value,
        secure,
    })
}

fn normalize_cookie_domain(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if let Ok(parsed) = url::Url::parse(raw) {
        return parsed.host_str().unwrap_or_default().to_string();
    }
    raw.trim_start_matches('.')
        .split('/')
        .next()
        .unwrap_or(raw)
        .to_string()
}

/// Parse any supported pasted cookie export.  Raw `Cookie:` headers are
/// handled separately by [`normalize_cookie_header`].
pub fn parse_cookie_export(text: &str) -> Vec<CookieEntry> {
    let text = strip_bom(text).trim();
    if text.is_empty() {
        return Vec::new();
    }
    if looks_like_json_cookies(text) {
        parse_json_cookies(text)
    } else if looks_like_netscape(text) {
        parse_netscape_cookies(text)
    } else {
        Vec::new()
    }
}

/// Read a cookie file in Netscape, JSON, or raw-header form.
pub fn load_cookies_file(path: &Path) -> Result<Vec<CookieEntry>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading cookies file {}", path.display()))?;
    let parsed = parse_cookie_export(&text);
    if !parsed.is_empty() {
        return Ok(parsed);
    }
    // A file containing just `name=value; ...` is a raw Cookie header.
    Ok(parse_raw_cookie_header(&text))
}

pub fn load_netscape_cookies(path: &Path) -> Result<Vec<CookieEntry>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading cookies file {}", path.display()))?;
    Ok(parse_netscape_cookies(&text))
}

/// Normalise a raw `Cookie:` header value: remove the `Cookie:` prefix,
/// newlines, and a trailing semicolon.
pub fn normalize_cookie_header(text: &str) -> Option<String> {
    let mut text = strip_bom(text).trim();
    if text
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("cookie:"))
    {
        text = text[7..].trim();
    }
    let joined = text
        .lines()
        .map(|line| line.trim().trim_end_matches(';').trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    let joined = joined.trim().trim_end_matches(';').trim();
    if joined.is_empty() {
        None
    } else {
        Some(joined.to_string())
    }
}

/// Turn any supported cookie export (raw header, Netscape file, or JSON) into a
/// single `Cookie:` header value the browser can be seeded with.
pub fn cookie_header_from_text(text: &str) -> Option<String> {
    let cookies = parse_cookie_export(text);
    if !cookies.is_empty() {
        return Some(
            cookies
                .iter()
                .map(|cookie| format!("{}={}", cookie.name, cookie.value))
                .collect::<Vec<_>>()
                .join("; "),
        );
    }
    normalize_cookie_header(text)
}

fn parse_raw_cookie_header(text: &str) -> Vec<CookieEntry> {    let Some(header) = normalize_cookie_header(text) else {
        return Vec::new();
    };
    header
        .split(';')
        .filter_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            Some(CookieEntry {
                domain: String::new(),
                path: "/".to_string(),
                name: name.to_string(),
                value: value.trim().to_string(),
                secure: false,
            })
        })
        .collect()
}

fn host_matches(host: &str, domain: &str) -> bool {
    let domain = domain
        .trim()
        .trim_start_matches('.')
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if domain.is_empty() {
        return true;
    }
    let host = host.to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn cookie_path_matches(request_path: &str, cookie_path: &str) -> bool {
    let cookie_path = cookie_path.trim();
    if cookie_path.is_empty() || cookie_path == "/" {
        return true;
    }
    if !cookie_path.starts_with('/') {
        return false;
    }
    let cookie_path = cookie_path.trim_end_matches('/');
    request_path == cookie_path || request_path.starts_with(&format!("{cookie_path}/"))
}

fn merge_cookie_pairs(pairs: &mut Vec<(String, String)>, header: &str) {
    for part in header.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        pairs.retain(|(existing, _)| existing != name);
        pairs.push((name.to_string(), value.trim().to_string()));
    }
}

fn origin_of(raw_url: &str) -> Option<String> {
    let url = url::Url::parse(raw_url).ok()?;
    let host = url.host_str()?;
    match url.port() {
        Some(port) => Some(format!("{}://{host}:{port}", url.scheme())),
        None => Some(format!("{}://{host}", url.scheme())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_netscape_cookies() {
        let path =
            std::env::temp_dir().join(format!("webtoepub-cookies-{}.txt", std::process::id()));
        std::fs::write(
            &path,
            "# Netscape HTTP Cookie File\n.example.com\tTRUE\t/\tFALSE\t0\tcf_clearance\tabc\n#HttpOnly_.foo.com\tTRUE\t/\tFALSE\t0\tsession\txyz\n",
        )
        .unwrap();
        let cookies = load_netscape_cookies(&path).unwrap();
        assert_eq!(cookies.len(), 2);
        assert_eq!(cookies[0].name, "cf_clearance");
        assert_eq!(cookies[1].value, "xyz");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn reads_cookies_pasted_as_text() {
        let export =
            "# Netscape HTTP Cookie File\n.wtr-lab.com\tTRUE\t/\tTRUE\t0\tcf_clearance\tabc\n";
        assert!(looks_like_netscape(export));
        let cookies = parse_netscape_cookies(export);
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "cf_clearance");
        assert_eq!(cookies[0].value, "abc");

        // A ready-made header is not a Netscape export.
        assert!(!looks_like_netscape("cf_clearance=abc; session=xyz"));
        assert!(parse_netscape_cookies("cf_clearance=abc; session=xyz").is_empty());
    }

    #[test]
    fn reads_json_cookie_exports() {
        let export = r#"[
            {"domain": ".wtr-lab.com", "path": "/", "name": "cf_clearance", "value": "abc", "secure": true},
            {"host": "wtr-lab.com", "name": "__Secure-better-auth.session_token", "value": "tok", "secure": true}
        ]"#;
        assert!(looks_like_json_cookies(export));
        let cookies = parse_cookie_export(export);
        assert_eq!(cookies.len(), 2);
        assert_eq!(cookies[0].domain, "wtr-lab.com");
        assert_eq!(cookies[1].path, "/");
        assert_eq!(cookies[1].name, "__Secure-better-auth.session_token");
        assert!(cookies[1].secure);

        let wrapped = r#"{"cookies":[{"name":"session","value":"xyz"}]}"#;
        let cookies = parse_cookie_export(wrapped);
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "session");
        assert!(cookies[0].domain.is_empty());

        // A plain name→value map, with and without a `cookies` wrapper.
        let map = r#"{"__Secure-better-auth.session_token":"abc","cf_clearance":"xyz"}"#;
        let cookies = parse_cookie_export(map);
        assert_eq!(cookies.len(), 2);
        assert!(
            cookies
                .iter()
                .any(|cookie| cookie.name == "__Secure-better-auth.session_token"
                    && cookie.value == "abc")
        );

        let nested = r#"{"cookies":{"session":"nested"}}"#;
        let cookies = parse_cookie_export(nested);
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "session");
        assert_eq!(cookies[0].value, "nested");

        let detailed = r#"{"session":{"value":"tok2","secure":true}}"#;
        let cookies = parse_cookie_export(detailed);
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].value, "tok2");
        assert!(cookies[0].secure);
    }

    #[test]
    fn normalizes_raw_cookie_headers() {
        assert_eq!(
            normalize_cookie_header("Cookie: a=1; b=2;").unwrap(),
            "a=1; b=2"
        );
        assert_eq!(
            normalize_cookie_header("Cookie:\r\n a=1;\r\n b=2\r\n").unwrap(),
            "a=1; b=2"
        );
        assert_eq!(
            normalize_cookie_header("cookie: __Secure-better-auth.session_token=abc%2Bdef")
                .unwrap(),
            "__Secure-better-auth.session_token=abc%2Bdef"
        );
        assert!(normalize_cookie_header("   ").is_none());
    }

    #[test]
    fn cookie_header_matches_domains_paths_and_scope() {
        let mut client = HttpClient::with_options(
            0,
            USER_AGENT,
            vec![
                CookieEntry {
                    domain: ".wtr-lab.com".into(),
                    path: "/".into(),
                    name: "cf_clearance".into(),
                    value: "abc".into(),
                    secure: false,
                },
                CookieEntry {
                    domain: "wtr-lab.com".into(),
                    path: "/".into(),
                    name: "__Secure-better-auth.session_token".into(),
                    value: "tok".into(),
                    secure: true,
                },
                CookieEntry {
                    domain: "wtr-lab.com".into(),
                    path: "/api".into(),
                    name: "api_only".into(),
                    value: "1".into(),
                    secure: false,
                },
            ],
            Some("better-auth.session_token=pasted; cf_clearance=override".into()),
        )
        .unwrap();
        client.set_cookie_scope(Some("wtr-lab.com"));

        let header = client
            .cookie_header_for("https://wtr-lab.com/api/reader/get")
            .unwrap();
        assert_eq!(
            header,
            "__Secure-better-auth.session_token=tok; api_only=1; better-auth.session_token=pasted; cf_clearance=override"
        );

        // A different site gets neither parsed cookies nor the pasted header.
        assert!(
            client
                .cookie_header_for("https://example.com/api/reader/get")
                .is_none()
        );

        // The secure cookie must not be sent over plain HTTP.
        let plain = client
            .cookie_header_for("http://wtr-lab.com/api/reader/get")
            .unwrap();
        assert!(!plain.contains("__Secure-better-auth.session_token"));
        assert!(plain.contains("cf_clearance=override"));
    }

    #[test]
    fn turnstile_tokens_are_one_shot() {
        let mut client = HttpClient::new(0).unwrap();
        assert!(client.take_turnstile_token().is_none());
        client.set_turnstile_token(Some("  token-value  ".into()));
        assert_eq!(
            client.take_turnstile_token().as_deref(),
            Some("token-value")
        );
        assert!(client.take_turnstile_token().is_none());
        client.set_turnstile_token(Some("   ".into()));
        assert!(client.take_turnstile_token().is_none());
    }

    #[test]
    fn reports_cookie_names_without_values() {
        let client = HttpClient::with_options(
            0,
            USER_AGENT,
            vec![CookieEntry {
                domain: "wtr-lab.com".into(),
                path: "/".into(),
                name: "session".into(),
                value: "secret".into(),
                secure: true,
            }],
            Some("cf_clearance=xyz; session=other".into()),
        )
        .unwrap();
        assert_eq!(
            client.cookie_names(),
            vec!["cf_clearance".to_string(), "session".to_string()]
        );
    }

    #[test]
    fn merges_server_set_cookies_into_the_manual_header() {
        let client = HttpClient::new(0).unwrap();
        let base = url::Url::parse("https://wtr-lab.com/en/novel/1/x/chapter-1").unwrap();
        client
            .cookie_jar
            .add_cookie_str("turnstile_verified=yes; Path=/", &base);
        let header = client
            .cookie_header_for("https://wtr-lab.com/api/reader/get")
            .unwrap();
        assert!(header.contains("turnstile_verified=yes"));
        // Cookies from another domain stay out.
        assert!(
            client
                .cookie_header_for("https://example.com/api/reader/get")
                .is_none()
        );
    }

    #[test]
    fn decodes_meta_charset() {
        let html: &[u8] = b"<meta charset=\"windows-1252\"><p>caf\xe9</p>";
        let text = decode_html(html, "text/html");
        assert!(text.contains("caf\u{00e9}"));
    }

    #[test]
    fn reads_json_from_a_rendered_pre_element() {
        // Chromium wraps a JSON document in <pre> and escapes &, < and >.
        let html = "<html><body><pre>{\"body\":[\"a &amp; b\",\"x &lt;y&gt;\"]}</pre></body></html>";
        let text = pre_text(html).unwrap();
        assert_eq!(text, "{\"body\":[\"a & b\",\"x <y>\"]}");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["body"][1], "x <y>");
    }

    #[test]
    fn missing_pre_element_is_not_an_error() {
        assert!(pre_text("<html><body>plain</body></html>").is_none());
    }
}
