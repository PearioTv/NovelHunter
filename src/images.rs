//! Image downloading and rewriting for the EPUB.

use std::collections::HashMap;

use anyhow::Result;

use crate::dom::{self, Handle};
use crate::http::HttpClient;
use crate::util;

#[derive(Debug, Clone)]
pub struct ImageAsset {
    pub id: String,
    pub href: String,
    pub media_type: String,
    pub data: Vec<u8>,
    pub is_cover: bool,
}

#[derive(Default)]
pub struct ImageStore {
    pub images: Vec<ImageAsset>,
    seen: HashMap<String, String>,
    counter: usize,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn next_href(&mut self, ext: &str) -> (String, String) {
        self.counter += 1;
        let name = format!("img_{:04}.{}", self.counter, ext);
        let href = format!("Images/{name}");
        let id = format!("image{:04}", self.counter);
        (id, href)
    }

    /// Re-add an image that a previous run already packaged (resume support).
    /// The href is kept so cached chapter bodies keep working.
    pub fn restore(&mut self, href: &str, media_type: &str, data: Vec<u8>) {
        if self.images.iter().any(|image| image.href == href) {
            return;
        }
        // Keep future numbering above the restored names to avoid collisions.
        if let Some(stem) = href.rsplit('/').next() {
            if let Some(number) = stem
                .trim_start_matches("img_")
                .split('.')
                .next()
                .and_then(|value| value.parse::<usize>().ok())
            {
                self.counter = self.counter.max(number);
            }
        }
        let id = format!("image{}", self.images.len() + 1);
        self.images.push(ImageAsset {
            id,
            href: href.to_string(),
            media_type: media_type.to_string(),
            data,
            is_cover: href.contains("cover."),
        });
    }

    fn add_image(
        &mut self,
        key: String,
        media_type: String,
        data: Vec<u8>,
        is_cover: bool,
    ) -> String {
        if let Some(existing) = self.seen.get(&key) {
            return existing.clone();
        }
        let ext = util::ext_for_mime(&media_type);
        let (id, href) = if is_cover {
            ("cover-image".to_string(), format!("Images/cover.{ext}"))
        } else {
            self.next_href(ext)
        };
        self.seen.insert(key, href.clone());
        self.images.push(ImageAsset {
            id,
            href: href.clone(),
            media_type,
            data,
            is_cover,
        });
        href
    }

    /// Rewrite every `<img>` under `content` to a packaged image (or, on failure,
    /// leave it pointing at the absolute URL). `referer` is sent to defeat
    /// hotlink protection.
    pub fn rewrite_images(
        &mut self,
        client: &mut HttpClient,
        content: &Handle,
        base: &url::Url,
        referer: Option<&str>,
        mut log: impl FnMut(&str),
    ) {
        let mut images = Vec::new();
        collect_images(content, &mut images);
        for image in images {
            let src = match dom::attr(&image, "src") {
                Some(src) => src.trim().to_string(),
                None => continue,
            };
            if src.is_empty() {
                continue;
            }

            // data: URI embedded in the page.
            if src.starts_with("data:") {
                if let Some((mime, bytes)) = util::decode_data_uri(&src) {
                    let media_type = util::sniff_image_mime(&bytes)
                        .map(str::to_string)
                        .unwrap_or(mime);
                    let href = self.add_image(src.clone(), media_type, bytes, false);
                    dom::set_attr(&image, "src", &format!("../{href}"));
                }
                continue;
            }

            let Some(url) = util::resolve_url(base, &src) else {
                continue;
            };
            let key = util::dedupe_key(&url);
            if let Some(href) = self.seen.get(&key) {
                dom::set_attr(&image, "src", &format!("../{href}"));
                continue;
            }

            match client.fetch_bytes(url.as_str(), referer) {
                Ok((bytes, content_type)) => {
                    let media_type = content_type
                        .as_deref()
                        .and_then(|ct| ct.split(';').next())
                        .map(str::trim)
                        .filter(|ct| ct.starts_with("image/"))
                        .map(str::to_string)
                        .or_else(|| util::sniff_image_mime(&bytes).map(str::to_string))
                        .unwrap_or_else(|| {
                            let ext = util::image_ext_for_url(&url);
                            util::mime_for_ext(if ext.is_empty() { "jpg" } else { &ext })
                                .to_string()
                        });
                    if !util::is_epub_image_mime(&media_type) {
                        log(&format!(
                            "  image skipped ({url}): {media_type} is not an EPUB image format"
                        ));
                        dom::set_attr(&image, "src", url.as_str());
                        dom::remove_attr(&image, "srcset");
                        continue;
                    }
                    let href = self.add_image(key, media_type, bytes, false);
                    dom::set_attr(&image, "src", &format!("../{href}"));
                }
                Err(err) => {
                    log(&format!("  image skipped ({url}): {err}"));
                    dom::set_attr(&image, "src", url.as_str());
                    dom::remove_attr(&image, "srcset");
                }
            }
        }
    }

    /// Download the cover image; returns its packaged href.
    pub fn download_cover(
        &mut self,
        client: &mut HttpClient,
        cover_url: &str,
        referer: Option<&str>,
        mut log: impl FnMut(&str),
    ) -> Option<String> {
        let url = url::Url::parse(cover_url).ok()?;
        match client.fetch_bytes(url.as_str(), referer) {
            Ok((bytes, content_type)) => {
                let media_type = content_type
                    .as_deref()
                    .and_then(|ct| ct.split(';').next())
                    .map(str::trim)
                    .filter(|ct| ct.starts_with("image/"))
                    .map(str::to_string)
                    .or_else(|| util::sniff_image_mime(&bytes).map(str::to_string))
                    .unwrap_or_else(|| "image/jpeg".to_string());
                if !util::is_epub_image_mime(&media_type) {
                    log(&format!(
                        "  cover skipped ({cover_url}): {media_type} is not an EPUB image format"
                    ));
                    return None;
                }
                Some(self.add_image(util::dedupe_key(&url), media_type, bytes, true))
            }
            Err(err) => {
                log(&format!("  cover skipped ({cover_url}): {err}"));
                None
            }
        }
    }
}

fn collect_images(node: &Handle, out: &mut Vec<Handle>) {
    for kid in dom::children(node) {
        if dom::has_tag(&kid, "img") {
            out.push(kid.clone());
        }
        collect_images(&kid, out);
    }
}

pub fn has_cover(store: &ImageStore) -> Option<&ImageAsset> {
    store.images.iter().find(|image| image.is_cover)
}

pub fn warn_duplicate_assets(store: &ImageStore) -> Result<()> {
    // Placeholder for future validation: ids and hrefs must stay unique.
    let mut ids = std::collections::HashSet::new();
    for image in &store.images {
        assert!(ids.insert(image.id.clone()), "duplicate image id");
    }
    Ok(())
}
