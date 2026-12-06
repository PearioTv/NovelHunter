//! Regression test: a table of contents whose titles carry two numbers must
//! still yield one chapter per entry, numbered by the chapter's own number.

use webtoepub::chapter_title;
use webtoepub::dom::Document;
use webtoepub::extract;

fn toc_titles() -> Vec<String> {
    let html = include_str!("fixtures/twincount/index.html");
    let url = url::Url::parse("http://example.test/").unwrap();
    let doc = Document::parse(html, Some(url));
    let body = doc.body().expect("body");
    let links = extract::collect_chapter_links(&doc, &body);
    let mut titles: Vec<String> = links.into_iter().map(|(_, title)| title).collect();
    chapter_title::normalize_titles(&mut titles);
    titles
}

#[test]
fn each_entry_stays_one_chapter() {
    let titles = toc_titles();
    assert_eq!(titles.len(), 5, "one chapter per ToC entry: {titles:?}");
}

#[test]
fn stray_duplicate_numbers_are_dropped() {
    assert_eq!(
        toc_titles(),
        vec![
            "Chapter 1428: A Quiet Morning".to_string(),
            // The repeated `Chapter 630:` belongs to nobody.
            "Chapter 1429: The Emergence of Hongmeng Purple Qi!".to_string(),
            // `- 630` sits between the chapter number and the title.
            "Chapter 1430: Hongmeng Purple Qi Emerges! (Part 2)".to_string(),
            // No number at all: continue from the previous chapter.
            "Chapter 1431: Side Story 1".to_string(),
            "Chapter 494: Youth Performing Arts Department".to_string(),
        ]
    );
}
