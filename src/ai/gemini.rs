use crate::ai::engine::PromptMessage;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishCategory {
    Ok,
    Censored,
    ServerError,
    Fatal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiCallError {
    DailyQuota(String),
    RateLimited(String),
    Transient(String),
    TtftTimeout,
    Cancelled,
    Fatal(String),
}

#[derive(Debug, Clone)]
pub struct GeminiStreamResult {
    pub finish_reason: String,
    pub category: FinishCategory,
    #[allow(dead_code)]
    pub raw_text: String,
}

pub fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(240))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP 클라이언트 생성 실패: {e}"))
}

pub async fn verify_api_key(client: &reqwest::Client, api_key: &str) -> Result<(), String> {
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models?key={}&pageSize=1",
        urlencoding::encode(api_key)
    );
    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("네트워크 오류: {e}"))?;

    if resp.status().is_success() {
        let body: Value = resp
            .json()
            .await
            .map_err(|e| format!("응답 파싱 오류: {e}"))?;
        let has_model = body
            .get("models")
            .and_then(|m| m.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false);
        if has_model {
            Ok(())
        } else {
            Err("사용 가능한 모델 목록이 비어 있습니다.".to_string())
        }
    } else {
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        Err(format!("HTTP {status}: {err_text}"))
    }
}

fn safety_settings_with_threshold(threshold: &str) -> Value {
    json!([
        { "category": "HARM_CATEGORY_HATE_SPEECH", "threshold": threshold },
        { "category": "HARM_CATEGORY_HARASSMENT", "threshold": threshold },
        { "category": "HARM_CATEGORY_SEXUALLY_EXPLICIT", "threshold": threshold },
        { "category": "HARM_CATEGORY_DANGEROUS_CONTENT", "threshold": threshold },
        { "category": "HARM_CATEGORY_CIVIC_INTEGRITY", "threshold": threshold }
    ])
}

fn build_thinking_config(model: &str, _thinking_level: Option<&str>) -> Option<Value> {
    let lower = model.to_ascii_lowercase();

    if lower.starts_with("gemini-2.5-flash") {
        return Some(json!({ "thinkingBudget": 0 }));
    }

    if lower.starts_with("gemini-2.5-pro") {
        return Some(json!({ "thinkingBudget": 128 }));
    }

    if lower.starts_with("gemini-3") || lower.starts_with("gemini-4") {
        let is_high_tier = lower.contains("pro")
            || lower.contains("hydrogen")
            || lower.contains("neon")
            || lower.contains("carbon")
            || lower.contains("3.8-flash")
            || lower.contains("3.7-flash")
            || lower.contains("3.6-flash");
        let lvl = if is_high_tier { "low" } else { "minimal" };
        return Some(json!({ "thinkingLevel": lvl }));
    }

    None
}

fn build_generation_config_simple(
    model: &str,
    temperature: Option<f32>,
    top_p: Option<f32>,
    max_output_tokens: usize,
    thinking_level: Option<&str>,
) -> Value {
    let mut cfg = serde_json::Map::new();
    cfg.insert("maxOutputTokens".to_string(), json!(max_output_tokens));
    if let Some(tp) = top_p {
        cfg.insert("topP".to_string(), json!(tp));
    }
    if let Some(t) = temperature {
        // Omit temperature when 1.0 (use model default)
        if (t - 1.0).abs() >= 0.005 {
            cfg.insert("temperature".to_string(), json!(t));
        }
    }
    if let Some(tc) = build_thinking_config(model, thinking_level) {
        cfg.insert("thinkingConfig".to_string(), tc);
    }
    Value::Object(cfg)
}

#[allow(clippy::too_many_arguments)]
pub fn build_gemini_request_body(
    messages: &[PromptMessage],
    model: &str,
    temperature: Option<f32>,
    top_p: f32,
    thinking_level: Option<&str>,
    max_output_tokens: usize,
    safety_threshold: &str,
    include_thinking: bool,
) -> Value {
    let mut system_parts = Vec::new();
    let mut contents = Vec::new();
    for msg in messages {
        if msg.role == "system" {
            system_parts.push(json!({ "text": msg.content }));
        } else {
            let api_role = if msg.role == "assistant" {
                "model"
            } else {
                "user"
            };
            contents.push(json!({
                "role": api_role,
                "parts": [{ "text": msg.content }]
            }));
        }
    }

    let eff_thinking = if include_thinking {
        thinking_level
    } else {
        None
    };
    let mut payload = serde_json::Map::new();
    if !system_parts.is_empty() {
        payload.insert(
            "systemInstruction".to_string(),
            json!({ "parts": system_parts }),
        );
    }
    payload.insert("contents".to_string(), Value::Array(contents));
    let mut gen_cfg = build_generation_config_simple(
        model,
        temperature,
        Some(top_p),
        max_output_tokens,
        eff_thinking,
    );
    if !include_thinking {
        if let Some(obj) = gen_cfg.as_object_mut() {
            obj.remove("thinkingConfig");
        }
    }
    payload.insert("generationConfig".to_string(), gen_cfg);
    payload.insert(
        "safetySettings".to_string(),
        safety_settings_with_threshold(safety_threshold),
    );
    Value::Object(payload)
}

