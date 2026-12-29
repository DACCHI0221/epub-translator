use crate::config::resolve_portable_root;
use crate::models::{
    AppConfig, GlossaryEntry, NovelDocument, SentenceStatus, TocEpisode, WebSiteKind, WorkProfile,
    APP_VERSION,
};
use chrono::Local;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct WorksIndex {
    works: Vec<WorkProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryBackupPayload {
    pub version: String,
    pub exported_at: String,
    pub works: Vec<WorkProfile>,
    #[serde(default)]
    pub config: Option<AppConfig>,
}

pub fn library_dir() -> PathBuf {
    resolve_portable_root().join("library")
}

pub fn works_index_path() -> PathBuf {
    library_dir().join("works.json")
}

pub fn work_dir(work_id: &str) -> PathBuf {
    library_dir().join("works").join(sanitize_filename(work_id))
}

pub fn episode_cache_path(work_id: &str, episode_id: &str) -> PathBuf {
    let safe_ep = sanitize_filename(episode_id);
    work_dir(work_id)
        .join("episodes")
        .join(format!("{safe_ep}.json"))
}

fn atomic_write_json<T: Serialize>(path: &Path, val: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("디렉터리 생성 실패: {e}"))?;
    }
    let json = serde_json::to_string_pretty(val).map_err(|e| format!("직렬화 실패: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes()).map_err(|e| format!("임시 파일 쓰기 실패: {e}"))?;
    for attempt in 0..3 {
        if fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
    let res = fs::write(path, json.as_bytes());
    let _ = fs::remove_file(&tmp);
    res.map_err(|e| format!("파일 저장 실패: {e}"))
}

pub fn sanitize_filename(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "item".to_string()
    } else {
        s
    }
}

pub fn stable_id_from_str(seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hex::encode(&hasher.finalize()[..8])
}

pub fn extract_first_number(s: &str) -> Option<u64> {
    let mut digits = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if ('０'..='９').contains(&ch) {
            digits.push(((ch as u32 - '０' as u32) as u8 + b'0') as char);
        } else if !digits.is_empty() {
            break;
        }
    }
    digits.parse::<u64>().ok()
}

pub fn compare_natural_str(a: &str, b: &str) -> std::cmp::Ordering {
    let mut a_chars = a.chars().peekable();
    let mut b_chars = b.chars().peekable();
    let to_ascii_digit = |c: char| -> Option<char> {
        if c.is_ascii_digit() {
            Some(c)
        } else if ('０'..='９').contains(&c) {
            Some(((c as u32 - '０' as u32) as u8 + b'0') as char)
        } else {
            None
        }
    };
    loop {
        match (a_chars.peek().copied(), b_chars.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ac), Some(bc)) => {
                if to_ascii_digit(ac).is_some() && to_ascii_digit(bc).is_some() {
                    let mut a_num = String::new();
                    while let Some(c) = a_chars.peek().copied() {
                        if let Some(d) = to_ascii_digit(c) {
                            a_num.push(d);
                            a_chars.next();
                        } else {
                            break;
                        }
                    }
                    let mut b_num = String::new();
                    while let Some(c) = b_chars.peek().copied() {
                        if let Some(d) = to_ascii_digit(c) {
                            b_num.push(d);
                            b_chars.next();
                        } else {
                            break;
                        }
                    }
                    let at = a_num.trim_start_matches('0');
                    let bt = b_num.trim_start_matches('0');
                    let ord = at.len().cmp(&bt.len()).then_with(|| at.cmp(bt));
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                } else {
                    a_chars.next();
                    b_chars.next();
                    let ord = ac.to_lowercase().cmp(bc.to_lowercase());
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                }
            }
        }
    }
}

pub fn sort_episodes_naturally(episodes: &mut [TocEpisode]) {
    episodes.sort_by(|a, b| {
        match (extract_first_number(&a.title), extract_first_number(&b.title)) {
            (Some(an), Some(bn)) if an != bn => an.cmp(&bn),
            _ => compare_natural_str(&a.title, &b.title).then_with(|| a.order.cmp(&b.order)),
        }
    });
    for (idx, ep) in episodes.iter_mut().enumerate() {
        ep.order = idx + 1;
    }
}

pub fn load_works() -> Vec<WorkProfile> {
    let mut works = load_works_from(&works_index_path());
    for w in &mut works {
        if w.site_kind != WebSiteKind::Epub {
            refresh_work_episode_stats(w);
        }
    }
    works
}

