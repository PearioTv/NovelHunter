<div align="center">

<img src="icons/128x128@2x.png" width="112" alt="Novel Hunter" />

# Novel Hunter

**Turn any web novel into a clean, professional EPUB 3 — in one click.**

A Arabic-first desktop app written from scratch in **Rust**. No external browser, no Node, no scripting runtime.
A hand-written HTML/CSS engine, image pipeline and EPUB generator — all inside a single small executable.

[![Latest release](https://img.shields.io/github/v/release/PearioTv/NovelHunter?style=for-the-badge&label=latest&color=2ea44f)](https://github.com/PearioTv/NovelHunter/releases/latest)
[![License](https://img.shields.io/github/license/PearioTv/NovelHunter?style=for-the-badge&color=blue)](LICENSE)
[![Platform](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?style=for-the-badge&logo=windows&logoColor=white)]()
[![Rust](https://img.shields.io/badge/Rust-1.90%2B-CE422B?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?style=for-the-badge&logo=tauri&logoColor=white)](https://tauri.app)

[العربية](README.md) · [Download](#-download) · [Features](#-features) · [CLI](#-command-line) · [Architecture](#-architecture)

</div>

![Novel Hunter UI](screenshots/gui-loaded.png)

---

## ✨ Why Novel Hunter?

Most novel downloaders are fragile browser extensions or Python scripts that need a full environment. Novel Hunter is different:

| | |
| :-- | :-- |
| ⚡ **A real Rust engine** | No browser, no JavaScript, no Node. The DOM, CSS selector engine and EPUB writer are hand-written. |
| 🌍 **14 site adapters** | From Royal Road and Archive of Our Own to WTR-Lab and Madara — plus a generic engine for everything else. |
| 🧠 **Smart chapter numbering** | Understands that `Chapter 1430 - 630` is one chapter, and continues numbering for untitled extras. |
| 🛡️ **Automatic Cloudflare handling** | Through the app's **own embedded WebView2 renderer** — a fully invisible window, no Edge or Chrome. |
| 🧹 **Always a clean book** | Failed chapters are never replaced with placeholder text: they are omitted and reported in a sidecar file. |
| 📚 **Standards-compliant EPUB 3** | Validated with **EPUBCheck 5.2.1**: `0 errors / 0 warnings`. |
| 🪟 **New desk UI** | A floating glass dock with four tabs, the real cover with a download button, and live book stats pulled from the site. |

> **Note:** inspired by the concept of the WebToEpub extension, but rebuilt from scratch as a standalone app. Not affiliated with the original project.

---

## ⬇️ Download

Grab the latest build from **Releases**:

**https://github.com/PearioTv/NovelHunter/releases/latest**

| File | Description |
| :-- | :-- |
| `NovelHunter.exe` | **GUI** — recommended |
| `NovelHunter-cli.exe` | **Command-line** build for automation |
| `NovelHunter.ico` | Application icon |
| `README-ar.md` | Arabic guide |
| `WebView2Loader.dll` | Needed only by the GNU build (bundled in the archive) |

**Requirements:** Windows 10/11 + the **WebView2** runtime (preinstalled on Windows 11, free from Microsoft).

No installer: unzip and run `NovelHunter.exe`. The app contains no telemetry and contacts no project-owned server.

---

## 🖥️ GUI workflow

1. Paste a **novel URL** or **table-of-contents URL** into the **Source** tab on the right.
2. Click **Fetch chapters** - the site is detected automatically.
3. Edit **title / author / language** in the **Book** tab, search, or deselect chapters you don't need.
4. Use **Select range** for something like chapters 77–100 in one go.
5. Click **Build EPUB** or **Save TXT** and pick a destination.

<div align="center">
<img src="screenshots/gui-options.png" width="49%" alt="Advanced options" />
<img src="screenshots/about-dialog.png" width="49%" alt="About dialog" />
</div>

### Advanced options

- **TOC URL** when the chapter list lives on a different page.
- **Paginated indexes** — follows `?page=2`, `?paged=2`, `?toc=2`, `/page/2/`, `/2/`, `<select>` menus and “next” links.
- **Adapter override** instead of auto-detection.
- **Request delay** (800 ms default, WTR-Lab enforces 1200 ms).
- **Skip images**, **remove author notes**.
- **Resume** — downloaded chapters are kept next to the output, so a rerun continues where it stopped.
- **Images** — only EPUB-safe formats are embedded (JPEG/PNG/GIF/WebP/SVG); unsupported ones are skipped rather than corrupting the file.

### Smart chapter titles

| Title from the site | Rendered in the book |
| :-- | :-- |
| `Chapter 1430 - 630: Hongmeng Purple Qi Emerges! (Part 2)` | `Chapter 1430: Hongmeng Purple Qi Emerges! (Part 2)` |
| `Chapter 1429: Chapter 630: The Emergence of Hongmeng Purple Qi!` | `Chapter 1429: The Emergence of Hongmeng Purple Qi!` |
| `Chapter 494 - 493: Youth Performing Arts Department` | `Chapter 494: Youth Performing Arts Department` |

The first number after `Chapter` wins; duplicated numbers between `-` and `:` are dropped. Untitled extras (`Prologue`, `Side Story 3`) continue from the previous chapter.

---

## 🛡️ Embedded WebView2 renderer

Sites behind Cloudflare cannot be read by a plain HTTP client, because the challenge script must execute. Novel Hunter solves this **inside the app**:

- **No Edge, no Chrome, no external browser.** The chapter is rendered in a **second WebView2 window owned by the app** — the same engine that draws the UI, present on every Windows install — driven over the **DevTools protocol** by a WebSocket client written in this repository (no Node, no Playwright).
- **A real window, invisible:** created hidden, then moved to `-30000,-30000` and marked as a tool window. It never appears on the desktop, in the taskbar or in Alt+Tab, yet keeps a full GPU-backed fingerprint — exactly what the check looks for.
- **Your signed-in session:** the cookies you paste are injected into the renderer before every navigation.
- **One warm window per run:** a chapter costs one navigation (usually under two seconds).
- **Fully automatic:** waits for the Turnstile widget, clicks it through the input pipeline, opens the standalone challenge page if needed, then returns to the chapter. The resulting `cf_clearance` stays in the profile.
- **All requests, not just chapters:** novel page, TOC and JSON endpoints fail over to the renderer automatically.
- **Separate profile:** `%LOCALAPPDATA%\NovelHunter\embedded-session`.
- **Works in the CLI too:** the invisible window runs on the main thread while the download runs on a worker thread.

Disable it with the **“Solve Cloudflare inside the embedded WebView2 engine”** option or `--no-browser`.

---

## 🧩 Supported adapters

| ID | Sites |
| :-- | :-- |
| `freewebnovel` | FreeWebNovel and mirrors (full chapter count via AJAX) |
| `madara` | Madara / WP-Manga themes (hundreds of sites) |
| `novelfull` | NovelFull, NovelBin, NovelPing, NovelNext and mirrors |
| `novelfire` | NovelFire, NovelPhoenix (paginated index, content from `#content`) |
| `readwn` | The Readwn/WuxiaWorld family (readwn, wuxiap, fanmtl…) |
| `noblemtl` | Noblemtl-themed sites (noblemtl, daotranslate, jobnib…) |
| `lightnovelworld` | LightNovelWorld, LightNovelPub, NovelPub, WebNovelPub |
| `royalroad` | Royal Road |
| `scribblehub` | Scribble Hub |
| `ao3` | Archive of Our Own (works and series) |
| `fanfiction` | FanFiction.net and FictionPress |
| `wordpress` | Common WordPress/Blogspot blogs |
| `wtrlab` | WTR-Lab (chapter list and text from the site's JSON API) |
| `generic` | Any other site via index discovery and text-density extraction |

<details>
<summary><strong>WTR-Lab details (JSON, tickets, encryption)</strong></summary>

<br/>

- **Chapter list:** `GET https://wtr-lab.com/api/chapters/<id>`.
- **Chapter text:** `POST https://wtr-lab.com/api/reader/get` with `raw_id`, `chapter_id`, `chapter_no`; reads `content_url` or inline content.
- **Encryption:** some responses arrive as `arr:` / `str:` (AES-256-GCM) and are decrypted automatically.
- **Locked chapters:** guest → `code: 1401` (sign in); signed in but locked → `CHAPTER_LOCKED` with a ticket `cost`. Use `--unlock all|10|25|50|100` to spend your own balance; the price and balance are printed before charging.
- **Turnstile:** `{"requireTurnstile": true}` is handled by the embedded renderer described above.

Easiest way to get cookies: **Advanced options → Open login window**, sign in, complete any check — the app captures the session cookies (including HttpOnly and `cf_clearance`). Or export them manually and pass `--cookies`, `--cookies-text` or the GUI field, using the **same User-Agent** as your browser.

```bash
NovelHunter-cli.exe --cookies cookies.json --unlock all -o book.epub "https://wtr-lab.com/en/novel/<id>/<slug>"
```

</details>

---

## ⌨️ Command line

```bash
# List chapters only
NovelHunter-cli.exe --list "https://example.com/novel/my-book"

# Full conversion with a chapter selection
NovelHunter-cli.exe "https://example.com/novel/my-book" -o "My Book.epub" --chapters 1-40,45

# Last 20 chapters
NovelHunter-cli.exe "https://example.com/novel/my-book" --latest 20

# List adapters
NovelHunter-cli.exe --list-parsers
```

| Option | Description |
| :-- | :-- |
| `-o, --output <FILE>` | Output EPUB path |
| `--toc <URL>` | Separate table-of-contents URL |
| `--chapters <RANGE>` | e.g. `1-20,25` |
| `--start` / `--end` / `--latest` / `--max` | Range selection |
| `--delay <MS>` | Delay between requests |
| `--no-images` | Skip images |
| `--remove-author-notes` | Remove author notes |
| `--cover <URL>` | Custom cover image |
| `--parser <ID>` | Force an adapter |
| `--cookies <FILE>` | Netscape or JSON cookie file |
| `--cookies-text <TEXT>` | Cookies pasted as text |
| `--cookie "<HEADER>"` | Raw `Cookie:` header |
| `--user-agent "<UA>"` | Custom User-Agent |
| `--turnstile-token <T>` | One-shot Turnstile token |
| `--no-browser` | Disable the embedded WebView2 renderer |
| `--unlock <COUNT\|all>` | WTR-Lab: unlock chapters with your tickets |
| `--cache <DIR>` | Keep chapters for resume |
| `--txt` | Save as `.txt` |
| `--list` / `--list-parsers` | List chapters / adapters only |

### Failed chapters

The book never contains “this chapter could not be downloaded” placeholders. Failed chapters are omitted and reported in the log, in `<book>.failed.txt` next to the book, and in a yellow GUI card with an **Open report** button.

---

## 🏗️ Architecture

```mermaid
flowchart LR
    A([Novel URL]) --> B{Site detection}
    B --> C[Matched adapter]
    C --> D[Fetch TOC]
    D --> E[Download chapters]
    E --> F{Content source?}
    F -->|JSON API| G[Decrypt + clean text]
    F -->|Cloudflare challenge| H[Embedded WebView2]
    H --> E
    G --> I[Build EPUB 3 / TXT]
    I --> J([Finished book])
```

```
NovelHunter/
├── src/
│   ├── dom.rs            DOM engine + CSS selectors + XHTML serializer
│   ├── http.rs           HTTP client: cookies, retries, encoding
│   ├── extract.rs        Chapter text detection and cleanup
│   ├── chapter_title.rs  Smart chapter-number parsing
│   ├── adapters.rs       Site adapters + auto-detection
│   ├── images.rs         Image download and embedding
│   ├── meta.rs           Book metadata
│   ├── epub.rs           EPUB 3 generator (OPF/NCX/Nav/XHTML/ZIP)
│   ├── pipeline.rs       Shared pipeline for GUI and CLI
│   ├── browser.rs        DevTools WebSocket client + cookie injection
│   ├── embedded.rs       Invisible WebView2 window
│   ├── host.rs           Tauri host for the CLI
│   └── bin/gui.rs        Tauri app + IPC commands
├── ui/                   Dark RTL HTML/CSS/JS interface
├── icons/                App icons
├── screenshots/          UI screenshots
├── tests/                Tests and fixtures
└── tauri.conf.json       Window configuration
```

---

## 🔧 Build from source

Requires **Rust 1.90+** on Windows and the WebView2 runtime.

```bash
git clone https://github.com/PearioTv/NovelHunter.git
cd NovelHunter
cargo build --release --bin webtoepub --bin webtoepub-gui
```

- GUI: `target/release/webtoepub-gui.exe` (shipped as `NovelHunter.exe`)
- CLI: `target/release/webtoepub.exe` (shipped as `NovelHunter-cli.exe`)

> Without MSVC, the GNU toolchain works with [w64devkit](https://github.com/skeeto/w64devkit). Copy `WebView2Loader.dll` from the `webview2-com-sys` crate next to the executable — it is included in the release archive.

### Tests

```bash
cargo test
```

60 unit tests (CSS engine, XHTML, EPUB, TXT, cookies, encoding, numbering, chapter-title parsing, ordering, WTR-Lab/NovelFire/NovelPing adapters, unlock batching, locked-chapter skipping, rendered-page conversion) plus integration tests, automated WebView2 UI tests, and an **EPUBCheck 5.2.1** validation with `0 errors / 0 warnings`.

---

## ❓ Troubleshooting

| Symptom | Cause / fix |
| :-- | :-- |
| `Security Check Required` | Cloudflare check — keep the embedded engine enabled or refresh cookies. |
| `You are not logged in` | Sign in and export cookies, or use the in-app login window. |
| `CHAPTER_LOCKED` | Paid ticket chapter, not a bug — use `--unlock`. |
| Every chapter fails | No empty book is written; the reason is in the log and report. |
| Text looks like `arr:` / `str:` | Decrypted automatically; if it persists, check cookies/challenge. |
| `403` from a site | Pass session cookies and the matching User-Agent. |
| Slow or blocked | Raise `--delay` and download in batches. |

**Known limits:** an image-puzzle Cloudflare challenge cannot be solved programmatically; DRM-protected or paywalled books are not supported; some sites need `--toc` / `--parser`.

---

## 🤝 Contributing

Issues and pull requests are welcome. Run `cargo test` before submitting Rust changes.

## 📄 License

MIT — see [LICENSE](LICENSE). Novel Hunter is an independent project, not affiliated with WebToEpub. Please respect each site's terms of service and authors' copyrights.

<div align="center">

**Made with Rust**

[Telegram](https://t.me/Dowge) · [Issues](https://github.com/PearioTv/NovelHunter/issues) · [Releases](https://github.com/PearioTv/NovelHunter/releases)

</div>