fn should_retry_compat_400(status: reqwest::StatusCode, err_text: &str) -> bool {
    if status.as_u16() != 400 {
        return false;
    }
    let lower = err_text.to_ascii_lowercase();
    lower.contains("thinking")
        || lower.contains("safety")
        || lower.contains("off")
        || lower.contains("threshold")
        || lower.contains("invalid")
}

pub fn classify_finish_reason(reason: Option<&str>) -> FinishCategory {
    match reason.map(|s| s.trim().to_ascii_uppercase()).as_deref() {
        None | Some("") | Some("STOP") | Some("MAX_TOKENS") => FinishCategory::Ok,
        Some("PROHIBITED_CONTENT") | Some("SAFETY") | Some("BLOCKLIST") | Some("OTHER")
        | Some("RECITATION") | Some("SPII") | Some("IMAGE_SAFETY") => FinishCategory::Censored,
        Some("RESOURCE_EXHAUSTED") | Some("INTERNAL") | Some("UNAVAILABLE")
        | Some("DEADLINE_EXCEEDED") => FinishCategory::ServerError,
        Some(_) => FinishCategory::Fatal,
    }
}

fn classify_http_error(status: reqwest::StatusCode, err_text: &str) -> GeminiCallError {
    let lower = err_text.to_ascii_lowercase();
    let code = status.as_u16();
    let msg = format!("HTTP {status}: {err_text}");

    if lower.contains("perday")
        || lower.contains("per_day")
        || lower.contains("insufficient_quota")
        || lower.contains("requests_per_day")
        || lower.contains("deprecated")
        || lower.contains("not found")
        || lower.contains("is not supported")
        || code == 404
        || code == 401
        || (code == 403 && (lower.contains("api key") || lower.contains("permission")))
    {
        return GeminiCallError::DailyQuota(msg);
    }

    if code == 429
        || lower.contains("resource_exhausted")
        || lower.contains("rate limit")
        || lower.contains("ratelimit")
        || lower.contains("quota")
    {
        return GeminiCallError::RateLimited(msg);
    }

    if code == 408
        || (500..=599).contains(&code)
        || lower.contains("unavailable")
        || lower.contains("internal")
        || lower.contains("deadline_exceeded")
        || lower.contains("overloaded")
        || lower.contains("high demand")
    {
        return GeminiCallError::Transient(msg);
    }

    if code == 400 {
        return GeminiCallError::Fatal(msg);
    }

    GeminiCallError::Transient(msg)
}

