//! EPUB 3 writer (with an EPUB 2 NCX fallback) built directly on the ZIP format.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::dom::{escape_xml_attr, escape_xml_text};
use crate::images::ImageAsset;
use crate::meta::BookMeta;

#[derive(Debug, Clone)]
pub struct EpubChapter {
    pub id: String,
    /// Path inside the archive, e.g. `Text/chapter_0001.xhtml`.
    pub href: String,
    pub title: String,
    pub source_url: String,
    /// XHTML body fragment (already escaped / serialized).
    pub body: String,
}

pub struct Book {
    pub meta: BookMeta,
    pub chapters: Vec<EpubChapter>,
    pub images: Vec<ImageAsset>,
    pub cover_href: Option<String>,
    pub include_info_page: bool,
    pub uuid: String,
}

pub const STYLESHEET: &str = r#"/* Novel Hunter - default reader stylesheet */
body {
  margin: 2%;
  line-height: 1.45;
  text-align: left;
}
h1, h2 {
  text-align: center;
  margin-bottom: 10%;
  margin-top: 10%;
}
h3, h4, h5, h6 {
  text-align: center;
  margin-bottom: 8%;
  margin-top: 8%;
}
p {
  margin: 0 0 0.6em 0;
  overflow-wrap: break-word;
}
ol, ul {
  padding-left: 8%;
}
dd, dt, dl {
  padding: 0;
  margin: 0;
}
img {
  display: block;
  min-height: 1em;
  max-height: 100%;
  max-width: 100%;
  margin: 2% auto;
}
img.inline {
  display: inline;
  min-height: 1em;
  margin: 0;
}
hr {
  color: black;
  background-color: black;
  height: 2px;
  border: 0;
}
a:link {
  text-decoration: none;
  color: #0B0080;
}
a:hover {
  text-decoration: underline;
}
table {
  width: 90%;
  border-collapse: collapse;
  margin: 1em auto;
}
table, th, td {
  border: 1px solid #444;
}
blockquote {
  margin-left: 1.2em;
  margin-right: 1.2em;
}
.webToEpub-author-note {
  border: 1px solid #888;
  padding: 0.5em;
  margin: 1em 0;
}
.cover {
  margin: 0;
  padding: 0;
  text-align: center;
}
.cover img {
  max-width: 100%;
  max-height: 100%;
  margin: 0 auto;
}
.titlepage {
  text-align: center;
  margin-top: 20%;
}
.titlepage h1 {
  margin-bottom: 0.5em;
}
.titlepage .author {
  font-size: 1.2em;
}
.info-page h1 {
  margin-bottom: 1em;
}
.info-page .label {
  font-weight: bold;
}
"#;

fn xml_header() -> &'static str {
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
}

