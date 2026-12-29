pub mod generic;
pub mod hameln;
pub mod kakuyomu;
pub mod narou;

use crate::models::{NovelDocument, WebSiteKind, WorkProfile};
use kuchikiki::traits::TendrilSink;
use kuchikiki::{NodeData, NodeRef};
use reqwest::header::{HeaderMap, HeaderValue, COOKIE, USER_AGENT};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct FetchedEpisode {
    pub doc: NovelDocument,
    pub discovered_work: Option<WorkProfile>,
}

pub fn build_web_client() -> Result<reqwest::Client, String> {
    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        ),
    );
    headers.insert(COOKIE, HeaderValue::from_static("over18=yes"));

    reqwest::Client::builder()
        .default_headers(headers)
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()
        .map_err(|e| format!("웹 HTTP 클라이언트 생성 실패: {e}"))
}

pub fn detect_site_kind(raw_url: &str) -> WebSiteKind {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return WebSiteKind::Generic;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if host.contains("kakuyomu.jp") {
        WebSiteKind::Kakuyomu
    } else if host.contains("syosetu.com") {
        WebSiteKind::Narou
    } else if host.contains("syosetu.org") {
        WebSiteKind::Hameln
    } else {
        WebSiteKind::Generic
    }
}

pub async fn fetch_html(
    client: &reqwest::Client,
    raw_url: &str,
) -> Result<(String, String), String> {
    let resp = client
        .get(raw_url.trim())
        .send()
        .await
        .map_err(|e| format!("페이지 요청 실패 ({raw_url}): {e}"))?;
    let final_url = resp.url().to_string();
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {status} 오류 ({final_url})"));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("응답 본문 수신 실패: {e}"))?;
    let html = crate::text_loader::decode_bytes_auto(&bytes);
    Ok((final_url, html))
}

pub async fn fetch_work_profile(
    client: &reqwest::Client,
    raw_url: &str,
) -> Result<WorkProfile, String> {
    let site = detect_site_kind(raw_url);
    let normalized = normalize_work_home_url(raw_url, site);
    let (final_url, html) = fetch_html(client, &normalized).await?;

    match site {
        WebSiteKind::Kakuyomu => kakuyomu::parse_work_html(&final_url, &html),
        WebSiteKind::Narou => narou::fetch_and_parse_work(client, &final_url, &html).await,
        WebSiteKind::Hameln => hameln::parse_work_html(&final_url, &html),
        WebSiteKind::Generic | WebSiteKind::Local | WebSiteKind::Epub => {
            generic::parse_work_html(&final_url, &html)
        }
    }
}

pub async fn fetch_episode(
    client: &reqwest::Client,
    raw_url: &str,
    known_work_id: Option<&str>,
) -> Result<FetchedEpisode, String> {
    let site = detect_site_kind(raw_url);
    let (final_url, html) = fetch_html(client, raw_url).await?;

    match site {
        WebSiteKind::Kakuyomu => kakuyomu::parse_episode_html(&final_url, &html, known_work_id),
        WebSiteKind::Narou => narou::parse_episode_html(&final_url, &html, known_work_id),
        WebSiteKind::Hameln => hameln::parse_episode_html(&final_url, &html, known_work_id),
        WebSiteKind::Generic | WebSiteKind::Local | WebSiteKind::Epub => {
            generic::parse_episode_html(&final_url, &html, known_work_id)
        }
    }
}

pub fn normalize_work_home_url(raw_url: &str, site: WebSiteKind) -> String {
    let trimmed = raw_url.trim();
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return trimmed.to_string();
    };
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    match site {
        WebSiteKind::Kakuyomu if segs.len() >= 2 && segs[0] == "works" => {
            format!("https://kakuyomu.jp/works/{}", segs[1])
        }
        WebSiteKind::Narou if !segs.is_empty() => {
            let host = parsed.host_str().unwrap_or("ncode.syosetu.com");
            format!("https://{}/{}/", host, segs[0])
        }
        WebSiteKind::Hameln if segs.len() >= 2 && segs[0] == "novel" => {
            format!("https://syosetu.org/novel/{}/", segs[1])
        }
        _ => trimmed.to_string(),
    }
}

pub fn parse_html(html: &str) -> NodeRef {
    kuchikiki::parse_html().one(html)
}

pub fn flatten_ruby_node(ruby_node: &NodeRef) -> String {
    let mut rb = String::new();
    let mut rt = String::new();
    collect_ruby_parts(ruby_node, false, &mut rb, &mut rt);
    let rb_trimmed = rb.trim();
    let rt_trimmed = rt.trim();
    if !rb_trimmed.is_empty() && !rt_trimmed.is_empty() {
        format!("{rb_trimmed}({rt_trimmed})")
    } else {
        format!("{rb_trimmed}{rt_trimmed}")
    }
}

fn collect_ruby_parts(node: &NodeRef, in_rt_or_rp: bool, rb: &mut String, rt: &mut String) {
    match node.data() {
        NodeData::Text(t) => {
            if !in_rt_or_rp {
                rb.push_str(&t.borrow());
            }
        }
        NodeData::Element(el) => {
            let tag = el.name.local.as_ref();
            if tag.eq_ignore_ascii_case("rt") {
                rt.push_str(node.text_contents().trim());
                return;
            }
            if tag.eq_ignore_ascii_case("rp") {
                return;
            }
            for child in node.children() {
                collect_ruby_parts(&child, in_rt_or_rp, rb, rt);
            }
        }
        _ => {
            for child in node.children() {
                collect_ruby_parts(&child, in_rt_or_rp, rb, rt);
            }
        }
    }
}

pub fn ruby_flattened_plain_text(node: &NodeRef) -> String {
    let mut out = String::new();
    collect_ruby_flattened_plain(node, &mut out);
    out.replace('\u{00A0}', " ")
        .lines()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

fn collect_ruby_flattened_plain(node: &NodeRef, out: &mut String) {
    match node.data() {
        NodeData::Text(t) => out.push_str(&t.borrow()),
        NodeData::Element(el) => {
            let tag = el.name.local.as_ref();
            if tag.eq_ignore_ascii_case("ruby") {
                out.push_str(&flatten_ruby_node(node));
            } else if tag.eq_ignore_ascii_case("br") {
                out.push('\n');
            } else if matches!(tag.to_ascii_lowercase().as_str(), "script" | "style") {
                return;
            } else {
                for child in node.children() {
                    collect_ruby_flattened_plain(&child, out);
                }
            }
        }
        _ => {
            for child in node.children() {
                collect_ruby_flattened_plain(&child, out);
            }
        }
    }
}

pub fn resolve_href(base_url: &str, href: &str) -> Option<String> {
    let base = url::Url::parse(base_url).ok()?;
    base.join(href.trim()).ok().map(|u| u.to_string())
}
