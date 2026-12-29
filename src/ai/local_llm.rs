use crate::ai::hardware::{lookup_artifact, HardwareInfo, LocalModelArtifact};
use crate::ai::win_process::assign_child_to_kill_on_close_job;
use crate::config::resolve_portable_root;
use crate::models::{
    LocalLlmConfig, LocalModelFamily, LocalServerStatus, LogLevel, ScannedGgufModel,
    ScannedModelKind, WorkerEvent,
};
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc::UnboundedSender;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn local_bin_dir() -> PathBuf {
    resolve_portable_root().join("local_llm").join("bin")
}

pub fn llama_server_exe_path() -> PathBuf {
    local_bin_dir().join("llama-server.exe")
}

pub fn detect_llama_server_exe(custom_path: &str) -> Option<PathBuf> {
    let trimmed = custom_path.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }

    let managed = llama_server_exe_path();
    if managed.is_file() {
        return Some(managed);
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["llama-server.exe", "llama-server"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let prog_files = std::env::var("PROGRAMFILES").unwrap_or_default();
        let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
        let candidates = [
            PathBuf::from(&local_app)
                .join("Programs")
                .join("Ollama")
                .join("lib")
                .join("ollama")
                .join("llama-server.exe"),
            PathBuf::from(&prog_files)
                .join("Ollama")
                .join("lib")
                .join("ollama")
                .join("llama-server.exe"),
            PathBuf::from(&local_app)
                .join("llama.cpp")
                .join("llama-server.exe"),
            PathBuf::from(&user_profile)
                .join("scoop")
                .join("shims")
                .join("llama-server.exe"),
        ];
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
    }

    None
}

pub fn resolve_llama_backend_dir(exe: &Path, hw: &HardwareInfo) -> (PathBuf, &'static str) {
    let exe_dir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let gpu_low = hw.gpu_name.to_ascii_lowercase();
    let is_nvidia = gpu_low.contains("nvidia")
        || gpu_low.contains("geforce")
        || gpu_low.contains("rtx")
        || gpu_low.contains("gtx")
        || gpu_low.contains("quadro")
        || gpu_low.contains("tesla");

    let has_any_subdir = ["cuda_v12", "cuda_v13", "vulkan", "rocm_v7_1"]
        .iter()
        .any(|sub| exe_dir.join(sub).is_dir());

    if has_any_subdir {
        let order: &[(&str, &str)] = if is_nvidia {
            &[
                ("cuda_v12", "CUDA"),
                ("cuda_v13", "CUDA"),
                ("vulkan", "Vulkan"),
            ]
        } else if hw.has_dedicated_gpu || hw.vram_gb >= 2.0 {
            &[("vulkan", "Vulkan"), ("rocm_v7_1", "ROCm")]
        } else {
            &[]
        };
        for &(sub, label) in order {
            let candidate = exe_dir.join(sub);
            if candidate.is_dir() {
                return (candidate, label);
            }
        }
    }

    if exe_dir.join("ggml-cuda.dll").is_file() {
        (exe_dir, "CUDA")
    } else if exe_dir.join("ggml-vulkan.dll").is_file() {
        (exe_dir, "Vulkan")
    } else {
        (exe_dir, "CPU")
    }
}

pub fn is_ollama_blob_path(path: &Path, scanned: &[ScannedGgufModel]) -> bool {
    if scanned.iter().any(|m| {
        m.path == path && matches!(m.source_kind, ScannedModelKind::OllamaBlob { .. })
    }) {
        return true;
    }
    let parent_is_blobs = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("blobs"));
    let name_is_sha256 = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().starts_with("sha256-"));
    parent_is_blobs && name_is_sha256
}

pub fn default_models_dir() -> PathBuf {
    resolve_portable_root().join("local_llm").join("models")
}

pub fn resolve_models_dir(cfg: &LocalLlmConfig) -> PathBuf {
    let trimmed = cfg.models_dir.trim();
    if trimmed.is_empty() {
        default_models_dir()
    } else {
        PathBuf::from(trimmed)
    }
}

pub fn scan_gguf_files(dir: &Path) -> Vec<ScannedGgufModel> {
    let mut results = Vec::new();
    let mut seen_paths = HashSet::new();
    if !dir.is_dir() {
        return results;
    }
    collect_gguf_in_dir(dir, 0, &mut seen_paths, &mut results);
    collect_ollama_manifests(dir, &mut seen_paths, &mut results);
    results.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    results
}

fn collect_gguf_in_dir(
    dir: &Path,
    depth: usize,
    seen_paths: &mut HashSet<PathBuf>,
    out: &mut Vec<ScannedGgufModel>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if depth < 4 {
                collect_gguf_in_dir(&path, depth + 1, seen_paths, out);
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else {
            continue;
        };
        let lower = file_name.to_ascii_lowercase();
        if !lower.ends_with(".gguf") || lower.starts_with("mmproj") || lower.ends_with(".part") {
            continue;
        }
        let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_paths.insert(key) {
            continue;
        }
        let display_name = file_name.clone();
        out.push(ScannedGgufModel {
            path,
            file_name,
            display_name,
            size_bytes: meta.len(),
            source_kind: ScannedModelKind::GgufFile,
            mmproj_path: None,
        });
    }
}

fn collect_ollama_manifests(
    root: &Path,
    seen_paths: &mut HashSet<PathBuf>,
    out: &mut Vec<ScannedGgufModel>,
) {
    let blobs_dir = root.join("blobs");
    if !blobs_dir.is_dir() {
        return;
    }
    for manifest_root_name in ["manifests", "manifests-v2"] {
        let manifest_root = root.join(manifest_root_name);
        if manifest_root.is_dir() {
            walk_ollama_manifest_dir(&manifest_root, &manifest_root, &blobs_dir, 0, seen_paths, out);
        }
    }
}

