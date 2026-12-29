use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "DACCHI0221/epub-translator";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TranslationProvider {
    #[default]
    Api,
    Local,
    Cli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ApiProvider {
    #[default]
    Gemini,
    ChatGpt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum CliTool {
    #[default]
    ClaudeCode,
    Codex,
    Agy,
}

impl CliTool {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            CliTool::ClaudeCode => "Claude Code",
            CliTool::Codex => "Codex",
            CliTool::Agy => "AGY",
        }
    }

    pub fn bin_name(self) -> &'static str {
        match self {
            CliTool::ClaudeCode => "claude",
            CliTool::Codex => "codex",
            CliTool::Agy => "agy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LocalModelFamily {
    Gemma4E4B,
    #[default]
    Gemma4_12B,
    Gemma4_26B,
    Gemma4_31B,
    TranslateGemma4SubE4B,
    CustomGguf,
}

impl LocalModelFamily {
    pub fn display_name(self) -> &'static str {
        match self {
            LocalModelFamily::Gemma4E4B => "Gemma 4 E4B",
            LocalModelFamily::Gemma4_12B => "Gemma 4 12B",
            LocalModelFamily::Gemma4_26B => "Gemma 4 26B-A4B",
            LocalModelFamily::Gemma4_31B => "Gemma 4 31B",
            LocalModelFamily::TranslateGemma4SubE4B => "Translate Gemma 4 Sub E4B",
            LocalModelFamily::CustomGguf => "사용자 GGUF",
        }
    }

    pub fn supports_q5(self) -> bool {
        matches!(
            self,
            LocalModelFamily::Gemma4E4B
                | LocalModelFamily::Gemma4_12B
                | LocalModelFamily::Gemma4_26B
                | LocalModelFamily::Gemma4_31B
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LocalQuant {
    #[default]
    UdQ4KXl,
    UdQ5KXl,
}

impl LocalQuant {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            LocalQuant::UdQ4KXl => "UD-Q4_K_XL",
            LocalQuant::UdQ5KXl => "UD-Q5_K_XL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiModelPreset {
    pub id: String,
    pub label: String,
    pub default: bool,
    pub max_chunk_tokens: usize,
    pub base_temp: f32,
}

impl Default for OpenAiModelPreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            default: false,
            max_chunk_tokens: 16384,
            base_temp: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliModelPreset {
    pub id: String,
    pub label: String,
    pub default: bool,
    pub default_effort: String,
    pub supported_efforts: Vec<String>,
    pub max_chunk_tokens: usize,
}

impl Default for CliModelPreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            default: false,
            default_effort: "low".to_string(),
            supported_efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
            max_chunk_tokens: 16384,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliModelCatalog {
    pub claude_code: Vec<CliModelPreset>,
    pub codex: Vec<CliModelPreset>,
    pub agy: Vec<CliModelPreset>,
}

impl Default for CliModelCatalog {
    fn default() -> Self {
        default_cli_model_catalog()
    }
}

impl CliModelCatalog {
    pub fn list_for(&self, tool: CliTool) -> &[CliModelPreset] {
        match tool {
            CliTool::ClaudeCode => &self.claude_code,
            CliTool::Codex => &self.codex,
            CliTool::Agy => &self.agy,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteModelsCatalog {
    pub gemini_models: Vec<ModelProfile>,
    pub openai_models: Vec<OpenAiModelPreset>,
    pub cli_models: CliModelCatalog,
}

pub fn default_openai_models() -> Vec<OpenAiModelPreset> {
    vec![
        OpenAiModelPreset {
            id: "gpt-6-luna".to_string(),
            label: "GPT-6 Luna".to_string(),
            default: true,
            max_chunk_tokens: 16384,
            base_temp: 1.0,
        },
        OpenAiModelPreset {
            id: "gpt-6.1-terra".to_string(),
            label: "GPT-6.1 Terra".to_string(),
            default: false,
            max_chunk_tokens: 16384,
            base_temp: 1.0,
        },
        OpenAiModelPreset {
            id: "gpt-6.2-sol".to_string(),
            label: "GPT-6.2 Sol".to_string(),
            default: false,
            max_chunk_tokens: 24576,
            base_temp: 1.0,
        },
        OpenAiModelPreset {
            id: "gpt-6.3-astra".to_string(),
            label: "GPT-6.3 Astra".to_string(),
            default: false,
            max_chunk_tokens: 24576,
            base_temp: 1.0,
        },
        OpenAiModelPreset {
            id: "gpt-5-mini".to_string(),
            label: "GPT-5 Mini".to_string(),
            default: false,
            max_chunk_tokens: 16384,
            base_temp: 1.0,
        },
        OpenAiModelPreset {
            id: "gpt-5-nano".to_string(),
            label: "GPT-5 Nano".to_string(),
            default: false,
            max_chunk_tokens: 12288,
            base_temp: 1.0,
        },
    ]
}

fn cli_preset(id: &str, label: &str, default: bool, max_chunk_tokens: usize) -> CliModelPreset {
    CliModelPreset {
        id: id.to_string(),
        label: label.to_string(),
        default,
        default_effort: "low".to_string(),
        supported_efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
        max_chunk_tokens,
    }
}

pub fn default_cli_model_catalog() -> CliModelCatalog {
    CliModelCatalog {
        claude_code: vec![
            cli_preset("claude-haiku-5-5", "Claude Haiku 5.5", true, 16384),
            cli_preset("claude-fable-5-2", "Claude Fable 5.2", false, 16384),
            cli_preset("claude-sonnet-5-6", "Claude Sonnet 5.6", false, 16384),
            cli_preset("claude-opus-5-6", "Claude Opus 5.6", false, 16384),
        ],
        codex: vec![
            cli_preset("gpt-6-luna", "GPT-6 Luna", true, 24576),
            cli_preset("gpt-6.1-terra", "GPT-6.1 Terra", false, 24576),
            cli_preset("gpt-6.2-sol", "GPT-6.2 Sol", false, 24576),
            cli_preset("gpt-6.2-astra", "GPT-6.2 Astra", false, 24576),
            cli_preset("gpt-6.3-astra", "GPT-6.3 Astra", false, 24576),
        ],
        agy: vec![
            cli_preset("gemini-helium", "Gemini Helium", true, 24576),
            cli_preset("gemini-4-hydrogen", "Gemini 4 Hydrogen", false, 24576),
            cli_preset("gemini-4-neon", "Gemini 4 Neon", false, 24576),
            cli_preset("gemini-4-carbon", "Gemini 4 Carbon", false, 24576),
        ],
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiConfig {
    pub api_keys: Vec<String>,
    pub verified_keys: HashMap<String, bool>,
    pub base_url: String,
    pub model: String,
    pub base_temp: f32,
    pub max_chunk_tokens: usize,
    pub prev_context_lines: usize,
    pub next_context_lines: usize,
    pub cooldown_secs: f32,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            api_keys: Vec::new(),
            verified_keys: HashMap::new(),
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-6-luna".to_string(),
            base_temp: 1.0,
            max_chunk_tokens: 16384,
            prev_context_lines: 4,
            next_context_lines: 2,
            cooldown_secs: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalLlmConfig {
    pub model_family: LocalModelFamily,
    pub quant: LocalQuant,
    pub llama_server_path: String,
    pub models_dir: String,
    pub custom_gguf_path: String,
    pub custom_model_label: String,
    pub use_external_server: bool,
    pub external_server_url: String,
    pub external_model_name: String,
    pub context_size: usize,
    pub max_chunk_tokens: usize,
    pub prev_context_lines: usize,
    pub next_context_lines: usize,
    pub temperature: f32,
    pub top_p: f32,
    pub max_output_tokens: usize,
    pub quality_preset: QualityPreset,
    pub gpu_layers: i32,
    pub port: u16,
    pub auto_recommended_applied: bool,
}

impl Default for LocalLlmConfig {
    fn default() -> Self {
        Self {
            model_family: LocalModelFamily::Gemma4_12B,
            quant: LocalQuant::UdQ4KXl,
            llama_server_path: String::new(),
            models_dir: String::new(),
            custom_gguf_path: String::new(),
            custom_model_label: String::new(),
            use_external_server: false,
            external_server_url: "http://127.0.0.1:11434/v1".to_string(),
            external_model_name: String::new(),
            context_size: 8192,
            max_chunk_tokens: 900,
            prev_context_lines: 6,
            next_context_lines: 4,
            temperature: 0.60,
            top_p: 0.90,
            max_output_tokens: 4096,
            quality_preset: QualityPreset::Recommended,
            gpu_layers: -1,
            port: 18080,
            auto_recommended_applied: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliConfig {
    pub tool: CliTool,
    pub claude_path: String,
    pub claude_model: String,
    pub codex_path: String,
    pub codex_model: String,
    pub agy_path: String,
    pub agy_model: String,
    pub model_efforts: HashMap<String, String>,
    pub claude_chunk_tokens: usize,
    pub codex_chunk_tokens: usize,
    pub agy_chunk_tokens: usize,
    pub prev_context_lines: usize,
    pub next_context_lines: usize,
    pub timeout_secs: u64,
}

impl Default for CliConfig {
    fn default() -> Self {
        Self {
            tool: CliTool::ClaudeCode,
            claude_path: String::new(),
            claude_model: "claude-haiku-5-5".to_string(),
            codex_path: String::new(),
            codex_model: "gpt-6-luna".to_string(),
            agy_path: String::new(),
            agy_model: "gemini-helium".to_string(),
            model_efforts: HashMap::new(),
            claude_chunk_tokens: 16384,
            codex_chunk_tokens: 24576,
            agy_chunk_tokens: 24576,
            prev_context_lines: 6,
            next_context_lines: 4,
            timeout_secs: 180,
        }
    }
}

impl CliConfig {
    pub fn path_for(&self, tool: CliTool) -> &str {
        match tool {
            CliTool::ClaudeCode => &self.claude_path,
            CliTool::Codex => &self.codex_path,
            CliTool::Agy => &self.agy_path,
        }
    }

    pub fn path_for_mut(&mut self, tool: CliTool) -> &mut String {
        match tool {
            CliTool::ClaudeCode => &mut self.claude_path,
            CliTool::Codex => &mut self.codex_path,
            CliTool::Agy => &mut self.agy_path,
        }
    }

    pub fn model_for(&self, tool: CliTool) -> &str {
        match tool {
            CliTool::ClaudeCode => &self.claude_model,
            CliTool::Codex => &self.codex_model,
            CliTool::Agy => &self.agy_model,
        }
    }

    pub fn model_for_mut(&mut self, tool: CliTool) -> &mut String {
        match tool {
            CliTool::ClaudeCode => &mut self.claude_model,
            CliTool::Codex => &mut self.codex_model,
            CliTool::Agy => &mut self.agy_model,
        }
    }

    pub fn chunk_tokens_for(&self, tool: CliTool) -> usize {
        match tool {
            CliTool::ClaudeCode => self.claude_chunk_tokens,
            CliTool::Codex => self.codex_chunk_tokens,
            CliTool::Agy => self.agy_chunk_tokens,
        }
    }

    pub fn chunk_tokens_for_mut(&mut self, tool: CliTool) -> &mut usize {
        match tool {
            CliTool::ClaudeCode => &mut self.claude_chunk_tokens,
            CliTool::Codex => &mut self.codex_chunk_tokens,
            CliTool::Agy => &mut self.agy_chunk_tokens,
        }
    }

    fn effort_key(tool: CliTool, model: &str) -> String {
        format!("{}:{}", tool.bin_name(), model.trim())
    }

    pub fn effort_for(&self, tool: CliTool, model: &str) -> String {
        let key = Self::effort_key(tool, model);
        self.model_efforts
            .get(&key)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "low" | "medium" | "high" | "xhigh" | "max"))
            .unwrap_or_else(|| "low".to_string())
    }

    pub fn set_effort_for(&mut self, tool: CliTool, model: &str, effort: &str) {
        let key = Self::effort_key(tool, model);
        self.model_efforts
            .insert(key, effort.trim().to_ascii_lowercase());
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LocalServerStatus {
    #[default]
    Stopped,
    Starting {
        model_label: String,
    },
    Loaded {
        model_path: PathBuf,
        model_label: String,
        port: u16,
        gpu_mode: String,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannedModelKind {
    GgufFile,
    OllamaBlob { repo_hint: String, tag: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedGgufModel {
    pub path: PathBuf,
    pub file_name: String,
    pub display_name: String,
    pub size_bytes: u64,
    pub source_kind: ScannedModelKind,
    pub mmproj_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BilingualMode {
    #[default]
    Off,
    TransAboveOrig,
    OrigAboveTrans,
}

impl BilingualMode {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            BilingualMode::Off => "끄기 (번역문만)",
            BilingualMode::TransAboveOrig => "번역문 위 · 원문 아래",
            BilingualMode::OrigAboveTrans => "원문 위 · 번역문 아래",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StylePreset {
    #[default]
    Standard,
    LightNovel,
    Literary,
    Literal,
    Custom,
}

impl StylePreset {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            StylePreset::Standard => "표준 소설체",
            StylePreset::LightNovel => "웹소설체",
            StylePreset::Literary => "문학체",
            StylePreset::Literal => "직역체",
            StylePreset::Custom => "직접 지정",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            StylePreset::Standard => "표준",
            StylePreset::LightNovel => "웹소설",
            StylePreset::Literary => "문학",
            StylePreset::Literal => "직역",
            StylePreset::Custom => "직접",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            StylePreset::Standard => "자연스럽고 균형 잡힌 한국어 소설 서술",
            StylePreset::LightNovel => "경쾌한 호흡과 생동감 있는 캐릭터 대사 강조",
            StylePreset::Literary => "정제된 어휘와 섬세한 감정·묘사 중심",
            StylePreset::Literal => "원문 구조와 세세한 정보를 충실히 보존",
            StylePreset::Custom => "프리셋을 끄고 아래 추가 문체 지침만 사용",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NarrationTone {
    #[default]
    Plain,
    Polite,
    Formal,
}

impl NarrationTone {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            NarrationTone::Plain => "해라체",
            NarrationTone::Polite => "해요체",
            NarrationTone::Formal => "하십시오체",
        }
    }

    pub fn sample(self) -> &'static str {
        match self {
            NarrationTone::Plain => "~다 / ~는다 / ~었다",
            NarrationTone::Polite => "~해요 / ~했어요",
            NarrationTone::Formal => "~합니다 / ~했습니다",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslationStyleConfig {
    pub preset: StylePreset,
    pub narration_tone: NarrationTone,
    pub convert_quotes: bool,
    pub custom_style_note: String,
}

impl Default for TranslationStyleConfig {
    fn default() -> Self {
        Self {
            preset: StylePreset::Standard,
            narration_tone: NarrationTone::Plain,
            convert_quotes: true,
            custom_style_note: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReaderTheme {
    Paper,
    Sepia,
    DimDark,
    #[default]
    OledDark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReaderMaxWidth {
    Narrow,
    #[default]
    Normal,
    Wide,
}

impl ReaderMaxWidth {
    pub fn px(self) -> f32 {
        match self {
            ReaderMaxWidth::Narrow => 720.0,
            ReaderMaxWidth::Normal => 860.0,
            ReaderMaxWidth::Wide => 1040.0,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            ReaderMaxWidth::Narrow => "좁게",
            ReaderMaxWidth::Normal => "보통",
            ReaderMaxWidth::Wide => "넓게",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BilingualLayout {
    #[default]
    Interlinear,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QualityPreset {
    #[default]
    Recommended,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GlossaryCategory {
    Character,
    Place,
    #[default]
    Term,
    Other,
}

impl GlossaryCategory {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            GlossaryCategory::Character => "인물",
            GlossaryCategory::Place => "지명",
            GlossaryCategory::Term => "고유명사",
            GlossaryCategory::Other => "기타",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlossaryEntry {
    pub source_jp: String,
    pub target_ko: String,
    pub category: GlossaryCategory,
    pub note: String,
    pub always_include: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WebSiteKind {
    Epub,
    Kakuyomu,
    Narou,
    Hameln,
    #[default]
    Generic,
    Local,
}

impl WebSiteKind {
    pub fn badge(self) -> &'static str {
        match self {
            WebSiteKind::Epub => "EPUB",
            WebSiteKind::Kakuyomu => "카쿠요무",
            WebSiteKind::Narou => "소설가가 되자",
            WebSiteKind::Hameln => "하멜른",
            WebSiteKind::Local => "TXT",
            WebSiteKind::Generic => "웹소설",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TocEpisode {
    pub episode_id: String,
    pub title: String,
    pub url: String,
    pub chapter_title: String,
    pub order: usize,
    pub cached: bool,
    pub translated_count: usize,
    pub total_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorkProfile {
    pub id: String,
    pub home_url: Option<String>,
    pub epub_path: Option<PathBuf>,
    pub site_kind: WebSiteKind,
    pub jp_title: String,
    pub ko_title: String,
    pub author: String,
    pub glossary: Vec<GlossaryEntry>,
    pub style: TranslationStyleConfig,
    pub episodes: Vec<TocEpisode>,
    pub epub_done_sentences: usize,
    pub epub_total_sentences: usize,
    pub epub_note: String,
    pub last_episode_id: Option<String>,
    pub last_read_at: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: String,
}

impl WorkProfile {
    pub fn display_title(&self) -> &str {
        if !self.ko_title.trim().is_empty() {
            self.ko_title.trim()
        } else if !self.jp_title.trim().is_empty() {
            self.jp_title.trim()
        } else {
            "제목 없는 작품"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum DocumentSource {
    WebEpisode {
        work_id: String,
        episode_id: String,
        url: String,
        work_home_url: Option<String>,
        prev_url: Option<String>,
        next_url: Option<String>,
    },
    TxtFile {
        path: PathBuf,
    },
    PastedText,
}

impl Default for DocumentSource {
    fn default() -> Self {
        DocumentSource::PastedText
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NovelSentence {
    pub sent_id: String,
    pub orig_raw: String,
    pub orig_display: String,
    pub trans: String,
    pub status: SentenceStatus,
    pub is_heading: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NovelParagraph {
    pub para_id: usize,
    pub is_heading: bool,
    pub is_blank_separator: bool,
    pub sentences: Vec<NovelSentence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NovelDocument {
    pub id: String,
    pub work_id: Option<String>,
    pub episode_id: Option<String>,
    pub title: String,
    pub work_title_jp: String,
    pub site_kind: WebSiteKind,
    pub source: DocumentSource,
    pub paragraphs: Vec<NovelParagraph>,
    pub updated_at: String,
}

impl NovelDocument {
    pub fn total_sentences(&self) -> usize {
        self.paragraphs
            .iter()
            .filter(|p| !p.is_blank_separator)
            .map(|p| p.sentences.len())
            .sum()
    }

    pub fn completed_sentences(&self) -> usize {
        self.paragraphs
            .iter()
            .filter(|p| !p.is_blank_separator)
            .flat_map(|p| p.sentences.iter())
            .filter(|s| s.status == SentenceStatus::Completed && !s.trans.trim().is_empty())
            .count()
    }

    pub fn update_sentence(&mut self, sent_id: &str, text: String, failed: bool) {
        for p in &mut self.paragraphs {
            for s in &mut p.sentences {
                if s.sent_id == sent_id {
                    s.trans = text;
                    s.status = if failed {
                        SentenceStatus::Failed
                    } else {
                        SentenceStatus::Completed
                    };
                    return;
                }
            }
        }
    }

    pub fn mark_sentence_status(&mut self, sent_id: &str, status: SentenceStatus) {
        for p in &mut self.paragraphs {
            for s in &mut p.sentences {
                if s.sent_id == sent_id {
                    s.status = status;
                    return;
                }
            }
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
        ModelProfile {
            id: "gemini-3.8-flash".to_string(),
            label: "Gemini 3.8 Flash".to_string(),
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
            id: "gemini-4-hydrogen".to_string(),
            label: "Gemini 4 Hydrogen".to_string(),
            description: String::new(),
            enabled: false,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 32768,
            chunk_size: 80,
            max_chunk_chars: 8000,
            thinking_level: "low".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            is_custom: false,
        },
        ModelProfile {
            id: "gemini-4-neon".to_string(),
            label: "Gemini 4 Neon".to_string(),
            description: String::new(),
            enabled: false,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 32768,
            chunk_size: 80,
            max_chunk_chars: 8000,
            thinking_level: "low".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            is_custom: false,
        },
        ModelProfile {
            id: "gemini-4-carbon".to_string(),
            label: "Gemini 4 Carbon".to_string(),
            description: String::new(),
            enabled: false,
            base_temp: 1.0,
            top_p: 0.8,
            retry_temp: 0.15,
            max_chunk_tokens: 32768,
            chunk_size: 80,
            max_chunk_chars: 8000,
            thinking_level: "low".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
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
    pub prev_context_lines: usize,
    pub next_context_lines: usize,
    pub api_keys: Vec<String>,
    pub user_note: String,
    pub enable_manual_input: bool,
    pub verified_keys: HashMap<String, bool>,
    pub api_cooldown_secs: f32,
    pub bilingual: BilingualConfig,
    pub style: TranslationStyleConfig,
    pub show_log_panel: bool,
    pub sidebar_collapsed: bool,
    pub models_custom_override: bool,
    pub reader_font_size: f32,
    pub reader_line_height: f32,
    pub reader_paragraph_spacing: f32,
    pub reader_spread_zero_one: bool,
    pub reader_spread_rtl: bool,
    pub reader_theme: ReaderTheme,
    pub reader_font_family: String,
    pub reader_max_width: ReaderMaxWidth,
    pub reader_first_line_indent: bool,
    pub reader_auto_hide_bar: bool,
    pub reader_bilingual_layout: BilingualLayout,
    pub reader_show_bilingual: bool,
    pub translate_illustrations: bool,
    pub translation_provider: TranslationProvider,
    pub api_provider: ApiProvider,
    pub openai: OpenAiConfig,
    pub local: LocalLlmConfig,
    pub cli: CliConfig,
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
            prev_context_lines: 4,
            next_context_lines: 2,
            model_profiles: profiles,
            api_keys: Vec::new(),
            user_note: String::new(),
            enable_manual_input: true,
            verified_keys: HashMap::new(),
            api_cooldown_secs: 7.0,
            bilingual: BilingualConfig::default(),
            style: TranslationStyleConfig::default(),
            show_log_panel: true,
            sidebar_collapsed: false,
            models_custom_override: false,
            reader_font_size: 16.0,
            reader_line_height: 1.68,
            reader_paragraph_spacing: 16.0,
            reader_spread_zero_one: false,
            reader_spread_rtl: false,
            reader_theme: ReaderTheme::OledDark,
            reader_font_family: "pretendard".to_string(),
            reader_max_width: ReaderMaxWidth::Normal,
            reader_first_line_indent: false,
            reader_auto_hide_bar: false,
            reader_bilingual_layout: BilingualLayout::Interlinear,
            reader_show_bilingual: true,
            translate_illustrations: true,
            translation_provider: TranslationProvider::default(),
            api_provider: ApiProvider::default(),
            openai: OpenAiConfig::default(),
            local: LocalLlmConfig::default(),
            cli: CliConfig::default(),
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

    pub fn active_backend_summary(&self) -> String {
        match self.translation_provider {
            TranslationProvider::Api => match self.api_provider {
                ApiProvider::Gemini => "Gemini API".to_string(),
                ApiProvider::ChatGpt => {
                    let model = self.openai.model.trim();
                    if model.is_empty() {
                        "ChatGPT".to_string()
                    } else {
                        format!("ChatGPT · {model}")
                    }
                }
            },
            TranslationProvider::Local => {
                if self.local.use_external_server {
                    let m = self.local.external_model_name.trim();
                    if m.is_empty() {
                        "로컬 · 외부 서버".to_string()
                    } else {
                        format!("로컬 · 외부 서버 ({m})")
                    }
                } else {
                    match self.local.model_family {
                        LocalModelFamily::CustomGguf => {
                            let label = self.local.custom_model_label.trim();
                            if !label.is_empty() {
                                format!("로컬 · {label}")
                            } else {
                                let name = std::path::Path::new(&self.local.custom_gguf_path)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("사용자 GGUF");
                                format!("로컬 · {name}")
                            }
                        }
                        LocalModelFamily::TranslateGemma4SubE4B => {
                            "로컬 · Translate Gemma 4 Sub E4B Q4_K_XL".to_string()
                        }
                        fam => format!("로컬 · {} {}", fam.display_name(), self.local.quant.label()),
                    }
                }
            }
            TranslationProvider::Cli => {
                let model = self.cli.model_for(self.cli.tool).trim();
                if model.is_empty() {
                    format!("CLI · {}", self.cli.tool.label())
                } else {
                    format!("CLI · {} ({model})", self.cli.tool.label())
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SentenceStatus {
    #[default]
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
        ocr_translation: Option<String>,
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

#[derive(Debug, Clone, Default)]
pub struct CliQuotaBucket {
    pub label: String,
    pub remaining_pct: f32,
    pub reset_text: String,
}

#[derive(Debug, Clone, Default)]
pub struct CliToolStatusInfo {
    pub installed: bool,
    pub binary_path: Option<PathBuf>,
    pub version_text: String,
    pub logged_in: Option<bool>,
    pub account_label: String,
    pub quota_buckets: Vec<CliQuotaBucket>,
    pub quota_note: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CliSessionTokens {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Log {
        level: LogLevel,
        text: String,
    },
    ApiTestFinished(HashMap<String, bool>),
    TranslationProgress(f32),
    TokenSpeed(Option<f32>),
    ChapterUpdated(String),
    SentenceRealtime {
        filename: String,
        sent_id: String,
    },
    SingleRetranslateFinished {
        filename: String,
        sent_id: String,
        result: Result<String, String>,
    },
    RequestManualInput {
        sent_id: String,
        filename: String,
        original: String,
    },
    ManualInputResolved {
        sent_id: String,
    },
    ManualRetryFailed {
        sent_id: String,
    },
    TranslationFinished {
        output_path: Option<PathBuf>,
        cancelled: bool,
        error: Option<String>,
    },
    TranslationPausedForPriority,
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
        catalog: Option<RemoteModelsCatalog>,
        error: Option<String>,
        force_apply: bool,
    },
    AgyModelsRefreshed {
        models: Option<Vec<CliModelPreset>>,
        error: Option<String>,
    },
    OpenAiTestFinished(HashMap<String, bool>),
    CliStatusRefreshed {
        tool: CliTool,
        info: CliToolStatusInfo,
    },
    CliInstallFinished {
        tool: CliTool,
        ok: bool,
        message: String,
    },
    CliLoginFinished {
        tool: CliTool,
        ok: bool,
        message: String,
    },
    CliTokensRecorded {
        tool: CliTool,
        input_tokens: u64,
        output_tokens: u64,
    },
    LocalDownloadProgress {
        target_label: String,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        speed_bps: f64,
        eta_secs: Option<u64>,
    },
    LocalDownloadFinished {
        ok: bool,
        cancelled: bool,
        message: String,
    },
    LocalServerStateChanged(LocalServerStatus),
    ExternalServerCheckFinished {
        ok: bool,
        detail: String,
    },
    IllustrationTranslated {
        filename: String,
        el_idx: usize,
        result: Result<Option<String>, String>,
    },
    EpubIllustrationsFinished {
        done_count: usize,
        total: usize,
        error: Option<String>,
    },
    ParagraphRetranslateFinished {
        filename: String,
        result: Result<usize, String>,
    },
    WebWorkFetched {
        result: Result<WorkProfile, String>,
        ko_title: String,
        jp_title: String,
    },
    WebWorkPreviewed {
        result: Result<WorkProfile, String>,
    },
    WebTocRefreshed {
        work_id: String,
        result: Result<WorkProfile, String>,
    },
    NovelEpisodeOpened {
        result: Result<(NovelDocument, Option<WorkProfile>), String>,
        quick_mode: bool,
    },
    #[allow(dead_code)]
    NovelSentenceUpdated {
        doc_id: String,
        sent_id: String,
    },
    #[allow(dead_code)]
    NovelTranslationFinished {
        doc_id: String,
        cancelled: bool,
        error: Option<String>,
    },
    NovelBatchProgress {
        work_id: String,
        index: usize,
        total: usize,
        title: String,
    },
    NovelBatchFinished {
        work_id: String,
        completed: usize,
        total: usize,
        cancelled: bool,
        error: Option<String>,
    },
    NovelGlossaryExtracted {
        work_id: String,
        entries: Vec<GlossaryEntry>,
        error: Option<String>,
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
