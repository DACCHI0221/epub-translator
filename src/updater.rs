use crate::config::{resolve_app_exe_dir, resolve_portable_root};
use crate::models::{
    default_cli_model_catalog, default_openai_models, CliModelCatalog, CliModelPreset,
    ModelProfile, OpenAiModelPreset, ReleaseInfo, RemoteModelsCatalog, APP_VERSION, GITHUB_REPO,
    UPDATE_EXIT_CODE,
};
use futures_util::StreamExt;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub const EMBEDDED_CHANGELOG: &str = include_str!("../CHANGELOG.md");

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn normalize_semver(raw: &str) -> Option<Version> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts: Vec<&str> = core.split('.').collect();
    while parts.len() < 3 {
        parts.push("0");
    }
    let normalized = parts[..3].join(".");
    Version::parse(&normalized).ok()
}

pub fn is_newer_version(candidate_tag: &str, current_version: &str) -> bool {
    match (
        normalize_semver(candidate_tag),
        normalize_semver(current_version),
    ) {
        (Some(cand), Some(curr)) => cand > curr,
        _ => false,
    }
}

pub async fn fetch_releases() -> Result<(bool, Vec<ReleaseInfo>), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("업데이트 클라이언트 생성 실패: {e}"))?;

    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases?per_page=15");
    let resp = client
        .get(&url)
        .header("User-Agent", format!("epub-translator-rust/{APP_VERSION}"))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("GitHub 릴리즈 조회 실패: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API 응답 오류: HTTP {}", resp.status()));
    }

    let gh_releases: Vec<GhRelease> = resp
        .json()
        .await
        .map_err(|e| format!("릴리즈 정보 파싱 실패: {e}"))?;

    let releases: Vec<ReleaseInfo> = gh_releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .map(|r| {
            let exe_download_url = r
                .assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case("epub-translator.exe"))
                .or_else(|| {
                    r.assets
                        .iter()
                        .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
                })
                .map(|a| a.browser_download_url.clone());

            let sha256_url = r
                .assets
                .iter()
                .find(|a| {
                    let lower = a.name.to_ascii_lowercase();
                    lower == "checksums.txt"
                        || lower.ends_with(".sha256")
                        || lower.contains("sha256")
                })
                .map(|a| a.browser_download_url.clone());

            let published_at = r.published_at.split('T').next().unwrap_or("").to_string();

            ReleaseInfo {
                tag_name: r.tag_name,
                name: r.name,
                body: r.body,
                published_at,
                html_url: r.html_url,
                exe_download_url,
                sha256_url,
            }
        })
        .collect();

    let latest_is_newer = releases
        .first()
        .map(|r| is_newer_version(&r.tag_name, APP_VERSION))
        .unwrap_or(false);

    Ok((latest_is_newer, releases))
}

pub fn staged_update_path() -> PathBuf {
    resolve_app_exe_dir().join("epub-translator.new.exe")
}

pub async fn download_update<F>(
    exe_url: &str,
    sha256_url: Option<&str>,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(f32),
{
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("다운로드 클라이언트 생성 실패: {e}"))?;

    // Fetch optional expected SHA-256 checksum first
    let expected_sha256 = if let Some(chk_url) = sha256_url {
        match client
            .get(chk_url)
            .header("User-Agent", format!("epub-translator-rust/{APP_VERSION}"))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let text = resp.text().await.unwrap_or_default();
                parse_sha256_from_checksum_text(&text)
            }
            _ => None,
        }
    } else {
        None
    };

    let resp = client
        .get(exe_url)
        .header("User-Agent", format!("epub-translator-rust/{APP_VERSION}"))
        .send()
        .await
        .map_err(|e| format!("업데이트 다운로드 연결 실패: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("업데이트 다운로드 오류: HTTP {}", resp.status()));
    }

    let total_size = resp.content_length().unwrap_or(0);
    let target_path = staged_update_path();
    let tmp_path = target_path.with_extension("exe.part");

    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("업데이트 폴더 준비 실패: {e}"))?;
    }

    let mut file =
        fs::File::create(&tmp_path).map_err(|e| format!("임시 파일 생성 실패: {e}"))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("다운로드 스트림 오류: {e}"))?;
        file.write_all(&chunk)
            .map_err(|e| format!("임시 파일 쓰기 실패: {e}"))?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        if total_size > 0 {
            on_progress((downloaded as f32 / total_size as f32).clamp(0.0, 0.99));
        }
    }
    file.flush().map_err(|e| format!("파일 플러시 실패: {e}"))?;
    drop(file);

    if downloaded < 100_000 {
        let _ = fs::remove_file(&tmp_path);
        return Err("다운로드된 실행 파일 크기가 비정상적으로 작습니다.".to_string());
    }

    if let Some(expected) = expected_sha256 {
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(&expected) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "SHA-256 무결성 검증 실패 (기대: {expected}, 실제: {actual})"
            ));
        }
    }

    if target_path.exists() {
        let _ = fs::remove_file(&target_path);
    }
    fs::rename(&tmp_path, &target_path).map_err(|e| format!("업데이트 파일 준비 실패: {e}"))?;
    on_progress(1.0);
    Ok(target_path)
}