fn walk_ollama_manifest_dir(
    manifest_root: &Path,
    dir: &Path,
    blobs_dir: &Path,
    depth: usize,
    seen_paths: &mut HashSet<PathBuf>,
    out: &mut Vec<ScannedGgufModel>,
) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            walk_ollama_manifest_dir(manifest_root, &path, blobs_dir, depth + 1, seen_paths, out);
            continue;
        }
        if !meta.is_file() || meta.len() == 0 || meta.len() > 1024 * 1024 {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(layers) = json.get("layers").and_then(|v| v.as_array()) else {
            continue;
        };
        let Some(model_layer) = layers.iter().find(|l| {
            l.get("mediaType")
                .and_then(|v| v.as_str())
                .is_some_and(|mt| mt == "application/vnd.ollama.image.model")
        }) else {
            continue;
        };
        let Some(digest) = model_layer.get("digest").and_then(|v| v.as_str()) else {
            continue;
        };
        let blob_name = digest.replace(':', "-");
        let blob_path = blobs_dir.join(&blob_name);
        let Ok(blob_meta) = fs::metadata(&blob_path) else {
            continue;
        };
        if !blob_meta.is_file() {
            continue;
        }
        let key = fs::canonicalize(&blob_path).unwrap_or_else(|_| blob_path.clone());
        if !seen_paths.insert(key) {
            continue;
        }
        let (repo_hint, tag) = parse_ollama_manifest_relpath(manifest_root, &path);
        let display_name = if tag.is_empty() {
            repo_hint.clone()
        } else {
            format!("{repo_hint} : {tag}")
        };
        let size_bytes = model_layer
            .get("size")
            .and_then(|v| v.as_u64())
            .filter(|&s| s > 0)
            .unwrap_or_else(|| blob_meta.len());
        let mmproj_path = layers
            .iter()
            .find(|l| {
                l.get("mediaType")
                    .and_then(|v| v.as_str())
                    .is_some_and(|mt| mt == "application/vnd.ollama.image.projector")
            })
            .and_then(|l| l.get("digest").and_then(|v| v.as_str()))
            .map(|d| blobs_dir.join(d.replace(':', "-")))
            .filter(|p| p.is_file());
        out.push(ScannedGgufModel {
            path: blob_path,
            file_name: blob_name,
            display_name,
            size_bytes,
            source_kind: ScannedModelKind::OllamaBlob { repo_hint, tag },
            mmproj_path,
        });
    }
}

fn parse_ollama_manifest_relpath(manifest_root: &Path, manifest_path: &Path) -> (String, String) {
    let rel = manifest_path.strip_prefix(manifest_root).unwrap_or(manifest_path);
    let comps: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if comps.len() < 2 {
        let name = comps.last().cloned().unwrap_or_else(|| "ollama-model".to_string());
        return (name, String::new());
    }
    let tag = comps[comps.len() - 1].clone();
    let repo_parts = &comps[..comps.len() - 1];
    let stripped = if repo_parts.len() >= 3
        && repo_parts[0].eq_ignore_ascii_case("registry.ollama.ai")
        && repo_parts[1].eq_ignore_ascii_case("library")
    {
        &repo_parts[2..]
    } else if repo_parts.len() >= 2 && repo_parts[0].eq_ignore_ascii_case("hf.co") {
        &repo_parts[1..]
    } else {
        repo_parts
    };
    (stripped.join("/"), tag)
}

pub fn find_artifact_local_path(
    cfg: &LocalLlmConfig,
    artifact: &LocalModelArtifact,
    scanned: &[ScannedGgufModel],
) -> Option<PathBuf> {
    let direct = resolve_models_dir(cfg).join(artifact.file_name);
    if direct.is_file() {
        return Some(direct);
    }
    let target_lower = artifact.file_name.to_ascii_lowercase();
    if let Some(found) = scanned.iter().find(|m| {
        matches!(m.source_kind, ScannedModelKind::GgufFile)
            && m.file_name.to_ascii_lowercase() == target_lower
    }) {
        return Some(found.path.clone());
    }
    let hf_repo_lower = artifact.hf_repo.to_ascii_lowercase();
    let repo_suffix = hf_repo_lower
        .rsplit('/')
        .next()
        .unwrap_or(&hf_repo_lower);
    let quant_lower = artifact.quant_label.to_ascii_lowercase();
    scanned
        .iter()
        .find(|m| match &m.source_kind {
            ScannedModelKind::OllamaBlob { repo_hint, tag } => {
                let rh = repo_hint.to_ascii_lowercase();
                let rh_suffix = rh.rsplit('/').next().unwrap_or(&rh);
                (rh == hf_repo_lower || rh_suffix == repo_suffix)
                    && tag.to_ascii_lowercase() == quant_lower
            }
            ScannedModelKind::GgufFile => false,
        })
        .map(|m| m.path.clone())
}

pub fn resolve_mmproj_for_model(
    cfg: &LocalLlmConfig,
    model_path: &Path,
    scanned: &[ScannedGgufModel],
) -> Option<PathBuf> {
    let model_canon = fs::canonicalize(model_path).unwrap_or_else(|_| model_path.to_path_buf());
    if let Some(found) = scanned.iter().find(|m| {
        let mc = fs::canonicalize(&m.path).unwrap_or_else(|_| m.path.clone());
        m.path == model_path || mc == model_canon
    }) {
        if let Some(ref mp) = found.mmproj_path {
            if mp.is_file() {
                return Some(mp.clone());
            }
        }
    }

    let models_dir = resolve_models_dir(cfg);
    let model_name_low = model_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_translate_sub = model_name_low.contains("translate")
        && model_name_low.contains("e4b");

    if !is_translate_sub && cfg.model_family != LocalModelFamily::CustomGguf {
        if let Some(art) = lookup_artifact(cfg.model_family, cfg.quant) {
            if let Some(local_name) = art.mmproj_local_name {
                let c1 = models_dir.join(local_name);
                if c1.is_file() {
                    return Some(c1);
                }
                if let Some(parent) = model_path.parent() {
                    let c2 = parent.join(local_name);
                    if c2.is_file() {
                        return Some(c2);
                    }
                }
            }
        }
    }

    let family_hint = if is_translate_sub {
        Some("translate")
    } else if model_name_low.contains("gemma-4-e4b") || model_name_low.contains("gemma4-e4b") {
        Some("e4b")
    } else if model_name_low.contains("gemma-4-12b") || model_name_low.contains("gemma4-12b") {
        Some("12b")
    } else if model_name_low.contains("gemma-4-26b") || model_name_low.contains("gemma4-26b") {
        Some("26b")
    } else if model_name_low.contains("gemma-4-31b") || model_name_low.contains("gemma4-31b") {
        Some("31b")
    } else {
        None
    };

    let mut search_dirs = Vec::new();
    if let Some(parent) = model_path.parent() {
        search_dirs.push(parent.to_path_buf());
    }
    if models_dir.is_dir() && !search_dirs.iter().any(|d| d == &models_dir) {
        search_dirs.push(models_dir.clone());
    }

    for dir in &search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut mmprojs = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let low = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if low.starts_with("mmproj") && low.ends_with(".gguf") {
                mmprojs.push((low, p));
            }
        }
        if let Some(hint) = family_hint {
            if is_translate_sub {
                if let Some((_, p)) = mmprojs
                    .iter()
                    .find(|(low, _)| low.contains("translate") && low.contains("e4b"))
                {
                    return Some(p.clone());
                }
            } else if let Some((_, p)) = mmprojs.iter().find(|(low, _)| low.contains(hint)) {
                return Some(p.clone());
            }
        } else if !is_translate_sub {
            let is_dedicated_subdir = model_path
                .parent()
                .is_some_and(|parent| parent == dir && parent != models_dir);
            if is_dedicated_subdir && mmprojs.len() == 1 {
                return Some(mmprojs[0].1.clone());
            }
        }
    }
    None
}

