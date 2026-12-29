use crate::ai::engine::PromptMessage;
use crate::ai::gemini::GeminiCallError;
use crate::ai::openai_compat::ThoughtTagFilter;
use crate::models::CliTool;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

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

pub fn build_cli_args(tool: CliTool, model: &str) -> Vec<String> {
    let mut args = Vec::new();
    let trimmed_model = model.trim();
    match tool {
        CliTool::ClaudeCode => {
            args.extend([
                "-p".to_string(),
                "--output-format".to_string(),
                "text".to_string(),
                "--tools".to_string(),
                String::new(),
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
            if !trimmed_model.is_empty() {
                args.push("--model".to_string());
                args.push(trimmed_model.to_string());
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

fn build_command(exe_path: &Path, args: &[String]) -> tokio::process::Command {
    let is_script = exe_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);

    let mut cmd = if is_script {
        let mut c = tokio::process::Command::new("cmd.exe");
        c.arg("/C").arg(exe_path);
        for a in args {
            c.arg(a);
        }
        c
    } else {
        let mut c = tokio::process::Command::new(exe_path);
        for a in args {
            c.arg(a);
        }
        c
    };
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.kill_on_drop(true);
    cmd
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
    let mut cmd = build_command(&exe, &version_args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let output = tokio::time::timeout(Duration::from_secs(15), cmd.output())
        .await
        .map_err(|_| "버전 확인 시간 초과 (15초)".to_string())?
        .map_err(|e| format!("실행 오류: {e}"))?;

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

pub async fn call_cli_stream<F>(
    tool: CliTool,
    custom_path: &str,
    model: &str,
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

    let args = build_cli_args(tool, model);
    let mut cmd = build_command(&exe, &args);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| GeminiCallError::Fatal(format!("{} 실행 실패: {e}", tool.label())))?;

    let prompt_text = format_cli_prompt(messages);
    let stdin_payload = if tool == CliTool::Agy {
        format_agy_stream_input(&prompt_text)
    } else {
        prompt_text
    };

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(stdin_payload.as_bytes()).await {
            let _ = child.kill().await;
            return Err(GeminiCallError::Transient(format!("CLI stdin 쓰기 실패: {e}")));
        }
        let _ = stdin.shutdown().await;
        drop(stdin);
    }

    let stderr_handle = child.stderr.take().map(|mut err_pipe| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).trim().to_string()
        })
    });

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| GeminiCallError::Transient("CLI stdout 파이프 없음".to_string()))?;

    let mut raw_text = String::new();
    let mut agy_error: Option<String> = None;
    let mut abort_early = false;
    let mut filter = ThoughtTagFilter::default();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs.max(30));

    if tool == CliTool::Agy {
        let mut lines = BufReader::new(stdout).lines();
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill().await;
                return Err(GeminiCallError::Cancelled);
            }
            if abort_early {
                let _ = child.kill().await;
                break;
            }
            let next_line = tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    let _ = child.kill().await;
                    return Err(GeminiCallError::Transient(format!(
                        "{} 응답 시간 초과 ({}초)",
                        tool.label(),
                        timeout_secs
                    )));
                }
                res = lines.next_line() => res,
            };
            let line_opt = next_line
                .map_err(|e| GeminiCallError::Transient(format!("CLI stdout 읽기 실패: {e}")))?;
            let Some(line) = line_opt else {
                break;
            };
            let (delta_opt, result_opt) = parse_agy_stream_line(&line);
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
                        agy_error = Some(e);
                    }
                }
                break;
            }
        }
    } else {
        let mut reader = BufReader::new(stdout);
        let mut buf = [0u8; 4096];
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill().await;
                return Err(GeminiCallError::Cancelled);
            }
            if abort_early {
                let _ = child.kill().await;
                break;
            }
            let n_res = tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    let _ = child.kill().await;
                    return Err(GeminiCallError::Transient(format!(
                        "{} 응답 시간 초과 ({}초)",
                        tool.label(),
                        timeout_secs
                    )));
                }
                r = reader.read(&mut buf) => r,
            };
            let n = n_res
                .map_err(|e| GeminiCallError::Transient(format!("CLI 출력 읽기 실패: {e}")))?;
            if n == 0 {
                break;
            }
            let chunk = String::from_utf8_lossy(&buf[..n]);
            let cleaned = filter.push(&chunk);
            if !cleaned.is_empty() {
                raw_text.push_str(&cleaned);
                if !on_delta(&cleaned) {
                    abort_early = true;
                }
            }
        }
    }

    if !abort_early {
        let tail = filter.flush();
        if !tail.is_empty() {
            raw_text.push_str(&tail);
            let _ = on_delta(&tail);
        }
    }

    let status = child.wait().await.ok();
    let stderr_text = if let Some(h) = stderr_handle {
        h.await.unwrap_or_default()
    } else {
        String::new()
    };

    if let Some(err) = agy_error {
        return Err(GeminiCallError::Transient(format!("{} 오류: {err}", tool.label())));
    }
    if !abort_early && raw_text.trim().is_empty() {
        let code_txt = status.map(|s| s.to_string()).unwrap_or_else(|| "unknown".to_string());
        let detail = if stderr_text.is_empty() {
            format!("빈 응답 ({code_txt})")
        } else {
            stderr_text.chars().take(240).collect()
        };
        return Err(GeminiCallError::Transient(format!(
            "{} 실패: {detail}",
            tool.label()
        )));
    }
    Ok(raw_text)
}

pub async fn generate_cli_text(
    tool: CliTool,
    custom_path: &str,
    model: &str,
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
    match call_cli_stream(tool, custom_path, model, &msgs, timeout_secs, cancel, |_| true).await {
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
            build_cli_args(CliTool::ClaudeCode, ""),
            vec!["-p", "--output-format", "text", "--tools", ""]
        );
        assert_eq!(
            build_cli_args(CliTool::ClaudeCode, "sonnet"),
            vec!["-p", "--output-format", "text", "--tools", "", "--model", "sonnet"]
        );
        assert_eq!(
            build_cli_args(CliTool::Codex, "gpt-5.4"),
            vec!["exec", "--sandbox", "read-only", "--skip-git-repo-check", "--model", "gpt-5.4", "-"]
        );
        assert_eq!(
            build_cli_args(CliTool::Agy, "gemini-4-neon"),
            vec![
                "--disable-slash-commands",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--model",
                "gemini-4-neon"
            ]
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
}
