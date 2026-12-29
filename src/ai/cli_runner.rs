use crate::ai::engine::PromptMessage;
use crate::ai::gemini::GeminiCallError;
use crate::ai::openai_compat::ThoughtTagFilter;
use crate::ai::win_process::{assign_child_to_kill_on_close_job, create_sync_pipe};
use crate::models::{CliModelPreset, CliTool};
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn detect_cli_binary(tool: CliTool, custom_path: &str) -> Option<PathBuf> {
    let trimmed = custom_path.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
    }

    let bin = tool.bin_name();
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for ext in ["exe", "cmd", "bat", ""] {
                let candidate = if ext.is_empty() {
                    dir.join(bin)
                } else {
                    dir.join(format!("{bin}.{ext}"))
                };
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let app_data = std::env::var("APPDATA").unwrap_or_default();
        let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
        let candidates: Vec<PathBuf> = match tool {
            CliTool::Agy => vec![
                PathBuf::from(&local_app).join("agy").join("bin").join("agy.exe"),
            ],
            CliTool::ClaudeCode => vec![
                PathBuf::from(&user_profile).join(".local").join("bin").join("claude.exe"),
                PathBuf::from(&app_data).join("npm").join("claude.cmd"),
                PathBuf::from(&local_app).join("Programs").join("claude").join("claude.exe"),
            ],
            CliTool::Codex => vec![
                PathBuf::from(&app_data).join("npm").join("codex.cmd"),
                PathBuf::from(&user_profile).join(".local").join("bin").join("codex.exe"),
            ],
        };
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
    }

    None
}

fn normalize_effort(effort: &str) -> &'static str {
    match effort.trim().to_ascii_lowercase().as_str() {
        "medium" => "medium",
        "high" => "high",
        "xhigh" => "xhigh",
        "max" => "max",
        _ => "low",
    }
}

pub fn resolve_agy_model_slug(model: &str, effort: &str) -> String {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("orchestrator")
        || lower.ends_with("-low")
        || lower.ends_with("-medium")
        || lower.ends_with("-high")
        || lower.ends_with("-xhigh")
    {
        return trimmed.to_string();
    }
    let eff = match normalize_effort(effort) {
        "max" => "high",
        other => other,
    };
    format!("{trimmed}-{eff}")
}

pub fn build_cli_args(tool: CliTool, model: &str, effort: &str) -> Vec<String> {
    let mut args = Vec::new();
    let trimmed_model = model.trim();
    let eff = normalize_effort(effort);
    match tool {
        CliTool::ClaudeCode => {
            args.extend([
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
                "--include-partial-messages".to_string(),
                "--no-session-persistence".to_string(),
                "--tools".to_string(),
                String::new(),
                "--effort".to_string(),
                eff.to_string(),
            ]);
            if !trimmed_model.is_empty() {
                args.push("--model".to_string());
                args.push(trimmed_model.to_string());
            }
        }
        CliTool::Codex => {
            args.extend([
                "exec".to_string(),
                "--sandbox".to_string(),
                "read-only".to_string(),
                "--skip-git-repo-check".to_string(),
                "--json".to_string(),
                "-c".to_string(),
                format!("model_reasoning_effort=\"{eff}\""),
            ]);
            if !trimmed_model.is_empty() {
                args.push("--model".to_string());
                args.push(trimmed_model.to_string());
            }
            args.push("-".to_string());
        }
        CliTool::Agy => {
            args.extend([
                "--disable-slash-commands".to_string(),
                "--input-format".to_string(),
                "stream-json".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ]);
            let slug = resolve_agy_model_slug(trimmed_model, eff);
            if !slug.is_empty() {
                args.push("--model".to_string());
                args.push(slug);
            }
        }
    }
    args
}