pub fn load_works_from(path: &Path) -> Vec<WorkProfile> {
    if let Ok(content) = fs::read_to_string(path) {
        if let Ok(idx) = serde_json::from_str::<WorksIndex>(&content) {
            return idx.works;
        }
    }
    Vec::new()
}

pub fn save_works(works: &[WorkProfile]) -> Result<(), String> {
    atomic_write_json(
        &works_index_path(),
        &WorksIndex {
            works: works.to_vec(),
        },
    )
}

pub fn load_cached_episode(work_id: &str, episode_id: &str) -> Option<NovelDocument> {
    load_cached_episode_from(&episode_cache_path(work_id, episode_id))
}

pub fn load_cached_episode_from(path: &Path) -> Option<NovelDocument> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str::<NovelDocument>(&content).ok()
}

pub fn save_cached_episode(doc: &NovelDocument) -> Result<(), String> {
    let (Some(work_id), Some(ep_id)) = (&doc.work_id, &doc.episode_id) else {
        return Ok(());
    };
    let mut snapshot = doc.clone();
    snapshot.updated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    atomic_write_json(&episode_cache_path(work_id, ep_id), &snapshot)
}

pub fn reset_cached_episode_translations(work_id: &str, episode_id: &str) -> Result<bool, String> {
    let path = episode_cache_path(work_id, episode_id);
    let Some(mut doc) = load_cached_episode_from(&path) else {
        return Ok(false);
    };
    for p in &mut doc.paragraphs {
        for s in &mut p.sentences {
            s.trans.clear();
            s.status = SentenceStatus::Pending;
        }
    }
    doc.updated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    atomic_write_json(&path, &doc)?;
    Ok(true)
}

#[allow(dead_code)]
pub fn apply_cached_translations_if_matching(cached: &NovelDocument, target: &mut NovelDocument) {
    let mut map: HashMap<String, String> = HashMap::new();
    for p in &cached.paragraphs {
        for s in &p.sentences {
            if s.status == SentenceStatus::Completed && !s.trans.trim().is_empty() {
                map.insert(s.orig_raw.trim().to_string(), s.trans.clone());
            }
        }
    }
    if map.is_empty() {
        return;
    }
    for p in &mut target.paragraphs {
        for s in &mut p.sentences {
            if let Some(tr) = map.get(s.orig_raw.trim()) {
                s.trans = tr.clone();
                s.status = SentenceStatus::Completed;
            }
        }
    }
}

pub fn refresh_work_episode_stats(work: &mut WorkProfile) {
    if work.site_kind == WebSiteKind::Epub {
        return;
    }
    for ep in &mut work.episodes {
        if let Some(doc) = load_cached_episode(&work.id, &ep.episode_id) {
            ep.cached = true;
            ep.translated_count = doc.completed_sentences();
            ep.total_count = doc.total_sentences();
        } else {
            ep.cached = false;
        }
    }
}

pub fn canonical_work_key(url: &str) -> Option<(WebSiteKind, String)> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    if host.contains("kakuyomu.jp") && segs.len() >= 2 && segs[0] == "works" {
        return Some((WebSiteKind::Kakuyomu, format!("kakuyomu:{}", segs[1])));
    }
    if host.contains("syosetu.com") && !segs.is_empty() {
        return Some((
            WebSiteKind::Narou,
            format!("narou:{}", segs[0].to_ascii_lowercase()),
        ));
    }
    if host.contains("syosetu.org") && segs.len() >= 2 && segs[0] == "novel" {
        return Some((WebSiteKind::Hameln, format!("hameln:{}", segs[1])));
    }
    None
}

pub fn find_matching_work_idx(works: &[WorkProfile], url_or_home: &str) -> Option<usize> {
    if let Some((_, key)) = canonical_work_key(url_or_home) {
        for (idx, w) in works.iter().enumerate() {
            if let Some(home) = &w.home_url {
                if canonical_work_key(home).is_some_and(|(_, wk)| wk == key) {
                    return Some(idx);
                }
            }
            if w.id == key {
                return Some(idx);
            }
        }
    }
    let trimmed = url_or_home.trim().trim_end_matches('/');
    works.iter().position(|w| {
        w.home_url
            .as_deref()
            .is_some_and(|h| h.trim().trim_end_matches('/') == trimmed)
    })
}