pub fn resolve_active_model_path(
    cfg: &LocalLlmConfig,
    scanned: &[ScannedGgufModel],
) -> Option<(PathBuf, String, bool, f64)> {
    match cfg.model_family {
        LocalModelFamily::CustomGguf => {
            let trimmed = cfg.custom_gguf_path.trim();
            if trimmed.is_empty() {
                return None;
            }
            let p = PathBuf::from(trimmed);
            if !p.is_file() {
                return None;
            }
            let matched = scanned.iter().find(|m| m.path == p);
            let size_gb = matched
                .map(|m| m.size_bytes as f64 / (1024.0 * 1024.0 * 1024.0))
                .or_else(|| {
                    fs::metadata(&p)
                        .ok()
                        .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                })
                .unwrap_or(6.0);
            let name = matched
                .map(|m| m.display_name.clone())
                .or_else(|| p.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()))
                .unwrap_or_else(|| "custom.gguf".to_string());
            let lower = name.to_ascii_lowercase();
            let is_moe = lower.contains("a4b") || lower.contains("a3b") || lower.contains("moe");
            Some((p, name, is_moe, size_gb))
        }
        fam => {
            let art = lookup_artifact(fam, cfg.quant)?;
            let path = find_artifact_local_path(cfg, art, scanned)?;
            let size_gb = fs::metadata(&path)
                .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                .unwrap_or(art.approx_size_gb);
            Some((path, art.full_label(), art.is_moe, size_gb))
        }
    }
}

pub fn format_bytes_short(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 1.0 {
        return format!("{gb:.2} GB");
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        return format!("{mb:.1} MB");
    }
    format!("{} KB", (bytes / 1024).max(1))
}

pub fn format_eta(secs: Option<u64>) -> String {
    let Some(s) = secs else {
        return "계산 중".to_string();
    };
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m:02}:{sec:02}")
    }
}

fn build_download_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent("epub-translator")
        .build()
        .map_err(|e| format!("다운로드 클라이언트 생성 실패: {e}"))
}

async fn resolve_latest_llama_vulkan_url(client: &reqwest::Client) -> Result<(String, String), String> {
    let resp = client
        .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10")
        .send()
        .await
        .map_err(|e| format!("llama.cpp 릴리즈 조회 실패: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("llama.cpp 릴리즈 조회 오류: HTTP {}", resp.status()));
    }
    let releases: Vec<Value> = resp
        .json()
        .await
        .map_err(|e| format!("llama.cpp 릴리즈 파싱 실패: {e}"))?;
    for rel in releases {
        if rel.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let Some(assets) = rel.get("assets").and_then(|v| v.as_array()) else {
            continue;
        };
        for asset in assets {
            let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            if name.starts_with("llama-")
                && name.contains("bin-win-vulkan-x64")
                && name.ends_with(".zip")
            {
                if let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) {
                    return Ok((name.to_string(), url.to_string()));
                }
            }
        }
    }
    Err("최신 llama.cpp Windows Vulkan 빌드를 찾지 못했습니다.".to_string())
}

async fn stream_file_with_progress(
    client: &reqwest::Client,
    url: &str,
    dest_part: &Path,
    label: &str,
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
) -> Result<(), String> {
    if let Some(parent) = dest_part.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("폴더 생성 실패: {e}"))?;
    }
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("다운로드 연결 실패: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("다운로드 오류: HTTP {}", resp.status()));
    }
    let total_bytes = resp.content_length();
    let mut file = tokio::fs::File::create(dest_part)
        .await
        .map_err(|e| format!("임시 파일 생성 실패: {e}"))?;

    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut window_bytes: u64 = 0;
    let mut window_start = Instant::now();
    let mut ema_speed: f64 = 0.0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = tokio::fs::remove_file(dest_part).await;
            return Err("__CANCELLED__".to_string());
        }
        let next = tokio::time::timeout(Duration::from_secs(60), stream.next()).await;
        let chunk_res = match next {
            Ok(Some(r)) => r,
            Ok(None) => break,
            Err(_) => {
                drop(file);
                let _ = tokio::fs::remove_file(dest_part).await;
                return Err("다운로드 응답 시간 초과 (60초)".to_string());
            }
        };
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(dest_part).await;
                return Err(format!("다운로드 수신 오류: {e}"));
            }
        };
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(dest_part).await;
            return Err(format!("파일 쓰기 실패: {e}"));
        }
        let n = chunk.len() as u64;
        downloaded += n;
        window_bytes += n;

        let win_elapsed = window_start.elapsed().as_secs_f64();
        if win_elapsed >= 0.25 {
            let inst_speed = window_bytes as f64 / win_elapsed;
            ema_speed = if ema_speed <= 0.0 {
                inst_speed
            } else {
                ema_speed * 0.7 + inst_speed * 0.3
            };
            window_bytes = 0;
            window_start = Instant::now();
        }

        if last_emit.elapsed() >= Duration::from_millis(120) {
            let eta_secs = match (total_bytes, ema_speed > 1.0) {
                (Some(total), true) if total > downloaded => {
                    Some(((total - downloaded) as f64 / ema_speed).ceil() as u64)
                }
                (Some(_), true) => Some(0),
                _ => None,
            };
            let _ = tx.send(WorkerEvent::LocalDownloadProgress {
                target_label: label.to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                speed_bps: ema_speed,
                eta_secs,
            });
            repaint.request_repaint();
            last_emit = Instant::now();
        }
    }

    file.flush()
        .await
        .map_err(|e| format!("파일 플러시 실패: {e}"))?;
    drop(file);

    let _ = tx.send(WorkerEvent::LocalDownloadProgress {
        target_label: label.to_string(),
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        speed_bps: ema_speed,
        eta_secs: Some(0),
    });
    repaint.request_repaint();
    Ok(())
}

fn extract_llama_vulkan_zip(zip_path: &Path, bin_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(bin_dir).map_err(|e| format!("런타임 폴더 생성 실패: {e}"))?;
    let f = fs::File::open(zip_path).map_err(|e| format!("압축 파일 열기 실패: {e}"))?;
    let mut archive = zip::ZipArchive::new(f).map_err(|e| format!("압축 해제 초기화 실패: {e}"))?;

    let mut found_server = false;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("압축 항목 읽기 실패: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let Some(file_name) = Path::new(entry.name())
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
        else {
            continue;
        };
        let lower = file_name.to_ascii_lowercase();
        if lower == "llama-server.exe" || lower.ends_with(".dll") {
            let out_path = bin_dir.join(&file_name);
            let mut out = fs::File::create(&out_path)
                .map_err(|e| format!("파일 추출 실패 ({file_name}): {e}"))?;
            io::copy(&mut entry, &mut out)
                .map_err(|e| format!("파일 복사 실패 ({file_name}): {e}"))?;
            if lower == "llama-server.exe" {
                found_server = true;
            }
        }
    }

    if !found_server {
        return Err("압축 파일 안에서 llama-server.exe를 찾지 못했습니다.".to_string());
    }
    Ok(())
}

