use crate::ai::gemini::{call_gemini_vision, GeminiCallError};
use crate::ai::hardware::HardwareInfo;
use crate::ai::local_llm::{
    detect_llama_server_exe, resolve_active_model_path, resolve_mmproj_for_model, resolve_models_dir,
    scan_gguf_files, LocalServerManager,
};
use crate::ai::openai_compat::call_openai_vision;
use crate::models::{ApiProvider, AppConfig, TranslationProvider, WorkerEvent};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

const MIN_VISION_DIM: u32 = 120;
const MAX_VISION_DIM: u32 = 1536;
const JPEG_QUALITY: u8 = 85;

const VISION_SYSTEM_PROMPT: &str = "\
You are a Japanese-to-Korean translator for light-novel illustrations.
Read all meaningful Japanese text inside the image (speech bubbles, narration boxes, captions, signs, handwritten notes, chapter titles, character profiles).
Output ONLY the natural Korean translation, preserving reading order with clean line breaks.
Do NOT add explanations, Japanese text, romaji, furigana, markdown fences, or labels.
If the image has no meaningful Japanese text to translate (pure artwork, decorative border, page number, publisher logo, watermark, or tiny credit), output exactly: NO_TEXT";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionOutcome {
    Translated(String),
    NoText,
    Skipped(String),
}

pub fn prepare_image_for_vision(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let img = image::load_from_memory(bytes).ok()?;
    let w = img.width();
    let h = img.height();
    if w < MIN_VISION_DIM || h < MIN_VISION_DIM {
        return None;
    }

    let resized = if w > MAX_VISION_DIM || h > MAX_VISION_DIM {
        let scale = (MAX_VISION_DIM as f32 / w.max(h) as f32).min(1.0);
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        img.resize_exact(nw, nh, FilterType::Triangle)
    } else {
        img
    };

    let rgb = resized.to_rgb8();
    let mut buf = Cursor::new(Vec::new());
    let mut encoder = JpegEncoder::new_with_quality(&mut buf, JPEG_QUALITY);
    encoder.encode_image(&rgb).ok()?;
    Some(BASE64.encode(buf.into_inner()))
}

pub fn parse_vision_response(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unfenced = if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest
            .find('\n')
            .map(|idx| &rest[idx + 1..])
            .unwrap_or(rest);
        after_lang
            .strip_suffix("```")
            .unwrap_or(after_lang)
            .trim()
    } else {
        trimmed
    };

    let normalized_marker = unfenced
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '.' | '[' | ']' | '(' | ')')
        })
        .to_ascii_uppercase();
    if normalized_marker.is_empty()
        || normalized_marker == "NO_TEXT"
        || normalized_marker == "NO TEXT"
        || normalized_marker == "텍스트 없음"
        || normalized_marker == "번역할 텍스트 없음"
    {
        return None;
    }

    let mut lines: Vec<&str> = Vec::new();
    let mut blank_run = 0usize;
    for line in unfenced.lines() {
        let l = line.trim();
        if l.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push("");
            }
        } else {
            blank_run = 0;
            lines.push(l);
        }
    }
    while lines.last() == Some(&"") {
        lines.pop();
    }
    let out = lines.join("\n").trim().to_string();
    if out.is_empty() || out.eq_ignore_ascii_case("NO_TEXT") {
        None
    } else {
        Some(out)
    }
}

fn build_vision_user_prompt(glossary_note: &str) -> String {
    let note = glossary_note.trim();
    if note.is_empty() {
        "Translate any meaningful Japanese text in this illustration into Korean, or output NO_TEXT.".to_string()
    } else {
        let capped: String = note.chars().take(1200).collect();
        format!(
            "Glossary hint:\n{capped}\n\nTranslate any meaningful Japanese text in this illustration into Korean, or output NO_TEXT."
        )
    }
}