pub fn merge_work_toc(existing: &mut WorkProfile, incoming: WorkProfile) {
    if existing.jp_title.trim().is_empty() && !incoming.jp_title.trim().is_empty() {
        existing.jp_title = incoming.jp_title;
    }
    if existing.author.trim().is_empty() && !incoming.author.trim().is_empty() {
        existing.author = incoming.author;
    }
    if existing.home_url.is_none() {
        existing.home_url = incoming.home_url;
    }
    let mut old_by_id: HashMap<String, TocEpisode> = existing
        .episodes
        .drain(..)
        .map(|ep| (ep.episode_id.clone(), ep))
        .collect();
    let mut merged = Vec::with_capacity(incoming.episodes.len());
    for mut ep in incoming.episodes {
        if let Some(old) = old_by_id.remove(&ep.episode_id) {
            ep.cached = old.cached;
            ep.translated_count = old.translated_count;
            ep.total_count = old.total_count;
        }
        merged.push(ep);
    }
    for (_, ep) in old_by_id {
        merged.push(ep);
    }
    if existing.site_kind != WebSiteKind::Local {
        sort_episodes_naturally(&mut merged);
    }
    existing.episodes = merged;
    refresh_work_episode_stats(existing);
    existing.updated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
}

pub fn upsert_episode_into_work(work: &mut WorkProfile, doc: &NovelDocument) {
    let Some(ep_id) = doc.episode_id.clone() else {
        return;
    };
    let done = doc.completed_sentences();
    let total = doc.total_sentences();
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(ep) = work.episodes.iter_mut().find(|e| e.episode_id == ep_id) {
        if !doc.title.trim().is_empty() && ep.title.trim().is_empty() {
            ep.title = doc.title.clone();
        }
        ep.cached = true;
        ep.translated_count = done;
        ep.total_count = total;
    } else {
        let url = match &doc.source {
            crate::models::DocumentSource::WebEpisode { url, .. } => url.clone(),
            _ => String::new(),
        };
        let order = work.episodes.len() + 1;
        work.episodes.push(TocEpisode {
            episode_id: ep_id.clone(),
            title: if doc.title.trim().is_empty() {
                format!("{order}화")
            } else {
                doc.title.clone()
            },
            url,
            chapter_title: String::new(),
            order,
            cached: true,
            translated_count: done,
            total_count: total,
        });
    }
    work.last_episode_id = Some(ep_id);
    work.last_read_at = Some(now.clone());
    work.updated_at = now;
}

pub fn upsert_epub_work(
    works: &mut Vec<WorkProfile>,
    epub_path: &Path,
    done: usize,
    total: usize,
) -> String {
    let id = format!("epub:{}", stable_id_from_str(&epub_path.to_string_lossy()));
    let stem = epub_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("EPUB")
        .to_string();
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(existing) = works
        .iter_mut()
        .find(|w| w.id == id || w.epub_path.as_deref() == Some(epub_path))
    {
        if existing.jp_title.trim().is_empty() {
            existing.jp_title = stem;
        }
        existing.epub_path = Some(epub_path.to_path_buf());
        if total > 0 {
            existing.epub_done_sentences = done;
            existing.epub_total_sentences = total;
        }
        existing.last_read_at = Some(now.clone());
        existing.updated_at = now;
        existing.id.clone()
    } else {
        let profile = WorkProfile {
            id: id.clone(),
            home_url: None,
            epub_path: Some(epub_path.to_path_buf()),
            site_kind: WebSiteKind::Epub,
            jp_title: stem.clone(),
            ko_title: stem,
            author: String::new(),
            epub_done_sentences: done,
            epub_total_sentences: total,
            last_read_at: Some(now.clone()),
            created_at: Some(now.clone()),
            updated_at: now,
            ..Default::default()
        };
        works.insert(0, profile);
        id
    }
}

pub fn create_local_txt_work(ko_title: String, jp_title: String) -> WorkProfile {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let seed = format!("{ko_title}:{jp_title}:{now}");
    WorkProfile {
        id: format!("local_{}", stable_id_from_str(&seed)),
        home_url: None,
        epub_path: None,
        site_kind: WebSiteKind::Local,
        jp_title: jp_title.trim().to_string(),
        ko_title: ko_title.trim().to_string(),
        author: String::new(),
        last_read_at: Some(now.clone()),
        created_at: Some(now.clone()),
        updated_at: now,
        ..Default::default()
    }
}

