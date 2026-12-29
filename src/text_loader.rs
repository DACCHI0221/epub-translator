use crate::library::stable_id_from_str;
use crate::models::{
    DocumentSource, NovelDocument, NovelParagraph, NovelSentence, SentenceStatus, WebSiteKind,
};
use chrono::Local;
use encoding_rs::{EUC_JP, SHIFT_JIS, UTF_16BE, UTF_16LE, UTF_8};
use std::fs;
use std::path::Path;

pub fn decode_bytes_auto(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = UTF_16LE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = UTF_16BE.decode(&bytes[2..]);
        return cow.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }

    let (sjis_cow, _, sjis_err) = SHIFT_JIS.decode(bytes);
    if !sjis_err {
        return sjis_cow.into_owned();
    }
    let (euc_cow, _, euc_err) = EUC_JP.decode(bytes);
    if !euc_err {
        return euc_cow.into_owned();
    }

    let sjis_rep = sjis_cow.matches('\u{FFFD}').count();
    let euc_rep = euc_cow.matches('\u{FFFD}').count();
    if euc_rep < sjis_rep {
        euc_cow.into_owned()
    } else if sjis_rep < bytes.len() / 10 {
        sjis_cow.into_owned()
    } else {
        UTF_8.decode(bytes).0.into_owned()
    }
}

pub fn split_into_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    let mut quote_level: usize = 0;

    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '「' | '『' | '(' | '（' | '〈') {
            quote_level += 1;
        } else if matches!(ch, '」' | '』' | ')' | '）' | '〉') {
            quote_level = quote_level.saturating_sub(1);
        } else if matches!(ch, '。' | '！' | '？' | '\n') && quote_level == 0 {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                sentences.push(trimmed.to_string());
            }
            current.clear();
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        sentences.push(trimmed.to_string());
    }

    if sentences.is_empty() && !text.trim().is_empty() {
        vec![text.trim().to_string()]
    } else {
        sentences
    }
}

pub fn build_paragraphs_from_lines(lines: &[String], doc_prefix: &str) -> Vec<NovelParagraph> {
    let mut paragraphs = Vec::new();
    let mut para_idx = 0usize;
    let mut prev_was_blank = true;

    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !prev_was_blank {
                paragraphs.push(NovelParagraph {
                    para_id: para_idx,
                    is_heading: false,
                    is_blank_separator: true,
                    sentences: Vec::new(),
                });
                para_idx += 1;
                prev_was_blank = true;
            }
            continue;
        }
        prev_was_blank = false;
        let parts = split_into_sentences(trimmed);
        let mut sentences = Vec::with_capacity(parts.len());
        for (j, part) in parts.into_iter().enumerate() {
            let clean = part.trim().to_string();
            if clean.is_empty() {
                continue;
            }
            sentences.push(NovelSentence {
                sent_id: format!("{doc_prefix}_p{para_idx}_s{j}"),
                orig_raw: clean.clone(),
                orig_display: clean,
                trans: String::new(),
                status: SentenceStatus::Pending,
                is_heading: false,
            });
        }
        if !sentences.is_empty() {
            paragraphs.push(NovelParagraph {
                para_id: para_idx,
                is_heading: false,
                is_blank_separator: false,
                sentences,
            });
            para_idx += 1;
        }
    }
    paragraphs
}

pub fn load_txt_file(path: &Path, work_id: Option<String>) -> Result<NovelDocument, String> {
    let bytes = fs::read(path).map_err(|e| format!("TXT 파일 읽기 실패: {e}"))?;
    let text = decode_bytes_auto(&bytes);
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("텍스트 파일")
        .to_string();
    let doc_id = format!("txt_{}", stable_id_from_str(&path.to_string_lossy()));
    let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let paragraphs = build_paragraphs_from_lines(&lines, &doc_id);

    Ok(NovelDocument {
        id: doc_id.clone(),
        work_id,
        episode_id: Some(doc_id),
        title,
        work_title_jp: String::new(),
        site_kind: WebSiteKind::Local,
        source: DocumentSource::TxtFile {
            path: path.to_path_buf(),
        },
        paragraphs,
        updated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
    })
}

pub fn build_pasted_document(
    title: &str,
    raw_text: &str,
    work_id: Option<String>,
) -> NovelDocument {
    let clean_title = if title.trim().is_empty() {
        "직접 입력 텍스트".to_string()
    } else {
        title.trim().to_string()
    };
    let doc_id = format!(
        "paste_{}",
        stable_id_from_str(&format!(
            "{}:{}",
            clean_title,
            raw_text.chars().take(120).collect::<String>()
        ))
    );
    let lines: Vec<String> = raw_text.lines().map(|l| l.to_string()).collect();
    let paragraphs = build_paragraphs_from_lines(&lines, &doc_id);

    NovelDocument {
        id: doc_id.clone(),
        work_id,
        episode_id: Some(doc_id),
        title: clean_title,
        work_title_jp: String::new(),
        site_kind: WebSiteKind::Local,
        source: DocumentSource::PastedText,
        paragraphs,
        updated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_shift_jis_and_split() {
        let original = "「こんにちは。」彼女は笑った。外は雨だ。\n次の行。";
        let (encoded, _, _) = SHIFT_JIS.encode(original);
        let decoded = decode_bytes_auto(&encoded);
        assert_eq!(decoded, original);

        let doc = build_pasted_document("테스트", &decoded, None);
        assert_eq!(doc.paragraphs.len(), 2);
        assert_eq!(doc.paragraphs[0].sentences.len(), 2);
    }
}
