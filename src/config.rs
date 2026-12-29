use crate::models::{default_model_profiles, AppConfig, ModelProfile};
use std::fs;
use std::path::{Path, PathBuf};

const CONFIG_FILE_NAME: &str = "epub_translation_config.json";

/// Resolves the portable root directory:
/// - If executable lives inside `<root>/app/epub-translator.exe`, returns `<root>`.
/// - If running via `cargo run` from `target/...`, falls back to current working directory.
pub fn resolve_portable_root() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let dir_name = exe_dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if dir_name == "app" {
                if let Some(root) = exe_dir.parent() {
                    return root.to_path_buf();
                }
            }
            // If running from target/(debug|release) during development, use CWD
            let exe_str = exe_dir.to_string_lossy().to_ascii_lowercase();
            if exe_str.contains("target\\debug")
                || exe_str.contains("target/debug")
                || exe_str.contains("target\\release")
                || exe_str.contains("target/release")
            {
                if let Ok(cwd) = std::env::current_dir() {
                    return cwd;
                }
            }
            return exe_dir.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn resolve_app_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(resolve_portable_root)
}

pub fn config_file_path() -> PathBuf {
    let root = resolve_portable_root();
    let candidate = root.join(CONFIG_FILE_NAME);
    if candidate.exists() {
        return candidate;
    }
    // Check parent directory in case rust_app is launched from inside rust_app/
    if let Some(parent) = root.parent() {
        let parent_candidate = parent.join(CONFIG_FILE_NAME);
        if parent_candidate.exists() && root.file_name().and_then(|s| s.to_str()) == Some("rust_app") {
            return candidate;
        }
    }
    candidate
}

pub fn load_config() -> AppConfig {
    let path = config_file_path();
    load_config_from(&path)
}