pub async fn download_llama_runtime_only(
    cancel: Arc<AtomicBool>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let emit_log = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };
    let client = match build_download_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: false,
                cancelled: false,
                message: e,
            });
            repaint.request_repaint();
            return;
        }
    };
    emit_log(
        LogLevel::Info,
        "[로컬] llama-server (Vulkan) 런타임 조회 중...".to_string(),
    );
    let (asset_name, url) = match resolve_latest_llama_vulkan_url(&client).await {
        Ok(v) => v,
        Err(e) => {
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: false,
                cancelled: false,
                message: e,
            });
            repaint.request_repaint();
            return;
        }
    };
    let zip_part = local_bin_dir().join("llama-vulkan.zip.part");
    emit_log(LogLevel::Info, format!("[로컬] 다운로드: {asset_name}"));
    if let Err(e) = stream_file_with_progress(
        &client,
        &url,
        &zip_part,
        "llama-server (Vulkan)",
        &cancel,
        &tx,
        &repaint,
    )
    .await
    {
        let cancelled = e == "__CANCELLED__";
        let _ = tx.send(WorkerEvent::LocalDownloadFinished {
            ok: false,
            cancelled,
            message: if cancelled {
                "다운로드 중단됨".to_string()
            } else {
                e
            },
        });
        repaint.request_repaint();
        return;
    }
    let extract_res = tokio::task::spawn_blocking({
        let zp = zip_part.clone();
        let bd = local_bin_dir();
        move || extract_llama_vulkan_zip(&zp, &bd)
    })
    .await;
    let _ = fs::remove_file(&zip_part);
    match extract_res {
        Ok(Ok(())) => {
            emit_log(
                LogLevel::Success,
                "[로컬] llama-server (Vulkan) 설치 완료".to_string(),
            );
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: true,
                cancelled: false,
                message: "llama-server (Vulkan) 설치 완료".to_string(),
            });
        }
        Ok(Err(e)) => {
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: false,
                cancelled: false,
                message: e,
            });
        }
        Err(e) => {
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: false,
                cancelled: false,
                message: format!("압축 해제 작업 오류: {e}"),
            });
        }
    }
    repaint.request_repaint();
}

pub async fn download_runtime_and_model(
    cfg: LocalLlmConfig,
    artifact: LocalModelArtifact,
    cancel: Arc<AtomicBool>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let emit_log = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };

    let client = match build_download_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: false,
                cancelled: false,
                message: e,
            });
            repaint.request_repaint();
            return;
        }
    };

    if detect_llama_server_exe(&cfg.llama_server_path).is_none() {
        emit_log(
            LogLevel::Info,
            "[로컬] llama-server (Vulkan) 런타임 조회 중...".to_string(),
        );
        let (asset_name, url) = match resolve_latest_llama_vulkan_url(&client).await {
            Ok(v) => v,
            Err(e) => {
                let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                    ok: false,
                    cancelled: false,
                    message: e,
                });
                repaint.request_repaint();
                return;
            }
        };
        let zip_part = local_bin_dir().join("llama-vulkan.zip.part");
        emit_log(LogLevel::Info, format!("[로컬] 다운로드: {asset_name}"));
        if let Err(e) = stream_file_with_progress(
            &client,
            &url,
            &zip_part,
            "llama-server (Vulkan)",
            &cancel,
            &tx,
            &repaint,
        )
        .await
        {
            let cancelled = e == "__CANCELLED__";
            let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                ok: false,
                cancelled,
                message: if cancelled {
                    "다운로드 중단됨".to_string()
                } else {
                    e
                },
            });
            repaint.request_repaint();
            return;
        }
        let extract_res = tokio::task::spawn_blocking({
            let zp = zip_part.clone();
            let bd = local_bin_dir();
            move || extract_llama_vulkan_zip(&zp, &bd)
        })
        .await;
        let _ = fs::remove_file(&zip_part);
        match extract_res {
            Ok(Ok(())) => {
                emit_log(
                    LogLevel::Success,
                    "[로컬] llama-server (Vulkan) 설치 완료".to_string(),
                );
            }
            Ok(Err(e)) => {
                let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                    ok: false,
                    cancelled: false,
                    message: e,
                });
                repaint.request_repaint();
                return;
            }
            Err(e) => {
                let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                    ok: false,
                    cancelled: false,
                    message: format!("압축 해제 작업 오류: {e}"),
                });
                repaint.request_repaint();
                return;
            }
        }
    }

    let models_dir = resolve_models_dir(&cfg);
    let final_path = models_dir.join(artifact.file_name);
    if !final_path.is_file() {
        let part_path = models_dir.join(format!("{}.part", artifact.file_name));
        emit_log(
            LogLevel::Info,
            format!("[로컬] 모델 다운로드: {}", artifact.file_name),
        );
        match stream_file_with_progress(
            &client,
            &artifact.download_url(),
            &part_path,
            &artifact.full_label(),
            &cancel,
            &tx,
            &repaint,
        )
        .await
        {
            Ok(()) => {
                if let Err(e) = fs::rename(&part_path, &final_path) {
                    let _ = fs::remove_file(&part_path);
                    let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                        ok: false,
                        cancelled: false,
                        message: format!("모델 파일 이동 실패: {e}"),
                    });
                    repaint.request_repaint();
                    return;
                }
                emit_log(
                    LogLevel::Success,
                    format!("[로컬] 다운로드 완료: {}", final_path.display()),
                );
            }
            Err(e) => {
                let cancelled = e == "__CANCELLED__";
                if cancelled {
                    emit_log(
                        LogLevel::Warning,
                        "[로컬] 다운로드가 중단되었습니다.".to_string(),
                    );
                } else {
                    emit_log(LogLevel::Error, format!("[로컬] 다운로드 실패: {e}"));
                }
                let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                    ok: false,
                    cancelled,
                    message: if cancelled {
                        "다운로드 중단됨".to_string()
                    } else {
                        e
                    },
                });
                repaint.request_repaint();
                return;
            }
        }
    }

    if let (Some(mm_url), Some(mm_name)) =
        (artifact.mmproj_download_url(), artifact.mmproj_local_name)
    {
        let mm_final = models_dir.join(mm_name);
        if !mm_final.is_file() && !cancel.load(Ordering::Relaxed) {
            let mm_part = models_dir.join(format!("{mm_name}.part"));
            emit_log(
                LogLevel::Info,
                format!("[로컬] 비전 프로젝터(mmproj) 다운로드: {mm_name}"),
            );
            match stream_file_with_progress(
                &client,
                &mm_url,
                &mm_part,
                "비전 프로젝터 (mmproj)",
                &cancel,
                &tx,
                &repaint,
            )
            .await
            {
                Ok(()) => {
                    if let Err(e) = fs::rename(&mm_part, &mm_final) {
                        let _ = fs::remove_file(&mm_part);
                        emit_log(
                            LogLevel::Warning,
                            format!("[로컬] 비전 프로젝터(mmproj) 다운로드 생략: {e}"),
                        );
                    } else {
                        emit_log(
                            LogLevel::Success,
                            format!("[로컬] 비전 프로젝터 준비 완료: {mm_name}"),
                        );
                    }
                }
                Err(e) if e == "__CANCELLED__" => {
                    emit_log(
                        LogLevel::Warning,
                        "[로컬] 비전 프로젝터 다운로드가 중단되었습니다 (텍스트 모델은 사용 가능).".to_string(),
                    );
                }
                Err(e) => {
                    emit_log(
                        LogLevel::Warning,
                        format!("[로컬] 비전 프로젝터(mmproj) 다운로드 생략: {e}"),
                    );
                }
            }
        }
    }

    let _ = tx.send(WorkerEvent::LocalDownloadFinished {
        ok: true,
        cancelled: false,
        message: format!("{} 준비 완료", artifact.full_label()),
    });
    repaint.request_repaint();
}

