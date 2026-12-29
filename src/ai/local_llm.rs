use crate::ai::hardware::{lookup_artifact, HardwareInfo, LocalModelArtifact};
use crate::config::resolve_portable_root;
use crate::models::{
    LocalLlmConfig, LocalModelFamily, LocalServerStatus, LogLevel, ScannedGgufModel, WorkerEvent,
};
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::UnboundedSender;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn local_bin_dir() -> PathBuf {
    resolve_portable_root().join("local_llm").join("bin")
}

pub fn llama_server_exe_path() -> PathBuf {
    local_bin_dir().join("llama-server.exe")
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
    if !dir.is_dir() {
        return results;
    }
    collect_gguf_in_dir(dir, 0, &mut results);
    results.sort_by(|a, b| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()));
    results
}

fn collect_gguf_in_dir(dir: &Path, depth: usize, out: &mut Vec<ScannedGgufModel>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if depth == 0 {
                collect_gguf_in_dir(&path, depth + 1, out);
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
        out.push(ScannedGgufModel {
            path,
            file_name,
            size_bytes: meta.len(),
        });
    }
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
    scanned
        .iter()
        .find(|m| m.file_name.to_ascii_lowercase() == target_lower)
        .map(|m| m.path.clone())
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
            let size_gb = fs::metadata(&p)
                .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                .unwrap_or(6.0);
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("custom.gguf")
                .to_string();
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

    if !llama_server_exe_path().is_file() {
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
    if final_path.is_file() {
        let _ = tx.send(WorkerEvent::LocalDownloadFinished {
            ok: true,
            cancelled: false,
            message: format!("{} 준비 완료", artifact.full_label()),
        });
        repaint.request_repaint();
        return;
    }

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
            } else {
                emit_log(
                    LogLevel::Success,
                    format!("[로컬] 다운로드 완료: {}", final_path.display()),
                );
                let _ = tx.send(WorkerEvent::LocalDownloadFinished {
                    ok: true,
                    cancelled: false,
                    message: format!("{} 다운로드 완료", artifact.full_label()),
                });
            }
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
        }
    }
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

struct RunningLocalServer {
    child: tokio::process::Child,
    model_path: PathBuf,
    model_label: String,
    port: u16,
}