fn is_vision_unsupported_err(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    low.contains("mmproj")
        || low.contains("multimodal")
        || low.contains("vision")
        || low.contains("image input")
        || low.contains("image_url")
        || low.contains("does not support image")
        || low.contains("not support images")
        || low.contains("unsupported media")
        || (low.contains("http 400") && low.contains("image"))
        || (low.contains("http 501") && low.contains("image"))
}

fn err_to_string(err: GeminiCallError) -> String {
    match err {
        GeminiCallError::Cancelled => "취소됨".to_string(),
        GeminiCallError::TtftTimeout => "응답 시간 초과".to_string(),
        GeminiCallError::DailyQuota(m)
        | GeminiCallError::RateLimited(m)
        | GeminiCallError::Transient(m)
        | GeminiCallError::Fatal(m) => m,
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_illustration_text(
    cfg: &AppConfig,
    client: &reqwest::Client,
    local_server: &LocalServerManager,
    hw: &HardwareInfo,
    image_bytes: &[u8],
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
) -> Result<VisionOutcome, String> {
    let Some(jpeg_b64) = prepare_image_for_vision(image_bytes) else {
        return Ok(VisionOutcome::Skipped(
            "작거나 디코딩할 수 없는 이미지".to_string(),
        ));
    };
    let user_prompt = build_vision_user_prompt(&cfg.user_note);

    let raw_res: Result<String, GeminiCallError> = match cfg.translation_provider {
        TranslationProvider::Api => match cfg.api_provider {
            ApiProvider::Gemini => {
                let profiles = cfg.active_model_profiles();
                if profiles.is_empty() {
                    return Err("활성화된 Gemini 모델이 없습니다.".to_string());
                }
                let api_key = cfg
                    .api_keys
                    .first()
                    .ok_or_else(|| "등록된 Gemini API 키가 없습니다.".to_string())?;
                let mut last_err = None;
                let mut got = None;
                for profile in profiles.iter().take(3) {
                    match call_gemini_vision(
                        client,
                        api_key,
                        &profile.id,
                        VISION_SYSTEM_PROMPT,
                        &user_prompt,
                        &jpeg_b64,
                        cancel,
                    )
                    .await
                    {
                        Ok(t) => {
                            got = Some(t);
                            break;
                        }
                        Err(GeminiCallError::Cancelled) => return Err("취소됨".to_string()),
                        Err(e) => last_err = Some(e),
                    }
                }
                match got {
                    Some(t) => Ok(t),
                    None => Err(last_err.unwrap_or_else(|| {
                        GeminiCallError::Fatal("비전 모델 호출 실패".to_string())
                    })),
                }
            }
            ApiProvider::ChatGpt => {
                let api_key = cfg
                    .openai
                    .api_keys
                    .first()
                    .ok_or_else(|| "등록된 OpenAI API 키가 없습니다.".to_string())?;
                call_openai_vision(
                    client,
                    &cfg.openai.base_url,
                    Some(api_key.as_str()),
                    &cfg.openai.model,
                    VISION_SYSTEM_PROMPT,
                    &user_prompt,
                    &jpeg_b64,
                    false,
                    cancel,
                )
                .await
            }
        },
        TranslationProvider::Local => {
            let (url, model) = if cfg.local.use_external_server {
                let u = cfg.local.external_server_url.trim().to_string();
                let m = cfg.local.external_model_name.trim().to_string();
                if u.is_empty() || m.is_empty() {
                    return Err("외부 로컬 서버 URL과 모델명을 입력하세요.".to_string());
                }
                (u, m)
            } else {
                let exe_path = detect_llama_server_exe(&cfg.local.llama_server_path)
                    .ok_or_else(|| "llama-server.exe를 찾지 못했습니다.".to_string())?;
                let scanned = scan_gguf_files(&resolve_models_dir(&cfg.local));
                let active_res = resolve_active_model_path(&cfg.local, &scanned);
                let (path, label, is_moe, size_gb) = if let Some(v) = active_res {
                    v
                } else if let Some((_, p, lbl, _)) = local_server.active_loaded_endpoint().await {
                    let sz = std::fs::metadata(&p)
                        .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                        .unwrap_or(6.0);
                    let low = lbl.to_ascii_lowercase();
                    (p, lbl, low.contains("a4b") || low.contains("moe"), sz)
                } else {
                    return Err("선택된 로컬 GGUF 모델 파일이 없습니다.".to_string());
                };
                let expected_mmproj = resolve_mmproj_for_model(&cfg.local, &path, &scanned);
                if expected_mmproj.is_none() {
                    return Ok(VisionOutcome::Skipped(
                        "선택된 로컬 모델에 비전 프로젝터(mmproj)가 없습니다. Gemma 4 (E4B/12B/26B/31B)를 사용하세요."
                            .to_string(),
                    ));
                }
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                        expected_mmproj.as_deref(),
                    )
                    .await
                {
                    p
                } else {
                    local_server
                        .load_model(
                            &cfg.local,
                            hw,
                            path,
                            label,
                            is_moe,
                            size_gb,
                            cancel.clone(),
                            tx.clone(),
                            repaint.clone(),
                        )
                        .await?
                        .0
                };
                (format!("http://127.0.0.1:{port}/v1"), "local".to_string())
            };
            call_openai_vision(
                client,
                &url,
                None,
                &model,
                VISION_SYSTEM_PROMPT,
                &user_prompt,
                &jpeg_b64,
                true,
                cancel,
            )
            .await
        }
        TranslationProvider::Cli => {
            return Ok(VisionOutcome::Skipped(
                "CLI 모드는 삽화 비전 번역을 건너뜁니다.".to_string(),
            ));
        }
    };

    match raw_res {
        Ok(text) => match parse_vision_response(&text) {
            Some(ko) => Ok(VisionOutcome::Translated(ko)),
            None => Ok(VisionOutcome::NoText),
        },
        Err(GeminiCallError::Cancelled) => Err("취소됨".to_string()),
        Err(err) => {
            let msg = err_to_string(err);
            if cfg.translation_provider == TranslationProvider::Local
                && is_vision_unsupported_err(&msg)
            {
                Ok(VisionOutcome::Skipped(
                    "로컬 모델이 이미지 입력(mmproj)을 지원하지 않습니다.".to_string(),
                ))
            } else {
                Err(msg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};

    fn make_png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut cursor = Cursor::new(Vec::new());
        img.write_to(&mut cursor, ImageFormat::Png).unwrap();
        cursor.into_inner()
    }

    #[test]
    fn test_prepare_image_skips_tiny_and_resizes_large() {
        assert!(prepare_image_for_vision(&[]).is_none());
        assert!(prepare_image_for_vision(&make_png(64, 64)).is_none());
        assert!(prepare_image_for_vision(&make_png(200, 80)).is_none());

        let large_b64 = prepare_image_for_vision(&make_png(2000, 1000)).expect("resized jpeg");
        let decoded = BASE64.decode(large_b64).expect("valid base64");
        let re_img = image::load_from_memory(&decoded).expect("valid jpeg bytes");
        assert!(re_img.width() <= MAX_VISION_DIM);
        assert!(re_img.height() <= MAX_VISION_DIM);
        assert_eq!(re_img.width(), 1536);
        assert_eq!(re_img.height(), 768);
    }

    #[test]
    fn test_parse_vision_response_handles_no_text_and_fences() {
        assert_eq!(parse_vision_response(""), None);
        assert_eq!(parse_vision_response("NO_TEXT"), None);
        assert_eq!(parse_vision_response("  `no_text.`  "), None);
        assert_eq!(
            parse_vision_response("```\n첫 줄 번역\n\n\n둘째 줄 번역\n```"),
            Some("첫 줄 번역\n\n둘째 줄 번역".to_string())
        );
    }
}