#[derive(Debug, Deserialize)]
struct RemoteModelsCatalogJson {
    #[serde(default)]
    models: Vec<ModelProfile>,
    #[serde(default)]
    openai_models: Vec<OpenAiModelPreset>,
    #[serde(default)]
    cli_models: Option<CliModelCatalog>,
}

#[derive(Debug, Deserialize)]
struct RemoteModelsLegacyJson {
    #[serde(default)]
    models: Vec<String>,
}

fn sanitize_profile(mut p: ModelProfile) -> Option<ModelProfile> {
    p.id = p.id.trim().to_string();
    if p.id.is_empty() {
        return None;
    }
    if p.label.trim().is_empty() {
        p.label = p.id.clone();
    }
    p.base_temp = p.base_temp.clamp(0.0, 2.0);
    p.top_p = p.top_p.clamp(0.1, 1.0);
    p.retry_temp = p.retry_temp.clamp(0.0, 1.0);
    if p.max_chunk_tokens == 0 {
        p.max_chunk_tokens = 24576;
    }
    p.max_chunk_tokens = p.max_chunk_tokens.clamp(1024, 65535);
    p.chunk_size = p.chunk_size.clamp(5, 250);
    p.max_chunk_chars = p.max_chunk_chars.clamp(600, 30000);
    if p.thinking_level.trim().is_empty() {
        p.thinking_level = "default".to_string();
    }
    p.is_custom = false;
    Some(p)
}

fn sanitize_openai_preset(mut p: OpenAiModelPreset) -> Option<OpenAiModelPreset> {
    p.id = p.id.trim().to_string();
    if p.id.is_empty() {
        return None;
    }
    if p.label.trim().is_empty() {
        p.label = p.id.clone();
    }
    p.max_chunk_tokens = p.max_chunk_tokens.clamp(512, 65535);
    p.base_temp = p.base_temp.clamp(0.0, 2.0);
    Some(p)
}

fn sanitize_cli_preset(mut p: CliModelPreset) -> Option<CliModelPreset> {
    p.id = p.id.trim().to_string();
    if p.id.is_empty() {
        return None;
    }
    if p.label.trim().is_empty() {
        p.label = p.id.clone();
    }
    p.supported_efforts
        .retain(|e| matches!(e.trim().to_ascii_lowercase().as_str(), "low" | "medium" | "high" | "xhigh" | "max"));
    if p.supported_efforts.is_empty() {
        p.supported_efforts = vec!["low".to_string(), "medium".to_string(), "high".to_string()];
    }
    let def_eff = p.default_effort.trim().to_ascii_lowercase();
    p.default_effort = if p.supported_efforts.iter().any(|e| e.eq_ignore_ascii_case(&def_eff)) {
        def_eff
    } else {
        p.supported_efforts[0].clone()
    };
    p.max_chunk_tokens = p.max_chunk_tokens.clamp(1024, 65535);
    Some(p)
}

fn sanitize_cli_catalog(cat: Option<CliModelCatalog>) -> CliModelCatalog {
    let defaults = default_cli_model_catalog();
    let Some(raw) = cat else {
        return defaults;
    };
    let claude_code: Vec<CliModelPreset> = raw.claude_code.into_iter().filter_map(sanitize_cli_preset).collect();
    let codex: Vec<CliModelPreset> = raw.codex.into_iter().filter_map(sanitize_cli_preset).collect();
    let agy: Vec<CliModelPreset> = raw.agy.into_iter().filter_map(sanitize_cli_preset).collect();
    CliModelCatalog {
        claude_code: if claude_code.is_empty() { defaults.claude_code } else { claude_code },
        codex: if codex.is_empty() { defaults.codex } else { codex },
        agy: if agy.is_empty() { defaults.agy } else { agy },
    }
}