pub async fn generate_content_text(
    client: &reqwest::Client,
    api_key: &str,
    model: &str,
    system_instruction: &str,
    prompt: &str,
    temperature: f32,
    thinking_level: Option<&str>,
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
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        urlencoding::encode(model),
        urlencoding::encode(api_key)
    );

    let mut payload = build_gemini_request_body(
        &msgs,
        model,
        Some(temperature),
        0.8,
        thinking_level,
        16384,
        "BLOCK_NONE",
        true,
    );

    let mut resp = client
        .post(&url)
        .timeout(Duration::from_secs(60))
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("통신 실패: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        if should_retry_compat_400(status, &err_text) {
            payload = build_gemini_request_body(
                &msgs,
                model,
                Some(temperature),
                0.8,
                None,
                16384,
                "BLOCK_NONE",
                false,
            );
            resp = client
                .post(&url)
                .timeout(Duration::from_secs(60))
                .json(&payload)
                .send()
                .await
                .map_err(|e| format!("통신 실패: {e}"))?;
            if !resp.status().is_success() {
                let s2 = resp.status();
                let e2 = resp.text().await.unwrap_or_default();
                return Err(format!("HTTP {s2}: {e2}"));
            }
        } else {
            return Err(format!("HTTP {status}: {err_text}"));
        }
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("응답 JSON 파싱 실패: {e}"))?;

    let text = extract_text_from_response(&body);
    if text.trim().is_empty() {
        Err("빈 응답을 받았습니다 (안전 필터 차단 등 의심).".to_string())
    } else {
        Ok(text)
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn call_gemini_vision(
    client: &reqwest::Client,
    api_key: &str,
    model: &str,
    system_instruction: &str,
    user_prompt: &str,
    jpeg_base64: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<String, GeminiCallError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(GeminiCallError::Cancelled);
    }

    let make_payload = |safety_threshold: &str, include_thinking: bool| {
        let mut gen_cfg = build_generation_config_simple(
            model,
            Some(0.2),
            Some(0.8),
            2048,
            None,
        );
        if !include_thinking {
            if let Some(obj) = gen_cfg.as_object_mut() {
                obj.remove("thinkingConfig");
            }
        }
        json!({
            "systemInstruction": { "parts": [{ "text": system_instruction }] },
            "contents": [{
                "role": "user",
                "parts": [
                    { "inlineData": { "mimeType": "image/jpeg", "data": jpeg_base64 } },
                    { "text": user_prompt }
                ]
            }],
            "generationConfig": gen_cfg,
            "safetySettings": safety_settings_with_threshold(safety_threshold)
        })
    };

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
        urlencoding::encode(model),
        urlencoding::encode(api_key)
    );
    let payload = make_payload("BLOCK_NONE", true);
    let mut resp = tokio::select! {
        _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
        r = client.post(&url).timeout(Duration::from_secs(90)).json(&payload).send() => {
            r.map_err(|e| GeminiCallError::Transient(format!("비전 API 연결 오류: {e}")))?
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        if should_retry_compat_400(status, &err_text) {
            let fallback = make_payload("BLOCK_NONE", false);
            resp = tokio::select! {
                _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                r = client.post(&url).timeout(Duration::from_secs(90)).json(&fallback).send() => {
                    r.map_err(|e| GeminiCallError::Transient(format!("비전 API 연결 오류: {e}")))?
                }
            };
            if !resp.status().is_success() {
                let s2 = resp.status();
                let e2 = resp.text().await.unwrap_or_default();
                return Err(classify_http_error(s2, &e2));
            }
        } else {
            return Err(classify_http_error(status, &err_text));
        }
    }

    let body: Value = tokio::select! {
        _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
        r = resp.json() => r.map_err(|e| GeminiCallError::Transient(format!("비전 응답 파싱 실패: {e}")))?,
    };
    let text = extract_text_from_response(&body);
    if text.trim().is_empty() {
        let block_reason = body
            .pointer("/promptFeedback/blockReason")
            .and_then(|v| v.as_str());
        let finish_reason = body
            .pointer("/candidates/0/finishReason")
            .and_then(|v| v.as_str());
        if let Some(reason) = block_reason.or(finish_reason) {
            if !reason.eq_ignore_ascii_case("STOP") {
                return Err(GeminiCallError::Transient(format!("비전 응답 차단 ({reason})")));
            }
        }
    }
    Ok(text)
}