pub fn glossary_match_key(source_jp: &str) -> String {
    let trimmed = source_jp.trim();
    let base = trimmed
        .split('(')
        .next()
        .unwrap_or(trimmed)
        .split('（')
        .next()
        .unwrap_or(trimmed)
        .trim();
    if base.is_empty() {
        trimmed.to_string()
    } else {
        base.to_string()
    }
}

pub fn normalize_glossary_key(raw: &str) -> String {
    glossary_match_key(raw).to_lowercase()
}

pub fn select_relevant_glossary<'a>(
    glossary: &'a [GlossaryEntry],
    combined_context: &str,
    max_entries: usize,
) -> Vec<&'a GlossaryEntry> {
    let mut selected = Vec::new();
    for entry in glossary {
        if entry.source_jp.trim().is_empty() || entry.target_ko.trim().is_empty() {
            continue;
        }
        if entry.always_include {
            selected.push(entry);
            if selected.len() >= max_entries {
                return selected;
            }
        }
    }
    for entry in glossary {
        if entry.always_include
            || entry.source_jp.trim().is_empty()
            || entry.target_ko.trim().is_empty()
        {
            continue;
        }
        let full = entry.source_jp.trim();
        let base = glossary_match_key(full);
        if combined_context.contains(full) || (!base.is_empty() && combined_context.contains(&base))
        {
            selected.push(entry);
            if selected.len() >= max_entries {
                break;
            }
        }
    }
    selected
}

pub fn merge_glossary_entries(target: &mut Vec<GlossaryEntry>, incoming: Vec<GlossaryEntry>) -> usize {
    let mut seen: HashSet<String> = target
        .iter()
        .map(|g| normalize_glossary_key(&g.source_jp))
        .collect();
    let mut added = 0usize;
    for entry in incoming {
        let key = normalize_glossary_key(&entry.source_jp);
        if key.is_empty() || seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        target.push(entry);
        added += 1;
    }
    added
}