pub fn format_cli_prompt(messages: &[PromptMessage]) -> String {
    let mut sys_parts = Vec::new();
    let mut user_parts = Vec::new();
    for m in messages {
        if m.role == "system" {
            sys_parts.push(m.content.as_str());
        } else {
            user_parts.push(m.content.as_str());
        }
    }
    if sys_parts.is_empty() {
        user_parts.join("\n\n")
    } else {
        format!(
            "[System]\n{}\n\n[User]\n{}",
            sys_parts.join("\n\n"),
            user_parts.join("\n\n")
        )
    }
}

pub fn format_agy_stream_input(prompt: &str) -> String {
    let payload = json!({
        "event": "user",
        "message": {
            "content": prompt
        }
    });
    format!("{payload}\n")
}

pub fn parse_agy_stream_line(line: &str) -> (Option<String>, Option<Result<String, String>>) {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return (None, None);
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return (None, None);
    };
    let event = val.get("event").and_then(|v| v.as_str()).unwrap_or("");
    match event {
        "step_update" => {
            let step_type = val
                .pointer("/step_update/step_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if step_type == "agent_response" {
                let delta = val
                    .pointer("/step_update/text_delta")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                return (delta, None);
            }
            (None, None)
        }
        "result" => {
            let status = val
                .pointer("/result/status")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if status.eq_ignore_ascii_case("SUCCESS") {
                let response = val
                    .pointer("/result/response")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                (None, Some(Ok(response)))
            } else {
                let err = val
                    .pointer("/result/error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("알 수 없는 오류")
                    .to_string();
                (None, Some(Err(err)))
            }
        }
        _ => (None, None),
    }
}

struct KillOnDrop(Option<Child>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
        }
    }
}

fn build_command(exe_path: &Path, args: &[String]) -> Command {
    let is_script = exe_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);

    let mut cmd = if is_script {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(exe_path);
        for a in args {
            c.arg(a);
        }
        c
    } else {
        let mut c = Command::new(exe_path);
        for a in args {
            c.arg(a);
        }
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(windows)]
fn open_pipe_pair(parent_reads: bool) -> io::Result<(std::fs::File, Stdio)> {
    create_sync_pipe(parent_reads)
}

#[cfg(not(windows))]
fn open_pipe_pair(_parent_reads: bool) -> io::Result<(std::fs::File, Stdio)> {
    let _ = create_sync_pipe;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sync pipe helper only used on Windows",
    ))
}

