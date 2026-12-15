use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use webtoepub::pipeline::{self, Config, OutputFormat, Progress};

#[derive(Parser, Debug)]
#[command(
    name = "novel-hunter",
    version,
    about = "Convert web novels and serial fiction into EPUB files",
    long_about = "Novel Hunter — a native Rust desktop app that turns web novels into EPUB 3 books.\n\n\
        Give it a story page or table-of-contents URL and it downloads the chapters, \
        packages images, and writes a standard EPUB 3 file.\n\n\
        Examples:\n  \
        novel-hunter https://www.royalroad.com/fiction/21220/mother-of-learning\n  \
        novel-hunter https://archiveofourown.org/works/123456 -o story.epub --chapters 1-50\n  \
        novel-hunter https://example.com/novel/book --list"
)]
struct Cli {
    /// Story page or table-of-contents URL.
    #[arg(value_name = "URL")]
    url: Option<String>,

    /// Output EPUB path (default: <book title>.epub).
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,

    /// Explicit table-of-contents URL, if different from the story page.
    #[arg(long, value_name = "URL")]
    toc: Option<String>,

    /// Chapters to include, 1-based, e.g. "1-20,25".
    #[arg(long, value_name = "RANGE")]
    chapters: Option<String>,

    /// First chapter number to include.
    #[arg(long)]
    start: Option<usize>,

    /// Last chapter number to include.
    #[arg(long)]
    end: Option<usize>,

    /// Only the most recent N chapters.
    #[arg(long)]
    latest: Option<usize>,

    /// Stop after N chapters.
    #[arg(long = "max", value_name = "N")]
    max_chapters: Option<usize>,

    /// Milliseconds to wait between requests (default: adapter minimum, at least 800).
    #[arg(long)]
    delay: Option<u64>,

    /// Do not download or package images.
    #[arg(long)]
    no_images: bool,

    /// Drop author notes in chapter bodies.
    #[arg(long)]
    remove_author_notes: bool,

    /// Cover image URL (overrides the one found on the page).
    #[arg(long)]
    cover: Option<String>,

    /// Netscape cookies.txt file exported from your browser (helps with Cloudflare sites).
    #[arg(long, value_name = "FILE")]
    cookies: Option<PathBuf>,

    /// Cookies pasted as text: a browser export (Netscape) or a raw Cookie header.
    #[arg(long = "cookies-text", value_name = "TEXT")]
    cookies_text: Option<String>,

    /// Directory that keeps downloaded chapters, so a later run resumes where
    /// an interrupted download stopped (useful for sites with a reading quota).
    #[arg(long, value_name = "DIR")]
    cache: Option<PathBuf>,

    /// Raw Cookie header, e.g. "cf_clearance=...; session=...".
    #[arg(long, value_name = "HEADER")]
    cookie: Option<String>,

    /// User-Agent to send (use the same browser the cookies came from).
    #[arg(long, value_name = "UA")]
    user_agent: Option<String>,

    /// One-shot Cloudflare Turnstile token. WTR-Lab asks for it when it
    /// challenges the IP; solve the challenge in your browser, copy the
    /// `turnstileToken` value from the POST /api/reader/get request in the
    /// browser's Network tab, then pass it here.
    #[arg(long = "turnstile-token", value_name = "TOKEN")]
    turnstile_token: Option<String>,

    /// Do not render challenged pages in the app's embedded WebView2 engine
    /// when a site's anti-bot challenge (WTR-Lab / Cloudflare Turnstile)
    /// blocks the request.
    #[arg(long = "no-browser")]
    no_browser: bool,

    /// WTR-Lab: unlock paywalled chapters with your account's tickets before
    /// downloading. Use `all` or a count such as 10/25/50/100. The app prints
    /// the cost and your balance first, and spends nothing if the balance is
    /// too low.
    #[arg(long, value_name = "COUNT|all")]
    unlock: Option<String>,

    /// Force a site adapter by id (see --list-parsers).
    #[arg(long, value_name = "ID")]
    parser: Option<String>,

    /// Override the book title.
    #[arg(long)]
    title: Option<String>,

    /// Override the book author.
    #[arg(long)]
    author: Option<String>,

    /// Override the book language (e.g. en, ar, ja).
    #[arg(long)]
    language: Option<String>,

    /// Omit the "About this book" page.
    #[arg(long)]
    no_info_page: bool,

    /// Save plain text (.txt) instead of EPUB.
    #[arg(long)]
    txt: bool,

    /// Only list the discovered chapters; do not download them.
    #[arg(long)]
    list: bool,

    /// Print available site adapters and exit.
    #[arg(long)]
    list_parsers: bool,

    /// Print extra progress information.
    #[arg(short, long)]
    verbose: bool,
}