pub fn parse_remote_models_catalog(text: &str) -> Result<RemoteModelsCatalog, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("원격 모델 목록이 비어 있습니다.".to_string());
    }

    if let Ok(v4) = serde_json::from_str::<RemoteModelsCatalogJson>(trimmed) {
        let gemini_models: Vec<ModelProfile> = v4.models.into_iter().filter_map(sanitize_profile).collect();
        if !gemini_models.is_empty() {
            let openai_models: Vec<OpenAiModelPreset> = v4
                .openai_models
                .into_iter()
                .filter_map(sanitize_openai_preset)
                .collect();
            return Ok(RemoteModelsCatalog {
                gemini_models,
                openai_models: if openai_models.is_empty() {
                    default_openai_models()
                } else {
                    openai_models
                },
                cli_models: sanitize_cli_catalog(v4.cli_models),
            });
        }
    }

    let gemini_models = parse_legacy_gemini_models(trimmed)?;
    Ok(RemoteModelsCatalog {
        gemini_models,
        openai_models: default_openai_models(),
        cli_models: default_cli_model_catalog(),
    })
}

fn parse_legacy_gemini_models(trimmed: &str) -> Result<Vec<ModelProfile>, String> {
    let clean: Vec<ModelProfile> = if let Ok(v2_arr) = serde_json::from_str::<Vec<ModelProfile>>(trimmed) {
        v2_arr.into_iter().filter_map(sanitize_profile).collect()
    } else if let Ok(obj) = serde_json::from_str::<RemoteModelsLegacyJson>(trimmed) {
        obj.models
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut p = ModelProfile::custom_default(&s);
                p.is_custom = false;
                p
            })
            .collect()
    } else if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
        arr.into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut p = ModelProfile::custom_default(&s);
                p.is_custom = false;
                p
            })
            .collect()
    } else {
        trimmed
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|s| {
                let mut p = ModelProfile::custom_default(s);
                p.is_custom = false;
                p
            })
            .collect()
    };

    if clean.is_empty() {
        return Err("파싱된 모델 ID가 없습니다.".to_string());
    }
    Ok(clean)
}

#[allow(dead_code)]
pub fn parse_remote_models_payload(text: &str) -> Result<Vec<ModelProfile>, String> {
    parse_remote_models_catalog(text).map(|c| c.gemini_models)
}

pub fn merge_remote_profiles(
    current: &[ModelProfile],
    remote: Vec<ModelProfile>,
    force_reset: bool,
) -> Vec<ModelProfile> {
    if force_reset || current.is_empty() {
        return remote;
    }

    // Preserve user order/edits; refresh descriptions and append newly introduced remote models.
    let mut remote_map: std::collections::HashMap<String, ModelProfile> = remote
        .iter()
        .cloned()
        .map(|r| (r.id.clone(), r))
        .collect();
    let mut out = Vec::with_capacity(current.len() + remote.len());
    for cur in current {
        let mut next = cur.clone();
        if let Some(rem) = remote_map.remove(&cur.id) {
            if !rem.description.is_empty() {
                next.description = rem.description;
            }
            if !rem.label.is_empty() && !cur.is_custom {
                next.label = rem.label;
            }
        }
        out.push(next);
    }
    for rem in remote {
        if remote_map.contains_key(&rem.id) {
            out.push(rem);
        }
    }
    out
}

pub async fn fetch_remote_models_catalog() -> Result<RemoteModelsCatalog, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| format!("모델 조회 클라이언트 생성 실패: {e}"))?;

    let url = format!("https://raw.githubusercontent.com/{GITHUB_REPO}/main/models.json");
    let resp = client
        .get(&url)
        .header("User-Agent", format!("epub-translator-rust/{APP_VERSION}"))
        .header("Cache-Control", "no-cache")
        .send()
        .await
        .map_err(|e| format!("GitHub 모델 목록 조회 실패: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub 모델 목록 응답 오류: HTTP {}", resp.status()));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| format!("모델 목록 응답 읽기 실패: {e}"))?;
    parse_remote_models_catalog(&body)
}

pub fn parse_sha256_from_checksum_text(text: &str) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("epub-translator.exe") || text.lines().count() == 1 {
            for token in line.split_whitespace() {
                if token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Some(token.to_ascii_lowercase());
                }
            }
        }
    }
    None
}

