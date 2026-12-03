use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

pub struct RawEpubArchive {
    pub opf_path: Option<String>,
    pub spine_html_paths: Vec<String>,
    pub entry_order: Vec<String>,
    pub entries: HashMap<String, Vec<u8>>,
}

pub fn read_epub_archive(path: &Path) -> Result<RawEpubArchive, String> {
    let file = File::open(path).map_err(|e| format!("EPUB 파일 열기 실패: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("EPUB ZIP 파싱 실패: {e}"))?;

    let mut entry_order = Vec::with_capacity(archive.len());
    let mut entries = HashMap::with_capacity(archive.len());

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("EPUB 엔트리 읽기 실패 ({i}): {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut buf)
            .map_err(|e| format!("EPUB 데이터 읽기 실패 ({name}): {e}"))?;
        entry_order.push(name.clone());
        entries.insert(name, buf);
    }

    let (opf_path, mut spine_html_paths) = extract_reading_order(&entries);
    let mut seen: HashSet<String> = spine_html_paths.iter().cloned().collect();

    // Append any HTML/XHTML files not listed in OPF spine (matching Python worker behavior)
    for name in &entry_order {
        let lower = name.to_ascii_lowercase();
        if (lower.ends_with(".html") || lower.ends_with(".xhtml") || lower.ends_with(".htm"))
            && !seen.contains(name)
        {
            seen.insert(name.clone());
            spine_html_paths.push(name.clone());
        }
    }

    Ok(RawEpubArchive {
        opf_path,
        spine_html_paths,
        entry_order,
        entries,
    })
}

fn extract_reading_order(entries: &HashMap<String, Vec<u8>>) -> (Option<String>, Vec<String>) {
    let Some(container_bytes) = entries.get("META-INF/container.xml") else {
        return (None, Vec::new());
    };
    let container_str = String::from_utf8_lossy(container_bytes);
    let Ok(container_doc) = roxmltree::Document::parse(&container_str) else {
        return (None, Vec::new());
    };

    let opf_path = container_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("rootfile"))
        .and_then(|n| n.attribute("full-path"))
        .map(|s| s.to_string());

    let Some(opf_rel) = opf_path else {
        return (None, Vec::new());
    };

    let Some(opf_bytes) = entries.get(&opf_rel) else {
        return (Some(opf_rel), Vec::new());
    };
    let opf_str = String::from_utf8_lossy(opf_bytes);
    let Ok(opf_doc) = roxmltree::Document::parse(&opf_str) else {
        return (Some(opf_rel), Vec::new());
    };

    let mut manifest: HashMap<String, String> = HashMap::new();
    for node in opf_doc.descendants() {
        if node.is_element() && node.tag_name().name().eq_ignore_ascii_case("item") {
            if let (Some(id), Some(href)) = (node.attribute("id"), node.attribute("href")) {
                let decoded = urlencoding::decode(href)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| href.to_string());
                manifest.insert(id.to_string(), decoded);
            }
        }
    }

    let opf_dir = posix_dirname(&opf_rel);
    let mut spine_files = Vec::new();

    if let Some(spine_node) = opf_doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("spine"))
    {
        for itemref in spine_node.children() {
            if itemref.is_element() && itemref.tag_name().name().eq_ignore_ascii_case("itemref") {
                if let Some(idref) = itemref.attribute("idref") {
                    if let Some(href) = manifest.get(idref) {
                        let full = posix_join(opf_dir, href);
                        if entries.contains_key(&full) {
                            spine_files.push(full);
                        }
                    }
                }
            }
        }
    }

    (Some(opf_rel), spine_files)
}

pub fn posix_dirname(path: &str) -> &str {
    match path.rfind('/') {
        Some(idx) => &path[..idx],
        None => "",
    }
}

pub fn posix_join(base_dir: &str, rel: &str) -> String {
    let combined = if base_dir.is_empty() {
        rel.to_string()
    } else if rel.starts_with('/') {
        rel.trim_start_matches('/').to_string()
    } else {
        format!("{base_dir}/{rel}")
    };
    posix_normalize(&combined)
}

pub fn posix_normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

pub fn posix_relative_path(from_file: &str, to_file: &str) -> String {
    let from_dir = posix_dirname(from_file);
    let from_parts: Vec<&str> = if from_dir.is_empty() {
        Vec::new()
    } else {
        from_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    let to_parts: Vec<&str> = to_file.split('/').filter(|s| !s.is_empty()).collect();

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut rel_parts = vec![".."; from_parts.len().saturating_sub(common)];
    for part in &to_parts[common..] {
        rel_parts.push(*part);
    }
    if rel_parts.is_empty() {
        to_file.to_string()
    } else {
        rel_parts.join("/")
    }
}