async fn run_command_capture(
    exe: &Path,
    args: &[String],
    timeout: Duration,
    timeout_msg: &str,
) -> Result<Output, String> {
    let mut cmd = build_command(exe, args);
    #[cfg(windows)]
    let (stdout_file, stdout_stdio) =
        open_pipe_pair(true).map_err(|e| format!("stdout 파이프 생성 실패: {e}"))?;
    #[cfg(windows)]
    let (stderr_file, stderr_stdio) =
        open_pipe_pair(true).map_err(|e| format!("stderr 파이프 생성 실패: {e}"))?;
    #[cfg(not(windows))]
    let (stdout_stdio, stderr_stdio) = (Stdio::piped(), Stdio::piped());

    cmd.stdin(Stdio::null())
        .stdout(stdout_stdio)
        .stderr(stderr_stdio);

    let child = cmd.spawn().map_err(|e| format!("실행 오류: {e}"))?;
    assign_child_to_kill_on_close_job(&child);
    let mut guard = KillOnDrop(Some(child));

    let (stdout_tx, stdout_rx) = tokio::sync::oneshot::channel();
    let (stderr_tx, stderr_rx) = tokio::sync::oneshot::channel();

    #[cfg(windows)]
    {
        std::thread::spawn(move || {
            let mut reader = stdout_file;
            let mut buf = Vec::new();
            let _ = reader.read_to_end(&mut buf);
            let _ = stdout_tx.send(buf);
        });
        std::thread::spawn(move || {
            let mut reader = stderr_file;
            let mut buf = Vec::new();
            let _ = reader.read_to_end(&mut buf);
            let _ = stderr_tx.send(buf);
        });
    }
    #[cfg(not(windows))]
    {
        if let Some(mut reader) = guard.0.as_mut().and_then(|c| c.stdout.take()) {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = reader.read_to_end(&mut buf);
                let _ = stdout_tx.send(buf);
            });
        } else {
            let _ = stdout_tx.send(Vec::new());
        }
        if let Some(mut reader) = guard.0.as_mut().and_then(|c| c.stderr.take()) {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = reader.read_to_end(&mut buf);
                let _ = stderr_tx.send(buf);
            });
        } else {
            let _ = stderr_tx.send(Vec::new());
        }
    }

    let deadline = tokio::time::Instant::now() + timeout;
    let status = loop {
        let wait_res = guard.0.as_mut().and_then(|c| c.try_wait().transpose());
        match wait_res {
            Some(Ok(st)) => break st,
            Some(Err(e)) => return Err(format!("실행 대기 오류: {e}")),
            None => {}
        }
        if tokio::time::Instant::now() >= deadline {
            if let Some(mut c) = guard.0.take() {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = c.kill();
                    let _ = c.wait();
                })
                .await;
            }
            return Err(timeout_msg.to_string());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    if let Some(mut c) = guard.0.take() {
        let _ = tokio::task::spawn_blocking(move || c.wait()).await;
    }
    let stdout = stdout_rx.await.unwrap_or_default();
    let stderr = stderr_rx.await.unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub async fn verify_cli_tool(
    tool: CliTool,
    custom_path: &str,
    model: &str,
) -> Result<String, String> {
    let Some(exe) = detect_cli_binary(tool, custom_path) else {
        return Err(format!("{} 실행 파일을 찾지 못했습니다.", tool.label()));
    };

    let version_args = vec!["--version".to_string()];
    let output = run_command_capture(
        &exe,
        &version_args,
        Duration::from_secs(15),
        "버전 확인 시간 초과 (15초)",
    )
    .await?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let ver_line = stdout
        .lines()
        .next()
        .or_else(|| stderr.lines().next())
        .unwrap_or("")
        .trim()
        .to_string();

    if !output.status.success() && ver_line.is_empty() {
        return Err(format!("실행 실패 ({})", output.status));
    }

    let suffix = if model.trim().is_empty() {
        String::new()
    } else {
        format!(" · {}", model.trim())
    };
    if ver_line.is_empty() {
        Ok(format!("감지됨{suffix}"))
    } else {
        let short: String = ver_line.chars().take(48).collect();
        Ok(format!("감지됨 · {short}{suffix}"))
    }
}

pub fn parse_claude_stream_line(line: &str) -> (Option<String>, Option<Result<String, String>>) {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return (None, None);
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return (None, None);
    };
    match val.get("type").and_then(|v| v.as_str()).unwrap_or("") {
        "stream_event" => {
            let delta_type = val
                .pointer("/event/delta/type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if delta_type == "text_delta" {
                let text = val
                    .pointer("/event/delta/text")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                return (text, None);
            }
            // Explicitly ignore thinking_delta and other non-text events
            (None, None)
        }
        "result" => {
            let is_err = val.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false)
                || val
                    .get("subtype")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.starts_with("error"));
            let res_text = val
                .get("result")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if is_err {
                let err_msg = if res_text.is_empty() {
                    val.get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Claude Code 오류")
                        .to_string()
                } else {
                    res_text
                };
                (None, Some(Err(err_msg)))
            } else {
                (None, Some(Ok(res_text)))
            }
        }
        _ => (None, None),
    }
}

