//! NovelArrow moved to NovelPing. Both /novel and /book are accepted, but
//! redirects can change the slug. The overview contains only a preview, and
//! the complete archive is HTML inside a template, in reading order.

use reqwest::Url;
use scraper::{Html, Selector};

use super::{novelfull, ChapterContent, ChapterRef, NovelInfo, NovelSource, PoliteClient};
use crate::error::{FeroError, Result};

const HOST: &str = "https://novelping.com";

pub struct NovelArrowSource;

impl NovelSource for NovelArrowSource {
    fn id(&self) -> &'static str {
        // Existing subscriptions and manifests keep their original source id.
        "novelarrow"
    }

    fn fetch_novel_info(&self, client: &PoliteClient, url: &str) -> Result<NovelInfo> {
        let slug = book_slug(url).ok_or_else(|| {
            FeroError::ExternalApi(format!("NovelPing: Ungültige Werkadresse: {url}"))
        })?;
        // Use the new host even for old subscriptions. /novel resolves former
        // slugs to their replacements without contacting the retired domain.
        let (page, body) = client.get_text(&format!("{HOST}/novel/{slug}"))?;
        let html = Html::parse_document(&body);
        let mut info = novelfull::parse_novel_page(&page, &html)?;
        let id = archive_id(&html).ok_or_else(|| {
            FeroError::ExternalApi(format!("NovelPing: Werkkennung fehlt: {page}"))
        })?;
        let archive = format!("{HOST}/ajax/chapter-archive?novelId={id}");
        let (_, body) =
            client.get_text_with(&archive, &[("X-Requested-With", "XMLHttpRequest")])?;
        info.chapters = parse_archive(&body, id)?;
        Ok(info)
    }

    fn fetch_chapter(&self, client: &PoliteClient, chapter: &ChapterRef) -> Result<ChapterContent> {
        novelfull::NovelFullSource.fetch_chapter(client, chapter)
    }
}

fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn archive_id(html: &Html) -> Option<&str> {
    let selector = Selector::parse("#rating[data-novel-id], [data-novel-bookmark]").ok()?;
    html.select(&selector)
        .filter_map(|node| node.value().attr("data-novel-id"))
        .find(|id| valid_slug(id))
}

fn parse_archive(body: &str, slug: &str) -> Result<Vec<ChapterRef>> {
    let html = Html::parse_document(body);
    let prefix = format!("{HOST}/book/{slug}/");
    let mut chapters = novelfull::parse_chapter_links(HOST, &html);
    chapters.retain(|chapter| chapter.url.starts_with(&prefix));
    if chapters.is_empty() {
        return Err(FeroError::ExternalApi(format!(
            "NovelPing: Kein Kapitelarchiv für {slug} gefunden."
        )));
    }
    Ok(chapters)
}

/// Match a subscription or one of its chapter URLs across the domain move.
/// Keep unrelated sites out of the comparison even if they use the same path.
fn source_url(url: &str) -> Option<Url> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    if super::host_matches(host, "novelarrow.com") || super::host_matches(host, "novelping.com") {
        Some(parsed)
    } else {
        None
    }
}

pub(crate) fn book_slug(url: &str) -> Option<String> {
    let url = source_url(url)?;
    let mut parts = url.path_segments()?;
    match (parts.next()?, parts.next()?) {
        ("book" | "novel" | "chapter", slug) if valid_slug(slug) => Some(slug.to_string()),
        _ => None,
    }
}

/// Only used to match old /chapter/ records to the new /book/ links within
/// the same subscription. Ignore ambiguous formats such as fractional parts.
pub(crate) fn chapter_number(url: &str) -> Option<u32> {
    let url = source_url(url)?;
    let mut parts = url.path_segments()?;
    if !matches!(parts.next()?, "chapter" | "book") {
        return None;
    }
    let id = parts.nth(1)?;
    let number = id
        .strip_prefix("cchapter-")
        .or_else(|| id.strip_prefix("chapter-"))
        .unwrap_or(id);
    number.split('-').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_actual_archive_id_and_reads_both_chapter_formats_from_template() {
        let page = Html::parse_document(r#"<div id="rating" data-novel-id="new-name"></div>"#);
        assert_eq!(archive_id(&page), Some("new-name"));
        let body = r#"<template data-chapter-item-template>
            <li data-chapter-item><a href="/book/new-name/cchapter-1" title="One">1</a></li>
            <li data-chapter-item><a href="/book/new-name/chapter-2-two">Two</a></li>
            <li data-chapter-item><a href="/book/new-name/chapter-2-two">Duplicate</a></li>
            <li data-chapter-item><a href="https://other.org/book/new-name/3">Other</a></li>
            </template>"#;
        let chapters = parse_archive(body, "new-name").unwrap();
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].title, "One");
        assert_eq!(chapter_number(&chapters[0].url), Some(1));
        assert_eq!(chapter_number(&chapters[1].url), Some(2));
        assert!(parse_archive(body, "wrong-name").is_err());
    }

    #[test]
    fn legacy_urls_and_new_book_links_identify_the_same_work() {
        let old = "https://novelarrow.com/novel/a?tab=chapters";
        assert_eq!(book_slug(old), book_slug("https://novelping.com/book/a/"));
        assert_eq!(book_slug(old).as_deref(), Some("a"));
        assert_eq!(book_slug("https://notnovelping.com/book/a"), None);
        assert_eq!(
            chapter_number("https://novelarrow.com/chapter/a/9"),
            Some(9)
        );
        assert_eq!(chapter_number("https://novelping.com/book/a/9.5"), None);
    }
}