#[allow(clippy::too_many_arguments)]
pub async fn call_gemini_stream<F, L>(
    client: &reqwest::Client,
    api_key: &str,
    model: &str,
    messages: &[PromptMessage],
    stream: bool,
    temperature: Option<f32>,
    top_p: f32,
    thinking_level: Option<&str>,
    max_output_tokens: usize,
    ttft_timeout: Option<Duration>,
    cancel: &Arc<AtomicBool>,
    mut on_delta: F,
    mut on_debug_log: L,
) -> Result<GeminiStreamResult, GeminiCallError>
where
    F: FnMut(&str) -> bool, // returns false to abort early (e.g. ChapterSeparator)
    L: FnMut(String),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(GeminiCallError::Cancelled);
    }

    let build_url = |api_ver: &str| {
        let method = if stream {
            "streamGenerateContent?alt=sse&"
        } else {
            "generateContent?"
        };
        format!(
            "https://generativelanguage.googleapis.com/{api_ver}/models/{}:{}key={}",
            urlencoding::encode(model),
            method,
            urlencoding::encode(api_key)
        )
    };

    let mut ttft_deadline = ttft_timeout.map(|d| tokio::time::Instant::now() + d);

    // Try v1alpha + OFF safety first; on HTTP 400 fallback to v1beta + BLOCK_NONE without thinking
    let mut url = build_url("v1alpha");
    let mut body = build_gemini_request_body(
        messages,
        model,
        temperature,
        top_p,
        thinking_level,
        max_output_tokens,
        "OFF",
        true,
    );

    let send_req = |u: &str, b: &Value| {
        client
            .post(u)
            .timeout(Duration::from_secs(if stream { 240 } else { 150 }))
            .json(b)
            .send()
    };

    let mut resp = match ttft_deadline {
        Some(dl) if stream => {
            tokio::select! {
                _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                _ = tokio::time::sleep_until(dl) => return Err(GeminiCallError::TtftTimeout),
                r = send_req(&url, &body) => r.map_err(|e| GeminiCallError::Transient(format!("API 연결 오류: {e}")))?,
            }
        }
        _ => {
            tokio::select! {
                _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                r = send_req(&url, &body) => r.map_err(|e| GeminiCallError::Transient(format!("API 연결 오류: {e}")))?,
            }
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        if should_retry_compat_400(status, &err_text) {
            ttft_deadline = ttft_timeout.map(|d| tokio::time::Instant::now() + d);
            url = build_url("v1beta");
            body = build_gemini_request_body(
                messages,
                model,
                temperature,
                top_p,
                None,
                max_output_tokens,
                "BLOCK_NONE",
                false,
            );
            resp = match ttft_deadline {
                Some(dl) if stream => {
                    tokio::select! {
                        _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                        _ = tokio::time::sleep_until(dl) => return Err(GeminiCallError::TtftTimeout),
                        r = send_req(&url, &body) => r.map_err(|e| GeminiCallError::Transient(format!("API 연결 오류: {e}")))?,
                    }
                }
                _ => {
                    tokio::select! {
                        _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                        r = send_req(&url, &body) => r.map_err(|e| GeminiCallError::Transient(format!("API 연결 오류: {e}")))?,
                    }
                }
            };
            if !resp.status().is_success() {
                let s2 = resp.status();
                let e2 = resp.text().await.unwrap_or_default();
                return Err(classify_http_error(s2, &e2));
            }
        } else {
            return Err(classify_http_error(status, &err_text));
        }
    }

    if !stream {
        let val: Value = tokio::select! {
            _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
            r = resp.json() => r.map_err(|e| GeminiCallError::Transient(format!("응답 JSON 파싱 실패: {e}")))?,
        };

        let block_reason = val
            .pointer("/promptFeedback/blockReason")
            .and_then(|v| v.as_str());
        let finish_reason = val
            .pointer("/candidates/0/finishReason")
            .and_then(|v| v.as_str())
            .or(block_reason)
            .unwrap_or("STOP")
            .to_string();

        let text = extract_text_from_response(&val);
        if !text.is_empty() {
            let _ = on_delta(&text);
        }
        let mut category = classify_finish_reason(Some(finish_reason.as_str()));
        if text.trim().is_empty() && category == FinishCategory::Ok {
            category = FinishCategory::Censored;
        }
        return Ok(GeminiStreamResult {
            finish_reason,
            category,
            raw_text: text,
        });
    }

    // Streaming SSE mode with TTFT Watchdog until first non-empty text chunk
    let mut byte_stream = resp.bytes_stream();
    let mut sse_buf = String::new();
    let mut raw_text = String::new();
    let mut last_finish_reason = String::new();
    let mut prompt_block_reason: Option<String> = None;
    let mut got_first_token = false;
    let mut abort_early = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(GeminiCallError::Cancelled);
        }
        if abort_early {
            break;
        }

        let next_chunk = if !got_first_token {
            if let Some(dl) = ttft_deadline {
                tokio::select! {
                    _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                    _ = tokio::time::sleep_until(dl) => return Err(GeminiCallError::TtftTimeout),
                    item = byte_stream.next() => item,
                }
            } else {
                tokio::select! {
                    _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                    item = byte_stream.next() => item,
                }
            }
        } else {
            tokio::select! {
                _ = crate::ai::win_process::wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                item = byte_stream.next() => item,
            }
        };

        let Some(chunk_res) = next_chunk else {
            break;
        };
        let chunk =
            chunk_res.map_err(|e| GeminiCallError::Transient(format!("스트림 수신 오류: {e}")))?;
        let chunk_str = String::from_utf8_lossy(&chunk);
        sse_buf.push_str(&chunk_str);

        while let Some(nl_pos) = sse_buf.find('\n') {
            let line = sse_buf[..nl_pos].trim_end_matches('\r').to_string();
            sse_buf.drain(..=nl_pos);

            if let Some(json_part) = line.strip_prefix("data:") {
                let data_str = json_part.trim();
                if data_str.is_empty() || data_str == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(data_str) {
                    if let Some(br) = val
                        .pointer("/promptFeedback/blockReason")
                        .and_then(|v| v.as_str())
                    {
                        prompt_block_reason = Some(br.to_string());
                        on_debug_log(format!("[검열/차단 감지] promptFeedback: {br}"));
                    }
                    if let Some(reason) = val
                        .pointer("/candidates/0/finishReason")
                        .and_then(|v| v.as_str())
                    {
                        last_finish_reason = reason.to_string();
                        if reason != "STOP" {
                            on_debug_log(format!("[응답 종료 사유] finishReason: {reason}"));
                        }
                    }
                    let has_any_part = val
                        .pointer("/candidates/0/content/parts")
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| !a.is_empty());
                    if has_any_part
                        || prompt_block_reason.is_some()
                        || !last_finish_reason.is_empty()
                    {
                        got_first_token = true;
                    }
                    let delta = extract_text_from_response(&val);
                    if !delta.is_empty() {
                        got_first_token = true;
                        raw_text.push_str(&delta);
                        if !on_delta(&delta) {
                            abort_early = true;
                            break;
                        }
                    }
                }
            }
        }
    }

    if !abort_early {
        if let Some(json_part) = sse_buf.trim().strip_prefix("data:") {
            if let Ok(val) = serde_json::from_str::<Value>(json_part.trim()) {
                if let Some(reason) = val
                    .pointer("/candidates/0/finishReason")
                    .and_then(|v| v.as_str())
                {
                    last_finish_reason = reason.to_string();
                }
                let delta = extract_text_from_response(&val);
                if !delta.is_empty() {
                    raw_text.push_str(&delta);
                    let _ = on_delta(&delta);
                }
            }
        }
    }

    let eff_reason = if !last_finish_reason.is_empty() {
        last_finish_reason
    } else if let Some(br) = prompt_block_reason {
        br
    } else if raw_text.trim().is_empty() {
        "OTHER".to_string()
    } else {
        "STOP".to_string()
    };

    let category = classify_finish_reason(Some(eff_reason.as_str()));
    Ok(GeminiStreamResult {
        finish_reason: eff_reason,
        category,
        raw_text,
    })
}