pub fn pick_free_port(preferred: u16) -> u16 {
    if preferred > 0 && TcpListener::bind(("127.0.0.1", preferred)).is_ok() {
        return preferred;
    }
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(18080)
}

pub fn compute_offload_args(
    gpu_layers: i32,
    hw: &HardwareInfo,
    is_moe: bool,
    model_size_gb: f64,
    use_tensor_override_fallback: bool,
) -> (Vec<String>, String) {
    if gpu_layers == 0 || (!hw.has_dedicated_gpu && hw.vram_gb < 3.0) {
        return (vec!["-ngl".to_string(), "0".to_string()], "CPU".to_string());
    }
    if gpu_layers > 0 {
        return (
            vec!["-ngl".to_string(), gpu_layers.to_string()],
            format!("GPU ({gpu_layers}L)"),
        );
    }

    if hw.vram_gb >= model_size_gb + 1.4 {
        return (vec!["-ngl".to_string(), "99".to_string()], "GPU".to_string());
    }

    if is_moe && hw.vram_gb >= 6.0 {
        if use_tensor_override_fallback {
            return (
                vec![
                    "-ngl".to_string(),
                    "99".to_string(),
                    "-ot".to_string(),
                    ".ffn_.*_exps.=CPU".to_string(),
                ],
                "하이브리드 (MoE)".to_string(),
            );
        }
        return (
            vec!["-ngl".to_string(), "99".to_string(), "--cpu-moe".to_string()],
            "하이브리드 (MoE)".to_string(),
        );
    }

    if hw.vram_gb >= 4.0 {
        let usable = (hw.vram_gb - 1.2).max(1.0);
        let ratio = (usable / model_size_gb.max(1.0)).clamp(0.15, 0.95);
        let layers = (ratio * 32.0).round().max(1.0) as i32;
        return (
            vec!["-ngl".to_string(), layers.to_string()],
            format!("하이브리드 ({layers}L)"),
        );
    }

    (vec!["-ngl".to_string(), "0".to_string()], "CPU".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThinkingFlagMode {
    ReasoningOff,
    ChatTemplateKwargs,
    None,
}

fn read_new_log_lines(log_path: &Path, offset: &mut u64) -> Vec<String> {
    let Ok(mut file) = fs::File::open(log_path) else {
        return Vec::new();
    };
    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() || buf.is_empty() {
        return Vec::new();
    }
    let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else {
        return Vec::new();
    };
    *offset += (last_nl + 1) as u64;
    String::from_utf8_lossy(&buf[..=last_nl])
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn read_log_tail(log_path: &Path, max_lines: usize) -> String {
    let Ok(bytes) = fs::read(log_path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join(" | ")
}

fn emit_llama_log_lines(lines: Vec<String>, tx: &UnboundedSender<WorkerEvent>, repaint: &egui::Context) {
    let mut sent = false;
    for trimmed in lines {
        if trimmed.contains("error")
            || trimmed.contains("ERROR")
            || trimmed.contains("loaded")
            || trimmed.contains("listening")
        {
            let _ = tx.send(WorkerEvent::Log {
                level: LogLevel::Debug,
                text: format!("[llama] {trimmed}"),
            });
            sent = true;
        }
    }
    if sent {
        repaint.request_repaint();
    }
}

struct RunningLocalServer {
    child: Child,
    model_path: PathBuf,
    mmproj_path: Option<PathBuf>,
    exe_path: PathBuf,
    context_size: usize,
    gpu_layers: i32,
    model_label: String,
    port: u16,
}

#[derive(Clone, Default)]
pub struct LocalServerManager {
    inner: Arc<Mutex<Option<RunningLocalServer>>>,
    status: Arc<RwLock<LocalServerStatus>>,
}

impl LocalServerManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn set_status(
        &self,
        new_status: LocalServerStatus,
        tx: &UnboundedSender<WorkerEvent>,
        repaint: &egui::Context,
    ) {
        *self.status.write().unwrap_or_else(|e| e.into_inner()) = new_status.clone();
        let _ = tx.send(WorkerEvent::LocalServerStateChanged(new_status));
        repaint.request_repaint();
    }

    pub async fn active_loaded_endpoint(&self) -> Option<(u16, PathBuf, String, bool)> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(srv) = guard.as_mut() {
            if let Ok(None) = srv.child.try_wait() {
                return Some((
                    srv.port,
                    srv.model_path.clone(),
                    srv.model_label.clone(),
                    srv.mmproj_path.is_some(),
                ));
            }
            *guard = None;
        }
        None
    }

    pub async fn loaded_port_for(
        &self,
        model_path: &Path,
        exe_path: &Path,
        context_size: usize,
        gpu_layers: i32,
        mmproj_path: Option<&Path>,
    ) -> Option<u16> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(srv) = guard.as_mut() {
            if let Ok(None) = srv.child.try_wait() {
                if srv.model_path == model_path
                    && srv.exe_path == exe_path
                    && srv.context_size == context_size
                    && srv.gpu_layers == gpu_layers
                    && srv.mmproj_path.as_deref() == mmproj_path
                {
                    return Some(srv.port);
                }
            } else {
                *guard = None;
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn load_model(
        &self,
        cfg: &LocalLlmConfig,
        hw: &HardwareInfo,
        model_path: PathBuf,
        model_label: String,
        is_moe: bool,
        model_size_gb: f64,
        cancel: Arc<AtomicBool>,
        tx: UnboundedSender<WorkerEvent>,
        repaint: egui::Context,
    ) -> Result<(u16, String), String> {
        let Some(exe) = detect_llama_server_exe(&cfg.llama_server_path) else {
            let msg = "llama-server.exe를 찾지 못했습니다. 상단에서 파일 찾기 또는 자동 설치를 진행하세요."
                .to_string();
            self.set_status(LocalServerStatus::Error(msg.clone()), &tx, &repaint);
            return Err(msg);
        };
        if !model_path.is_file() {
            let msg = format!("모델 파일이 없습니다: {}", model_path.display());
            self.set_status(LocalServerStatus::Error(msg.clone()), &tx, &repaint);
            return Err(msg);
        }

        let scanned = scan_gguf_files(&resolve_models_dir(cfg));
        let mut mmproj_opt = resolve_mmproj_for_model(cfg, &model_path, &scanned);

        self.unload_model(&tx, &repaint).await;
        self.set_status(
            LocalServerStatus::Starting {
                model_label: model_label.clone(),
            },
            &tx,
            &repaint,
        );

        let port = pick_free_port(cfg.port);
        let mut use_ot_fallback = false;
        let mut thinking_mode = ThinkingFlagMode::ReasoningOff;
        let mut use_parallel_flag = true;
        let mut last_err = String::new();

        for attempt in 0..6 {
            let mmproj_gb = mmproj_opt
                .as_ref()
                .and_then(|p| fs::metadata(p).ok())
                .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                .unwrap_or(0.0);
            let effective_size_gb = model_size_gb + mmproj_gb;
            match self
                .spawn_and_wait(
                    &exe,
                    port,
                    cfg.context_size,
                    cfg.gpu_layers,
                    hw,
                    &model_path,
                    mmproj_opt.as_deref(),
                    &model_label,
                    is_moe,
                    effective_size_gb,
                    use_ot_fallback,
                    thinking_mode,
                    use_parallel_flag,
                    &cancel,
                    &tx,
                    &repaint,
                )
                .await
            {
                Ok((p, mode)) => return Ok((p, mode)),
                Err(err) => {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(err);
                    }
                    let err_low = err.to_ascii_lowercase();
                    let can_retry_args = attempt < 5
                        && (err_low.contains("unknown argument")
                            || err_low.contains("invalid argument"));
                    let mut adjusted = false;
                    if can_retry_args {
                        if use_parallel_flag && err_low.contains("parallel") {
                            use_parallel_flag = false;
                            adjusted = true;
                            let _ = tx.send(WorkerEvent::Log {
                                level: LogLevel::Warning,
                                text: "[로컬] --parallel 미지원 버전 감지, 옵션 제외 후 재시도합니다."
                                    .to_string(),
                            });
                        }
                        if thinking_mode == ThinkingFlagMode::ReasoningOff
                            && err_low.contains("reasoning")
                        {
                            thinking_mode = ThinkingFlagMode::ChatTemplateKwargs;
                            adjusted = true;
                            let _ = tx.send(WorkerEvent::Log {
                                level: LogLevel::Warning,
                                text: "[로컬] --reasoning 미지원 버전 감지, --chat-template-kwargs로 재시도합니다."
                                    .to_string(),
                            });
                        } else if thinking_mode == ThinkingFlagMode::ChatTemplateKwargs
                            && (err_low.contains("chat-template-kwargs")
                                || err_low.contains("enable_thinking"))
                        {
                            thinking_mode = ThinkingFlagMode::None;
                            adjusted = true;
                            let _ = tx.send(WorkerEvent::Log {
                                level: LogLevel::Warning,
                                text: "[로컬] --chat-template-kwargs 미지원 버전 감지, 옵션 제외 후 재시도합니다."
                                    .to_string(),
                            });
                        }
                        if is_moe && !use_ot_fallback && err_low.contains("cpu-moe") {
                            use_ot_fallback = true;
                            adjusted = true;
                            let _ = tx.send(WorkerEvent::Log {
                                level: LogLevel::Warning,
                                text: "[로컬] --cpu-moe 미지원 버전 감지, -ot 폴백으로 재시도합니다."
                                    .to_string(),
                            });
                        }
                    }
                    if !adjusted && mmproj_opt.is_some() && attempt < 5 {
                        mmproj_opt = None;
                        adjusted = true;
                        let _ = tx.send(WorkerEvent::Log {
                            level: LogLevel::Warning,
                            text: "[로컬] mmproj 로드 실패, 텍스트 전용 모드로 재시도합니다."
                                .to_string(),
                        });
                    }
                    if !adjusted {
                        return Err(err);
                    }
                    last_err = err;
                    repaint.request_repaint();
                }
            }
        }
        Err(last_err)
    }

    #[allow(clippy::too_many_arguments)]
    async fn spawn_and_wait(
        &self,
        exe: &Path,
        port: u16,
        context_size: usize,
        gpu_layers: i32,
        hw: &HardwareInfo,
        model_path: &Path,
        mmproj_path: Option<&Path>,
        model_label: &str,
        is_moe: bool,
        model_size_gb: f64,
        use_ot_fallback: bool,
        thinking_mode: ThinkingFlagMode,
        use_parallel_flag: bool,
        cancel: &Arc<AtomicBool>,
        tx: &UnboundedSender<WorkerEvent>,
        repaint: &egui::Context,
    ) -> Result<(u16, String), String> {
        let (work_dir, backend_label) = resolve_llama_backend_dir(exe, hw);
        let exe_dir = exe
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| work_dir.clone());
        let (offload_args, offload_mode) =
            compute_offload_args(gpu_layers, hw, is_moe, model_size_gb, use_ot_fallback);
        let mut gpu_mode = if offload_mode == "CPU" {
            "CPU".to_string()
        } else {
            format!("{backend_label} · {offload_mode}")
        };
        if mmproj_path.is_some() {
            gpu_mode.push_str(" · 비전");
        }

        let logs_dir = resolve_portable_root().join("logs");
        let _ = fs::create_dir_all(&logs_dir);
        let stderr_log_path = logs_dir.join(format!("llama_server_{port}.log"));
        let stderr_stdio = match fs::File::create(&stderr_log_path) {
            Ok(f) => Stdio::from(f),
            Err(_) => Stdio::null(),
        };

        let mut cmd = Command::new(exe);
        cmd.current_dir(&work_dir);
        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut path_entries = vec![exe_dir.clone()];
        if work_dir != exe_dir {
            path_entries.push(work_dir.clone());
        }
        path_entries.extend(std::env::split_paths(&existing_path));
        if let Ok(joined) = std::env::join_paths(path_entries) {
            cmd.env("PATH", joined);
        }

        cmd.arg("--model")
            .arg(model_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--ctx-size")
            .arg(context_size.to_string())
            .arg("--jinja");
        if let Some(mp) = mmproj_path {
            cmd.arg("--mmproj").arg(mp);
        }
        if use_parallel_flag {
            cmd.arg("--parallel").arg("1");
        }
        match thinking_mode {
            ThinkingFlagMode::ReasoningOff => {
                cmd.arg("--reasoning").arg("off");
            }
            ThinkingFlagMode::ChatTemplateKwargs => {
                cmd.arg("--chat-template-kwargs")
                    .arg(r#"{"enable_thinking":false}"#);
            }
            ThinkingFlagMode::None => {}
        }
        for arg in &offload_args {
            cmd.arg(arg);
        }
        // Redirect stderr to a file instead of Stdio::piped() to avoid Windows overlapped-pipe aborts.
        cmd.stdout(Stdio::null()).stderr(stderr_stdio);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let _ = tx.send(WorkerEvent::Log {
            level: LogLevel::Info,
            text: format!("[로컬] 서버 시작: {model_label} ({gpu_mode} · 포트 {port})"),
        });
        repaint.request_repaint();

        let mut child = cmd.spawn().map_err(|e| {
            let msg = format!("llama-server 실행 실패: {e}");
            self.set_status(LocalServerStatus::Error(msg.clone()), tx, repaint);
            msg
        })?;
        assign_child_to_kill_on_close_job(&child);

        let health_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| format!("HTTP 클라이언트 오류: {e}"))?;
        let health_url = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + Duration::from_secs(180);
        let mut last_log_offset = 0u64;

        loop {
            let new_lines = read_new_log_lines(&stderr_log_path, &mut last_log_offset);
            if !new_lines.is_empty() {
                emit_llama_log_lines(new_lines, tx, repaint);
            }

            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                self.set_status(LocalServerStatus::Stopped, tx, repaint);
                return Err("모델 로드가 중단되었습니다.".to_string());
            }
            if let Ok(Some(status)) = child.try_wait() {
                let rem_lines = read_new_log_lines(&stderr_log_path, &mut last_log_offset);
                if !rem_lines.is_empty() {
                    emit_llama_log_lines(rem_lines, tx, repaint);
                }
                let tail = read_log_tail(&stderr_log_path, 20);
                let msg = format!("llama-server 종료됨 ({status}): {tail}");
                self.set_status(LocalServerStatus::Error(msg.clone()), tx, repaint);
                return Err(msg);
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let msg = "llama-server 준비 대기 시간 초과 (180초)".to_string();
                self.set_status(LocalServerStatus::Error(msg.clone()), tx, repaint);
                return Err(msg);
            }

            if let Ok(resp) = health_client.get(&health_url).send().await {
                if resp.status().is_success() {
                    let rem_lines = read_new_log_lines(&stderr_log_path, &mut last_log_offset);
                    if !rem_lines.is_empty() {
                        emit_llama_log_lines(rem_lines, tx, repaint);
                    }
                    let loaded_status = LocalServerStatus::Loaded {
                        model_path: model_path.to_path_buf(),
                        model_label: model_label.to_string(),
                        port,
                        gpu_mode: gpu_mode.clone(),
                    };
                    let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    *guard = Some(RunningLocalServer {
                        child,
                        model_path: model_path.to_path_buf(),
                        mmproj_path: mmproj_path.map(|p| p.to_path_buf()),
                        exe_path: exe.to_path_buf(),
                        context_size,
                        gpu_layers,
                        model_label: model_label.to_string(),
                        port,
                    });
                    drop(guard);
                    self.set_status(loaded_status, tx, repaint);
                    let _ = tx.send(WorkerEvent::Log {
                        level: LogLevel::Success,
                        text: format!("[로컬] 로드 완료: {model_label} ({gpu_mode} · 포트 {port})"),
                    });
                    repaint.request_repaint();
                    return Ok((port, gpu_mode));
                }
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    pub async fn unload_model(
        &self,
        tx: &UnboundedSender<WorkerEvent>,
        repaint: &egui::Context,
    ) {
        let existing = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(mut srv) = existing {
            let label = srv.model_label.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = srv.child.kill();
                let _ = srv.child.wait();
            })
            .await;
            let _ = tx.send(WorkerEvent::Log {
                level: LogLevel::Info,
                text: format!("[로컬] 언로드 완료: {label}"),
            });
            repaint.request_repaint();
        }
        self.set_status(LocalServerStatus::Stopped, tx, repaint);
    }

    pub fn shutdown_now(&self) {
        let existing = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(mut srv) = existing {
            let _ = srv.child.kill();
            let _ = srv.child.wait();
        }
        *self.status.write().unwrap_or_else(|e| e.into_inner()) = LocalServerStatus::Stopped;
    }

    #[allow(dead_code)]
    pub fn shutdown_blocking(&self, _rt: &tokio::runtime::Runtime) {
        self.shutdown_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scan_gguf_filters_mmproj_and_part() {
        let dir = std::env::temp_dir().join(format!("epub_tr_scan_test_{}", std::process::id()));
        let sub = dir.join("nested");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&sub).unwrap();
        fs::write(dir.join("gemma-4-12b-it-UD-Q4_K_XL.gguf"), b"abc").unwrap();
        fs::write(dir.join("mmproj-gemma-4-12b-it-BF16.gguf"), b"abc").unwrap();
        fs::write(dir.join("gemma-4-E4B-it-UD-Q4_K_XL.gguf.part"), b"abc").unwrap();
        fs::write(dir.join("readme.txt"), b"abc").unwrap();
        fs::write(sub.join("custom-model.gguf"), b"abcd").unwrap();

        let found = scan_gguf_files(&dir);
        let _ = fs::remove_dir_all(&dir);

        let names: Vec<&str> = found.iter().map(|m| m.file_name.as_str()).collect();
        assert_eq!(names, vec!["custom-model.gguf", "gemma-4-12b-it-UD-Q4_K_XL.gguf"]);
    }

    #[test]
    fn test_format_eta_and_bytes() {
        assert_eq!(format_eta(None), "계산 중");
        assert_eq!(format_eta(Some(65)), "01:05");
        assert_eq!(format_eta(Some(3725)), "1:02:05");
        assert_eq!(format_bytes_short(512 * 1024), "512 KB");
        assert_eq!(format_bytes_short(25 * 1024 * 1024), "25.0 MB");
        assert_eq!(format_bytes_short(5 * 1024 * 1024 * 1024), "5.00 GB");
    }

    #[test]
    fn test_compute_offload_args() {
        let hw12 = HardwareInfo {
            gpu_name: "RTX".to_string(),
            vram_gb: 12.0,
            total_ram_gb: 32.0,
            avail_ram_gb: 24.0,
            has_dedicated_gpu: true,
        };
        let (a_gpu, m_gpu) = compute_offload_args(-1, &hw12, false, 6.86, false);
        assert_eq!(a_gpu, vec!["-ngl", "99"]);
        assert_eq!(m_gpu, "GPU");

        let (a_moe, m_moe) = compute_offload_args(-1, &hw12, true, 15.84, false);
        assert_eq!(a_moe, vec!["-ngl", "99", "--cpu-moe"]);
        assert_eq!(m_moe, "하이브리드 (MoE)");

        let (a_cpu, m_cpu) = compute_offload_args(0, &hw12, false, 6.86, false);
        assert_eq!(a_cpu, vec!["-ngl", "0"]);
        assert_eq!(m_cpu, "CPU");
    }

    #[test]
    fn test_scan_ollama_manifests_and_match_artifact() {
        use crate::models::LocalQuant;

        let dir = std::env::temp_dir().join(format!("epub_tr_ollama_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let blobs = dir.join("blobs");
        let m1_dir = dir
            .join("manifests")
            .join("hf.co")
            .join("unsloth")
            .join("gemma-4-12b-it-GGUF");
        let m2_dir = dir
            .join("manifests-v2")
            .join("hf.co")
            .join("unsloth")
            .join("gemma-4-12b-it-GGUF");
        let m3_dir = dir
            .join("manifests")
            .join("registry.ollama.ai")
            .join("library")
            .join("medgemma2");
        fs::create_dir_all(&blobs).unwrap();
        fs::create_dir_all(&m1_dir).unwrap();
        fs::create_dir_all(&m2_dir).unwrap();
        fs::create_dir_all(&m3_dir).unwrap();

        let digest1 = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let blob1 = blobs.join("sha256-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let proj1 = blobs.join("sha256-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        fs::write(&blob1, b"modelbytes").unwrap();
        fs::write(&proj1, b"projbytes").unwrap();
        let manifest1 = format!(
            r#"{{"schemaVersion":2,"layers":[{{"mediaType":"application/vnd.ollama.image.model","digest":"{digest1}","size":7366423360}},{{"mediaType":"application/vnd.ollama.image.projector","digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","size":100}}]}}"#
        );
        fs::write(m1_dir.join("UD-Q4_K_XL"), &manifest1).unwrap();
        fs::write(m2_dir.join("UD-Q4_K_XL"), &manifest1).unwrap();

        let digest2 = "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
        let blob2 = blobs.join("sha256-cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc");
        fs::write(&blob2, b"med").unwrap();
        let manifest2 = format!(
            r#"{{"schemaVersion":2,"layers":[{{"mediaType":"application/vnd.ollama.image.model","digest":"{digest2}","size":4000000000}}]}}"#
        );
        fs::write(m3_dir.join("e4b"), &manifest2).unwrap();

        let found = scan_gguf_files(&dir);
        assert_eq!(found.len(), 2, "manifests-v2 duplicate must be deduplicated");
        assert_eq!(found[0].display_name, "medgemma2 : e4b");
        assert_eq!(found[1].display_name, "unsloth/gemma-4-12b-it-GGUF : UD-Q4_K_XL");

        let cfg = LocalLlmConfig {
            models_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let art = lookup_artifact(LocalModelFamily::Gemma4_12B, LocalQuant::UdQ4KXl).unwrap();
        let matched = find_artifact_local_path(&cfg, art, &found);
        assert_eq!(matched.as_deref(), Some(blob1.as_path()));
        assert_eq!(found[1].mmproj_path.as_deref(), Some(proj1.as_path()));
        assert_eq!(
            resolve_mmproj_for_model(&cfg, &blob1, &found).as_deref(),
            Some(proj1.as_path())
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolve_mmproj_family_matching_no_cross_pair() {
        let dir = std::env::temp_dir().join(format!("epub_tr_mmproj_match_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let m12 = dir.join("gemma-4-12b-it-UD-Q4_K_XL.gguf");
        let me4b = dir.join("gemma-4-E4B-it-UD-Q4_K_XL.gguf");
        let msub = dir.join("translate_gemma4_sub-E4B-Q4_K_XL.gguf");
        let mm12 = dir.join("mmproj-gemma-4-12b-it-BF16.gguf");
        fs::write(&m12, b"m").unwrap();
        fs::write(&me4b, b"m").unwrap();
        fs::write(&msub, b"m").unwrap();
        fs::write(&mm12, b"p").unwrap();

        let cfg_12 = LocalLlmConfig {
            models_dir: dir.to_string_lossy().into_owned(),
            model_family: LocalModelFamily::Gemma4_12B,
            ..Default::default()
        };
        let cfg_e4b = LocalLlmConfig {
            models_dir: dir.to_string_lossy().into_owned(),
            model_family: LocalModelFamily::Gemma4E4B,
            ..Default::default()
        };
        let cfg_sub = LocalLlmConfig {
            models_dir: dir.to_string_lossy().into_owned(),
            model_family: LocalModelFamily::TranslateGemma4SubE4B,
            ..Default::default()
        };
        let scanned = scan_gguf_files(&dir);
        assert_eq!(
            resolve_mmproj_for_model(&cfg_12, &m12, &scanned).as_deref(),
            Some(mm12.as_path())
        );
        assert_eq!(resolve_mmproj_for_model(&cfg_e4b, &me4b, &scanned), None);
        assert_eq!(resolve_mmproj_for_model(&cfg_sub, &msub, &scanned), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolve_llama_backend_dir_and_ollama_blob_guard() {
        let dir = std::env::temp_dir().join(format!("epub_tr_backend_dir_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("cuda_v12")).unwrap();
        fs::create_dir_all(dir.join("vulkan")).unwrap();
        let exe = dir.join("llama-server.exe");
        fs::write(&exe, b"bin").unwrap();

        let nv = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 4060 Laptop GPU".to_string(),
            vram_gb: 7.8,
            total_ram_gb: 31.2,
            avail_ram_gb: 20.0,
            has_dedicated_gpu: true,
        };
        let (nv_dir, nv_lbl) = resolve_llama_backend_dir(&exe, &nv);
        assert_eq!(nv_dir, dir.join("cuda_v12"));
        assert_eq!(nv_lbl, "CUDA");

        let amd = HardwareInfo {
            gpu_name: "AMD Radeon 780M".to_string(),
            vram_gb: 4.0,
            total_ram_gb: 31.2,
            avail_ram_gb: 20.0,
            has_dedicated_gpu: true,
        };
        let (amd_dir, amd_lbl) = resolve_llama_backend_dir(&exe, &amd);
        assert_eq!(amd_dir, dir.join("vulkan"));
        assert_eq!(amd_lbl, "Vulkan");

        let blob = dir.join("blobs").join("sha256-123456");
        assert!(is_ollama_blob_path(&blob, &[]));
        assert!(!is_ollama_blob_path(&dir.join("model.gguf"), &[]));

        let _ = fs::remove_dir_all(&dir);
    }
}