/// Triggers safe self-replacement via `실행 파일.bat` and exits the process.
pub fn apply_staged_update_and_exit() -> ! {
    let launched_by_bat = std::env::var("EPUB_TRANSLATOR_LAUNCHER").as_deref() == Ok("1");
    if launched_by_bat {
        std::process::exit(UPDATE_EXIT_CODE);
    }

    let bat_path = resolve_portable_root().join("실행 파일.bat");
    if bat_path.is_file() {
        let cmd_arg = format!("\"{}\" --apply-update", bat_path.display());
        let _ = Command::new("cmd").args(["/C", &cmd_arg]).spawn();
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version_comparison() {
        assert!(is_newer_version("v2.1.0", "2.0.0"));
        assert!(is_newer_version("2.0.1", "2.0.0"));
        assert!(!is_newer_version("v2.0.0", "2.0.0"));
        assert!(!is_newer_version("1.3", "2.0.0"));
    }

    #[test]
    fn test_parse_sha256() {
        let sample = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  epub-translator.exe\n";
        assert_eq!(
            parse_sha256_from_checksum_text(sample).as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
    }

    #[test]
    fn test_parse_remote_models_payload() {
        let v2_json = r#"{
            "schema_version": 2,
            "models": [
                {
                    "id": "gemini-4-hydrogen",
                    "label": "Gemini 4 Hydrogen",
                    "description": "desc",
                    "enabled": true,
                    "base_temp": 0.55,
                    "retry_temp": 0.15,
                    "chunk_size": 55,
                    "max_chunk_chars": 4800,
                    "thinking_level": "low",
                    "prefer_for_nouns": false
                }
            ]
        }"#;
        let v2 = parse_remote_models_payload(v2_json).unwrap();
        assert_eq!(v2.len(), 1);
        assert_eq!(v2[0].id, "gemini-4-hydrogen");
        assert_eq!(v2[0].chunk_size, 55);
        assert_eq!(v2[0].thinking_level, "low");

        let json_obj = r#"{"models": ["gemini-3.5-flash-lite", "gemini-3.1-flash-lite"]}"#;
        let leg: Vec<String> = parse_remote_models_payload(json_obj)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(leg, vec!["gemini-3.5-flash-lite", "gemini-3.1-flash-lite"]);

        let json_arr = r#"["gemini-2.5-pro", "gemini-2.5-flash"]"#;
        let arr: Vec<String> = parse_remote_models_payload(json_arr)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(arr, vec!["gemini-2.5-pro", "gemini-2.5-flash"]);

        let plain = "# Gemini models\ngemini-3.5-flash-lite\n\ngemini-2.5-flash\n";
        let pl: Vec<String> = parse_remote_models_payload(plain)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(pl, vec!["gemini-3.5-flash-lite", "gemini-2.5-flash"]);
    }

    #[test]
    fn test_merge_remote_profiles_preserves_custom_and_resets() {
        let mut custom = ModelProfile::custom_default("gemini-custom-test");
        custom.base_temp = 0.7;
        let mut edited = crate::models::default_model_profiles();
        edited[0].base_temp = 0.99;
        edited.push(custom);

        let remote = vec![ModelProfile {
            id: "gemini-3.5-flash-lite".to_string(),
            label: "Gemini 3.5 Flash-Lite".to_string(),
            description: "updated desc".to_string(),
            base_temp: 0.55,
            ..Default::default()
        }];

        let soft = merge_remote_profiles(&edited, remote.clone(), false);
        assert!((soft[0].base_temp - 0.99).abs() < 0.001);
        assert_eq!(soft[0].description, "updated desc");
        assert!(soft.iter().any(|m| m.id == "gemini-custom-test"));

        let forced = merge_remote_profiles(&edited, remote, true);
        assert!((forced[0].base_temp - 0.55).abs() < 0.001);
        assert_eq!(forced.len(), 1);
        assert!(!forced.iter().any(|m| m.id == "gemini-custom-test"));
    }

    #[test]
    fn test_bundled_models_json_parses_all_sections() {
        let raw = include_str!("../models.json");
        let cat = parse_remote_models_catalog(raw).expect("models.json must parse");
        assert_eq!(cat.gemini_models.len(), 6);
        assert_eq!(cat.openai_models.len(), 6);
        assert_eq!(cat.cli_models.claude_code.len(), 4);
        assert_eq!(cat.cli_models.codex.len(), 5);
        assert_eq!(cat.cli_models.agy.len(), 4);
        assert_eq!(cat.openai_models[0].id, "gpt-6-luna");
        assert_eq!(cat.cli_models.claude_code[0].id, "claude-haiku-5-5");
        assert!(cat
            .cli_models
            .claude_code
            .iter()
            .any(|m| m.id == "claude-fable-5-2"));
        assert_eq!(cat.cli_models.codex[0].id, "gpt-6-luna");
        assert!(cat.cli_models.codex.iter().any(|m| m.id == "gpt-6.3-astra"));
        assert_eq!(cat.cli_models.agy[0].id, "gemini-helium");
        assert!(cat
            .cli_models
            .agy
            .iter()
            .all(|m| !m.id.to_ascii_lowercase().starts_with("claude-")));
    }
}