fn main() {
    let cli = Cli::parse();
    // Listing needs no browser at all.
    let uses_renderer = !cli.no_browser && !cli.list && !cli.list_parsers;
    if !uses_renderer {
        let result = run(cli);
        // A warm browser window lives outside `run`, so close it before exiting.
        webtoepub::browser::shutdown();
        if let Err(err) = result {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
        return;
    }

    // The embedded WebView2 renderer's event loop must live on the main thread
    // (tao enforces it), so the download runs beside it and ends the process
    // when it is done.  No external browser is ever started.
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        match ready_rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                eprintln!("error: the embedded WebView2 renderer could not start: {err}");
                std::process::exit(1);
            }
            Err(err) => {
                eprintln!("error: the embedded WebView2 renderer did not start ({err})");
                std::process::exit(1);
            }
        }
        let result = run(cli);
        webtoepub::browser::shutdown();
        if let Err(err) = result {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
        let _ = std::io::stdout().flush();
        std::process::exit(0);
    });
    webtoepub::host::serve(ready_tx);
}

fn run(cli: Cli) -> Result<()> {

    if cli.list_parsers {
        println!("{:<16} {}", "ID", "ADAPTER");
        for (id, label) in pipeline::adapter_catalog() {
            println!("{id:<16} {label}");
        }
        return Ok(());
    }

    let Some(url) = cli.url.clone() else {
        eprintln!("error: a URL is required (try --help)");
        std::process::exit(2);
    };

    let mut format = OutputFormat::Epub;
    if cli.txt {
        format = OutputFormat::Txt;
    }
    if let Some(output) = &cli.output {
        if output
            .extension()
            .map(|ext| ext.eq_ignore_ascii_case("txt"))
            .unwrap_or(false)
        {
            format = OutputFormat::Txt;
        }
    }

    let config = Config {
        url,
        toc_url: cli.toc.clone(),
        output: cli.output.clone(),
        chapters_spec: cli.chapters.clone(),
        start: cli.start,
        end: cli.end,
        latest: cli.latest,
        max_chapters: cli.max_chapters,
        delay_ms: cli.delay,
        no_images: cli.no_images,
        remove_author_notes: cli.remove_author_notes,
        cover: cli.cover.clone(),
        adapter: cli.parser.clone(),
        title: cli.title.clone(),
        author: cli.author.clone(),
        language: cli.language.clone(),
        include_info_page: !cli.no_info_page,
        verbose: cli.verbose,
        list_only: cli.list,
        chapter_override: None,
        cookies_file: cli.cookies.clone(),
        cookies_text: cli.cookies_text.clone(),
        cookie_header: cli.cookie.clone(),
        cache_dir: cli.cache.clone(),
        user_agent: cli.user_agent.clone(),
        turnstile_token: cli.turnstile_token.clone(),
        browser_fallback: !cli.no_browser,
        unlock: cli.unlock.clone(),
        format,
    };

    let list_mode = cli.list;

    let mut on_progress = |event: Progress| match event {
        Progress::Log(message) => {
            if cli.verbose || !message.starts_with("  ") {
                println!("{message}");
            }
        }
        Progress::Loaded {
            adapter,
            title,
            author,
            chapters,
            ..
        } => {
            println!();
            println!("Adapter : {adapter}");
            println!("Title   : {title}");
            println!("Author  : {author}");
            println!("Chapters: {}", chapters.len());
            println!();
            if list_mode {
                for chapter in &chapters {
                    println!("{:>5}. {}", chapter.index, chapter.title);
                }
                println!();
            }
        }
        Progress::ChapterStarted {
            index,
            total,
            title,
        } => {
            print!("[{index:>4}/{total}] {title} ... ");
            let _ = std::io::stdout().flush();
        }
        Progress::ChapterDone { ok, message, .. } => {
            if ok {
                println!("done");
            } else {
                println!("FAILED ({message})");
            }
        }
        Progress::Finished(summary) => {
            println!();
            match summary.path {
                Some(path) => {
                    let is_txt = path
                        .extension()
                        .map(|ext| ext.eq_ignore_ascii_case("txt"))
                        .unwrap_or(false);
                    println!(
                        "{} written to: {}",
                        if is_txt { "TXT" } else { "EPUB" },
                        path.display()
                    );
                    println!(
                        "{} chapters, {} images, {:.1}s",
                        summary.chapters,
                        summary.images,
                        summary.elapsed_ms as f64 / 1000.0
                    );
                    if !summary.failed.is_empty() {
                        println!(
                            "{} chapter(s) could not be downloaded and were left out of the book:",
                            summary.failed.len()
                        );
                        for failure in &summary.failed {
                            println!("  - chapter {}: {}", failure.index, failure.title.trim());
                        }
                        if let Some(report) = &summary.report {
                            println!("Full details: {}", report.display());
                        }
                    }
                }
                None => {
                    println!(
                        "{} chapters found in {:.1}s (nothing downloaded)",
                        summary.chapters,
                        summary.elapsed_ms as f64 / 1000.0
                    );
                }
            }
        }
    };

    pipeline::run(&config, &mut on_progress)?;
    Ok(())
}
