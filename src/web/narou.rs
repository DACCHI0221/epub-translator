use crate::library::canonical_work_key;
use crate::models::{DocumentSource, NovelDocument, TocEpisode, WebSiteKind, WorkProfile};
use crate::text_loader::build_paragraphs_from_lines;
use crate::web::{fetch_html, parse_html, resolve_href, ruby_flattened_plain_text, FetchedEpisode};
use chrono::Local;
use std::collections::HashSet;

fn extract_ncode_and_ep(url_str: &str) -> (Option<String>, Option<String>, String) {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return (None, None, "ncode.syosetu.com".to_string());
    };
    let host = parsed.host_str().unwrap_or("ncode.syosetu.com").to_string();
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let ncode = segs.first().map(|s| s.to_ascii_lowercase());
    let ep = segs.get(1).map(|s| s.to_string());
    (ncode, ep, host)
}

pub async fn fetch_and_parse_work(
    client: &reqwest::Client,
    first_url: &str,
    first_html: &str,
) -> Result<WorkProfile, String> {
    let (ncode_opt, _, host) = extract_ncode_and_ep(first_url);
    let ncode = ncode_opt.ok_or_else(|| "나로우 ncode를 URL에서 찾을 수 없습니다.".to_string())?;
    let work_id = format!("narou:{ncode}");
    let home_url = format!("https://{host}/{ncode}/");

    let mut episodes = Vec::new();
    let mut seen = HashSet::new();

    let (jp_title, author, mut has_next_page) = {
        let doc = parse_html(first_html);
        let mut jp_title = String::new();
        for sel in [".p-novel__title", ".novel_title", "h1"] {
            if let Ok(el) = doc.select_first(sel) {
                let t = el.text_contents().trim().to_string();
                if !t.is_empty() {
                    jp_title = t;
                    break;
                }
            }
        }
        let mut author = String::new();
        for sel in [
            ".p-novel__author a",
            ".p-novel__author",
            ".novel_writername a",
            ".novel_writername",
        ] {
            if let Ok(el) = doc.select_first(sel) {
                let t = el.text_contents().trim().replace("作者：", "");
                if !t.trim().is_empty() {
                    author = t.trim().to_string();
                    break;
                }
            }
        }
        parse_toc_page(&doc, &home_url, &ncode, &mut episodes, &mut seen);
        let has_p2 =
            find_next_toc_page_url(&doc, &home_url, 2).is_some() || first_html.contains("?p=2");
        (jp_title, author, has_p2)
    };

    let mut page = 2usize;
    while has_next_page && page <= 15 {
        let page_url = format!("{home_url}?p={page}");
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        match fetch_html(client, &page_url).await {
            Ok((_, p_html)) => {
                let before = episodes.len();
                has_next_page = {
                    let p_doc = parse_html(&p_html);
                    parse_toc_page(&p_doc, &home_url, &ncode, &mut episodes, &mut seen);
                    find_next_toc_page_url(&p_doc, &home_url, page + 1).is_some()
                };
                if episodes.len() == before {
                    break;
                }
            }
            Err(_) => break,
        }
        page += 1;
    }

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    Ok(WorkProfile {
        id: work_id,
        home_url: Some(home_url),
        site_kind: WebSiteKind::Narou,
        jp_title,
        author,
        episodes,
        created_at: Some(now.clone()),
        updated_at: now,
        ..Default::default()
    })
}

fn find_next_toc_page_url(doc: &kuchikiki::NodeRef, home_url: &str, page: usize) -> Option<String> {
    let needle = format!("?p={page}");
    if let Ok(links) = doc.select("a") {
        for a in links {
            if let Some(href) = a.attributes.borrow().get("href") {
                if href.contains(&needle) {
                    return resolve_href(home_url, href);
                }
            }
        }
    }
    None
}