pub fn parse_codex_stream_line(line: &str) -> (Option<String>, Option<Result<String, String>>) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    if !trimmed.starts_with('{') {
        return (Some(format!("{line}\n")), None);
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return (None, None);
    };
    match val.get("type").and_then(|v| v.as_str()).unwrap_or("") {
        "response.output_text.delta" | "item.agent_message.delta" => {
            let delta = val
                .get("delta")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            (delta, None)
        }
        "item.updated" => {
            let item_type = val.pointer("/item/type").and_then(|v| v.as_str()).unwrap_or("");
            if item_type == "agent_message" {
                let delta = val
                    .pointer("/item/delta")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                return (delta, None);
            }
            (None, None)
        }
        "item.completed" => {
            let item_type = val.pointer("/item/type").and_then(|v| v.as_str()).unwrap_or("");
            if item_type == "agent_message" {
                if let Some(text) = val.pointer("/item/text").and_then(|v| v.as_str()) {
                    return (Some(text.to_string()), None);
                }
                if let Some(arr) = val.pointer("/item/content").and_then(|v| v.as_array()) {
                    let mut combined = String::new();
                    for part in arr {
                        let ptype = part.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        if ptype == "output_text" || ptype == "text" {
                            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                                combined.push_str(t);
                            }
                        }
                    }
                    if !combined.is_empty() {
                        return (Some(combined), None);
                    }
                }
            }
            (None, None)
        }
        "turn.failed" | "error" => {
            let msg = val
                .pointer("/error/message")
                .or_else(|| val.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("Codex 오류")
                .to_string();
            (None, Some(Err(msg)))
        }
        "turn.completed" => (None, Some(Ok(String::new()))),
        _ => (None, None),
    }
}

pub fn parse_agy_models_output(stdout: &str) -> Vec<CliModelPreset> {
    let mut presets: Vec<CliModelPreset> = Vec::new();
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split('\t');
        let Some(slug) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let label_raw = parts.next().map(str::trim).unwrap_or(slug);
        let slug_low = slug.to_ascii_lowercase();
        if slug_low.contains("orchestrator") || slug_low.starts_with("claude-") {
            continue;
        }

        let (base_id, eff_opt) = if let Some(b) = slug.strip_suffix("-xhigh") {
            (b, Some("xhigh"))
        } else if let Some(b) = slug.strip_suffix("-high") {
            (b, Some("high"))
        } else if let Some(b) = slug.strip_suffix("-medium") {
            (b, Some("medium"))
        } else if let Some(b) = slug.strip_suffix("-low") {
            (b, Some("low"))
        } else {
            (slug, None)
        };

        let clean_label = strip_effort_suffix_from_label(label_raw);
        if let Some(existing) = presets.iter_mut().find(|p| p.id == base_id) {
            if let Some(eff) = eff_opt {
                if matches!(eff, "low" | "medium" | "high")
                    && !existing.supported_efforts.iter().any(|e| e == eff)
                {
                    existing.supported_efforts.push(eff.to_string());
                }
            }
        } else {
            let max_chunk_tokens = if base_id.to_ascii_lowercase().starts_with("claude-") {
                16384
            } else {
                24576
            };
            let mut supported_efforts = Vec::new();
            if let Some(eff) = eff_opt {
                if matches!(eff, "low" | "medium" | "high") {
                    supported_efforts.push(eff.to_string());
                }
            }
            if supported_efforts.is_empty() {
                supported_efforts.extend([
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                ]);
            }
            presets.push(CliModelPreset {
                id: base_id.to_string(),
                label: clean_label,
                default: false,
                default_effort: "low".to_string(),
                supported_efforts,
                max_chunk_tokens,
            });
        }
    }

    for p in &mut presets {
        p.supported_efforts.sort_by_key(|e| match e.as_str() {
            "low" => 0,
            "medium" => 1,
            "high" => 2,
            _ => 3,
        });
        if !p.supported_efforts.iter().any(|e| e == "low") {
            p.default_effort = p.supported_efforts[0].clone();
        }
    }
    if let Some(first) = presets.first_mut() {
        first.default = true;
    }
    presets
}

