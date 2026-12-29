use crate::library::canonical_work_key;
use crate::models::{DocumentSource, NovelDocument, TocEpisode, WebSiteKind, WorkProfile};
use crate::text_loader::build_paragraphs_from_lines;
use crate::web::{parse_html, resolve_href, ruby_flattened_plain_text, FetchedEpisode};
use chrono::Local;
use serde_json::Value;
use std::collections::HashSet;

fn extract_next_data(doc: &kuchikiki::NodeRef) -> Option<Value> {
    let script = doc.select_first("script#__NEXT_DATA__").ok()?;
    serde_json::from_str::<Value>(&script.text_contents()).ok()
}

fn extract_ids_from_url(url_str: &str) -> (Option<String>, Option<String>) {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return (None, None);
    };
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let work_id = if segs.len() >= 2 && segs[0] == "works" {
        Some(segs[1].to_string())
    } else {
        None
    };
    let ep_id = if segs.len() >= 4 && segs[0] == "works" && segs[2] == "episodes" {
        Some(segs[3].to_string())
    } else {
        None
    };
    (work_id, ep_id)
}

pub fn parse_work_html(url_str: &str, html: &str) -> Result<WorkProfile, String> {
    let doc = parse_html(html);
    let (work_num_opt, _) = extract_ids_from_url(url_str);
    let work_num = work_num_opt
        .ok_or_else(|| "카쿠요무 작품 ID를 URL에서 찾을 수 없습니다.".to_string())?;
    let work_id = format!("kakuyomu:{work_num}");
    let home_url = format!("https://kakuyomu.jp/works/{work_num}");

    let mut jp_title = String::new();
    let mut author = String::new();
    let mut episodes = Vec::new();

    if let Some(next_data) = extract_next_data(&doc) {
        if let Some(apollo) = next_data
            .pointer("/props/pageProps/__APOLLO_STATE__")
            .and_then(|v| v.as_object())
        {
            if let Some(work_obj) = apollo.get(&format!("Work:{work_num}")) {
                if let Some(t) = work_obj.get("title").and_then(|v| v.as_str()) {
                    jp_title = t.trim().to_string();
                }
                if let Some(auth_ref) = work_obj
                    .pointer("/author/__ref")
                    .and_then(|v| v.as_str())
                    .and_then(|r| apollo.get(r))
                {
                    if let Some(name) = auth_ref
                        .get("activityName")
                        .or_else(|| auth_ref.get("name"))
                        .and_then(|v| v.as_str())
                    {
                        author = name.trim().to_string();
                    }
                }
                if let Some(toc_refs) = work_obj
                    .get("tableOfContentsV2")
                    .or_else(|| work_obj.get("tableOfContents"))
                    .and_then(|v| v.as_array())
                {
                    let mut order = 0usize;
                    let mut seen_ids = HashSet::new();
                    for toc_ref in toc_refs {
                        let Some(toc_key) = toc_ref.get("__ref").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let Some(toc_obj) = apollo.get(toc_key) else {
                            continue;
                        };
                        if toc_key.starts_with("Episode:") {
                            let ep_id = toc_obj
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let ep_title = toc_obj
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if !ep_id.is_empty() && seen_ids.insert(ep_id.clone()) {
                                order += 1;
                                episodes.push(TocEpisode {
                                    episode_id: ep_id.clone(),
                                    title: if ep_title.is_empty() {
                                        format!("{order}화")
                                    } else {
                                        ep_title
                                    },
                                    url: format!(
                                        "https://kakuyomu.jp/works/{work_num}/episodes/{ep_id}"
                                    ),
                                    chapter_title: String::new(),
                                    order,
                                    cached: false,
                                    translated_count: 0,
                                    total_count: 0,
                                });
                            }
                            continue;
                        }
                        let chapter_title = toc_obj
                            .pointer("/chapter/__ref")
                            .and_then(|v| v.as_str())
                            .and_then(|r| apollo.get(r))
                            .and_then(|c| c.get("title"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if let Some(ep_refs) =
                            toc_obj.get("episodeUnions").and_then(|v| v.as_array())
                        {
                            for ep_ref in ep_refs {
                                let Some(ep_key) = ep_ref.get("__ref").and_then(|v| v.as_str())
                                else {
                                    continue;
                                };
                                let Some(ep_obj) = apollo.get(ep_key) else {
                                    continue;
                                };
                                let ep_id = ep_obj
                                    .get("id")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let ep_title = ep_obj
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                if !ep_id.is_empty() && seen_ids.insert(ep_id.clone()) {
                                    order += 1;
                                    episodes.push(TocEpisode {
                                        episode_id: ep_id.clone(),
                                        title: if ep_title.is_empty() {
                                            format!("{order}화")
                                        } else {
                                            ep_title
                                        },
                                        url: format!(
                                            "https://kakuyomu.jp/works/{work_num}/episodes/{ep_id}"
                                        ),
                                        chapter_title: chapter_title.clone(),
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
            }
        }
    }

    if jp_title.is_empty() {
        for sel in ["#workTitle a", "h1", "title"] {
            if let Ok(el) = doc.select_first(sel) {
                let txt = el.text_contents().trim().to_string();
                if !txt.is_empty() {
                    jp_title = txt
                        .split(" - カクヨム")
                        .next()
                        .unwrap_or(&txt)
                        .trim()
                        .to_string();
                    break;
                }
            }
        }
    }
    if author.is_empty() {
        if let Ok(el) = doc.select_first("#workAuthor-activityName a, #workAuthor-activityName") {
            author = el.text_contents().trim().to_string();
        }
    }

    if episodes.is_empty() {
        let mut seen = HashSet::new();
        let date_suffix_re =
            regex::Regex::new(r"\d{4}年\d{1,2}月\d{1,2}日公開.*$").expect("valid date regex");
        if let Ok(links) = doc.select("a[href*='/episodes/']") {
            for a in links {
                let attrs = a.attributes.borrow();
                let Some(href) = attrs.get("href") else {
                    continue;
                };
                if let Some(full) = resolve_href(&home_url, href) {
                    let (_, ep_opt) = extract_ids_from_url(&full);
                    if let Some(ep_id) = ep_opt {
                        let raw_txt = a.text_contents().trim().to_string();
                        if raw_txt.contains("話目から読む") || raw_txt.contains("最初から読む") {
                            continue;
                        }
                        if seen.insert(ep_id.clone()) {
                            let ep_title = date_suffix_re.replace(&raw_txt, "").trim().to_string();
                            let order = episodes.len() + 1;
                            episodes.push(TocEpisode {
                                episode_id: ep_id.clone(),
                                title: if ep_title.is_empty() {
                                    format!("{order}화")
                                } else {
                                    ep_title
                                },
                                url: format!(
                                    "https://kakuyomu.jp/works/{work_num}/episodes/{ep_id}"
                                ),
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
    }

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    Ok(WorkProfile {
        id: work_id,
        home_url: Some(home_url),
        site_kind: WebSiteKind::Kakuyomu,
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
    let (work_num_opt, ep_id_opt) = extract_ids_from_url(url_str);
    let derived_work_id = canonical_work_key(url_str).map(|(_, k)| k);
    let work_id = known_work_id
        .map(|s| s.to_string())
        .or_else(|| derived_work_id.clone())
        .unwrap_or_else(|| "kakuyomu:unknown".to_string());
    let ep_id = ep_id_opt.unwrap_or_else(|| crate::library::stable_id_from_str(url_str));
    let work_home_url = work_num_opt
        .as_ref()
        .map(|wn| format!("https://kakuyomu.jp/works/{wn}"));

    let mut ep_title = String::new();
    for sel in [".widget-episodeTitle", "header#contentMain-header h1", "h1"] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                ep_title = t;
                break;
            }
        }
    }

    let mut work_title_jp = String::new();
    for sel in [
        "#contentMain-header-workTitle",
        ".workTitle",
        "p#contentMain-header-workTitle a",
    ] {
        if let Ok(el) = doc.select_first(sel) {
            let t = el.text_contents().trim().to_string();
            if !t.is_empty() {
                work_title_jp = t;
                break;
            }
        }
    }

    let mut lines: Vec<String> = Vec::new();
    if let Ok(body_node) = doc.select_first(".widget-episodeBody") {
        let mut collected_p = false;
        if let Ok(p_nodes) = body_node.as_node().select("p") {
            for p in p_nodes {
                collected_p = true;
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
        if !collected_p {
            let text = ruby_flattened_plain_text(body_node.as_node());
            lines.extend(text.lines().map(|l| l.to_string()));
        }
    }

    if lines.is_empty() {
        return Err("카쿠요무 에피소드 본문(.widget-episodeBody)을 찾지 못했습니다.".to_string());
    }

    let mut prev_url = None;
    let mut next_url = None;
    for sel in [
        "#contentMain-readPreviousEpisode",
        "a[data-link-type='previous-episode']",
    ] {
        if let Ok(a) = doc.select_first(sel) {
            if let Some(href) = a.attributes.borrow().get("href") {
                prev_url = resolve_href(url_str, href);
                break;
            }
        }
    }
    for sel in [
        "#contentMain-readNextEpisode",
        "a[data-link-type='next-episode']",
    ] {
        if let Ok(a) = doc.select_first(sel) {
            if let Some(href) = a.attributes.borrow().get("href") {
                next_url = resolve_href(url_str, href);
                break;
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
        site_kind: WebSiteKind::Kakuyomu,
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
            site_kind: WebSiteKind::Kakuyomu,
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
    fn test_kakuyomu_episode_parsing_with_ruby() {
        let html = r#"
        <html><body>
          <p id="contentMain-header-workTitle">テスト作品</p>
          <h1 class="widget-episodeTitle">第1話 始まり</h1>
          <div class="widget-episodeBody">
            <p><ruby><rb>黒羽</rb><rp>(</rp><rt>くろは</rt><rp>)</rp></ruby>は歩いた。</p>
            <p>空が青い。</p>
          </div>
          <a id="contentMain-readPreviousEpisode" href="/works/111/episodes/221">前</a>
          <a id="contentMain-readNextEpisode" href="/works/111/episodes/223">次</a>
        </body></html>
        "#;
        let fetched =
            parse_episode_html("https://kakuyomu.jp/works/111/episodes/222", html, None)
                .expect("parse kakuyomu");
        assert_eq!(fetched.doc.title, "第1話 始まり");
        assert_eq!(fetched.doc.paragraphs.len(), 2);
        assert_eq!(
            fetched.doc.paragraphs[0].sentences[0].orig_raw,
            "黒羽(くろは)は歩いた。"
        );
    }

    #[test]
    fn test_kakuyomu_work_next_data_parsing() {
        let html = r#"
        <html><body>
          <script id="__NEXT_DATA__" type="application/json">
          {
            "props": {
              "pageProps": {
                "__APOLLO_STATE__": {
                  "Work:111": {
                    "title": "テスト作品",
                    "author": {"__ref": "UserAccount:1"},
                    "tableOfContents": [{"__ref": "TableOfContentsChapter:1"}]
                  },
                  "UserAccount:1": {"activityName": "著者A"},
                  "TableOfContentsChapter:1": {
                    "chapter": null,
                    "episodeUnions": [{"__ref": "Episode:222"}]
                  },
                  "Episode:222": {"id": "222", "title": "第1話"}
                }
              }
            }
          }
          </script>
        </body></html>
        "#;
        let work = parse_work_html("https://kakuyomu.jp/works/111", html).expect("work");
        assert_eq!(work.jp_title, "テスト作品");
        assert_eq!(work.author, "著者A");
        assert_eq!(work.episodes.len(), 1);
    }
}
