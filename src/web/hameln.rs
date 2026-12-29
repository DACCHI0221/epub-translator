use crate::library::canonical_work_key;
use crate::models::{DocumentSource, NovelDocument, TocEpisode, WebSiteKind, WorkProfile};
use crate::text_loader::build_paragraphs_from_lines;
use crate::web::{parse_html, resolve_href, ruby_flattened_plain_text, FetchedEpisode};
use chrono::Local;
use std::collections::HashSet;

fn extract_novel_and_ep(url_str: &str) -> (Option<String>, Option<String>) {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return (None, None);
    };
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let novel_id = if segs.len() >= 2 && segs[0] == "novel" {
        Some(segs[1].to_string())
    } else {
        None
    };
    let ep = if segs.len() >= 3 {
        Some(segs[2].trim_end_matches(".html").to_string())
    } else {
        None
    };
    (novel_id, ep)
}

pub fn parse_work_html(url_str: &str, html: &str) -> Result<WorkProfile, String> {
    let doc = parse_html(html);
    let (novel_id_opt, _) = extract_novel_and_ep(url_str);
    let novel_id = novel_id_opt
        .ok_or_else(|| "하멜른 작품 ID를 URL에서 찾을 수 없습니다.".to_string())?;
    let work_id = format!("hameln:{novel_id}");
    let home_url = format!("https://syosetu.org/novel/{novel_id}/");

    let mut jp_title = String::new();
    for sel in [".ss span[itemprop='name']", ".ss h1", "h1", "title"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                jp_title = t
                    .split(" - ハーメルン")
                    .next()
                    .unwrap_or(&t)
                    .trim()
                    .to_string();
                break;
            }
        }
    }

    let mut author = String::new();
    if let Ok(el) = doc.select_first("span[itemprop='author']") {
        author = el.text_contents().trim().to_string();
    }

    let mut episodes = Vec::new();
    let mut seen = HashSet::new();
    if let Ok(links) = doc.select("table a, .ss a") {
        for a in links {
            let Some(href) = a.attributes.borrow().get("href").map(|s| s.to_string()) else {
                continue;
            };
            let Some(full) = resolve_href(&home_url, &href) else {
                continue;
            };
            let (_, ep_opt) = extract_novel_and_ep(&full);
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
                    url: full,
                    chapter_title: String::new(),
                    order,
                    cached: false,
                    translated_count: 0,
                    total_count: 0,
                });
            }
        }
    }

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    Ok(WorkProfile {
        id: work_id,
        home_url: Some(home_url),
        site_kind: WebSiteKind::Hameln,
        jp_title,
        author,
        episodes,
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
    let (novel_id_opt, ep_opt) = extract_novel_and_ep(url_str);
    let derived_work_id = canonical_work_key(url_str).map(|(_, k)| k);
    let work_id = known_work_id
        .map(|s| s.to_string())
        .or_else(|| derived_work_id.clone())
        .unwrap_or_else(|| "hameln:unknown".to_string());
    let ep_id = ep_opt.unwrap_or_else(|| crate::library::stable_id_from_str(url_str));
    let work_home_url = novel_id_opt.map(|nid| format!("https://syosetu.org/novel/{nid}/"));

    let mut ep_title = String::new();
    for sel in [".ss span[style*='font-size']", "h1", "title"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                ep_title = t;
                break;
            }
        }
    }

    let mut work_title_jp = String::new();
    if let Ok(el) = doc.select_first(".ss a[href*='./']") {
        work_title_jp = el.text_contents().trim().to_string();
    }

    let mut lines = Vec::new();
    if let Ok(honbun) = doc.select_first("#honbun") {
        let mut got_p = false;
        if let Ok(p_nodes) = honbun.as_node().select("p") {
            for p in p_nodes {
                got_p = true;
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
        if !got_p {
            let text = ruby_flattened_plain_text(honbun.as_node());
            lines.extend(text.lines().map(|l| l.to_string()));
        }
    }

    if lines.is_empty() {
        return Err("하멜른 에피소드 본문(#honbun)을 찾지 못했습니다.".to_string());
    }

    let mut prev_url = None;
    let mut next_url = None;
    if let Ok(links) = doc.select("a") {
        for a in links {
            let txt = a.text_contents();
            if let Some(href) = a.attributes.borrow().get("href") {
                if (txt.contains("前の話") || txt.contains("<<")) && prev_url.is_none() {
                    prev_url = resolve_href(url_str, href);
                } else if (txt.contains("次の話") || txt.contains(">>")) && next_url.is_none() {
                    next_url = resolve_href(url_str, href);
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
        site_kind: WebSiteKind::Hameln,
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
            site_kind: WebSiteKind::Hameln,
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
    fn test_hameln_episode_parsing() {
        let html = r#"
        <html><body>
          <div id="honbun">
            <p>静かな朝だった。</p>
          </div>
          <a href="./2.html">次の話</a>
        </body></html>
        "#;
        let fetched =
            parse_episode_html("https://syosetu.org/novel/999/1.html", html, None).expect("hameln");
        assert_eq!(fetched.doc.paragraphs.len(), 1);
        assert_eq!(
            fetched.doc.paragraphs[0].sentences[0].orig_raw,
            "静かな朝だった。"
        );
    }
}