fn extract_text_from_response(val: &Value) -> String {
    let mut out = String::new();
    if let Some(parts) = val
        .pointer("/candidates/0/content/parts")
        .and_then(|p| p.as_array())
    {
        for p in parts {
            if p.get("thought").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                out.push_str(t);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_text_ignores_thought_parts() {
        let payload = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "thought": true, "text": "internal reasoning" },
                        { "text": "<main id=\"번역\"><p id=\"A\">번역</p></main>" }
                    ]
                }
            }]
        });
        assert_eq!(
            extract_text_from_response(&payload),
            "<main id=\"번역\"><p id=\"A\">번역</p></main>"
        );
    }

    #[test]
    fn test_finish_reason_and_http_error_classification() {
        assert_eq!(classify_finish_reason(Some("STOP")), FinishCategory::Ok);
        assert_eq!(classify_finish_reason(Some("MAX_TOKENS")), FinishCategory::Ok);
        assert_eq!(
            classify_finish_reason(Some("PROHIBITED_CONTENT")),
            FinishCategory::Censored
        );
        assert_eq!(classify_finish_reason(Some("SAFETY")), FinishCategory::Censored);
        assert_eq!(
            classify_finish_reason(Some("RESOURCE_EXHAUSTED")),
            FinishCategory::ServerError
        );
        assert!(matches!(
            classify_http_error(
                reqwest::StatusCode::TOO_MANY_REQUESTS,
                "Quota exceeded for GenerateContentRequestsPerDayPerProjectPerModel"
            ),
            GeminiCallError::DailyQuota(_)
        ));
        assert!(matches!(
            classify_http_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "Rate limit RPM"),
            GeminiCallError::RateLimited(_)
        ));
    }

    #[test]
    fn test_build_thinking_config_always_minimal_or_low() {
        assert_eq!(
            build_thinking_config("gemini-3.5-flash-lite", Some("high")),
            Some(json!({ "thinkingLevel": "minimal" }))
        );
        assert_eq!(
            build_thinking_config("gemini-3.8-flash", Some("high")),
            Some(json!({ "thinkingLevel": "low" }))
        );
        assert_eq!(
            build_thinking_config("gemini-4-neon", None),
            Some(json!({ "thinkingLevel": "low" }))
        );
        assert_eq!(
            build_thinking_config("gemini-2.5-flash", Some("high")),
            Some(json!({ "thinkingBudget": 0 }))
        );
        assert_eq!(
            build_thinking_config("gemini-2.5-pro", Some("high")),
            Some(json!({ "thinkingBudget": 128 }))
        );
        let stripped = build_gemini_request_body(
            &[],
            "gemini-3.5-flash-lite",
            None,
            0.8,
            None,
            1024,
            "BLOCK_NONE",
            false,
        );
        assert!(stripped.pointer("/generationConfig/thinkingConfig").is_none());
    }
}
