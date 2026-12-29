use crate::ai::engine::PromptMessage;
use crate::ai::gemini::{FinishCategory, GeminiCallError, GeminiStreamResult};
use crate::ai::win_process::wait_for_cancel;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn normalize_base_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "https://api.openai.com/v1".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn classify_openai_finish_reason(reason: Option<&str>) -> FinishCategory {
    match reason.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("stop") | Some("length") | Some("end_turn") => FinishCategory::Ok,
        Some("content_filter") => FinishCategory::Censored,
        Some("error") => FinishCategory::ServerError,
        Some(_) => FinishCategory::Ok,
    }
}

fn classify_http_error(status: reqwest::StatusCode, err_text: &str) -> GeminiCallError {
    let lower = err_text.to_ascii_lowercase();
    let code = status.as_u16();
    let msg = format!("HTTP {status}: {err_text}");

    if code == 401
        || code == 403
        || code == 404
        || lower.contains("insufficient_quota")
        || lower.contains("model_not_found")
    {
        return GeminiCallError::DailyQuota(msg);
    }
    if code == 429 || lower.contains("rate_limit") {
        return GeminiCallError::RateLimited(msg);
    }
    if code == 408 || (500..=599).contains(&code) || lower.contains("overloaded") {
        return GeminiCallError::Transient(msg);
    }
    if code == 400 {
        return GeminiCallError::Fatal(msg);
    }
    GeminiCallError::Transient(msg)
}

