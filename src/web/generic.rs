use crate::library::stable_id_from_str;
use crate::models::{DocumentSource, NovelDocument, TocEpisode, WebSiteKind, WorkProfile};
use crate::text_loader::build_paragraphs_from_lines;
use crate::web::{parse_html, ruby_flattened_plain_text, FetchedEpisode};
use chrono::Local;

pub fn parse_work_html(url_str: &str, html: &str) -> Result<WorkProfile, String> {
    let doc = parse_html(html);
    let mut jp_title = String::new();
    for sel in ["h1", "title"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                jp_title = t;
                break;
            }
        }
    }
    let work_id = format!("web_{}", stable_id_from_str(url_str));
    let ep_id = stable_id_from_str(url_str);
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    Ok(WorkProfile {
        id: work_id,
        home_url: Some(url_str.to_string()),
        site_kind: WebSiteKind::Generic,
        jp_title: jp_title.clone(),
        episodes: vec![TocEpisode {
            episode_id: ep_id,
            title: if jp_title.is_empty() {
                "본문".to_string()
            } else {
                jp_title
            },
            url: url_str.to_string(),
            chapter_title: String::new(),
            order: 1,
            cached: false,
            translated_count: 0,
            total_count: 0,
        }],
        created_at: Some(now.clone()),
        updated_at: now,
        ..Default::default()
    })
}

pub fn parse_episode_html(
    url_str: &str,
    html: &str,
    known_work_id: Option<&str>,
) -> Result<FetchedEpisode, String> {
    let doc = parse_html(html);
    let mut title = String::new();
    for sel in ["article h1", "main h1", "h1", "title"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                title = t;
                break;
            }
        }
    }

    let mut lines = Vec::new();
    for container_sel in ["article", "main", "body"] {
        if let Ok(container) = doc.select_first(container_sel) {
            if let Ok(p_nodes) = container.as_node().select("p") {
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
            if !lines.is_empty() {
                break;
            }
        }
    }

    if lines.is_empty() {
        return Err("웹페이지에서 본문 문단(<p>)을 추출하지 못했습니다.".to_string());
    }

    let work_id = known_work_id
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("web_{}", stable_id_from_str(url_str)));
    let ep_id = stable_id_from_str(url_str);
    let doc_id = format!("{work_id}::{ep_id}");
    let paragraphs = build_paragraphs_from_lines(&lines, &doc_id);
    if paragraphs.is_empty() {
        return Err("추출된 본문 문장이 비어 있습니다.".to_string());
    }

    Ok(FetchedEpisode {
        doc: NovelDocument {
            id: doc_id,
            work_id: Some(work_id),
            episode_id: Some(ep_id),
            title,
            work_title_jp: String::new(),
            site_kind: WebSiteKind::Generic,
            source: DocumentSource::WebEpisode {
                work_id: String::new(),
                episode_id: String::new(),
                url: url_str.to_string(),
                work_home_url: None,
                prev_url: None,
                next_url: None,
            },
            paragraphs,
            updated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        },
        discovered_work: None,
    })
}
