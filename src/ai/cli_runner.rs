use crate::ai::engine::PromptMessage;
use crate::ai::gemini::GeminiCallError;
use crate::ai::openai_compat::ThoughtTagFilter;
use crate::ai::win_process::{
    assign_child_to_kill_on_close_job, create_sync_pipe, kill_child_process_tree, wait_for_cancel,
    ScopedChildJob,
};
use crate::models::{CliModelPreset, CliQuotaBucket, CliTool, CliToolStatusInfo};
use chrono::{DateTime, Local};
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct CliStreamOutput {
    pub text: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

fn strip_ansi_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(windows)]
fn ensure_node_in_path(cmd: &mut Command) {
    let node_dir = Path::new(r"C:\Program Files\nodejs");
    if !node_dir.is_dir() {
        return;
    }
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let has_node = std::env::split_paths(&existing)
        .any(|p| p.to_string_lossy().eq_ignore_ascii_case(r"C:\Program Files\nodejs"));
    if has_node {
        return;
    }
    let mut paths: Vec<PathBuf> = std::env::split_paths(&existing).collect();
    paths.push(node_dir.to_path_buf());
    if let Ok(joined) = std::env::join_paths(paths) {
        cmd.env("PATH", joined);
    }
}

#[cfg(not(windows))]
fn ensure_node_in_path(_cmd: &mut Command) {}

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
                PathBuf::from(&local_app).join("Programs").join("codex").join("codex.exe"),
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

struct KillOnDrop {
    child: Option<Child>,
    job: Option<ScopedChildJob>,
}

impl KillOnDrop {
    fn new(child: Child) -> Self {
        let job = ScopedChildJob::new_for_child(&child);
        if job.is_none() {
            assign_child_to_kill_on_close_job(&child);
        }
        Self {
            child: Some(child),
            job,
        }
    }

    fn kill_now(&mut self) {
        if let Some(mut c) = self.child.take() {
            kill_child_process_tree(&mut c, &mut self.job);
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        }
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.kill_now();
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
    ensure_node_in_path(&mut cmd);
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
    let mut guard = KillOnDrop::new(child);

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
        if let Some(mut reader) = guard.child.as_mut().and_then(|c| c.stdout.take()) {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = reader.read_to_end(&mut buf);
                let _ = stdout_tx.send(buf);
            });
        } else {
            let _ = stdout_tx.send(Vec::new());
        }
        if let Some(mut reader) = guard.child.as_mut().and_then(|c| c.stderr.take()) {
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
        let wait_res = guard.child.as_mut().and_then(|c| c.try_wait().transpose());
        match wait_res {
            Some(Ok(st)) => break st,
            Some(Err(e)) => return Err(format!("실행 대기 오류: {e}")),
            None => {}
        }
        if tokio::time::Instant::now() >= deadline {
            guard.kill_now();
            return Err(timeout_msg.to_string());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    if let Some(mut c) = guard.child.take() {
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

pub fn cli_usage_web_url(tool: CliTool) -> Option<&'static str> {
    match tool {
        CliTool::ClaudeCode => Some("https://claude.ai/settings/usage"),
        CliTool::Codex => Some("https://chatgpt.com/codex/settings/usage"),
        CliTool::Agy => None,
    }
}

pub fn parse_claude_auth_status_json(stdout: &str) -> (Option<bool>, String) {
    let cleaned = strip_ansi_escapes(stdout);
    let trimmed = cleaned.trim();
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return (None, String::new());
    };
    let Some(logged_in) = val.get("loggedIn").and_then(|v| v.as_bool()) else {
        return (None, String::new());
    };
    if !logged_in {
        return (Some(false), String::new());
    }
    let email = val
        .get("email")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sub = val
        .get("subscriptionType")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let org = val
        .get("orgName")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let method = val
        .get("authMethod")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "none");

    let label = match (email, sub.or(org)) {
        (Some(em), Some(plan)) => format!("{em} ({plan})"),
        (Some(em), None) => em.to_string(),
        (None, Some(plan)) => plan.to_string(),
        (None, None) => method.unwrap_or("로그인됨").to_string(),
    };
    (Some(true), label)
}