pub fn format_document_as_txt(doc: &NovelDocument, bilingual: bool) -> String {
    let mut out = String::new();
    if !doc.title.trim().is_empty() {
        out.push_str(doc.title.trim());
        out.push_str("\n\n");
    }
    for p in &doc.paragraphs {
        if p.is_blank_separator {
            out.push('\n');
            continue;
        }
        let trans_line = p
            .sentences
            .iter()
            .map(|s| {
                if s.trans.trim().is_empty() {
                    s.orig_display.as_str()
                } else {
                    s.trans.as_str()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&trans_line);
        out.push('\n');
        if bilingual {
            let orig_line = p
                .sentences
                .iter()
                .map(|s| s.orig_display.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if !orig_line.trim().is_empty() {
                out.push_str(&orig_line);
                out.push('\n');
            }
        }
    }
    out
}

pub fn format_work_as_txt(
    work: &WorkProfile,
    episode_ids: Option<&[String]>,
    bilingual: bool,
) -> Result<String, String> {
    let filter_set: Option<HashSet<&str>> =
        episode_ids.map(|ids| ids.iter().map(|s| s.as_str()).collect());
    let mut episodes = work.episodes.clone();
    if work.site_kind != WebSiteKind::Local {
        sort_episodes_naturally(&mut episodes);
    }

    let mut out = String::new();
    out.push_str(work.display_title());
    if !work.author.trim().is_empty() {
        out.push_str(&format!(" — {}", work.author.trim()));
    }
    out.push_str("\n========================================\n\n");

    let mut exported = 0usize;
    for ep in episodes {
        if let Some(ref set) = filter_set {
            if !set.contains(ep.episode_id.as_str()) {
                continue;
            }
        }
        if let Some(doc) = load_cached_episode(&work.id, &ep.episode_id) {
            if exported > 0 {
                out.push_str("\n----------------------------------------\n\n");
            }
            out.push_str(&format_document_as_txt(&doc, bilingual));
            exported += 1;
        }
    }
    if exported == 0 {
        return Err("내보낼 수 있는 캐시된 회차가 없습니다.".to_string());
    }
    Ok(out)
}

pub fn parse_note_lines_to_glossary(text: &str) -> Vec<GlossaryEntry> {
    use crate::models::GlossaryCategory;
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw_line in text.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        // Strip leading bullets or numbering ("- ", "* ", "• ", "1. ")
        if let Some(rest) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
        {
            line = rest.trim();
        } else if let Some(dot_pos) = line.find(". ") {
            if dot_pos > 0
                && dot_pos <= 4
                && line[..dot_pos].chars().all(|c| c.is_ascii_digit())
            {
                line = line[dot_pos + 2..].trim();
            }
        }
        let pair = line
            .split_once("->")
            .or_else(|| line.split_once('→'))
            .or_else(|| line.split_once("=>"))
            .or_else(|| line.split_once(':'));
        let Some((left, right)) = pair else {
            continue;
        };
        let src = left.trim();
        let dst = right.trim();
        if src.is_empty() || dst.is_empty() || src.chars().count() > 60 || dst.chars().count() > 80
        {
            continue;
        }
        let key = src.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        out.push(GlossaryEntry {
            source_jp: src.to_string(),
            target_ko: dst.to_string(),
            category: GlossaryCategory::Term,
            note: String::new(),
            always_include: false,
        });
    }
    out
}

pub fn export_library_backup(
    works: &[WorkProfile],
    cfg: &AppConfig,
    output_path: &Path,
) -> Result<(), String> {
    let payload = LibraryBackupPayload {
        version: APP_VERSION.to_string(),
        exported_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        works: works.to_vec(),
        config: Some(cfg.clone()),
    };
    atomic_write_json(output_path, &payload)
}

pub fn import_library_backup(works: &mut Vec<WorkProfile>, input_path: &Path) -> Result<usize, String> {
    let raw = fs::read_to_string(input_path).map_err(|e| format!("백업 파일 읽기 실패: {e}"))?;
    let payload: LibraryBackupPayload =
        serde_json::from_str(&raw).map_err(|e| format!("백업 JSON 파싱 실패: {e}"))?;
    let mut touched = 0usize;
    for mut incoming in payload.works {
        if incoming.site_kind != WebSiteKind::Epub {
            refresh_work_episode_stats(&mut incoming);
        }
        if let Some(existing) = works.iter_mut().find(|w| w.id == incoming.id) {
            merge_glossary_entries(&mut existing.glossary, incoming.glossary);
            if !incoming.style.custom_style_note.trim().is_empty()
                && existing.style.custom_style_note.trim().is_empty()
            {
                existing.style.custom_style_note = incoming.style.custom_style_note;
            }
        } else {
            works.push(incoming);
        }
        touched += 1;
    }
    save_works(works)?;
    Ok(touched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::GlossaryCategory;

    #[test]
    fn test_select_relevant_glossary_and_merge() {
        let glossary = vec![
            GlossaryEntry {
                source_jp: "黒羽(くろは)".to_string(),
                target_ko: "쿠로하".to_string(),
                category: GlossaryCategory::Character,
                note: "주인공".to_string(),
                always_include: false,
            },
            GlossaryEntry {
                source_jp: "世界樹".to_string(),
                target_ko: "세계수".to_string(),
                always_include: true,
                ..Default::default()
            },
        ];
        let picked = select_relevant_glossary(&glossary, "黒羽は森へ入った。", 10);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].target_ko, "세계수");
        assert_eq!(picked[1].target_ko, "쿠로하");

        let mut target = vec![glossary[0].clone()];
        let added = merge_glossary_entries(&mut target, glossary.clone());
        assert_eq!(added, 1);
        assert_eq!(target.len(), 2);
    }

    #[test]
    fn test_upsert_epub_work_dedup() {
        let mut works = Vec::new();
        let p = Path::new(r"C:\books\demo.epub");
        let id1 = upsert_epub_work(&mut works, p, 10, 100);
        let id2 = upsert_epub_work(&mut works, p, 50, 100);
        assert_eq!(id1, id2);
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].epub_done_sentences, 50);
    }

    #[test]
    fn test_parse_note_lines_to_glossary() {
        let raw = "\
# comment
// another comment
- 桜羽エマ -> 사쿠라바 에마
1. 氷上メルル → 히카미 메루루
城ケ崎ノア => 죠가사키 노아
ゴクチョー: 교도소장
桜羽エマ -> 중복무시
설명 줄입니다
";
        let entries = parse_note_lines_to_glossary(raw);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].source_jp, "桜羽エマ");
        assert_eq!(entries[0].target_ko, "사쿠라바 에마");
        assert_eq!(entries[1].source_jp, "氷上メルル");
        assert_eq!(entries[2].target_ko, "죠가사키 노아");
        assert_eq!(entries[3].source_jp, "ゴクチョー");
    }
}