pub fn load_config_from(path: &Path) -> AppConfig {
    if let Ok(content) = fs::read_to_string(path) {
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&content) {
            if cfg.model_profiles.is_empty() {
                let mut profiles = default_model_profiles();
                for legacy_id in &cfg.models {
                    let trimmed = legacy_id.trim();
                    if !trimmed.is_empty() && !profiles.iter().any(|p| p.id == trimmed) {
                        let mut custom = ModelProfile::custom_default(trimmed);
                        custom.base_temp = cfg.base_temp.clamp(0.0, 2.0);
                        custom.retry_temp = cfg.retry_temp.clamp(0.0, 1.0);
                        custom.chunk_size = cfg.chunk_size.clamp(5, 250);
                        profiles.push(custom);
                    }
                }
                cfg.model_profiles = profiles;
            }
            for p in &mut cfg.model_profiles {
                p.id = p.id.trim().to_string();
                if p.label.trim().is_empty() {
                    p.label = p.id.clone();
                }
                p.base_temp = p.base_temp.clamp(0.0, 2.0);
                p.top_p = p.top_p.clamp(0.1, 1.0);
                p.retry_temp = p.retry_temp.clamp(0.0, 1.0);
                if p.max_chunk_tokens == 0 {
                    p.max_chunk_tokens = default_model_profiles()
                        .into_iter()
                        .find(|d| d.id == p.id)
                        .map(|d| d.max_chunk_tokens)
                        .unwrap_or(24576);
                }
                p.max_chunk_tokens = p.max_chunk_tokens.clamp(1024, 65535);
                p.chunk_size = p.chunk_size.clamp(5, 250);
                p.max_chunk_chars = p.max_chunk_chars.clamp(600, 30000);
                if p.thinking_level.trim().is_empty() {
                    p.thinking_level = "default".to_string();
                }
            }
            cfg.model_profiles.retain(|p| !p.id.is_empty());
            if cfg.model_profiles.is_empty() {
                cfg.model_profiles = default_model_profiles();
            }
            cfg.sync_legacy_fields();
            cfg.chunk_size = cfg.chunk_size.clamp(5, 250);
            cfg.prev_context_lines = cfg.prev_context_lines.clamp(0, 30);
            cfg.next_context_lines = cfg.next_context_lines.clamp(0, 30);
            cfg.base_temp = cfg.base_temp.clamp(0.0, 2.0);
            cfg.retry_temp = cfg.retry_temp.clamp(0.0, 2.0);
            cfg.api_cooldown_secs = cfg.api_cooldown_secs.clamp(0.0, 60.0);
            cfg.bilingual.orig_font_size_em = cfg.bilingual.orig_font_size_em.clamp(0.65, 1.15);
            cfg.reader_font_size = cfg.reader_font_size.clamp(13.0, 28.0);
            cfg.reader_line_height = cfg.reader_line_height.clamp(1.25, 2.30);
            cfg.reader_paragraph_spacing = cfg.reader_paragraph_spacing.clamp(6.0, 40.0);
            if cfg.reader_font_family.trim().is_empty() {
                cfg.reader_font_family = "pretendard".to_string();
            }

            if cfg.openai.base_url.trim().is_empty() {
                cfg.openai.base_url = "https://api.openai.com/v1".to_string();
            } else {
                cfg.openai.base_url = cfg.openai.base_url.trim().trim_end_matches('/').to_string();
            }
            if cfg.openai.model.trim().is_empty() {
                cfg.openai.model = "gpt-6-luna".to_string();
            } else {
                cfg.openai.model = cfg.openai.model.trim().to_string();
            }
            cfg.openai.base_temp = cfg.openai.base_temp.clamp(0.0, 2.0);
            cfg.openai.max_chunk_tokens = cfg.openai.max_chunk_tokens.clamp(512, 65535);
            cfg.openai.prev_context_lines = cfg.openai.prev_context_lines.clamp(0, 30);
            cfg.openai.next_context_lines = cfg.openai.next_context_lines.clamp(0, 30);
            cfg.openai.cooldown_secs = cfg.openai.cooldown_secs.clamp(0.0, 60.0);

            cfg.local.llama_server_path = cfg.local.llama_server_path.trim().to_string();
            cfg.local.custom_model_label = cfg.local.custom_model_label.trim().to_string();
            if cfg.local.external_server_url.trim().is_empty() {
                cfg.local.external_server_url = "http://127.0.0.1:11434/v1".to_string();
            } else {
                cfg.local.external_server_url = cfg
                    .local
                    .external_server_url
                    .trim()
                    .trim_end_matches('/')
                    .to_string();
            }
            cfg.local.context_size = cfg.local.context_size.clamp(2048, 131072);
            cfg.local.max_chunk_tokens = cfg.local.max_chunk_tokens.clamp(512, 65535);
            cfg.local.prev_context_lines = cfg.local.prev_context_lines.clamp(0, 30);
            cfg.local.next_context_lines = cfg.local.next_context_lines.clamp(0, 30);
            cfg.local.temperature = cfg.local.temperature.clamp(0.0, 2.0);
            if cfg.local.top_p <= 0.0 {
                cfg.local.top_p = 0.90;
            }
            cfg.local.top_p = cfg.local.top_p.clamp(0.5, 1.0);
            if cfg.local.max_output_tokens == 0 {
                cfg.local.max_output_tokens = 4096;
            }
            cfg.local.max_output_tokens = cfg.local.max_output_tokens.clamp(1024, 16384);
            if cfg.local.port == 0 {
                cfg.local.port = 18080;
            }

            if cfg.cli.claude_model.trim().is_empty() {
                cfg.cli.claude_model = "claude-haiku-5-5".to_string();
            } else {
                cfg.cli.claude_model = cfg.cli.claude_model.trim().to_string();
            }
            if cfg.cli.codex_model.trim().is_empty() {
                cfg.cli.codex_model = "gpt-6-luna".to_string();
            } else {
                cfg.cli.codex_model = cfg.cli.codex_model.trim().to_string();
            }
            if cfg.cli.agy_model.trim().is_empty() {
                cfg.cli.agy_model = "gemini-helium".to_string();
            } else {
                cfg.cli.agy_model = cfg.cli.agy_model.trim().to_string();
            }
            cfg.cli.claude_chunk_tokens = cfg.cli.claude_chunk_tokens.clamp(1024, 65535);
            cfg.cli.codex_chunk_tokens = cfg.cli.codex_chunk_tokens.clamp(1024, 65535);
            cfg.cli.agy_chunk_tokens = cfg.cli.agy_chunk_tokens.clamp(1024, 65535);
            cfg.cli.prev_context_lines = cfg.cli.prev_context_lines.clamp(0, 30);
            cfg.cli.next_context_lines = cfg.cli.next_context_lines.clamp(0, 30);
            cfg.cli.timeout_secs = cfg.cli.timeout_secs.clamp(30, 900);
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_file_path();
    save_config_to(&path, cfg)
}

pub fn save_config_to(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("설정 디렉터리 생성 실패: {e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("설정 직렬화 실패: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes()).map_err(|e| format!("임시 설정 파일 쓰기 실패: {e}"))?;
    for attempt in 0..3 {
        if fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
    let write_res = fs::write(path, json.as_bytes());
    let _ = fs::remove_file(&tmp);
    write_res.map_err(|e| format!("설정 파일 저장 실패: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ApiProvider, CliTool, LocalModelFamily, LocalQuant, TranslationProvider};

    #[test]
    fn test_load_legacy_config_populates_new_defaults() {
        let legacy = r#"{
            "models": ["gemini-3.5-flash-lite"],
            "api_keys": ["k1"],
            "api_cooldown_secs": 5.0
        }"#;
        let tmp_path = std::env::temp_dir().join(format!(
            "epub_tr_legacy_cfg_{}.json",
            std::process::id()
        ));
        fs::write(&tmp_path, legacy).unwrap();
        let cfg = load_config_from(&tmp_path);
        let _ = fs::remove_file(&tmp_path);

        assert_eq!(cfg.translation_provider, TranslationProvider::Api);
        assert_eq!(cfg.api_provider, ApiProvider::Gemini);
        assert_eq!(cfg.openai.base_url, "https://api.openai.com/v1");
        assert_eq!(cfg.openai.model, "gpt-6-luna");
        assert_eq!(cfg.prev_context_lines, 4);
        assert_eq!(cfg.next_context_lines, 2);
        assert_eq!(cfg.cli.claude_chunk_tokens, 16384);
        assert_eq!(cfg.cli.codex_chunk_tokens, 24576);
        assert_eq!(cfg.cli.agy_chunk_tokens, 24576);
        assert_eq!(cfg.local.model_family, LocalModelFamily::Gemma4_12B);
        assert_eq!(cfg.local.quant, LocalQuant::UdQ4KXl);
        assert_eq!(cfg.local.context_size, 8192);
        assert_eq!(cfg.cli.tool, CliTool::ClaudeCode);
        assert_eq!(cfg.api_keys, vec!["k1"]);
    }

    #[test]
    fn test_load_legacy_empty_cli_models_populates_defaults() {
        let legacy = r#"{
            "cli": {
                "claude_model": "",
                "codex_model": "   ",
                "agy_model": ""
            }
        }"#;
        let tmp_path = std::env::temp_dir().join(format!(
            "epub_tr_legacy_cli_cfg_{}.json",
            std::process::id()
        ));
        fs::write(&tmp_path, legacy).unwrap();
        let cfg = load_config_from(&tmp_path);
        let _ = fs::remove_file(&tmp_path);

        assert_eq!(cfg.cli.claude_model, "claude-haiku-5-5");
        assert_eq!(cfg.cli.codex_model, "gpt-6-luna");
        assert_eq!(cfg.cli.agy_model, "gemini-helium");
    }
}