pub fn parse_codex_login_status(stdout: &str, stderr: &str, success: bool) -> (Option<bool>, String) {
    let stdout_clean = strip_ansi_escapes(stdout);
    let stderr_clean = strip_ansi_escapes(stderr);
    let combined = format!("{}\n{}", stdout_clean.trim(), stderr_clean.trim());
    let first_line = combined
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let low = combined.to_ascii_lowercase();
    if low.contains("not logged in") || !success {
        return (Some(false), String::new());
    }
    let cleaned = first_line
        .strip_prefix("Logged in using ")
        .or_else(|| first_line.strip_prefix("Signed in as "))
        .unwrap_or(first_line)
        .trim_end_matches('.')
        .trim();
    if cleaned.is_empty() {
        (Some(true), "로그인됨".to_string())
    } else {
        (Some(true), cleaned.to_string())
    }
}

pub fn parse_agy_login_status(stdout: &str, stderr: &str, success: bool) -> (Option<bool>, String) {
    if !success {
        return (Some(false), String::new());
    }
    let stdout_clean = strip_ansi_escapes(stdout);
    let stderr_clean = strip_ansi_escapes(stderr);
    let combined = format!("{}\n{}", stdout_clean.trim(), stderr_clean.trim());
    let first_line = combined
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let stripped = first_line
        .strip_prefix("Signed in as ")
        .unwrap_or(first_line)
        .trim_end_matches('.')
        .trim();
    let cleaned = stripped
        .strip_suffix("(Google OAuth)")
        .or_else(|| stripped.strip_suffix("(OAuth)"))
        .unwrap_or(stripped)
        .trim();
    if cleaned.is_empty() {
        (Some(true), "로그인됨".to_string())
    } else {
        (Some(true), cleaned.to_string())
    }
}

fn format_reset_time_local(rfc3339: Option<&str>) -> String {
    let Some(raw) = rfc3339.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(raw) else {
        return String::new();
    };
    let local = dt.with_timezone(&Local);
    let diff_hours = local.signed_duration_since(Local::now()).num_hours();
    if diff_hours < 24 {
        format!("{} 초기화", local.format("%H:%M"))
    } else {
        format!("{} 초기화", local.format("%m/%d %H:%M"))
    }
}