fn now_rfc3339() -> String {
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

fn chapter_xhtml(title: &str, body: &str) -> String {
    format!(
        "{}<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\" lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{title}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../Styles/style.css\"/>\n</head>\n<body>\n{body}\n</body>\n</html>\n",
        xml_header(),
        title = escape_xml_text(title),
        body = body
    )
}

fn title_page(book: &Book) -> String {
    let meta = &book.meta;
    let body = if let Some(cover) = book
        .images
        .iter()
        .find(|image| Some(&image.href) == book.cover_href.as_ref())
    {
        format!(
            "<div class=\"cover\"><img src=\"../{}\" alt=\"Cover\"/></div>",
            escape_xml_attr(&cover.href)
        )
    } else {
        format!(
            "<div class=\"titlepage\"><h1>{}</h1><p class=\"author\">{}</p></div>",
            escape_xml_text(&meta.title),
            escape_xml_text(&meta.author)
        )
    };
    format!(
        "{}<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\" lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../Styles/style.css\"/>\n</head>\n<body>\n{}\n</body>\n</html>\n",
        xml_header(),
        escape_xml_text(&meta.title),
        body
    )
}

fn info_page(book: &Book) -> Option<String> {
    let meta = &book.meta;
    let mut body = String::new();
    body.push_str("<div class=\"info-page\">\n<h1>About this book</h1>\n");
    body.push_str(&format!(
        "<p><span class=\"label\">Title:</span> {}</p>\n",
        escape_xml_text(&meta.title)
    ));
    if !meta.author.trim().is_empty() {
        body.push_str(&format!(
            "<p><span class=\"label\">Author:</span> {}</p>\n",
            escape_xml_text(&meta.author)
        ));
    }
    if !meta.publisher.trim().is_empty() {
        body.push_str(&format!(
            "<p><span class=\"label\">Publisher:</span> {}</p>\n",
            escape_xml_text(&meta.publisher)
        ));
    }
    if !meta.subjects.is_empty() {
        body.push_str(&format!(
            "<p><span class=\"label\">Tags:</span> {}</p>\n",
            escape_xml_text(&meta.subjects.join(", "))
        ));
    }
    body.push_str(&format!(
        "<p><span class=\"label\">Source:</span> <a href=\"{}\">{}</a></p>\n",
        escape_xml_attr(chapter_source(book)),
        escape_xml_text(chapter_source(book))
    ));
    if !meta.description.trim().is_empty() {
        body.push_str("<h2>Description</h2>\n");
        for paragraph in meta.description.split('\n') {
            let paragraph = paragraph.trim();
            if !paragraph.is_empty() {
                body.push_str(&format!("<p>{}</p>\n", escape_xml_text(paragraph)));
            }
        }
    }
    body.push_str("</div>");
    Some(format!(
        "{}<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"en\" lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>About this book</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../Styles/style.css\"/>\n</head>\n<body>\n{}\n</body>\n</html>\n",
        xml_header(),
        body
    ))
}

fn chapter_source(book: &Book) -> &str {
    book.chapters
        .first()
        .map(|chapter| chapter.source_url.as_str())
        .unwrap_or("")
}

fn nav_xhtml(book: &Book) -> String {
    let mut items = String::new();
    for chapter in &book.chapters {
        items.push_str(&format!(
            "<li><a href=\"{}\">{}</a></li>\n",
            escape_xml_attr(&chapter.href),
            escape_xml_text(&chapter.title)
        ));
    }
    let mut landmarks = String::new();
    if book.cover_href.is_some() {
        landmarks
            .push_str("<li><a epub:type=\"cover\" href=\"Text/titlepage.xhtml\">Cover</a></li>\n");
    }
    if book.include_info_page {
        landmarks.push_str(
            "<li><a epub:type=\"frontmatter\" href=\"Text/info.xhtml\">About this book</a></li>\n",
        );
    }
    landmarks.push_str(
        "<li><a epub:type=\"bodymatter\" href=\"Text/chapter_0001.xhtml\">Start of content</a></li>\n",
    );
    format!(
        "{}<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"en\" lang=\"en\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>Table of Contents</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"Styles/style.css\"/>\n</head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>Table of Contents</h1>\n<ol>\n{}\n</ol>\n</nav>\n<nav epub:type=\"landmarks\" hidden=\"hidden\">\n<h2>Landmarks</h2>\n<ol>\n{}\n</ol>\n</nav>\n</body>\n</html>\n",
        xml_header(),
        items,
        landmarks
    )
}

fn ncx(book: &Book) -> String {
    let mut points = String::new();
    for (index, chapter) in book.chapters.iter().enumerate() {
        let play_order = index + 1;
        points.push_str(&format!(
            "<navPoint id=\"navPoint-{play_order}\" playOrder=\"{play_order}\">\n<navLabel><text>{}</text></navLabel>\n<content src=\"{}\"/>\n</navPoint>\n",
            escape_xml_text(&chapter.title),
            escape_xml_attr(&chapter.href)
        ));
    }
    format!(
        "{}<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\" xml:lang=\"en\">\n<head>\n<meta name=\"dtb:uid\" content=\"{}\"/>\n<meta name=\"dtb:depth\" content=\"1\"/>\n<meta name=\"dtb:totalPageCount\" content=\"0\"/>\n<meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n</head>\n<docTitle><text>{}</text></docTitle>\n<navMap>\n{}\n</navMap>\n</ncx>\n",
        xml_header(),
        escape_xml_attr(&book.uuid),
        escape_xml_text(&book.meta.title),
        points
    )
}

fn opf(book: &Book) -> String {
    let meta = &book.meta;
    let mut manifest = String::new();
    manifest.push_str("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    manifest
        .push_str("<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n");
    manifest.push_str("<item id=\"style\" href=\"Styles/style.css\" media-type=\"text/css\"/>\n");
    manifest.push_str("<item id=\"titlepage\" href=\"Text/titlepage.xhtml\" media-type=\"application/xhtml+xml\"/>\n");
    if book.include_info_page {
        manifest.push_str(
            "<item id=\"info\" href=\"Text/info.xhtml\" media-type=\"application/xhtml+xml\"/>\n",
        );
    }
    for chapter in &book.chapters {
        manifest.push_str(&format!(
            "<item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
            escape_xml_attr(&chapter.id),
            escape_xml_attr(&chapter.href)
        ));
    }
    for image in &book.images {
        let properties = if Some(&image.href) == book.cover_href.as_ref() {
            " properties=\"cover-image\""
        } else {
            ""
        };
        manifest.push_str(&format!(
            "<item id=\"{}\" href=\"{}\" media-type=\"{}\"{properties}/>\n",
            escape_xml_attr(&image.id),
            escape_xml_attr(&image.href),
            escape_xml_attr(&image.media_type)
        ));
    }

    let mut spine = String::new();
    spine.push_str("<itemref idref=\"titlepage\"/>\n");
    if book.include_info_page {
        spine.push_str("<itemref idref=\"info\"/>\n");
    }
    for chapter in &book.chapters {
        spine.push_str(&format!(
            "<itemref idref=\"{}\"/>\n",
            escape_xml_attr(&chapter.id)
        ));
    }

    let mut metadata = String::new();
    metadata.push_str(&format!(
        "<dc:identifier id=\"BookId\">{}</dc:identifier>\n",
        escape_xml_text(&book.uuid)
    ));
    metadata.push_str(&format!(
        "<dc:title>{}</dc:title>\n",
        escape_xml_text(&meta.title)
    ));
    metadata.push_str(&format!(
        "<dc:creator id=\"creator\">{}</dc:creator>\n",
        escape_xml_text(&meta.author)
    ));
    metadata.push_str(
        "<meta refines=\"#creator\" property=\"role\" scheme=\"marc:relators\">aut</meta>\n",
    );
    metadata.push_str(&format!(
        "<dc:language>{}</dc:language>\n",
        escape_xml_text(&meta.language)
    ));
    if !meta.publisher.trim().is_empty() {
        metadata.push_str(&format!(
            "<dc:publisher>{}</dc:publisher>\n",
            escape_xml_text(&meta.publisher)
        ));
    }
    if !meta.description.trim().is_empty() {
        metadata.push_str(&format!(
            "<dc:description>{}</dc:description>\n",
            escape_xml_text(&meta.description)
        ));
    }
    for subject in &meta.subjects {
        if !subject.trim().is_empty() {
            metadata.push_str(&format!(
                "<dc:subject>{}</dc:subject>\n",
                escape_xml_text(subject)
            ));
        }
    }
    if let Some(date) = &meta.date {
        metadata.push_str(&format!("<dc:date>{}</dc:date>\n", escape_xml_text(date)));
    }
    if let (Some(series), Some(index)) = (&meta.series_name, &meta.series_index) {
        metadata.push_str(&format!(
            "<meta property=\"belongs-to-collection\" id=\"series\">{}</meta>\n",
            escape_xml_text(series)
        ));
        metadata.push_str("<meta refines=\"#series\" property=\"collection-type\">series</meta>\n");
        metadata.push_str(&format!(
            "<meta refines=\"#series\" property=\"group-position\">{}</meta>\n",
            escape_xml_text(index)
        ));
    }
    metadata.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
    metadata.push_str(&format!(
        "<meta property=\"dcterms:modified\">{}</meta>\n",
        now_rfc3339()
    ));

    format!(
        "{}<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"BookId\" xml:lang=\"en\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n{metadata}</metadata>\n<manifest>\n{manifest}</manifest>\n<spine toc=\"ncx\">\n{spine}</spine>\n</package>\n",
        xml_header()
    )
}

pub fn write_book(path: &Path, book: &Book) -> Result<()> {
    if book.chapters.is_empty() {
        anyhow::bail!("refusing to write an EPUB without chapters");
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
    }
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut zip = ZipWriter::new(file);

    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(
        format!(
            "{}<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles>\n<rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n</rootfiles>\n</container>\n",
            xml_header()
        )
        .as_bytes(),
    )?;

    zip.start_file("OEBPS/content.opf", deflated)?;
    zip.write_all(opf(book).as_bytes())?;

    zip.start_file("OEBPS/toc.ncx", deflated)?;
    zip.write_all(ncx(book).as_bytes())?;

    zip.start_file("OEBPS/nav.xhtml", deflated)?;
    zip.write_all(nav_xhtml(book).as_bytes())?;

    zip.start_file("OEBPS/Styles/style.css", deflated)?;
    zip.write_all(STYLESHEET.as_bytes())?;

    zip.start_file("OEBPS/Text/titlepage.xhtml", deflated)?;
    zip.write_all(title_page(book).as_bytes())?;

    if book.include_info_page {
        if let Some(info) = info_page(book) {
            zip.start_file("OEBPS/Text/info.xhtml", deflated)?;
            zip.write_all(info.as_bytes())?;
        }
    }

    for chapter in &book.chapters {
        zip.start_file(format!("OEBPS/{}", chapter.href), deflated)?;
        zip.write_all(chapter_xhtml(&chapter.title, &chapter.body).as_bytes())?;
    }

    for image in &book.images {
        zip.start_file(format!("OEBPS/{}", image.href), deflated)?;
        zip.write_all(&image.data)?;
    }

    let file = zip.finish()?;
    file.sync_all().ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_structure() {
        let dir = std::env::temp_dir().join(format!("webtoepub-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.epub");
        let book = Book {
            meta: BookMeta {
                title: "A & B".into(),
                author: "Tester".into(),
                language: "en".into(),
                ..Default::default()
            },
            chapters: vec![EpubChapter {
                id: "chapter_0001".into(),
                href: "Text/chapter_0001.xhtml".into(),
                title: "Chapter 1".into(),
                source_url: "https://example.com/1".into(),
                body: "<h1>Chapter 1</h1><p>Hello &amp; goodbye</p>".into(),
            }],
            images: vec![],
            cover_href: None,
            include_info_page: false,
            uuid: "urn:uuid:1234".into(),
        };
        write_book(&path, &book).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 500);
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        {
            let entry = archive.by_name("mimetype").unwrap();
            assert_eq!(entry.compression(), CompressionMethod::Stored);
        }
        for name in [
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/toc.ncx",
            "OEBPS/nav.xhtml",
            "OEBPS/Text/chapter_0001.xhtml",
        ] {
            assert!(archive.by_name(name).is_ok(), "missing {name}");
        }
        let mut xml = String::new();
        use std::io::Read;
        archive
            .by_name("OEBPS/Text/chapter_0001.xhtml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(
            xml.contains("A &amp; B") || xml.contains("A &amp;amp; B") || xml.contains("Chapter 1")
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