#[derive(Clone, Default)]
pub struct LocalServerManager {
    inner: Arc<tokio::sync::Mutex<Option<RunningLocalServer>>>,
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
        if let Ok(mut guard) = self.status.write() {
            *guard = new_status.clone();
        }
        let _ = tx.send(WorkerEvent::LocalServerStateChanged(new_status));
        repaint.request_repaint();
    }

    pub async fn loaded_port_for(&self, model_path: &Path) -> Option<u16> {
        let mut guard = self.inner.lock().await;
        if let Some(srv) = guard.as_mut() {
            if let Ok(None) = srv.child.try_wait() {
                if srv.model_path == model_path {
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
        let exe = llama_server_exe_path();
        if !exe.is_file() {
            let msg = "llama-server.exe가 설치되어 있지 않습니다. 먼저 모델을 다운로드하세요."
                .to_string();
            self.set_status(LocalServerStatus::Error(msg.clone()), &tx, &repaint);
            return Err(msg);
        }
        if !model_path.is_file() {
            let msg = format!("모델 파일이 없습니다: {}", model_path.display());
            self.set_status(LocalServerStatus::Error(msg.clone()), &tx, &repaint);
            return Err(msg);
        }

        self.unload_model(&tx, &repaint).await;
        self.set_status(
            LocalServerStatus::Starting {
                model_label: model_label.clone(),
            },
            &tx,
            &repaint,
        );

        let port = pick_free_port(cfg.port);
        let res = self
            .spawn_and_wait(
                &exe,
                port,
                cfg.context_size,
                cfg.gpu_layers,
                hw,
                &model_path,
                &model_label,
                is_moe,
                model_size_gb,
                false,
                &cancel,
                &tx,
                &repaint,
            )
            .await;

        match res {
            Ok((p, mode)) => Ok((p, mode)),
            Err(first_err)
                if is_moe
                    && first_err.contains("unknown argument")
                    && !cancel.load(Ordering::Relaxed) =>
            {
                let _ = tx.send(WorkerEvent::Log {
                    level: LogLevel::Warning,
                    text: "[로컬] --cpu-moe 미지원 버전 감지, -ot 폴백으로 재시도합니다."
                        .to_string(),
                });
                repaint.request_repaint();
                self.spawn_and_wait(
                    &exe,
                    port,
                    cfg.context_size,
                    cfg.gpu_layers,
                    hw,
                    &model_path,
                    &model_label,
                    is_moe,
                    model_size_gb,
                    true,
                    &cancel,
                    &tx,
                    &repaint,
                )
                .await
            }
            Err(e) => Err(e),
        }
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
        model_label: &str,
        is_moe: bool,
        model_size_gb: f64,
        use_ot_fallback: bool,
        cancel: &Arc<AtomicBool>,
        tx: &UnboundedSender<WorkerEvent>,
        repaint: &egui::Context,
    ) -> Result<(u16, String), String> {
        let (offload_args, gpu_mode) =
            compute_offload_args(gpu_layers, hw, is_moe, model_size_gb, use_ot_fallback);

        let mut cmd = tokio::process::Command::new(exe);
        cmd.arg("--model")
            .arg(model_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--ctx-size")
            .arg(context_size.to_string())
            .arg("--jinja");
        for arg in &offload_args {
            cmd.arg(arg);
        }
        cmd.stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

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

        let stderr_tail: Arc<RwLock<VecDeque<String>>> = Arc::new(RwLock::new(VecDeque::new()));
        if let Some(stderr) = child.stderr.take() {
            let tail_ref = stderr_tail.clone();
            let tx_log = tx.clone();
            let rep_log = repaint.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(mut buf) = tail_ref.write() {
                        buf.push_back(trimmed.to_string());
                        while buf.len() > 20 {
                            buf.pop_front();
                        }
                    }
                    if trimmed.contains("error")
                        || trimmed.contains("ERROR")
                        || trimmed.contains("loaded")
                        || trimmed.contains("listening")
                    {
                        let _ = tx_log.send(WorkerEvent::Log {
                            level: LogLevel::Debug,
                            text: format!("[llama] {trimmed}"),
                        });
                        rep_log.request_repaint();
                    }
                }
            });
        }

        let health_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| format!("HTTP 클라이언트 오류: {e}"))?;
        let health_url = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + Duration::from_secs(180);

        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill().await;
                let _ = child.wait().await;
                self.set_status(LocalServerStatus::Stopped, tx, repaint);
                return Err("모델 로드가 중단되었습니다.".to_string());
            }
            if let Ok(Some(status)) = child.try_wait() {
                let tail = stderr_tail
                    .read()
                    .map(|q| q.iter().cloned().collect::<Vec<_>>().join(" | "))
                    .unwrap_or_default();
                let msg = format!("llama-server 종료됨 ({status}): {tail}");
                self.set_status(LocalServerStatus::Error(msg.clone()), tx, repaint);
                return Err(msg);
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let msg = "llama-server 준비 대기 시간 초과 (180초)".to_string();
                self.set_status(LocalServerStatus::Error(msg.clone()), tx, repaint);
                return Err(msg);
            }

            if let Ok(resp) = health_client.get(&health_url).send().await {
                if resp.status().is_success() {
                    let loaded_status = LocalServerStatus::Loaded {
                        model_path: model_path.to_path_buf(),
                        model_label: model_label.to_string(),
                        port,
                        gpu_mode: gpu_mode.clone(),
                    };
                    let mut guard = self.inner.lock().await;
                    *guard = Some(RunningLocalServer {
                        child,
                        model_path: model_path.to_path_buf(),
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
            let mut guard = self.inner.lock().await;
            guard.take()
        };
        if let Some(mut srv) = existing {
            let _ = srv.child.kill().await;
            let _ = srv.child.wait().await;
            let _ = tx.send(WorkerEvent::Log {
                level: LogLevel::Info,
                text: format!("[로컬] 언로드 완료: {}", srv.model_label),
            });
            repaint.request_repaint();
        }
        self.set_status(LocalServerStatus::Stopped, tx, repaint);
    }

    pub fn shutdown_blocking(&self, rt: &tokio::runtime::Runtime) {
        let inner = self.inner.clone();
        let status = self.status.clone();
        rt.block_on(async move {
            if let Some(mut srv) = inner.lock().await.take() {
                let _ = srv.child.kill().await;
                let _ = srv.child.wait().await;
            }
            if let Ok(mut s) = status.write() {
                *s = LocalServerStatus::Stopped;
            }
        });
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
}