fn strip_effort_suffix_from_label(label: &str) -> String {
    let trimmed = label.trim();
    for suffix in [" (Low)", " (Medium)", " (High)", " (XHigh)", " (low)", " (medium)", " (high)", " (xhigh)", " Low", " Medium", " High", " XHigh"] {
        if let Some(base) = trimmed.strip_suffix(suffix) {
            return base.trim().to_string();
        }
    }
    trimmed.to_string()
}

pub async fn fetch_live_agy_models(custom_path: &str) -> Result<Vec<CliModelPreset>, String> {
    let Some(exe) = detect_cli_binary(CliTool::Agy, custom_path) else {
        return Err("AGY 실행 파일을 찾지 못했습니다.".to_string());
    };
    let output = run_command_capture(
        &exe,
        &["models".to_string()],
        Duration::from_secs(15),
        "AGY 모델 목록 조회 시간 초과 (15초)",
    )
    .await
    .map_err(|e| {
        if e.starts_with("AGY ") {
            e
        } else {
            format!("AGY 모델 목록 실행 실패: {e}")
        }
    })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("AGY models 실패 ({})", output.status)
        } else {
            err
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let models = parse_agy_models_output(&stdout);
    if models.is_empty() {
        return Err("파싱된 AGY 모델이 없습니다.".to_string());
    }
    Ok(models)
}

