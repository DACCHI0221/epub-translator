use crate::config::resolve_portable_root;
use chrono::Local;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionCheckpoint {
    pub source_path: String,
    pub total_sentences: usize,
    pub completed: HashMap<String, String>,
    pub failed_ids: HashSet<String>,
    #[serde(default)]
    pub image_translations: HashMap<String, String>,
    pub updated_at: String,
}

impl SessionCheckpoint {
    pub fn progress_ratio(&self) -> f32 {
        if self.total_sentences == 0 {
            0.0
        } else {
            self.completed.len() as f32 / self.total_sentences as f32
        }
    }
}

pub fn sessions_dir() -> PathBuf {
    resolve_portable_root().join("sessions")
}

pub fn checkpoint_path_for(epub_path: &Path) -> PathBuf {
    checkpoint_path_in(&sessions_dir(), epub_path)
}

pub fn checkpoint_path_in(dir: &Path, epub_path: &Path) -> PathBuf {
    let mut hasher = Sha256::new();
    let canonical = fs::canonicalize(epub_path).unwrap_or_else(|_| epub_path.to_path_buf());
    hasher.update(canonical.to_string_lossy().as_bytes());

    if let Ok(meta) = fs::metadata(epub_path) {
        hasher.update(meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified() {
            if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                hasher.update(dur.as_secs().to_le_bytes());
            }
        }
    }
    let digest = hex::encode(hasher.finalize());
    dir.join(format!("{}.session.json", &digest[..16]))
}

pub fn load_checkpoint(epub_path: &Path) -> Option<SessionCheckpoint> {
    load_checkpoint_at(&checkpoint_path_for(epub_path))
}

pub fn load_checkpoint_at(path: &Path) -> Option<SessionCheckpoint> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

pub fn save_checkpoint(
    epub_path: &Path,
    total_sentences: usize,
    completed: &HashMap<String, String>,
    failed_ids: &HashSet<String>,
    image_translations: &HashMap<String, String>,
) -> Result<(), String> {
    let path = checkpoint_path_for(epub_path);
    save_checkpoint_at(
        &path,
        epub_path,
        total_sentences,
        completed,
        failed_ids,
        image_translations,
    )
}

pub fn save_checkpoint_at(
    checkpoint_path: &Path,
    epub_path: &Path,
    total_sentences: usize,
    completed: &HashMap<String, String>,
    failed_ids: &HashSet<String>,
    image_translations: &HashMap<String, String>,
) -> Result<(), String> {
    if let Some(parent) = checkpoint_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("세션 디렉터리 생성 실패: {e}"))?;
    }
    let payload = SessionCheckpoint {
        source_path: epub_path.to_string_lossy().into_owned(),
        total_sentences,
        completed: completed.clone(),
        failed_ids: failed_ids.clone(),
        image_translations: image_translations.clone(),
        updated_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
    };
    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("세션 직렬화 실패: {e}"))?;
    let tmp = checkpoint_path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes()).map_err(|e| format!("임시 세션 쓰기 실패: {e}"))?;
    for attempt in 0..3 {
        if fs::rename(&tmp, checkpoint_path).is_ok() {
            return Ok(());
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
    let write_res = fs::write(checkpoint_path, json.as_bytes());
    let _ = fs::remove_file(&tmp);
    write_res.map_err(|e| format!("세션 파일 저장 실패: {e}"))?;
    Ok(())
}

pub fn delete_checkpoint(epub_path: &Path) {
    let path = checkpoint_path_for(epub_path);
    let _ = fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_checkpoint_round_trip() {
        let temp_dir = std::env::temp_dir().join("epub_translator_session_test");
        let _ = fs::create_dir_all(&temp_dir);
        let dummy_epub = temp_dir.join("book.epub");
        fs::write(&dummy_epub, b"dummy epub content").unwrap();

        let cp_path = checkpoint_path_in(&temp_dir, &dummy_epub);
        let mut completed = HashMap::new();
        completed.insert("s1".into(), "안녕".into());
        let mut failed = HashSet::new();
        failed.insert("s2".into());
        let mut img_tr = HashMap::new();
        img_tr.insert("ch1.xhtml::img/01.jpg".into(), "삽화 캡션".into());

        save_checkpoint_at(&cp_path, &dummy_epub, 10, &completed, &failed, &img_tr).unwrap();
        let loaded = load_checkpoint_at(&cp_path).unwrap();
        assert_eq!(loaded.total_sentences, 10);
        assert_eq!(loaded.completed.get("s1").map(|s| s.as_str()), Some("안녕"));
        assert!(loaded.failed_ids.contains("s2"));
        assert_eq!(
            loaded.image_translations.get("ch1.xhtml::img/01.jpg").map(|s| s.as_str()),
            Some("삽화 캡션")
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