pub async fn verify_openai_compatible(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
) -> Result<String, String> {
    let url = format!("{}/models", normalize_base_url(base_url));
    let mut req = client.get(&url).timeout(Duration::from_secs(20));
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            req = req.bearer_auth(trimmed);
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("연결 오류: {e}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("HTTP {status}: {text}"));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("응답 파싱 오류: {e}"))?;
    let count = body
        .get("data")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .or_else(|| {
            body.get("models")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
        })
        .unwrap_or(0);
    Ok(format!("연결됨 (모델 {count}개)"))
}

#[derive(Debug, Default)]
pub struct ThoughtTagFilter {
    buf: String,
    in_thought: bool,
}

impl ThoughtTagFilter {
    pub fn push(&mut self, chunk: &str) -> String {
        self.buf.push_str(chunk);
        let mut out = String::new();
        loop {
            if self.in_thought {
                if let Some(end_idx) = self.buf.find("</thought>") {
                    self.buf.drain(..end_idx + "</thought>".len());
                    self.in_thought = false;
                } else if let Some(end_idx) = self.buf.find("</think>") {
                    self.buf.drain(..end_idx + "</think>".len());
                    self.in_thought = false;
                } else if let Some(end_idx) = self.buf.find("<channel|>") {
                    self.buf.drain(..end_idx + "<channel|>".len());
                    self.in_thought = false;
                } else {
                    if self.buf.len() > 24 {
                        let keep = 24;
                        let cut = floor_char_boundary(&self.buf, self.buf.len() - keep);
                        self.buf.drain(..cut);
                    }
                    break;
                }
            } else {
                let open = ["<thought>", "<think>", "<|channel>thought"]
                    .iter()
                    .filter_map(|tag| self.buf.find(tag).map(|idx| (idx, tag.len())))
                    .min_by_key(|(idx, _)| *idx);
                if let Some((idx, len)) = open {
                    out.push_str(&self.buf[..idx]);
                    self.buf.drain(..idx + len);
                    self.in_thought = true;
                } else {
                    let safe = keep_partial_tag_tail(&self.buf);
                    if safe > 0 {
                        out.push_str(&self.buf[..safe]);
                        self.buf.drain(..safe);
                    }
                    break;
                }
            }
        }
        out
    }

    pub fn flush(&mut self) -> String {
        if self.in_thought {
            self.buf.clear();
            String::new()
        } else {
            std::mem::take(&mut self.buf)
        }
    }
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn keep_partial_tag_tail(s: &str) -> usize {
    let mut safe = s.len();
    if let Some(lt_pos) = s.rfind('<') {
        let tail = &s[lt_pos..];
        if tail.len() <= 20 && !tail.contains('>') {
            safe = safe.min(lt_pos);
        }
    }
    for tag in ["<|channel>thought", "<thought>", "<think>"] {
        let max_prefix = tag.len().saturating_sub(1).min(s.len());
        for len in (1..=max_prefix).rev() {
            let start = s.len() - len;
            if s.is_char_boundary(start) && tag.starts_with(&s[start..]) {
                safe = safe.min(start);
                break;
            }
        }
    }
    safe
}

fn extract_delta_content(val: &Value) -> (String, Option<String>) {
    let choice = val.pointer("/choices/0");
    let finish = choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let delta = choice
        .and_then(|c| c.pointer("/delta/content"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            choice
                .and_then(|c| c.pointer("/message/content"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_string();
    (delta, finish)
}

#[allow(clippy::too_many_arguments)]
fn build_chat_body(
    model: &str,
    messages: &[PromptMessage],
    stream: bool,
    temperature: Option<f32>,
    top_p: Option<f32>,
    max_tokens: usize,
    use_max_completion_tokens: bool,
    include_temperature: bool,
    include_top_p: bool,
    disable_thinking: bool,
) -> Value {
    let msg_vals: Vec<Value> = messages
        .iter()
        .map(|m| json!({ "role": m.role, "content": m.content }))
        .collect();
    let mut obj = serde_json::Map::new();
    obj.insert("model".to_string(), json!(model));
    obj.insert("messages".to_string(), Value::Array(msg_vals));
    obj.insert("stream".to_string(), json!(stream));
    if use_max_completion_tokens {
        obj.insert("max_completion_tokens".to_string(), json!(max_tokens));
    } else {
        obj.insert("max_tokens".to_string(), json!(max_tokens));
    }
    if include_temperature {
        if let Some(t) = temperature {
            if (t - 1.0).abs() >= 0.005 {
                obj.insert("temperature".to_string(), json!(t));
            }
        }
    }
    if include_top_p {
        if let Some(tp) = top_p {
            obj.insert("top_p".to_string(), json!(tp.clamp(0.05, 1.0)));
        }
    }
    if disable_thinking {
        obj.insert(
            "chat_template_kwargs".to_string(),
            json!({ "enable_thinking": false }),
        );
    }
    Value::Object(obj)
}

#[allow(clippy::too_many_arguments)]
pub async fn call_openai_compat_stream<F, L>(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[PromptMessage],
    stream: bool,
    temperature: Option<f32>,
    top_p: Option<f32>,
    max_tokens: usize,
    disable_thinking: bool,
    ttft_timeout: Option<Duration>,
    cancel: &Arc<AtomicBool>,
    mut on_delta: F,
    mut on_debug_log: L,
) -> Result<GeminiStreamResult, GeminiCallError>
where
    F: FnMut(&str) -> bool,
    L: FnMut(String),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(GeminiCallError::Cancelled);
    }

    let url = format!("{}/chat/completions", normalize_base_url(base_url));
    let mut use_completion_tokens = false;
    let mut include_temp = true;
    let mut include_top_p = top_p.is_some();
    let mut send_disable_thinking = disable_thinking;
    let mut resp_opt = None;

    for attempt in 0..4 {
        let body = build_chat_body(
            model,
            messages,
            stream,
            temperature,
            top_p,
            max_tokens,
            use_completion_tokens,
            include_temp,
            include_top_p,
            send_disable_thinking,
        );
        let mut req = client
            .post(&url)
            .timeout(Duration::from_secs(if stream { 300 } else { 180 }))
            .json(&body);
        if let Some(key) = api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                req = req.bearer_auth(trimmed);
            }
        }
        let dl = ttft_timeout.map(|d| tokio::time::Instant::now() + d);
        let resp = match dl {
            Some(deadline) if stream => {
                tokio::select! {
                    _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                    _ = tokio::time::sleep_until(deadline) => return Err(GeminiCallError::TtftTimeout),
                    r = req.send() => r.map_err(|e| GeminiCallError::Transient(format!("API 연결 오류: {e}")))?,
                }
            }
            _ => {
                tokio::select! {
                    _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                    r = req.send() => r.map_err(|e| GeminiCallError::Transient(format!("API 연결 오류: {e}")))?,
                }
            }
        };

        if resp.status().is_success() {
            resp_opt = Some(resp);
            break;
        }
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        if status.as_u16() == 400 && attempt < 3 {
            let low = err_text.to_ascii_lowercase();
            let mut adjusted = false;
            if low.contains("max_tokens") && !use_completion_tokens {
                use_completion_tokens = true;
                adjusted = true;
            }
            if low.contains("temperature") && include_temp {
                include_temp = false;
                adjusted = true;
            }
            if low.contains("top_p") && include_top_p {
                include_top_p = false;
                adjusted = true;
            }
            if (low.contains("chat_template_kwargs") || low.contains("enable_thinking"))
                && send_disable_thinking
            {
                send_disable_thinking = false;
                adjusted = true;
            }
            if adjusted {
                on_debug_log("[호환] 400 응답에 따라 요청 파라미터를 조정해 재시도합니다.".to_string());
                continue;
            }
        }
        return Err(classify_http_error(status, &err_text));
    }

    let resp = resp_opt.ok_or_else(|| GeminiCallError::Transient("응답 없음".to_string()))?;

    if !stream {
        let val: Value = tokio::select! {
            _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
            r = resp.json() => r.map_err(|e| GeminiCallError::Transient(format!("응답 JSON 파싱 실패: {e}")))?,
        };
        let (raw, finish_opt) = extract_delta_content(&val);
        let mut filter = ThoughtTagFilter::default();
        let mut text = filter.push(&raw);
        text.push_str(&filter.flush());
        if !text.is_empty() {
            let _ = on_delta(&text);
        }
        let finish_reason = finish_opt.unwrap_or_else(|| "stop".to_string());
        let mut category = classify_openai_finish_reason(Some(&finish_reason));
        if text.trim().is_empty() && category == FinishCategory::Ok {
            category = FinishCategory::Censored;
        }
        return Ok(GeminiStreamResult {
            finish_reason,
            category,
            raw_text: text,
        });
    }

    let mut byte_stream = resp.bytes_stream();
    let mut sse_buf: Vec<u8> = Vec::new();
    let mut raw_text = String::new();
    let mut last_finish = String::new();
    let mut got_first = false;
    let mut abort_early = false;
    let mut filter = ThoughtTagFilter::default();
    let ttft_deadline = ttft_timeout.map(|d| tokio::time::Instant::now() + d);

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(GeminiCallError::Cancelled);
        }
        if abort_early {
            break;
        }
        let next_chunk = if !got_first {
            if let Some(dl) = ttft_deadline {
                tokio::select! {
                    _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                    _ = tokio::time::sleep_until(dl) => return Err(GeminiCallError::TtftTimeout),
                    item = byte_stream.next() => item,
                }
            } else {
                tokio::select! {
                    _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                    item = byte_stream.next() => item,
                }
            }
        } else {
            tokio::select! {
                _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
                item = byte_stream.next() => item,
            }
        };
        let Some(chunk_res) = next_chunk else {
            break;
        };
        let chunk = chunk_res
            .map_err(|e| GeminiCallError::Transient(format!("스트림 수신 오류: {e}")))?;
        sse_buf.extend_from_slice(&chunk);

        while let Some(nl) = sse_buf.iter().position(|&b| b == b'\n') {
            let raw_line: Vec<u8> = sse_buf.drain(..=nl).collect();
            let line_bytes = raw_line
                .strip_suffix(b"\n")
                .unwrap_or(&raw_line);
            let line_bytes = line_bytes
                .strip_suffix(b"\r")
                .unwrap_or(line_bytes);
            let line = String::from_utf8_lossy(line_bytes);
            let Some(json_part) = line.strip_prefix("data:") else {
                continue;
            };
            let data = json_part.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(data) {
                let (delta, finish_opt) = extract_delta_content(&val);
                if let Some(f) = finish_opt {
                    last_finish = f;
                }
                if !delta.is_empty() {
                    got_first = true;
                    let cleaned = filter.push(&delta);
                    if !cleaned.is_empty() {
                        raw_text.push_str(&cleaned);
                        if !on_delta(&cleaned) {
                            abort_early = true;
                            break;
                        }
                    }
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

    let eff_reason = if !last_finish.is_empty() {
        last_finish
    } else if raw_text.trim().is_empty() {
        "content_filter".to_string()
    } else {
        "stop".to_string()
    };
    let category = classify_openai_finish_reason(Some(&eff_reason));
    Ok(GeminiStreamResult {
        finish_reason: eff_reason,
        category,
        raw_text,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn generate_openai_compat_text(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    system_instruction: &str,
    prompt: &str,
    temperature: f32,
    max_tokens: usize,
    disable_thinking: bool,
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
    let cancel = Arc::new(AtomicBool::new(false));
    match call_openai_compat_stream(
        client,
        base_url,
        api_key,
        model,
        &msgs,
        false,
        Some(temperature),
        None,
        max_tokens.max(64),
        disable_thinking,
        None,
        &cancel,
        |_| true,
        |_| {},
    )
    .await
    {
        Ok(res) if !res.raw_text.trim().is_empty() => Ok(res.raw_text),
        Ok(_) => Err("빈 응답을 받았습니다.".to_string()),
        Err(GeminiCallError::DailyQuota(m))
        | Err(GeminiCallError::RateLimited(m))
        | Err(GeminiCallError::Transient(m))
        | Err(GeminiCallError::Fatal(m)) => Err(m),
        Err(GeminiCallError::TtftTimeout) => Err("응답 시간 초과".to_string()),
        Err(GeminiCallError::Cancelled) => Err("취소됨".to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn call_openai_vision(
    client: &reqwest::Client,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    system_instruction: &str,
    user_prompt: &str,
    jpeg_base64: &str,
    disable_thinking: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<String, GeminiCallError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(GeminiCallError::Cancelled);
    }

    let url = format!("{}/chat/completions", normalize_base_url(base_url));
    let data_url = format!("data:image/jpeg;base64,{jpeg_base64}");
    let mut use_completion_tokens = false;
    let mut include_temp = true;
    let mut send_disable_thinking = disable_thinking;
    let mut fold_system_into_user = false;
    let mut resp_opt = None;

    for attempt in 0..5 {
        let mut obj = serde_json::Map::new();
        obj.insert("model".to_string(), json!(model));
        let messages_val = if fold_system_into_user {
            let combined = format!("{system_instruction}\n\n{user_prompt}");
            json!([
                {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": combined },
                        { "type": "image_url", "image_url": { "url": data_url } }
                    ]
                }
            ])
        } else {
            json!([
                { "role": "system", "content": system_instruction },
                {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": user_prompt },
                        { "type": "image_url", "image_url": { "url": data_url } }
                    ]
                }
            ])
        };
        obj.insert("messages".to_string(), messages_val);
        obj.insert("stream".to_string(), json!(false));
        if use_completion_tokens {
            obj.insert("max_completion_tokens".to_string(), json!(2048));
        } else {
            obj.insert("max_tokens".to_string(), json!(2048));
        }
        if include_temp {
            obj.insert("temperature".to_string(), json!(0.2));
        }
        if send_disable_thinking {
            obj.insert(
                "chat_template_kwargs".to_string(),
                json!({ "enable_thinking": false }),
            );
        }
        let body = Value::Object(obj);

        let mut req = client.post(&url).timeout(Duration::from_secs(120)).json(&body);
        if let Some(key) = api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                req = req.bearer_auth(trimmed);
            }
        }
        let resp = tokio::select! {
            _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
            r = req.send() => r.map_err(|e| GeminiCallError::Transient(format!("비전 API 연결 오류: {e}")))?,
        };
        if resp.status().is_success() {
            resp_opt = Some(resp);
            break;
        }
        let status = resp.status();
        let err_text = resp.text().await.unwrap_or_default();
        if status.as_u16() == 400 && attempt < 4 {
            let low = err_text.to_ascii_lowercase();
            let mut adjusted = false;
            if low.contains("max_tokens") && !use_completion_tokens {
                use_completion_tokens = true;
                adjusted = true;
            }
            if low.contains("temperature") && include_temp {
                include_temp = false;
                adjusted = true;
            }
            if (low.contains("chat_template_kwargs") || low.contains("enable_thinking"))
                && send_disable_thinking
            {
                send_disable_thinking = false;
                adjusted = true;
            }
            if (low.contains("system") || low.contains("role")) && !fold_system_into_user {
                fold_system_into_user = true;
                adjusted = true;
            }
            if adjusted {
                continue;
            }
        }
        return Err(classify_http_error(status, &err_text));
    }

    let resp = resp_opt.ok_or_else(|| GeminiCallError::Transient("응답 없음".to_string()))?;
    let val: Value = tokio::select! {
        _ = wait_for_cancel(cancel) => return Err(GeminiCallError::Cancelled),
        r = resp.json() => r.map_err(|e| GeminiCallError::Transient(format!("비전 응답 JSON 파싱 실패: {e}")))?,
    };
    let (raw, _) = extract_delta_content(&val);
    let mut filter = ThoughtTagFilter::default();
    let mut text = filter.push(&raw);
    text.push_str(&filter.flush());
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_delta_content_and_finish_reason() {
        let chunk = json!({
            "choices": [{
                "delta": { "content": "안녕하세요" },
                "finish_reason": null
            }]
        });
        assert_eq!(extract_delta_content(&chunk), ("안녕하세요".to_string(), None));

        let end = json!({
            "choices": [{
                "delta": {},
                "finish_reason": "content_filter"
            }]
        });
        assert_eq!(
            extract_delta_content(&end),
            (String::new(), Some("content_filter".to_string()))
        );
        assert_eq!(
            classify_openai_finish_reason(Some("content_filter")),
            FinishCategory::Censored
        );
        assert_eq!(
            classify_openai_finish_reason(Some("stop")),
            FinishCategory::Ok
        );
    }

    #[test]
    fn test_thought_tag_filter_strips_reasoning() {
        let mut f = ThoughtTagFilter::default();
        let a = f.push("<think>internal ");
        let b = f.push("step</think><main id=\"번역\">");
        let c = f.push("<p id=\"1\">번역</p></main>");
        let d = f.flush();
        assert_eq!(format!("{a}{b}{c}{d}"), "<main id=\"번역\"><p id=\"1\">번역</p></main>");
    }

    #[test]
    fn test_thought_tag_filter_handles_gemma_channel_split() {
        let mut f = ThoughtTagFilter::default();
        let a = f.push("앞<|channel>");
        let b = f.push("thought\nhidden reasoning<channel|>");
        let c = f.push("<main id=\"번역\"><p id=\"1\">안녕</p></main>");
        let d = f.flush();
        assert_eq!(
            format!("{a}{b}{c}{d}"),
            "앞<main id=\"번역\"><p id=\"1\">안녕</p></main>"
        );
    }
}
