//! FreeWebNovel lists recent releases separately from the paginated archive.
//! Labels may start with a volume or a title rather than "Chapter".

use std::collections::HashSet;

use scraper::{Html, Selector};

use super::{
    absolutize, meta_content, og_image, sanitized_chapter, ChapterContent, ChapterRef, NovelInfo,
    NovelSource, PoliteClient,
};
use crate::error::{FeroError, Result};

pub struct FreeWebNovelSource;

impl NovelSource for FreeWebNovelSource {
    fn id(&self) -> &'static str {
        "freewebnovel"
    }

    fn fetch_novel_info(&self, client: &PoliteClient, url: &str) -> Result<NovelInfo> {
        let base = book_url(url)?;
        let (_, body) = client.get_text(&base)?;
        parse_book(&base, &body, |page| {
            client
                .get_text(&format!("{base}?page={page}"))
                .map(|(_, body)| body)
        })
    }

    fn fetch_chapter(&self, client: &PoliteClient, chapter: &ChapterRef) -> Result<ChapterContent> {
        let (_, body) = client.get_text(&chapter.url)?;
        let html = Html::parse_document(&body);
        let xhtml = sanitized_chapter(&html, &["#article"]).ok_or_else(|| {
            FeroError::ExternalApi(format!("FreeWebNovel: Kapiteltext fehlt: {}", chapter.url))
        })?;
        Ok(ChapterContent {
            title: chapter.title.clone(),
            xhtml,
        })
    }
}

fn book_url(url: &str) -> Result<String> {
    let invalid = || FeroError::ExternalApi(format!("FreeWebNovel: Ungültige Werkadresse: {url}"));
    let parsed = reqwest::Url::parse(url).map_err(|_| invalid())?;
    let mut parts = parsed.path_segments().ok_or_else(invalid)?;
    let slug = match parts.next() {
        Some("novel" | "book") => parts.next(),
        Some(file) => file.strip_suffix(".html"),
        None => None,
    }
    .filter(|s| !s.is_empty())
    .ok_or_else(invalid)?;
    Ok(format!("https://freewebnovel.com/novel/{slug}"))
}

fn page_number(html: &Html, attr: &str) -> Option<usize> {
    let selector = Selector::parse("#indexListPage").ok()?;
    html.select(&selector)
        .next()?
        .value()
        .attr(attr)?
        .parse()
        .ok()
}

fn parse_book(
    base: &str,
    body: &str,
    mut load: impl FnMut(usize) -> Result<String>,
) -> Result<NovelInfo> {
    let first = Html::parse_document(body);
    let missing =
        || FeroError::ExternalApi(format!("FreeWebNovel: Kapitelliste unvollständig: {base}"));
    let title = meta_content(&first, "og:novel:novel_name")
        .ok_or_else(|| FeroError::ExternalApi(format!("FreeWebNovel: Titel fehlt: {base}")))?;
    let pages = page_number(&first, "data-total-page")
        .filter(|n| (1..=500).contains(n))
        .ok_or_else(missing)?;
    let total = page_number(&first, "data-total-chapters");
    let selector = Selector::parse("#idData a[href]")
        .map_err(|e| FeroError::ExternalApi(format!("selector parse error: {e}")))?;
    let prefix = format!("{base}/chapter-");
    let mut chapters = Vec::new();
    let mut seen = HashSet::new();
    for page in 1..=pages {
        let next;
        let html = if page == 1 {
            &first
        } else {
            next = Html::parse_document(&load(page)?);
            &next
        };
        if page_number(html, "data-current-page") != Some(page) {
            return Err(missing());
        }
        let before = chapters.len();
        for link in html.select(&selector) {
            let url = absolutize(base, link.value().attr("href").unwrap_or_default());
            if !url.starts_with(&prefix) || !seen.insert(url.clone()) {
                continue;
            }
            let title = link.text().collect::<String>().trim().to_string();
            chapters.push(ChapterRef { title, url });
        }
        if chapters.len() == before {
            return Err(missing());
        }
    }
    if total.is_some_and(|count| chapters.len() != count) {
        return Err(missing());
    }
    let status = meta_content(&first, "og:novel:status");
    let genres = meta_content(&first, "og:novel:genre").unwrap_or_default();
    Ok(NovelInfo {
        title,
        author: meta_content(&first, "og:novel:author"),
        cover_url: og_image(&first).map(|src| absolutize(base, &src)),
        description: meta_content(&first, "og:description"),
        completed_hint: status
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("completed")),
        source_status_text: status,
        latest_release_unix: None,
        genres: genres
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
        tags: Vec::new(),
        chapters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://freewebnovel.com/novel/test";
    const FIRST: &str = r#"<meta property="og:novel:novel_name" content="Test">
        <div id="indexListPage" data-current-page="1" data-total-page="2" data-total-chapters="2">
        <a href="/novel/test/chapter-2">Latest</a>
        <ul id="idData"><li><a href="/novel/test/chapter-1">Book 1</a></li></ul></div>"#;

    #[test]
    fn normalizes_old_book_links_and_starts_on_page_one() {
        for path in ["test.html", "book/test/", "novel/test?page=3"] {
            let url = format!("https://freewebnovel.com/{path}");
            assert_eq!(book_url(&url).unwrap(), BASE);
        }
    }

    #[test]
    fn follows_the_archive_instead_of_the_latest_releases() {
        let info = parse_book(BASE, FIRST, |page| {
            assert_eq!(page, 2);
            Ok(r#"<div id="indexListPage" data-current-page="2">
                <ul id="idData"><li><a href="/novel/test/chapter-2">End</a></li></ul></div>"#
                .to_string())
        })
        .unwrap();
        assert_eq!(info.chapters.len(), 2);
        assert_eq!(info.chapters[0].title, "Book 1");
        assert_eq!(info.chapters[1].title, "End");
        assert!(parse_book(BASE, FIRST, |_| Ok(FIRST.to_string())).is_err());
    }
}