#[allow(clippy::too_many_arguments)]
pub async fn call_cli_stream<F>(
    tool: CliTool,
    custom_path: &str,
    model: &str,
    effort: &str,
    messages: &[PromptMessage],
    timeout_secs: u64,
    cancel: &Arc<AtomicBool>,
    mut on_delta: F,
) -> Result<String, GeminiCallError>
where
    F: FnMut(&str) -> bool,
{
    if cancel.load(Ordering::Relaxed) {
        return Err(GeminiCallError::Cancelled);
    }
    let Some(exe) = detect_cli_binary(tool, custom_path) else {
        return Err(GeminiCallError::Fatal(format!(
            "{} CLI가 설치되어 있지 않습니다.",
            tool.label()
        )));
    };

    let args = build_cli_args(tool, model, effort);
    let mut cmd = build_command(&exe, &args);
    #[cfg(windows)]
    let (stdin_file, stdin_stdio) = open_pipe_pair(false)
        .map_err(|e| GeminiCallError::Transient(format!("CLI stdin 파이프 생성 실패: {e}")))?;
    #[cfg(windows)]
    let (stdout_file, stdout_stdio) = open_pipe_pair(true)
        .map_err(|e| GeminiCallError::Transient(format!("CLI stdout 파이프 생성 실패: {e}")))?;
    #[cfg(windows)]
    let (stderr_file, stderr_stdio) = open_pipe_pair(true)
        .map_err(|e| GeminiCallError::Transient(format!("CLI stderr 파이프 생성 실패: {e}")))?;
    #[cfg(not(windows))]
    let (stdin_stdio, stdout_stdio, stderr_stdio) = (Stdio::piped(), Stdio::piped(), Stdio::piped());

    cmd.stdin(stdin_stdio)
        .stdout(stdout_stdio)
        .stderr(stderr_stdio);

    let child = cmd
        .spawn()
        .map_err(|e| GeminiCallError::Fatal(format!("{} 실행 실패: {e}", tool.label())))?;
    assign_child_to_kill_on_close_job(&child);
    let mut child_guard = KillOnDrop(Some(child));

    let prompt_text = format_cli_prompt(messages);
    let stdin_payload = if tool == CliTool::Agy {
        format_agy_stream_input(&prompt_text)
    } else {
        prompt_text
    };

    let (stdin_err_tx, mut stdin_err_rx) = tokio::sync::oneshot::channel::<String>();
    #[cfg(windows)]
    std::thread::spawn(move || {
        let mut writer = stdin_file;
        if let Err(e) = writer.write_all(stdin_payload.as_bytes()).and_then(|()| writer.flush()) {
            let _ = stdin_err_tx.send(e.to_string());
        }
        drop(writer);
    });
    #[cfg(not(windows))]
    if let Some(mut writer) = child_guard.0.as_mut().and_then(|c| c.stdin.take()) {
        std::thread::spawn(move || {
            if let Err(e) =
                writer.write_all(stdin_payload.as_bytes()).and_then(|()| writer.flush())
            {
                let _ = stdin_err_tx.send(e.to_string());
            }
            drop(writer);
        });
    }

    let (stderr_tx, stderr_rx) = tokio::sync::oneshot::channel::<String>();
    #[cfg(windows)]
    std::thread::spawn(move || {
        let mut reader = stderr_file;
        let mut buf = Vec::new();
        let _ = reader.read_to_end(&mut buf);
        let _ = stderr_tx.send(String::from_utf8_lossy(&buf).trim().to_string());
    });
    #[cfg(not(windows))]
    if let Some(mut reader) = child_guard.0.as_mut().and_then(|c| c.stderr.take()) {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = reader.read_to_end(&mut buf);
            let _ = stderr_tx.send(String::from_utf8_lossy(&buf).trim().to_string());
        });
    } else {
        let _ = stderr_tx.send(String::new());
    }

    let (line_tx, mut line_rx) = tokio::sync::mpsc::unbounded_channel::<io::Result<String>>();
    #[cfg(windows)]
    std::thread::spawn(move || {
        let reader = io::BufReader::new(stdout_file);
        for line in reader.lines() {
            let is_err = line.is_err();
            if line_tx.send(line).is_err() || is_err {
                break;
            }
        }
    });
    #[cfg(not(windows))]
    {
        let stdout = child_guard
            .0
            .as_mut()
            .and_then(|c| c.stdout.take())
            .ok_or_else(|| GeminiCallError::Transient("CLI stdout 파이프 없음".to_string()))?;
        std::thread::spawn(move || {
            let reader = io::BufReader::new(stdout);
            for line in reader.lines() {
                let is_err = line.is_err();
                if line_tx.send(line).is_err() || is_err {
                    break;
                }
            }
        });
    }

    let mut raw_text = String::new();
    let mut stream_error: Option<String> = None;
    let mut abort_early = false;
    let mut saw_codex_delta = false;
    let mut filter = ThoughtTagFilter::default();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs.max(30));

    loop {
        if cancel.load(Ordering::Relaxed) {
            if let Some(mut c) = child_guard.0.take() {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = c.kill();
                    let _ = c.wait();
                })
                .await;
            }
            return Err(GeminiCallError::Cancelled);
        }
        if abort_early {
            if let Some(mut c) = child_guard.0.take() {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = c.kill();
                    let _ = c.wait();
                })
                .await;
            }
            break;
        }
        let next_line = tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                if let Some(mut c) = child_guard.0.take() {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = c.kill();
                        let _ = c.wait();
                    })
                    .await;
                }
                return Err(GeminiCallError::Transient(format!(
                    "{} 응답 시간 초과 ({}초)",
                    tool.label(),
                    timeout_secs
                )));
            }
            res = line_rx.recv() => res,
        };
        let Some(line_res) = next_line else {
            break;
        };
        let line = line_res
            .map_err(|e| GeminiCallError::Transient(format!("CLI stdout 읽기 실패: {e}")))?;
        let (delta_opt, result_opt) = match tool {
            CliTool::ClaudeCode => parse_claude_stream_line(&line),
            CliTool::Codex => {
                let trimmed = line.trim();
                let is_delta_event = trimmed.contains("\"response.output_text.delta\"")
                    || trimmed.contains("\"item.agent_message.delta\"")
                    || trimmed.contains("\"item.updated\"");
                let is_completed_item = trimmed.contains("\"item.completed\"");
                if is_delta_event {
                    saw_codex_delta = true;
                }
                if saw_codex_delta && is_completed_item {
                    (None, None)
                } else {
                    parse_codex_stream_line(&line)
                }
            }
            CliTool::Agy => parse_agy_stream_line(&line),
        };
        if let Some(delta) = delta_opt {
            if !delta.is_empty() {
                let cleaned = filter.push(&delta);
                if !cleaned.is_empty() {
                    raw_text.push_str(&cleaned);
                    if !on_delta(&cleaned) {
                        abort_early = true;
                    }
                }
            }
        }
        if let Some(res) = result_opt {
            match res {
                Ok(full) => {
                    if raw_text.is_empty() && !full.is_empty() {
                        let mut cleaned = filter.push(&full);
                        cleaned.push_str(&filter.flush());
                        raw_text.push_str(&cleaned);
                        let _ = on_delta(&cleaned);
                    }
                }
                Err(e) => {
                    stream_error = Some(e);
                }
            }
            break;
        }
    }

    if !abort_early {
        let tail = filter.flush();
        if !tail.is_empty() {
            raw_text.push_str(&tail);
            let _ = on_delta(&tail);
        }
    }

    let status = if let Some(mut c) = child_guard.0.take() {
        tokio::task::spawn_blocking(move || c.wait())
            .await
            .ok()
            .and_then(|r| r.ok())
    } else {
        None
    };
    let stderr_text = stderr_rx.await.unwrap_or_default();

    if let Some(err) = stream_error {
        return Err(GeminiCallError::Transient(format!("{} 오류: {err}", tool.label())));
    }
    if !abort_early && raw_text.trim().is_empty() {
        let stdin_err = stdin_err_rx.try_recv().ok();
        let code_txt = status.map(|s| s.to_string()).unwrap_or_else(|| "unknown".to_string());
        let detail = if !stderr_text.is_empty() {
            stderr_text.chars().take(240).collect()
        } else if let Some(se) = stdin_err {
            format!("stdin 쓰기 실패: {se}")
        } else {
            format!("빈 응답 ({code_txt})")
        };
        return Err(GeminiCallError::Transient(format!(
            "{} 실패: {detail}",
            tool.label()
        )));
    }
    Ok(raw_text)
}