fn parse_toc_page(
    doc: &kuchikiki::NodeRef,
    home_url: &str,
    ncode: &str,
    episodes: &mut Vec<TocEpisode>,
    seen: &mut HashSet<String>,
) {
    let mut current_chapter = String::new();
    if let Ok(items) = doc.select(
        ".p-eplist__chapter-title, .p-eplist__subtitle, .chapter_title, .subtitle a",
    ) {
        for node in items {
            let el = node.as_node();
            let class_str = node
                .attributes
                .borrow()
                .get("class")
                .unwrap_or("")
                .to_string();
            if class_str.contains("chapter") {
                current_chapter = el.text_contents().trim().to_string();
                continue;
            }
            let href_opt = if el
                .as_element()
                .is_some_and(|e| e.name.local.as_ref() == "a")
            {
                node.attributes.borrow().get("href").map(|s| s.to_string())
            } else {
                el.select_first("a")
                    .ok()
                    .and_then(|a| a.attributes.borrow().get("href").map(|s| s.to_string()))
            };
            let Some(href) = href_opt else {
                continue;
            };
            let Some(full_url) = resolve_href(home_url, &href) else {
                continue;
            };
            let (_, ep_opt, _) = extract_ncode_and_ep(&full_url);
            let Some(ep_id) = ep_opt else {
                continue;
            };
            if !ep_id.chars().all(|c| c.is_ascii_digit()) || !seen.insert(ep_id.clone()) {
                continue;
            }
            let title = el.text_contents().trim().to_string();
            let order = episodes.len() + 1;
            episodes.push(TocEpisode {
                episode_id: ep_id.clone(),
                title: if title.is_empty() {
                    format!("{order}화")
                } else {
                    title
                },
                url: format!("{home_url}{ep_id}/"),
                chapter_title: current_chapter.clone(),
                order,
                cached: false,
                translated_count: 0,
                total_count: 0,
            });
        }
    }

    if episodes.is_empty() {
        let prefix = format!("/{ncode}/");
        if let Ok(links) = doc.select("a") {
            for a in links {
                let Some(href) = a.attributes.borrow().get("href").map(|s| s.to_string()) else {
                    continue;
                };
                if !href.to_ascii_lowercase().contains(&prefix) {
                    continue;
                }
                let Some(full_url) = resolve_href(home_url, &href) else {
                    continue;
                };
                let (_, ep_opt, _) = extract_ncode_and_ep(&full_url);
                let Some(ep_id) = ep_opt else {
                    continue;
                };
                if ep_id.chars().all(|c| c.is_ascii_digit()) && seen.insert(ep_id.clone()) {
                    let title = a.text_contents().trim().to_string();
                    let order = episodes.len() + 1;
                    episodes.push(TocEpisode {
                        episode_id: ep_id,
                        title: if title.is_empty() {
                            format!("{order}화")
                        } else {
                            title
                        },
                        url: full_url,
                        chapter_title: String::new(),
                        order,
                        cached: false,
                        translated_count: 0,
                        total_count: 0,
                    });
                }
            }
        }
    }
}