pub fn parse_agy_usage_json(stdout: &str) -> Result<Vec<CliQuotaBucket>, String> {
    let val: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("AGY 할당량 JSON 파싱 실패: {e}"))?;
    let Some(groups) = val
        .pointer("/command/data/groups")
        .and_then(|v| v.as_array())
    else {
        return Err("AGY 할당량 데이터 없음".to_string());
    };

    let gemini_groups: Vec<&Value> = groups
        .iter()
        .filter(|g| {
            g.get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains("gemini"))
        })
        .collect();
    let target_groups: Vec<&Value> = if gemini_groups.is_empty() {
        groups.iter().collect()
    } else {
        gemini_groups
    };

    let mut ranked: Vec<(u8, CliQuotaBucket)> = Vec::new();
    for grp in target_groups {
        let Some(buckets) = grp.get("buckets").and_then(|v| v.as_array()) else {
            continue;
        };
        for b in buckets {
            let window = b
                .get("window")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let (rank, label) = match window.as_str() {
                "5h" => (0u8, "5시간 잔여".to_string()),
                "weekly" => (1u8, "주간 잔여".to_string()),
                _ => {
                    let name = b
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("잔여")
                        .to_string();
                    (2u8, name)
                }
            };
            let frac = b
                .get("remaining_fraction")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let remaining_pct = ((frac * 100.0) as f32).clamp(0.0, 100.0);
            let reset_text =
                format_reset_time_local(b.get("reset_time").and_then(|v| v.as_str()));
            ranked.push((
                rank,
                CliQuotaBucket {
                    label,
                    remaining_pct,
                    reset_text,
                },
            ));
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    Ok(ranked.into_iter().map(|(_, b)| b).collect())
}

pub async fn inspect_cli_status(tool: CliTool, custom_path: &str) -> CliToolStatusInfo {
    let mut info = CliToolStatusInfo::default();
    let Some(exe) = detect_cli_binary(tool, custom_path) else {
        return info;
    };
    info.installed = true;
    info.binary_path = Some(exe.clone());

    let ver_args = ["--version".to_string()];
    let auth_args: Vec<String> = match tool {
        CliTool::ClaudeCode => vec!["auth".to_string(), "status".to_string(), "--json".to_string()],
        CliTool::Codex => vec!["login".to_string(), "status".to_string()],
        CliTool::Agy => vec!["login".to_string(), "--status".to_string()],
    };
    let (ver_res, auth_res) = tokio::join!(
        run_command_capture(&exe, &ver_args, Duration::from_secs(10), "버전 확인 시간 초과"),
        run_command_capture(&exe, &auth_args, Duration::from_secs(12), "계정 확인 시간 초과"),
    );

    if let Ok(ver_out) = ver_res {
        let stdout = strip_ansi_escapes(&String::from_utf8_lossy(&ver_out.stdout));
        let stderr = strip_ansi_escapes(&String::from_utf8_lossy(&ver_out.stderr));
        if let Some(line) = stdout
            .lines()
            .chain(stderr.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
        {
            info.version_text = line.chars().take(48).collect();
        }
    }

    match tool {
        CliTool::ClaudeCode => {
            info.quota_note = "CLI 단독 조회 미지원 · /usage 또는 웹에서 확인".to_string();
            match auth_res {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let (logged, label) = parse_claude_auth_status_json(&stdout);
                    info.logged_in = logged;
                    info.account_label = label;
                    if logged.is_none() {
                        let err = strip_ansi_escapes(&String::from_utf8_lossy(&out.stderr))
                            .trim()
                            .to_string();
                        if !err.is_empty() {
                            info.error = Some(err.chars().take(160).collect());
                        }
                    }
                }
                Err(e) => info.error = Some(e),
            }
        }
        CliTool::Codex => {
            info.quota_note = "CLI 단독 조회 미지원 · /status 또는 웹에서 확인".to_string();
            match auth_res {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let (logged, label) =
                        parse_codex_login_status(&stdout, &stderr, out.status.success());
                    info.logged_in = logged;
                    info.account_label = label;
                }
                Err(e) => info.error = Some(e),
            }
        }
        CliTool::Agy => {
            match auth_res {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let (logged, label) =
                        parse_agy_login_status(&stdout, &stderr, out.status.success());
                    info.logged_in = logged;
                    info.account_label = label;
                }
                Err(e) => info.error = Some(e),
            }

            if info.logged_in == Some(true) {
                match run_command_capture(
                    &exe,
                    &["usage".to_string(), "--json".to_string()],
                    Duration::from_secs(12),
                    "할당량 조회 시간 초과",
                )
                .await
                {
                    Ok(out) => {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        match parse_agy_usage_json(&stdout) {
                            Ok(buckets) => info.quota_buckets = buckets,
                            Err(e) => info.quota_note = e,
                        }
                    }
                    Err(e) => info.quota_note = e,
                }
            }
        }
    }

    info
}

fn find_npm_cmd() -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("npm.cmd");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(windows)]
    {
        let pf = PathBuf::from(r"C:\Program Files\nodejs\npm.cmd");
        if pf.is_file() {
            return Some(pf);
        }
    }
    None
}

pub async fn install_cli_tool(tool: CliTool) -> Result<String, String> {
    let (exe, args): (PathBuf, Vec<String>) = match tool {
        CliTool::ClaudeCode => (
            PathBuf::from("powershell.exe"),
            vec![
                "-NoProfile".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-Command".to_string(),
                "irm https://claude.ai/install.ps1 | iex".to_string(),
            ],
        ),
        CliTool::Codex => {
            if let Some(npm) = find_npm_cmd() {
                (
                    npm,
                    vec![
                        "install".to_string(),
                        "-g".to_string(),
                        "@openai/codex".to_string(),
                    ],
                )
            } else {
                (
                    PathBuf::from("powershell.exe"),
                    vec![
                        "-NoProfile".to_string(),
                        "-ExecutionPolicy".to_string(),
                        "Bypass".to_string(),
                        "-Command".to_string(),
                        "irm https://chatgpt.com/codex/install.ps1 | iex".to_string(),
                    ],
                )
            }
        }
        CliTool::Agy => (
            PathBuf::from("powershell.exe"),
            vec![
                "-NoProfile".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-Command".to_string(),
                "irm https://antigravity.google/cli/install.ps1 | iex".to_string(),
            ],
        ),
    };

    let output = run_command_capture(
        &exe,
        &args,
        Duration::from_secs(180),
        "설치 시간 초과 (180초)",
    )
    .await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let tail_src = if !stderr.is_empty() { stderr } else { stdout };
        let short: String = tail_src.chars().take(200).collect();
        return Err(if short.is_empty() {
            format!("{} 설치 실패 ({})", tool.label(), output.status)
        } else {
            format!("{} 설치 실패: {short}", tool.label())
        });
    }

    if let Some(found) = detect_cli_binary(tool, "") {
        Ok(format!("설치 완료 · {}", found.display()))
    } else {
        Ok(format!("{} 설치 명령 완료 (재실행 또는 경로 지정 필요)", tool.label()))
    }
}