#[allow(clippy::too_many_arguments)]
pub async fn generate_cli_text(
    tool: CliTool,
    custom_path: &str,
    model: &str,
    effort: &str,
    system_instruction: &str,
    prompt: &str,
    timeout_secs: u64,
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    let msgs = vec![
        PromptMessage {
            role: "system".to_string(),
            content: system_instruction.to_string(),
        },
        PromptMessage {
            role: "user".to_string(),
            content: prompt.to_string(),
        },
    ];
    match call_cli_stream(
        tool,
        custom_path,
        model,
        effort,
        &msgs,
        timeout_secs,
        cancel,
        |_| true,
    )
    .await
    {
        Ok(text) if !text.trim().is_empty() => Ok(text),
        Ok(_) => Err("빈 응답을 받았습니다.".to_string()),
        Err(GeminiCallError::DailyQuota(m))
        | Err(GeminiCallError::RateLimited(m))
        | Err(GeminiCallError::Transient(m))
        | Err(GeminiCallError::Fatal(m)) => Err(m),
        Err(GeminiCallError::TtftTimeout) => Err("응답 시간 초과".to_string()),
        Err(GeminiCallError::Cancelled) => Err("취소됨".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_cli_args_all_tools() {
        assert_eq!(
            build_cli_args(CliTool::ClaudeCode, "", "low"),
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--no-session-persistence",
                "--tools",
                "",
                "--effort",
                "low"
            ]
        );
        assert_eq!(
            build_cli_args(CliTool::ClaudeCode, "claude-haiku-5-5", "medium"),
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--no-session-persistence",
                "--tools",
                "",
                "--effort",
                "medium",
                "--model",
                "claude-haiku-5-5"
            ]
        );
        assert_eq!(
            build_cli_args(CliTool::Codex, "gpt-6-luna", "low"),
            vec![
                "exec",
                "--sandbox",
                "read-only",
                "--skip-git-repo-check",
                "--json",
                "-c",
                "model_reasoning_effort=\"low\"",
                "--model",
                "gpt-6-luna",
                "-"
            ]
        );
        assert_eq!(
            build_cli_args(CliTool::Agy, "gemini-helium", "low"),
            vec![
                "--disable-slash-commands",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--model",
                "gemini-helium-low"
            ]
        );
        assert_eq!(
            resolve_agy_model_slug("gemini-4-neon-high", "low"),
            "gemini-4-neon-high"
        );
    }

    #[test]
    fn test_parse_claude_and_codex_stream_lines() {
        let thk = r#"{"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"hidden"}}}"#;
        assert_eq!(parse_claude_stream_line(thk), (None, None));

        let txt = r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"번역문"}}}"#;
        assert_eq!(parse_claude_stream_line(txt), (Some("번역문".to_string()), None));

        let cres = r#"{"type":"result","is_error":false,"result":"완료"}"#;
        assert_eq!(parse_claude_stream_line(cres), (None, Some(Ok("완료".to_string()))));

        let codex_delta = r#"{"type":"response.output_text.delta","delta":"조각"}"#;
        assert_eq!(parse_codex_stream_line(codex_delta), (Some("조각".to_string()), None));

        let codex_item = r#"{"type":"item.completed","item":{"type":"agent_message","text":"본문"}}"#;
        assert_eq!(parse_codex_stream_line(codex_item), (Some("본문".to_string()), None));

        let codex_arr = r#"{"type":"item.completed","item":{"type":"agent_message","content":[{"type":"output_text","text":"배열본문"}]}}"#;
        assert_eq!(parse_codex_stream_line(codex_arr), (Some("배열본문".to_string()), None));

        let codex_reason = r#"{"type":"item.completed","item":{"type":"reasoning","text":"생각"}}"#;
        assert_eq!(parse_codex_stream_line(codex_reason), (None, None));

        let codex_plain = "일반 텍스트";
        assert_eq!(
            parse_codex_stream_line(codex_plain),
            (Some("일반 텍스트\n".to_string()), None)
        );
    }

    #[test]
    fn test_parse_agy_stream_line() {
        let delta_line = r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"안녕"}}"#;
        let (d, r) = parse_agy_stream_line(delta_line);
        assert_eq!(d.as_deref(), Some("안녕"));
        assert!(r.is_none());

        let ok_line = r#"{"event":"result","result":{"status":"SUCCESS","response":"완료"}}"#;
        let (d2, r2) = parse_agy_stream_line(ok_line);
        assert!(d2.is_none());
        assert_eq!(r2, Some(Ok("완료".to_string())));

        let err_line = r#"{"event":"result","result":{"status":"ERROR","error":"auth required"}}"#;
        let (_, r3) = parse_agy_stream_line(err_line);
        assert_eq!(r3, Some(Err("auth required".to_string())));
    }

    #[test]
    fn test_parse_agy_models_output() {
        let sample = "\
gemini-helium-low\tGemini Helium (Low)
gemini-helium-medium\tGemini Helium (Medium)
gemini-helium-high\tGemini Helium (High)
gemini-helium-xhigh\tGemini Helium (XHigh)
gemini-pro-orchestrator-neon\tOrchestrator Neon
claude-sonnet-5-5-low\tClaude Sonnet 5.5 (Low)
claude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)
";
        let models = parse_agy_models_output(sample);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gemini-helium");
        assert_eq!(models[0].label, "Gemini Helium");
        assert_eq!(models[0].supported_efforts, vec!["low", "medium", "high"]);
        assert_eq!(models[0].max_chunk_tokens, 24576);
        assert!(models[0].default);
    }
}
