use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "DACCHI0221/epub-translator";
pub const UPDATE_EXIT_CODE: i32 = 42;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BilingualMode {
    #[default]
    Off,
    TransAboveOrig,
    OrigAboveTrans,
}

impl BilingualMode {
    pub fn label(self) -> &'static str {
        match self {
            BilingualMode::Off => "끄기 (번역문만)",
            BilingualMode::TransAboveOrig => "번역문 위 · 원문 아래",
            BilingualMode::OrigAboveTrans => "원문 위 · 번역문 아래",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BilingualConfig {
    pub mode: BilingualMode,
    pub orig_font_size_em: f32,
    pub orig_color_hex: String,
    pub preserve_ruby_in_orig: bool,
}

impl Default for BilingualConfig {
    fn default() -> Self {
        Self {
            mode: BilingualMode::TransAboveOrig,
            orig_font_size_em: 0.85,
            orig_color_hex: "#666666".to_string(),
            preserve_ruby_in_orig: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProfile {
    pub id: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    pub base_temp: f32,
    pub top_p: f32,
    pub retry_temp: f32,
    pub max_chunk_tokens: usize,
    pub chunk_size: usize,
    pub max_chunk_chars: usize,
    pub thinking_level: String,
    pub censor_resilient: bool,
    pub prefer_for_nouns: bool,
    pub is_custom: bool,
}

impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            description: String::new(),
            enabled: true,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 24576,
            chunk_size: 60,
            max_chunk_chars: 6000,
            thinking_level: "default".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            is_custom: false,
        }
    }
}

impl ModelProfile {
    pub fn custom_default(id: &str) -> Self {
        let lower = id.to_ascii_lowercase();
        let is_lite = lower.contains("lite");
        Self {
            id: id.trim().to_string(),
            label: id.trim().to_string(),
            description: String::new(),
            enabled: true,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: if is_lite { 8192 } else { 32768 },
            chunk_size: if is_lite { 60 } else { 80 },
            max_chunk_chars: if is_lite { 6000 } else { 8000 },
            thinking_level: if is_lite {
                "minimal".to_string()
            } else {
                "default".to_string()
            },
            censor_resilient: true,
            prefer_for_nouns: is_lite,
            is_custom: true,
        }
    }
}

pub fn default_model_profiles() -> Vec<ModelProfile> {
    vec![
        ModelProfile {
            id: "gemini-3.7-flash".to_string(),
            label: "Gemini 3.7 Flash".to_string(),
            description: String::new(),
            enabled: false,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 49152,
            chunk_size: 90,
            max_chunk_chars: 9000,
            thinking_level: "low".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            is_custom: false,
        },
        ModelProfile {
            id: "gemini-3-flash-preview".to_string(),
            label: "Gemini 3 Flash Preview".to_string(),
            description: String::new(),
            enabled: false,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 32768,
            chunk_size: 80,
            max_chunk_chars: 8000,
            thinking_level: "default".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            is_custom: false,
        },
        ModelProfile {
            id: "gemini-3.6-flash".to_string(),
            label: "Gemini 3.6 Flash".to_string(),
            description: String::new(),
            enabled: false,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 32768,
            chunk_size: 75,
            max_chunk_chars: 7500,
            thinking_level: "low".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            is_custom: false,
        },
        ModelProfile {
            id: "gemini-3.5-flash-lite".to_string(),
            label: "Gemini 3.5 Flash-Lite".to_string(),
            description: String::new(),
            enabled: true,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 8192,
            chunk_size: 60,
            max_chunk_chars: 6000,
            thinking_level: "minimal".to_string(),
            censor_resilient: true,
            prefer_for_nouns: true,
            is_custom: false,
        },
        ModelProfile {
            id: "gemini-3.1-flash-lite".to_string(),
            label: "Gemini 3.1 Flash-Lite".to_string(),
            description: String::new(),
            enabled: true,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 6144,
            chunk_size: 50,
            max_chunk_chars: 5000,
            thinking_level: "minimal".to_string(),
            censor_resilient: false,
            prefer_for_nouns: true,
            is_custom: false,
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub models: Vec<String>,
    pub model_profiles: Vec<ModelProfile>,
    pub base_temp: f32,
    pub retry_temp: f32,
    pub chunk_size: usize,
    pub api_keys: Vec<String>,
    pub user_note: String,
    pub enable_manual_input: bool,
    pub verified_keys: HashMap<String, bool>,
    pub api_cooldown_secs: f32,
    pub bilingual: BilingualConfig,
    pub show_log_panel: bool,
    pub models_custom_override: bool,
    pub reader_font_size: f32,
    pub reader_line_height: f32,
    pub reader_paragraph_spacing: f32,
    pub reader_spread_zero_one: bool,
    pub reader_spread_rtl: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let profiles = default_model_profiles();
        let active_ids: Vec<String> = profiles
            .iter()
            .filter(|p| p.enabled)
            .map(|p| p.id.clone())
            .collect();
        let primary = profiles
            .iter()
            .find(|p| p.enabled)
            .unwrap_or(&profiles[0]);
        Self {
            models: active_ids,
            base_temp: primary.base_temp,
            retry_temp: primary.retry_temp,
            chunk_size: primary.chunk_size,
            model_profiles: profiles,
            api_keys: Vec::new(),
            user_note: String::new(),
            enable_manual_input: true,
            verified_keys: HashMap::new(),
            api_cooldown_secs: 7.0,
            bilingual: BilingualConfig::default(),
            show_log_panel: true,
            models_custom_override: false,
            reader_font_size: 16.0,
            reader_line_height: 1.68,
            reader_paragraph_spacing: 16.0,
            reader_spread_zero_one: false,
            reader_spread_rtl: false,
        }
    }
}

impl AppConfig {
    pub fn active_model_profiles(&self) -> Vec<ModelProfile> {
        self.model_profiles
            .iter()
            .filter(|p| p.enabled && !p.id.trim().is_empty())
            .cloned()
            .collect()
    }

    pub fn noun_extraction_models(&self) -> Vec<ModelProfile> {
        let is_lite_like =
            |p: &ModelProfile| p.prefer_for_nouns || p.id.to_ascii_lowercase().contains("lite");
        let enabled_lite: Vec<ModelProfile> = self
            .model_profiles
            .iter()
            .filter(|p| p.enabled && !p.id.trim().is_empty() && is_lite_like(p))
            .cloned()
            .collect();
        if !enabled_lite.is_empty() {
            return enabled_lite;
        }
        let any_lite: Vec<ModelProfile> = self
            .model_profiles
            .iter()
            .filter(|p| !p.id.trim().is_empty() && is_lite_like(p))
            .cloned()
            .collect();
        if !any_lite.is_empty() {
            return any_lite;
        }
        self.active_model_profiles()
    }

    pub fn sync_legacy_fields(&mut self) {
        let active = self.active_model_profiles();
        self.models = active.iter().map(|p| p.id.clone()).collect();
        if let Some(first) = active.first().or_else(|| self.model_profiles.first()) {
            self.base_temp = first.base_temp;
            self.retry_temp = first.retry_temp;
            self.chunk_size = first.chunk_size;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SentenceStatus {
    Pending,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sentence {
    pub sent_id: String,
    pub tag_id: String,
    pub idx_in_tag: usize,
    pub orig_ai_html: String,
    pub orig_display: String,
    pub trans: String,
    #[serde(default)]
    pub html_prefix: String,
    #[serde(default)]
    pub html_suffix: String,
    pub status: SentenceStatus,
    pub edited_by_user: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParagraphBlock {
    pub tag_id: String,
    pub tag_name: String,
    pub orig_classes: Vec<String>,
    pub orig_id_attr: Option<String>,
    pub orig_attrs: Vec<(String, String)>,
    pub orig_html_with_ruby: String,
    pub orig_display: String,
    pub sentences: Vec<Sentence>,
    pub is_bilingual_pair: bool,
}

#[derive(Debug, Clone)]
pub enum ChapterElement {
    Text(ParagraphBlock),
    Image {
        src_path: String,
        bytes: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct Chapter {
    pub filename: String,
    pub raw_bytes: Vec<u8>,
    pub elements: Vec<ChapterElement>,
}

#[derive(Debug, Clone)]
pub struct EpubDocument {
    pub source_path: PathBuf,
    pub opf_path: Option<String>,
    pub chapters: Vec<Chapter>,
    pub other_entries: Vec<(String, Vec<u8>)>,
    pub detected_bilingual: Option<BilingualMode>,
}

impl EpubDocument {
    pub fn total_sentences(&self) -> usize {
        self.chapters
            .iter()
            .flat_map(|c| c.elements.iter())
            .filter_map(|el| match el {
                ChapterElement::Text(p) => Some(p.sentences.len()),
                ChapterElement::Image { .. } => None,
            })
            .sum()
    }

    pub fn completed_sentences(&self) -> usize {
        self.chapters
            .iter()
            .flat_map(|c| c.elements.iter())
            .filter_map(|el| match el {
                ChapterElement::Text(p) => Some(p.sentences.iter()),
                ChapterElement::Image { .. } => None,
            })
            .flatten()
            .filter(|s| s.status == SentenceStatus::Completed)
            .count()
    }

    pub fn failed_sentences(&self) -> usize {
        self.chapters
            .iter()
            .flat_map(|c| c.elements.iter())
            .filter_map(|el| match el {
                ChapterElement::Text(p) => Some(p.sentences.iter()),
                ChapterElement::Image { .. } => None,
            })
            .flatten()
            .filter(|s| s.status == SentenceStatus::Failed)
            .count()
    }

    pub fn update_sentence(&mut self, filename: &str, sent_id: &str, new_text: String, edited: bool) -> bool {
        for ch in &mut self.chapters {
            if ch.filename != filename {
                continue;
            }
            for el in &mut ch.elements {
                if let ChapterElement::Text(p) = el {
                    for s in &mut p.sentences {
                        if s.sent_id == sent_id {
                            s.trans = new_text;
                            s.status = SentenceStatus::Completed;
                            if edited {
                                s.edited_by_user = true;
                            }
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn mark_sentence_failed(&mut self, filename: &str, sent_id: &str) {
        for ch in &mut self.chapters {
            if ch.filename != filename {
                continue;
            }
            for el in &mut ch.elements {
                if let ChapterElement::Text(p) = el {
                    for s in &mut p.sentences {
                        if s.sent_id == sent_id {
                            s.trans.clear();
                            s.status = SentenceStatus::Failed;
                            return;
                        }
                    }
                }
            }
        }
    }

    pub fn apply_checkpoint(&mut self, completed: &HashMap<String, String>, failed: &HashSet<String>) {
        for ch in &mut self.chapters {
            for el in &mut ch.elements {
                if let ChapterElement::Text(p) = el {
                    for s in &mut p.sentences {
                        if let Some(trans) = completed.get(&s.sent_id) {
                            s.trans = trans.clone();
                            s.status = SentenceStatus::Completed;
                        } else if failed.contains(&s.sent_id) {
                            s.trans.clear();
                            s.status = SentenceStatus::Failed;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BilingualSaveMode {
    KeepCurrent,
    ApplyConfig(BilingualConfig),
    StripOriginal,
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub name: String,
    pub body: String,
    pub published_at: String,
    pub html_url: String,
    pub exe_download_url: Option<String>,
    pub sha256_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
    Debug,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Log {
        level: LogLevel,
        text: String,
    },
    ApiTestFinished(HashMap<String, bool>),
    TranslationProgress(f32),
    ChapterUpdated(String),
    SentenceRealtime {
        filename: String,
        sent_id: String,
    },
    RequestManualInput {
        sent_id: String,
        filename: String,
        original: String,
    },
    TranslationFinished {
        output_path: Option<PathBuf>,
        cancelled: bool,
        error: Option<String>,
    },
    EditLoaded {
        doc: EpubDocument,
    },
    EditLoadFailed(String),
    EditSaved {
        output_path: Option<PathBuf>,
        error: Option<String>,
    },
    NounsExtracted {
        result: Option<String>,
        error: Option<String>,
    },
    UpdateCheckFinished {
        latest_is_newer: bool,
        releases: Vec<ReleaseInfo>,
        error: Option<String>,
    },
    UpdateDownloadProgress(f32),
    UpdateDownloadFinished {
        ready_to_apply: bool,
        error: Option<String>,
    },
    RemoteModelsFetched {
        models: Option<Vec<ModelProfile>>,
        error: Option<String>,
        force_apply: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_noun_extraction_models_prefers_lite() {
        let cfg = AppConfig::default();
        let nouns = cfg.noun_extraction_models();
        assert_eq!(
            nouns.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["gemini-3.5-flash-lite", "gemini-3.1-flash-lite"]
        );

        let mut cfg_disabled_lite = AppConfig::default();
        for p in &mut cfg_disabled_lite.model_profiles {
            if p.id.contains("lite") {
                p.enabled = false;
            }
        }
        // Falls back to configured Lite models before non-Lite models
        let nouns_fallback = cfg_disabled_lite.noun_extraction_models();
        assert_eq!(
            nouns_fallback
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            vec!["gemini-3.5-flash-lite", "gemini-3.1-flash-lite"]
        );
    }
}