pub fn parse_episode_html(
    url_str: &str,
    html: &str,
    known_work_id: Option<&str>,
) -> Result<FetchedEpisode, String> {
    let doc = parse_html(html);
    let (ncode_opt, ep_opt, host) = extract_ncode_and_ep(url_str);
    let derived_work_id = canonical_work_key(url_str).map(|(_, k)| k);
    let work_id = known_work_id
        .map(|s| s.to_string())
        .or_else(|| derived_work_id.clone())
        .unwrap_or_else(|| "narou:unknown".to_string());
    let ep_id = ep_opt.unwrap_or_else(|| crate::library::stable_id_from_str(url_str));
    let work_home_url = ncode_opt.map(|nc| format!("https://{host}/{nc}/"));

    let mut ep_title = String::new();
    for sel in [".p-novel__title", ".novel_subtitle", "h1"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                ep_title = t;
                break;
            }
        }
    }

    let mut work_title_jp = String::new();
    for sel in [".c-announce a[href*='syosetu.com']", ".contents1 a"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                work_title_jp = t;
                break;
            }
        }
    }

    let mut lines = Vec::new();
    if let Ok(blocks) = doc.select(".p-novel__text") {
        for blk in blocks {
            let cls = blk
                .attributes
                .borrow()
                .get("class")
                .unwrap_or("")
                .to_string();
            if cls.contains("preface") || cls.contains("afterword") {
                continue;
            }
            if let Ok(p_nodes) = blk.as_node().select("p") {
                for p in p_nodes {
                    let text = ruby_flattened_plain_text(p.as_node());
                    if text.trim().is_empty() {
                        lines.push(String::new());
                    } else {
                        for sub in text.lines() {
                            lines.push(sub.to_string());
                        }
                    }
                }
            }
        }
    }

    if lines.is_empty() {
        if let Ok(honbun) = doc.select_first("#novel_honbun") {
            if let Ok(p_nodes) = honbun.as_node().select("p") {
                for p in p_nodes {
                    let text = ruby_flattened_plain_text(p.as_node());
                    if text.trim().is_empty() {
                        lines.push(String::new());
                    } else {
                        for sub in text.lines() {
                            lines.push(sub.to_string());
                        }
                    }
                }
            }
        }
    }

    if lines.is_empty() {
        return Err(
            "나로우 에피소드 본문(.p-novel__text / #novel_honbun)을 찾지 못했습니다.".to_string(),
        );
    }

    let mut prev_url = None;
    let mut next_url = None;
    if let Ok(a) = doc.select_first("a.c-pager__item--before") {
        if let Some(href) = a.attributes.borrow().get("href") {
            prev_url = resolve_href(url_str, href);
        }
    }
    if let Ok(a) = doc.select_first("a.c-pager__item--next") {
        if let Some(href) = a.attributes.borrow().get("href") {
            next_url = resolve_href(url_str, href);
        }
    }
    if prev_url.is_none() || next_url.is_none() {
        if let Ok(links) = doc.select(".novel_bn a") {
            for a in links {
                let txt = a.text_contents();
                if let Some(href) = a.attributes.borrow().get("href") {
                    if txt.contains("前") && prev_url.is_none() {
                        prev_url = resolve_href(url_str, href);
                    } else if txt.contains("次") && next_url.is_none() {
                        next_url = resolve_href(url_str, href);
                    }
                }
            }
        }
    }

    let doc_id = format!("{work_id}::{ep_id}");
    let paragraphs = build_paragraphs_from_lines(&lines, &doc_id);
    if paragraphs.is_empty() {
        return Err("에피소드 본문에 추출된 문장이 없습니다.".to_string());
    }

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let discovered_work = work_home_url.clone().map(|home| WorkProfile {
        id: work_id.clone(),
        home_url: Some(home),
        site_kind: WebSiteKind::Narou,
        jp_title: work_title_jp.clone(),
        last_episode_id: Some(ep_id.clone()),
        created_at: Some(now.clone()),
        updated_at: now.clone(),
        ..Default::default()
    });

    Ok(FetchedEpisode {
        doc: NovelDocument {
            id: doc_id,
            work_id: Some(work_id),
            episode_id: Some(ep_id),
            title: ep_title,
            work_title_jp,
            site_kind: WebSiteKind::Narou,
            source: DocumentSource::WebEpisode {
                work_id: derived_work_id.unwrap_or_default(),
                episode_id: String::new(),
                url: url_str.to_string(),
                work_home_url,
                prev_url,
                next_url,
            },
            paragraphs,
            updated_at: now,
        },
        discovered_work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_narou_episode_parsing() {
        let html = r#"
        <html><body>
          <h1 class="p-novel__title">第一話</h1>
          <div class="p-novel__text p-novel__text--preface"><p>前書き</p></div>
          <div class="p-novel__text">
            <p>「おはようございます」</p>
            <p>今日もいい天気だ。</p>
          </div>
          <a class="c-pager__item--next" href="/n1234ab/2/">次へ</a>
        </body></html>
        "#;
        let fetched =
            parse_episode_html("https://ncode.syosetu.com/n1234ab/1/", html, None).expect("narou");
        assert_eq!(fetched.doc.title, "第一話");
        assert_eq!(fetched.doc.paragraphs.len(), 2);
        assert_eq!(
            fetched.doc.paragraphs[0].sentences[0].orig_raw,
            "「おはようございます」"
        );
    }
}