pub async fn login_cli_tool(tool: CliTool, custom_path: &str) -> Result<String, String> {
    let Some(exe) = detect_cli_binary(tool, custom_path) else {
        return Err(format!("{} 실행 파일을 찾지 못했습니다.", tool.label()));
    };
    let login_args: &[&str] = match tool {
        CliTool::ClaudeCode => &["auth", "login"],
        CliTool::Codex => &["login"],
        CliTool::Agy => &["login"],
    };

    let tool_label = tool.label().to_string();
    let args_owned: Vec<String> = login_args.iter().map(|s| s.to_string()).collect();

    tokio::task::spawn_blocking(move || {
        // Launch in a visible console window so browser login / fallback URL prompts remain accessible.
        let is_script = exe
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
            .unwrap_or(false);

        let mut cmd = if is_script {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let mut c = Command::new("cmd.exe");
                c.raw_arg(format!("/C \"\"{}\" {}\"", exe.display(), args_owned.join(" ")));
                c.creation_flags(CREATE_NEW_CONSOLE);
                c
            }
            #[cfg(not(windows))]
            {
                let mut c = Command::new(&exe);
                c.args(&args_owned);
                c
            }
        } else {
            let mut c = Command::new(&exe);
            c.args(&args_owned);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(CREATE_NEW_CONSOLE);
            }
            c
        };
        ensure_node_in_path(&mut cmd);

        let child = cmd
            .spawn()
            .map_err(|e| format!("{tool_label} 로그인 실행 실패: {e}"))?;
        let mut guard = KillOnDrop::new(child);

        let deadline = std::time::Instant::now() + Duration::from_secs(300);
        loop {
            match guard.child.as_mut().and_then(|c| c.try_wait().transpose()) {
                Some(Ok(st)) => {
                    let _ = guard.child.take();
                    return if st.success() {
                        Ok(format!("{tool_label} 로그인 완료"))
                    } else {
                        Err(format!("{tool_label} 로그인 취소 또는 실패 ({st})"))
                    };
                }
                Some(Err(e)) => return Err(format!("{tool_label} 로그인 대기 오류: {e}")),
                None => {}
            }
            if std::time::Instant::now() >= deadline {
                guard.kill_now();
                return Err(format!("{tool_label} 로그인 시간 초과 (5분)"));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })
    .await
    .map_err(|e| format!("로그인 작업 오류: {e}"))?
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
) -> Result<CliStreamOutput, GeminiCallError>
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
    let mut child_guard = KillOnDrop::new(child);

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
    if let Some(mut writer) = child_guard.child.as_mut().and_then(|c| c.stdin.take()) {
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
    if let Some(mut reader) = child_guard.child.as_mut().and_then(|c| c.stderr.take()) {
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
            .child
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
    let mut input_tokens = 0u64;
    let mut output_tokens = 0u64;
    let mut stream_error: Option<String> = None;
    let mut abort_early = false;
    let mut saw_codex_delta = false;
    let mut filter = ThoughtTagFilter::default();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs.max(30));

    loop {
        if cancel.load(Ordering::Relaxed) {
            child_guard.kill_now();
            return Err(GeminiCallError::Cancelled);
        }
        if abort_early {
            child_guard.kill_now();
            break;
        }
        let next_line = tokio::select! {
            _ = wait_for_cancel(cancel) => {
                child_guard.kill_now();
                return Err(GeminiCallError::Cancelled);
            }
            _ = tokio::time::sleep_until(deadline) => {
                child_guard.kill_now();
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
        let (in_tok, out_tok) = extract_stream_usage(tool, &line);
        if in_tok > 0 {
            input_tokens = in_tok;
        }
        if out_tok > 0 {
            output_tokens = out_tok;
        }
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

    if cancel.load(Ordering::Relaxed) {
        child_guard.kill_now();
        return Err(GeminiCallError::Cancelled);
    }

    if !abort_early {
        let tail = filter.flush();
        if !tail.is_empty() {
            raw_text.push_str(&tail);
            let _ = on_delta(&tail);
        }
    }

    let status = if let Some(mut c) = child_guard.child.take() {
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
    Ok(CliStreamOutput {
        text: raw_text,
        input_tokens,
        output_tokens,
    })
}

fn extract_stream_usage(tool: CliTool, line: &str) -> (u64, u64) {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return (0, 0);
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return (0, 0);
    };
    match tool {
        CliTool::ClaudeCode => {
            if val.get("type").and_then(|v| v.as_str()) == Some("result") {
                let inp = val.pointer("/usage/input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let out = val.pointer("/usage/output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                return (inp, out);
            }
        }
        CliTool::Codex => {
            if val.get("type").and_then(|v| v.as_str()) == Some("turn.completed") {
                let inp = val.pointer("/usage/input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                let out = val.pointer("/usage/output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                return (inp, out);
            }
        }
        CliTool::Agy => {
            if val.get("event").and_then(|v| v.as_str()) == Some("result") {
                let inp = val
                    .pointer("/usage/input_tokens")
                    .or_else(|| val.pointer("/result/usage/input_tokens"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let out = val
                    .pointer("/usage/output_tokens")
                    .or_else(|| val.pointer("/result/usage/output_tokens"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                return (inp, out);
            }
        }
    }
    (0, 0)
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
        Ok(out) if !out.text.trim().is_empty() => Ok(out.text),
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

    #[test]
    fn test_parse_cli_auth_status_parsers() {
        let claude_out = r#"{"loggedIn":false,"authMethod":"none"}"#;
        assert_eq!(parse_claude_auth_status_json(claude_out), (Some(false), String::new()));

        let claude_in = r#"{"loggedIn":true,"email":"a@b.com","subscriptionType":"max"}"#;
        assert_eq!(
            parse_claude_auth_status_json(claude_in),
            (Some(true), "a@b.com (max)".to_string())
        );

        assert_eq!(
            parse_codex_login_status("Logged in using ChatGPT", "", true),
            (Some(true), "ChatGPT".to_string())
        );
        assert_eq!(
            parse_codex_login_status("Not logged in", "", false),
            (Some(false), String::new())
        );

        assert_eq!(
            parse_agy_login_status("Signed in as gpopcn@gmail.com (Google OAuth).", "", true),
            (Some(true), "gpopcn@gmail.com".to_string())
        );
        assert_eq!(
            parse_agy_login_status(
                "\x1b[32mSigned in as user@example.com (Google OAuth).\x1b[0m\n",
                "",
                true
            ),
            (Some(true), "user@example.com".to_string())
        );
        assert_eq!(
            parse_codex_login_status("\x1b[32mLogged in using ChatGPT\x1b[0m", "", true),
            (Some(true), "ChatGPT".to_string())
        );
        assert_eq!(
            parse_agy_login_status("", "Not signed in", false),
            (Some(false), String::new())
        );
    }

    #[test]
    fn test_parse_agy_usage_json() {
        let sample = r#"{
            "status":"SUCCESS",
            "command":{"name":"usage","data":{"groups":[
                {"name":"Gemini Models","buckets":[
                    {"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.5785,"reset_time":"2027-01-03T06:23:54Z"},
                    {"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.3085,"reset_time":"2026-12-29T18:17:00Z"}
                ]},
                {"name":"Claude and GPT models","buckets":[
                    {"id":"3p-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":1.0}
                ]}
            ]}}
        }"#;
        let buckets = parse_agy_usage_json(sample).expect("parse agy usage");
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0].label, "5시간 잔여");
        assert!((buckets[0].remaining_pct - 30.85).abs() < 0.2);
        assert!(!buckets[0].reset_text.is_empty());
        assert_eq!(buckets[1].label, "주간 잔여");
        assert!((buckets[1].remaining_pct - 57.85).abs() < 0.2);
    }
}
