use crate::ai::cli_runner::{call_cli_stream, detect_cli_binary};
use crate::ai::engine::{
    apply_quote_style, build_translation_prompt, clean_ruby_and_parens, compress_repetition,
    estimate_tokens, is_obviously_untranslated, line_tokens, should_use_prefill, ModelKeyBlacklist,
    SkipArray, StreamLineEvent, XmlLineStreamParser, BYPASS_STAGES,
};
use crate::ai::gemini::{build_http_client, call_gemini_stream, FinishCategory, GeminiCallError};
use crate::ai::hardware::HardwareInfo;
use crate::ai::local_llm::{
    detect_llama_server_exe, resolve_active_model_path, resolve_models_dir, scan_gguf_files,
    LocalServerManager,
};
use crate::ai::openai_compat::call_openai_compat_stream;
use crate::ai::rate_limit::KeyPool;
use crate::epub::save_epub;
use crate::models::{
    ApiProvider, AppConfig, BilingualSaveMode, ChapterElement, EpubDocument, LogLevel,
    ModelProfile, SentenceStatus, TranslationProvider, WorkerEvent,
};
use crate::session::{delete_checkpoint, save_checkpoint};
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

pub enum ManualAction {
    Input { sent_id: String, text: String },
    Retry { sent_id: String },
}

struct TokenSpeedMeter {
    first_delta_at: Option<Instant>,
    last_emit_at: Instant,
    acc_tokens: f64,
}

impl TokenSpeedMeter {
    fn new() -> Self {
        Self {
            first_delta_at: None,
            last_emit_at: Instant::now(),
            acc_tokens: 0.0,
        }
    }

    fn on_delta(
        &mut self,
        delta: &str,
        tx: &UnboundedSender<WorkerEvent>,
        repaint: &egui::Context,
    ) {
        if delta.is_empty() {
            return;
        }
        let now = Instant::now();
        let start = *self.first_delta_at.get_or_insert(now);
        self.acc_tokens += estimate_tokens(delta);
        let elapsed = now.duration_since(start).as_secs_f64();
        if elapsed >= 0.15 && now.duration_since(self.last_emit_at) >= Duration::from_millis(250) {
            self.last_emit_at = now;
            let _ = tx.send(WorkerEvent::TokenSpeed(Some((self.acc_tokens / elapsed) as f32)));
            repaint.request_repaint();
        }
    }

    fn finish_batch(&self, tx: &UnboundedSender<WorkerEvent>, repaint: &egui::Context) {
        let Some(start) = self.first_delta_at else {
            return;
        };
        let elapsed = start.elapsed().as_secs_f64();
        if self.acc_tokens > 0.0 && elapsed >= 0.05 {
            let _ = tx.send(WorkerEvent::TokenSpeed(Some((self.acc_tokens / elapsed) as f32)));
            repaint.request_repaint();
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn retranslate_single_sentence(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<EpubDocument>>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    filename: String,
    sent_id: String,
    temp_boost: f32,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) -> Result<String, String> {
    let (original, prev_pairs, lookahead) = {
        let doc = doc_lock.read().unwrap();
        let ch = doc
            .chapters
            .iter()
            .find(|c| c.filename == filename)
            .ok_or_else(|| format!("챕터를 찾지 못했습니다: {filename}"))?;
        let flat: Vec<(String, String, Option<String>)> = ch
            .elements
            .iter()
            .filter_map(|el| match el {
                ChapterElement::Text(p) => Some(p.sentences.iter()),
                ChapterElement::Image { .. } => None,
            })
            .flatten()
            .map(|s| {
                let done = if s.status == SentenceStatus::Completed && !s.trans.is_empty() {
                    Some(s.trans.clone())
                } else {
                    None
                };
                (s.sent_id.clone(), s.orig_ai_html.clone(), done)
            })
            .collect();
        let pos = flat
            .iter()
            .position(|(sid, _, _)| sid == &sent_id)
            .ok_or_else(|| format!("문장을 찾지 못했습니다: {sent_id}"))?;
        let orig = flat[pos].1.clone();

        let mut prev = Vec::new();
        for (_, o, t_opt) in flat[..pos].iter().rev() {
            if let Some(t) = t_opt {
                prev.push((compress_repetition(o), t.clone()));
                if prev.len() >= 2 {
                    break;
                }
            }
        }
        prev.reverse();

        let mut next = Vec::new();
        for (_, o, _) in flat[pos + 1..].iter() {
            if o.trim().is_empty() {
                continue;
            }
            next.push(compress_repetition(o));
            if next.len() >= 2 {
                break;
            }
        }
        (orig, prev, next)
    };

    let compressed_orig = compress_repetition(&original);
    let (messages, ctx_cnt) = build_translation_prompt(
        &cfg.user_note,
        &cfg.style,
        &prev_pairs,
        &[compressed_orig],
        &lookahead,
        false,
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let mut parser = XmlLineStreamParser::new(ctx_cnt);
    let mut parsed: Option<String> = None;

    let call_res: Result<(), String> = match cfg.translation_provider {
        TranslationProvider::Api => match cfg.api_provider {
            ApiProvider::Gemini => {
                let profile = cfg
                    .active_model_profiles()
                    .into_iter()
                    .next()
                    .ok_or_else(|| "활성화된 Gemini 모델이 없습니다.".to_string())?;
                let api_key = cfg
                    .api_keys
                    .first()
                    .cloned()
                    .ok_or_else(|| "등록된 Gemini API 키가 없습니다.".to_string())?;
                let client = build_http_client()?;
                let temp = (profile.base_temp + temp_boost).min(1.5);
                let thinking_opt = if profile.thinking_level.eq_ignore_ascii_case("default") {
                    None
                } else {
                    Some(profile.thinking_level.as_str())
                };
                call_gemini_stream(
                    &client,
                    &api_key,
                    &profile.id,
                    &messages,
                    false,
                    Some(temp),
                    profile.top_p,
                    thinking_opt,
                    2048,
                    None,
                    &cancel,
                    |delta| {
                        for ev in parser.feed_chunk(delta) {
                            if let StreamLineEvent::Translated { text, .. } = ev {
                                if parsed.is_none() {
                                    parsed = Some(text);
                                }
                            }
                        }
                        true
                    },
                    |_| {},
                )
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}"))
            }
            ApiProvider::ChatGpt => {
                let api_key = cfg
                    .openai
                    .api_keys
                    .first()
                    .cloned()
                    .ok_or_else(|| "등록된 OpenAI API 키가 없습니다.".to_string())?;
                let client = build_http_client()?;
                let temp = (cfg.openai.base_temp + temp_boost).min(1.5);
                call_openai_compat_stream(
                    &client,
                    &cfg.openai.base_url,
                    Some(&api_key),
                    &cfg.openai.model,
                    &messages,
                    false,
                    Some(temp),
                    2048,
                    false,
                    None,
                    &cancel,
                    |delta| {
                        for ev in parser.feed_chunk(delta) {
                            if let StreamLineEvent::Translated { text, .. } = ev {
                                if parsed.is_none() {
                                    parsed = Some(text);
                                }
                            }
                        }
                        true
                    },
                    |_| {},
                )
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}"))
            }
        },
        TranslationProvider::Local => {
            let client = build_http_client()?;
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
                let (path, label, is_moe, size_gb) =
                    resolve_active_model_path(&cfg.local, &scanned)
                        .ok_or_else(|| "선택된 로컬 GGUF 모델 파일이 없습니다.".to_string())?;
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                    )
                    .await
                {
                    p
                } else {
                    local_server
                        .load_model(
                            &cfg.local,
                            &hw,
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
            let temp = (cfg.local.temperature + temp_boost).min(1.2);
            call_openai_compat_stream(
                &client,
                &url,
                None,
                &model,
                &messages,
                false,
                Some(temp),
                2048,
                true,
                None,
                &cancel,
                |delta| {
                    for ev in parser.feed_chunk(delta) {
                        if let StreamLineEvent::Translated { text, .. } = ev {
                            if parsed.is_none() {
                                parsed = Some(text);
                            }
                        }
                    }
                    true
                },
                |_| {},
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
        }
        TranslationProvider::Cli => {
            let tool = cfg.cli.tool;
            if detect_cli_binary(tool, cfg.cli.path_for(tool)).is_none() {
                return Err(format!("{} 실행 파일을 찾지 못했습니다.", tool.label()));
            }
            let model = cfg.cli.model_for(tool);
            let effort = cfg.cli.effort_for(tool, model);
            call_cli_stream(
                tool,
                cfg.cli.path_for(tool),
                model,
                &effort,
                &messages,
                cfg.cli.timeout_secs,
                &cancel,
                |delta| {
                    for ev in parser.feed_chunk(delta) {
                        if let StreamLineEvent::Translated { text, .. } = ev {
                            if parsed.is_none() {
                                parsed = Some(text);
                            }
                        }
                    }
                    true
                },
            )
            .await
            .map(|out| {
                if out.input_tokens > 0 || out.output_tokens > 0 {
                    let _ = tx.send(WorkerEvent::CliTokensRecorded {
                        tool,
                        input_tokens: out.input_tokens,
                        output_tokens: out.output_tokens,
                    });
                }
            })
            .map_err(|e| format!("{e:?}"))
        }
    };

    call_res?;
    if parsed.is_none() {
        for ev in parser.finish() {
            if let StreamLineEvent::Translated { text, .. } = ev {
                parsed = Some(text);
                break;
            }
        }
    }
    let raw = parsed.ok_or_else(|| "응답에서 번역 줄을 파싱하지 못했습니다.".to_string())?;
    let cleaned = apply_quote_style(&clean_ruby_and_parens(&raw), cfg.style.convert_quotes);
    if cleaned.trim().is_empty() || is_obviously_untranslated(&original, &cleaned) {
        return Err("미번역 또는 불완전한 응답이 반환되었습니다.".to_string());
    }
    Ok(cleaned)
}

#[derive(Debug, Clone)]
pub(crate) struct SentenceWorkItem {
    pub filename: String,
    pub sent_id: String,
    pub original: String,
    pub idx_in_chapter: usize,
    pub total_in_chapter: usize,
}

#[derive(Debug, Clone)]
struct DeferredRetryItem {
    filename: String,
    sent_id: String,
    original: String,
}

fn compute_retry_temp(profile: &ModelProfile, stage_idx: usize) -> Option<f32> {
    if stage_idx == 0 {
        if (profile.base_temp - 1.0).abs() < 0.005 {
            None
        } else {
            Some(profile.base_temp)
        }
    } else {
        let dyn_var = profile.retry_temp + (0.05 * stage_idx as f32);
        let min_t = (profile.base_temp - dyn_var).max(0.0);
        let max_t = (profile.base_temp + dyn_var).min(1.5);
        if (max_t - min_t).abs() < f32::EPSILON {
            Some(min_t)
        } else {
            let v: f32 = rand::thread_rng().gen_range(min_t..=max_t);
            Some((v * 100.0).round() / 100.0)
        }
    }
}

fn ttft_timeout_for_model(
    _model_id: &str,
    _thinking_level: Option<&str>,
    _approx_tokens: f64,
) -> Duration {
    Duration::from_secs(10)
}

fn count_unblocked_pairs(
    models: &[ModelProfile],
    keys: &[String],
    blacklist: &mut ModelKeyBlacklist,
) -> usize {
    let mut cnt = 0usize;
    for m in models {
        for k in keys {
            if !blacklist.is_blocked(k, &m.id) {
                cnt += 1;
            }
        }
    }
    cnt
}

fn has_recoverable_candidate(
    models: &[ModelProfile],
    keys: &[String],
    blacklist: &mut ModelKeyBlacklist,
) -> bool {
    for m in models {
        for k in keys {
            if !blacklist.is_hourly_blocked(k, &m.id) && !blacklist.is_rate_limited(k, &m.id) {
                return true;
            }
        }
    }
    false
}

fn ordered_models_for_turn(active: &[ModelProfile], censored_ever: bool) -> Vec<ModelProfile> {
    if !censored_ever {
        return active.to_vec();
    }
    let mut resilient = Vec::new();
    let mut rest = Vec::new();
    for m in active {
        if m.censor_resilient {
            resilient.push(m.clone());
        } else {
            rest.push(m.clone());
        }
    }
    resilient.extend(rest);
    resilient
}

fn is_lite_model(m: &ModelProfile) -> bool {
    m.prefer_for_nouns || m.id.to_ascii_lowercase().contains("lite")
}

fn ordered_models_lite_first(active: &[ModelProfile], censored_ever: bool) -> Vec<ModelProfile> {
    let base = ordered_models_for_turn(active, censored_ever);
    let mut lite = Vec::new();
    let mut rest = Vec::new();
    for m in base {
        if is_lite_model(&m) {
            lite.push(m);
        } else {
            rest.push(m);
        }
    }
    lite.extend(rest);
    lite
}

fn select_next_model_and_key(
    ordered_models: &[ModelProfile],
    key_pool: &mut KeyPool,
    blacklist: &mut ModelKeyBlacklist,
) -> Option<(ModelProfile, usize, String, Duration, usize)> {
    let keys = key_pool.keys_snapshot();
    let total_avail = count_unblocked_pairs(ordered_models, &keys, blacklist);
    if total_avail == 0 {
        return None;
    }
    for profile in ordered_models {
        if let Some((key_idx, key, wait)) =
            key_pool.reserve_next_key_filtered(Instant::now(), |k| {
                !blacklist.is_blocked(k, &profile.id)
            })
        {
            return Some((profile.clone(), key_idx, key, wait, total_avail));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub async fn run_translation_pipeline(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<EpubDocument>>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    manual_rx: &mut UnboundedReceiver<ManualAction>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    if cfg.translation_provider != TranslationProvider::Api
        || cfg.api_provider != ApiProvider::Gemini
    {
        run_generic_backend_pipeline(
            cfg,
            doc_lock,
            local_server,
            hw,
            cancel,
            manual_rx,
            tx,
            repaint,
        )
        .await;
        return;
    }

    let emit = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };

    let active_models = cfg.active_model_profiles();
    if active_models.is_empty() {
        emit(
            LogLevel::Error,
            "설정 탭에서 활성화된 AI 모델이 없습니다.".to_string(),
        );
        let _ = tx.send(WorkerEvent::TranslationFinished {
            output_path: None,
            cancelled: false,
            error: Some("활성 모델 없음".to_string()),
        });
        repaint.request_repaint();
        return;
    }
    if cfg.api_keys.is_empty() {
        emit(LogLevel::Error, "등록된 API 키가 없습니다.".to_string());
        let _ = tx.send(WorkerEvent::TranslationFinished {
            output_path: None,
            cancelled: false,
            error: Some("API 키 없음".to_string()),
        });
        repaint.request_repaint();
        return;
    }

    let (source_path, all_items) = {
        let doc = doc_lock.read().unwrap();
        let mut items = Vec::new();
        for ch in &doc.chapters {
            let raw_items: Vec<(String, String)> = ch
                .elements
                .iter()
                .filter_map(|el| match el {
                    ChapterElement::Text(p) => Some(p.sentences.iter()),
                    ChapterElement::Image { .. } => None,
                })
                .flatten()
                .map(|s| (s.sent_id.clone(), s.orig_ai_html.clone()))
                .collect();
            let ch_total = raw_items.len();
            for (i, (sent_id, original)) in raw_items.into_iter().enumerate() {
                items.push(SentenceWorkItem {
                    filename: ch.filename.clone(),
                    sent_id,
                    original,
                    idx_in_chapter: i + 1,
                    total_in_chapter: ch_total,
                });
            }
        }
        (doc.source_path.clone(), items)
    };

    let output_path = derive_translated_path(&source_path);
    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            emit(LogLevel::Error, format!("클라이언트 초기화 실패: {e}"));
            let _ = tx.send(WorkerEvent::TranslationFinished {
                output_path: None,
                cancelled: false,
                error: Some(e),
            });
            repaint.request_repaint();
            return;
        }
    };

    let total_lines = all_items.len();
    let preprocessed_originals: Vec<String> = all_items
        .iter()
        .map(|it| compress_repetition(&it.original))
        .collect();
    let line_weights: Vec<f64> = all_items
        .iter()
        .map(|it| line_tokens(&it.original))
        .collect();
    let total_weight: f64 = line_weights.iter().sum();

    let mut skip = SkipArray::new(total_lines);
    let mut done_lines = 0usize;
    let mut done_weight = 0.0_f64;

    {
        let mut doc = doc_lock.write().unwrap();
        for (idx, item) in all_items.iter().enumerate() {
            if find_completed_sentence(&doc, &item.filename, &item.sent_id).is_some() {
                skip.mark_done(idx);
                done_lines += 1;
                done_weight += line_weights[idx];
            } else if !item.original.chars().any(|c| c.is_alphanumeric()) {
                let replaced = apply_quote_style(&item.original, cfg.style.convert_quotes);
                doc.update_sentence(&item.filename, &item.sent_id, replaced, false);
                skip.mark_done(idx);
                done_lines += 1;
                done_weight += line_weights[idx];
            }
        }
    }

    let model_ids: Vec<&str> = active_models.iter().map(|m| m.id.as_str()).collect();
    emit(
        LogLevel::Info,
        format!(
            "\n[1단계] 고속 토큰 청킹 번역을 시작합니다 (총 {total_lines}줄 · 완료 {done_lines}줄 · 모델: {})",
            model_ids.join(" → ")
        ),
    );

    let mut key_pool = KeyPool::new(cfg.api_keys.clone(), cfg.api_cooldown_secs);
    let mut blacklist = ModelKeyBlacklist::load_default();
    let mut deferred_retry: Vec<DeferredRetryItem> = Vec::new();
    let mut deferred_manual: Vec<DeferredRetryItem> = Vec::new();

    let mut stage_idx = 0usize;
    let mut censored_ever = false;
    let mut line_attempts = vec![0u8; total_lines];
    let mut batch_num = 0usize;
    let mut session_reset_rounds = 0usize;

    while !skip.is_all_done() && !cancel.load(Ordering::Relaxed) {
        let next_is_retry = skip
            .first_pending()
            .map(|idx| line_attempts[idx] > 0)
            .unwrap_or(false);
        let ordered = if next_is_retry {
            ordered_models_lite_first(&active_models, censored_ever)
        } else {
            ordered_models_for_turn(&active_models, censored_ever)
        };
        let Some((profile, key_idx, api_key, wait, avail_pairs)) =
            select_next_model_and_key(&ordered, &mut key_pool, &mut blacklist)
        else {
            let keys = key_pool.keys_snapshot();
            if has_recoverable_candidate(&ordered, &keys, &mut blacklist)
                && session_reset_rounds < 4
            {
                session_reset_rounds += 1;
                blacklist.clear_session_failures();
                emit(
                    LogLevel::Warning,
                    format!(
                        "[대기] 모든 가용 키·모델이 일시 제한되어 6초 후 재시도합니다... ({session_reset_rounds}/4)"
                    ),
                );
                if sleep_cancelable(Duration::from_secs(6), &cancel).await {
                    break;
                }
                continue;
            }
            emit(
                LogLevel::Error,
                "[중단] 사용 가능한 API 키·모델 조합이 모두 소진되어 남은 문장을 복구 큐로 넘깁니다."
                    .to_string(),
            );
            break;
        };

        if !wait.is_zero() {
            emit(
                LogLevel::Debug,
                format!("API 호출 간격 조절 중 ({:.2}초)...", wait.as_secs_f32()),
            );
            if sleep_cancelable(wait, &cancel).await {
                break;
            }
        }

        let stage = &BYPASS_STAGES[stage_idx];
        let stage_cap = if stage_idx == 0 {
            profile.max_chunk_tokens
        } else {
            stage.max_tokens.min(profile.max_chunk_tokens)
        };
        let chunk = if next_is_retry {
            skip.build_chunk_filtered(
                &preprocessed_originals,
                stage_cap.min(4096),
                |idx| line_attempts[idx] > 0,
            )
        } else {
            skip.build_chunk(&preprocessed_originals, stage_cap)
        };
        if chunk.is_empty() {
            break;
        }
        batch_num += 1;

        // Collect previous translated context lines (chronological) and lookahead source-only lines
        let first_idx = chunk[0].0;
        let last_idx = chunk.last().map(|&(i, _)| i).unwrap_or(first_idx);
        let context_pairs = collect_prev_context(
            &doc_lock,
            &all_items,
            &preprocessed_originals,
            first_idx,
            cfg.prev_context_lines,
        );
        let lookahead_lines =
            collect_lookahead_lines(&preprocessed_originals, last_idx, cfg.next_context_lines);

        let batch_lines: Vec<String> = chunk.iter().map(|(_, s)| s.clone()).collect();
        let thinking_opt = if profile.thinking_level.eq_ignore_ascii_case("default") {
            None
        } else {
            Some(profile.thinking_level.as_str())
        };
        let use_prefill = should_use_prefill(&profile.id, thinking_opt);
        let (messages, ctx_cnt) = build_translation_prompt(
            &cfg.user_note,
            &cfg.style,
            &context_pairs,
            &batch_lines,
            &lookahead_lines,
            use_prefill,
        );
        let call_temp = compute_retry_temp(&profile, stage_idx);

        let approx_tokens: f64 = chunk.iter().map(|&(idx, _)| line_weights[idx]).sum();
        let ttft_opt = if stage.stream && avail_pairs > 1 {
            Some(ttft_timeout_for_model(
                &profile.id,
                thinking_opt,
                approx_tokens,
            ))
        } else {
            None
        };
        let stage_tag = if stage_idx > 0 {
            format!(" · 검열 우회 {stage_idx}단계(비스트리밍)")
        } else if next_is_retry {
            " · 누락 재시도(Lite 우선)".to_string()
        } else {
            String::new()
        };
        emit(
            LogLevel::Info,
            format!(
                "\n[배치 {batch_num}] {} · {}줄 (약 {:.0}토큰) · Key {}/{}{stage_tag}",
                profile.id,
                chunk.len(),
                approx_tokens,
                key_idx,
                key_pool.len()
            ),
        );
        emit(LogLevel::Info, "-".repeat(40));

        let mut parser = XmlLineStreamParser::new(ctx_cnt);
        let mut completed_in_call = 0usize;
        let mut seq_cursor = 0usize;
        let mut completed_indices: HashSet<usize> = HashSet::new();
        let mut touched_files: HashSet<String> = HashSet::new();

        let apply_parsed_events = |events: Vec<StreamLineEvent>,
                                   completed_in_call: &mut usize,
                                   seq_cursor: &mut usize,
                                   completed_indices: &mut HashSet<usize>,
                                   touched_files: &mut HashSet<String>,
                                   skip: &mut SkipArray,
                                   done_lines: &mut usize,
                                   done_weight: &mut f64|
         -> bool {
            for ev in events {
                match ev {
                    StreamLineEvent::ChapterSeparator => return false,
                    StreamLineEvent::Translated { rel_idx, text } => {
                        let slot = match rel_idx {
                            Some(r) => {
                                *seq_cursor = r.saturating_add(1);
                                r
                            }
                            None => {
                                while *seq_cursor < chunk.len()
                                    && completed_indices.contains(&chunk[*seq_cursor].0)
                                {
                                    *seq_cursor += 1;
                                }
                                let r = *seq_cursor;
                                *seq_cursor += 1;
                                r
                            }
                        };
                        let Some(&(global_idx, _)) = chunk.get(slot) else {
                            continue;
                        };
                        if completed_indices.contains(&global_idx) {
                            continue;
                        }
                        let item = &all_items[global_idx];
                        let cleaned =
                            apply_quote_style(&clean_ruby_and_parens(&text), cfg.style.convert_quotes);
                        if is_obviously_untranslated(&item.original, &cleaned) {
                            continue;
                        }

                        skip.mark_done(global_idx);
                        completed_indices.insert(global_idx);
                        *completed_in_call += 1;
                        *done_lines += 1;
                        *done_weight += line_weights[global_idx];
                        touched_files.insert(item.filename.clone());

                        {
                            let mut doc = doc_lock.write().unwrap();
                            doc.update_sentence(&item.filename, &item.sent_id, cleaned.clone(), false);
                        }

                        let idx_str = format!("[{}/{}]", item.idx_in_chapter, item.total_in_chapter);
                        let pad = " ".repeat(idx_str.len());
                        let _ = tx.send(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("{idx_str} [원문] {}", item.original),
                        });
                        let _ = tx.send(WorkerEvent::Log {
                            level: LogLevel::Success,
                            text: format!("{pad} [번역] {cleaned}"),
                        });
                        let _ = tx.send(WorkerEvent::SentenceRealtime {
                            filename: item.filename.clone(),
                            sent_id: item.sent_id.clone(),
                        });

                        if (*completed_in_call).is_multiple_of(25) {
                            save_doc_checkpoint(&doc_lock, &source_path);
                            let pct = if total_weight > 0.0 {
                                (*done_weight / total_weight) as f32 * 0.80
                            } else {
                                0.0
                            };
                            let _ = tx.send(WorkerEvent::TranslationProgress(pct.clamp(0.0, 0.80)));
                        }
                        repaint.request_repaint();
                    }
                }
            }
            true
        };

        let mut speed_meter = TokenSpeedMeter::new();
        let call_res = call_gemini_stream(
            &client,
            &api_key,
            &profile.id,
            &messages,
            stage.stream,
            call_temp,
            profile.top_p,
            thinking_opt,
            65536,
            ttft_opt,
            &cancel,
            |delta| {
                speed_meter.on_delta(delta, &tx, &repaint);
                let events = parser.feed_chunk(delta);
                apply_parsed_events(
                    events,
                    &mut completed_in_call,
                    &mut seq_cursor,
                    &mut completed_indices,
                    &mut touched_files,
                    &mut skip,
                    &mut done_lines,
                    &mut done_weight,
                )
            },
            |dbg_msg| {
                let _ = tx.send(WorkerEvent::Log {
                    level: LogLevel::Debug,
                    text: dbg_msg,
                });
                repaint.request_repaint();
            },
        )
        .await;
        speed_meter.finish_batch(&tx, &repaint);

        let stream_finished_cleanly = matches!(
            &call_res,
            Ok(res)
                if res.category == FinishCategory::Ok
                    && res.finish_reason.eq_ignore_ascii_case("STOP")
        );
        if stream_finished_cleanly {
            let tail_events = parser.finish();
            if !tail_events.is_empty() {
                apply_parsed_events(
                    tail_events,
                    &mut completed_in_call,
                    &mut seq_cursor,
                    &mut completed_indices,
                    &mut touched_files,
                    &mut skip,
                    &mut done_lines,
                    &mut done_weight,
                );
            }
        }

        if completed_in_call > 0 {
            save_doc_checkpoint(&doc_lock, &source_path);
            for fname in &touched_files {
                let _ = tx.send(WorkerEvent::ChapterUpdated(fname.clone()));
            }
            let pct = if total_weight > 0.0 {
                (done_weight / total_weight) as f32 * 0.80
            } else {
                0.80
            };
            let _ = tx.send(WorkerEvent::TranslationProgress(pct.clamp(0.0, 0.80)));
            repaint.request_repaint();
        }

        match call_res {
            Ok(res) => match res.category {
                FinishCategory::Ok => {
                    session_reset_rounds = 0;
                    stage_idx = 0;
                    for &(global_idx, _) in &chunk {
                        if !completed_indices.contains(&global_idx) {
                            line_attempts[global_idx] = line_attempts[global_idx].saturating_add(1);
                            if line_attempts[global_idx] >= 3 {
                                let it = &all_items[global_idx];
                                let preview: String = it.original.chars().take(20).collect();
                                emit(
                                    LogLevel::Warning,
                                    format!(" └─ 3회 누락/미번역 → 2단계 복구 큐 이동: {preview}..."),
                                );
                                deferred_retry.push(DeferredRetryItem {
                                    filename: it.filename.clone(),
                                    sent_id: it.sent_id.clone(),
                                    original: it.original.clone(),
                                });
                                skip.mark_done(global_idx);
                            }
                        }
                    }
                    if completed_in_call == 0 {
                        blacklist.mark_session_failed(&api_key, &profile.id);
                    }
                }
                FinishCategory::Censored => {
                    censored_ever = true;
                    let can_step_down = stage_idx + 1 < BYPASS_STAGES.len()
                        && completed_in_call < BYPASS_STAGES[stage_idx + 1].max_tokens
                        && (profile.censor_resilient || active_models.len() == 1);
                    if can_step_down {
                        stage_idx += 1;
                        emit(
                            LogLevel::Warning,
                            format!(
                                "[검열 감지 ({})] 우회 {stage_idx}단계(최대 {}토큰 · 비스트리밍)로 축소 재시도합니다.",
                                res.finish_reason, BYPASS_STAGES[stage_idx].max_tokens
                            ),
                        );
                    } else if stage_idx + 1 >= BYPASS_STAGES.len()
                        && avail_pairs <= 1
                        && chunk.len() == 1
                    {
                        let it = &all_items[chunk[0].0];
                        let preview: String = it.original.chars().take(20).collect();
                        emit(
                            LogLevel::Warning,
                            format!(" └─ 최대 우회 후에도 검열 차단 → 2단계/수동 큐 이동: {preview}..."),
                        );
                        deferred_retry.push(DeferredRetryItem {
                            filename: it.filename.clone(),
                            sent_id: it.sent_id.clone(),
                            original: it.original.clone(),
                        });
                        skip.mark_done(chunk[0].0);
                        stage_idx = 0;
                    } else {
                        blacklist.mark_session_failed(&api_key, &profile.id);
                        stage_idx = 0;
                        emit(
                            LogLevel::Warning,
                            format!(
                                "[검열 전환 ({})] 모델({})을 세션 제외하고 다음 모델/키로 전환합니다.",
                                res.finish_reason, profile.id
                            ),
                        );
                    }
                }
                FinishCategory::ServerError | FinishCategory::Fatal => {
                    if res.finish_reason.eq_ignore_ascii_case("RESOURCE_EXHAUSTED") {
                        blacklist.mark_session_rate_limited(&api_key, &profile.id);
                        emit(
                            LogLevel::Warning,
                            format!(
                                "[Rate Limit ({})] 모델({})을 이번 세션에서 제외하고 다음 모델로 전환합니다.",
                                res.finish_reason, profile.id
                            ),
                        );
                    } else {
                        blacklist.mark_session_failed(&api_key, &profile.id);
                        emit(
                            LogLevel::Warning,
                            format!(
                                "[서버 오류 ({})] 모델({}) 세션 제외 후 전환",
                                res.finish_reason, profile.id
                            ),
                        );
                    }
                }
            },
            Err(GeminiCallError::Cancelled) => {
                emit(
                    LogLevel::Warning,
                    "[알림] 사용자 요청으로 현재까지의 번역을 체크포인트에 저장하고 중단합니다."
                        .to_string(),
                );
                break;
            }
            Err(GeminiCallError::TtftTimeout) => {
                blacklist.mark_session_failed(&api_key, &profile.id);
                emit(
                    LogLevel::Warning,
                    format!(
                        "[응답 지연] 모델({}) 첫 토큰 타임아웃 → 다음 모델/키로 즉시 전환",
                        profile.id
                    ),
                );
            }
            Err(GeminiCallError::RateLimited(msg)) => {
                blacklist.mark_session_rate_limited(&api_key, &profile.id);
                emit(
                    LogLevel::Warning,
                    format!(
                        "[Rate Limit] 모델({})을 이번 세션에서 제외하고 다음 모델로 전환합니다: {msg}",
                        profile.id
                    ),
                );
            }
            Err(GeminiCallError::Transient(msg)) => {
                blacklist.mark_session_failed(&api_key, &profile.id);
                emit(
                    LogLevel::Warning,
                    format!("[일시 오류] 모델({}) 전환: {msg}", profile.id),
                );
            }
            Err(GeminiCallError::DailyQuota(msg)) => {
                blacklist.mark_hourly_failed(&api_key, &profile.id);
                emit(
                    LogLevel::Warning,
                    format!(
                        "[할당/키 차단] 모델({}) Key {}을 1시간 제외합니다: {msg}",
                        profile.id, key_idx
                    ),
                );
            }
            Err(GeminiCallError::Fatal(msg)) => {
                blacklist.mark_session_failed(&api_key, &profile.id);
                emit(
                    LogLevel::Error,
                    format!("[요청 오류] 모델({}) 제외: {msg}", profile.id),
                );
            }
        }
    }

    // Any still-pending items (e.g. if all keys were exhausted) go to deferred_retry unless cancelled
    if !cancel.load(Ordering::Relaxed) {
        while let Some(idx) = skip.first_pending() {
            let it = &all_items[idx];
            if !deferred_retry
                .iter()
                .any(|d| d.filename == it.filename && d.sent_id == it.sent_id)
            {
                deferred_retry.push(DeferredRetryItem {
                    filename: it.filename.clone(),
                    sent_id: it.sent_id.clone(),
                    original: it.original.clone(),
                });
            }
            skip.mark_done(idx);
        }
    }

    // Stage 2: Standalone non-streaming small-chunk retry queue
    if !cancel.load(Ordering::Relaxed) && !deferred_retry.is_empty() {
        emit(
            LogLevel::Info,
            "\n==========================================".to_string(),
        );
        emit(
            LogLevel::Info,
            format!(
                "[2단계] 미완료/검열 차단 {}문장 단독 비스트리밍 복구 시도",
                deferred_retry.len()
            ),
        );
        emit(
            LogLevel::Info,
            "==========================================".to_string(),
        );
        run_standalone_retry_queue(
            &client,
            &mut key_pool,
            &mut blacklist,
            &cfg,
            &active_models,
            &deferred_retry,
            &mut deferred_manual,
            &doc_lock,
            &source_path,
            &cancel,
            &tx,
            &repaint,
        )
        .await;
    }

    // Stage 3: Manual translation input queue
    if !cancel.load(Ordering::Relaxed) && !deferred_manual.is_empty() {
        let total_manual = deferred_manual.len();
        emit(
            LogLevel::Info,
            "\n==========================================".to_string(),
        );
        emit(
            LogLevel::Info,
            "[3단계] 누락/실패 문장 수동 번역 일괄 처리".to_string(),
        );
        emit(
            LogLevel::Info,
            "==========================================".to_string(),
        );

        for (idx, req) in deferred_manual.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            {
                let doc = doc_lock.read().unwrap();
                if find_completed_sentence(&doc, &req.filename, &req.sent_id).is_some() {
                    continue;
                }
            }

            emit(
                LogLevel::Warning,
                format!(
                    "\n수동 번역 대기 중... ({}/{}) [파일: {}]",
                    idx + 1,
                    total_manual,
                    req.filename
                ),
            );
            let _ = tx.send(WorkerEvent::RequestManualInput {
                sent_id: req.sent_id.clone(),
                filename: req.filename.clone(),
                original: req.original.clone(),
            });
            repaint.request_repaint();

            let resolved_text = loop {
                if cancel.load(Ordering::Relaxed) {
                    break None;
                }
                {
                    let doc = doc_lock.read().unwrap();
                    if let Some(edited) = find_completed_sentence(&doc, &req.filename, &req.sent_id)
                    {
                        emit(
                            LogLevel::Info,
                            " └─ [시스템] '직접 편집' 창에서의 수정을 감지하여 대기를 자동으로 해제합니다."
                                .to_string(),
                        );
                        break Some(edited);
                    }
                }
                match tokio::time::timeout(Duration::from_millis(200), manual_rx.recv()).await {
                    Ok(Some(ManualAction::Input { sent_id, text })) if sent_id == req.sent_id => {
                        break Some(text);
                    }
                    Ok(Some(ManualAction::Retry { sent_id })) if sent_id == req.sent_id => {
                        emit(LogLevel::Info, " └─ [수동 단계] 재번역 시도 중...".to_string());
                        match retranslate_single_sentence(
                            cfg.clone(),
                            doc_lock.clone(),
                            local_server.clone(),
                            hw.clone(),
                            req.filename.clone(),
                            req.sent_id.clone(),
                            0.25,
                            tx.clone(),
                            repaint.clone(),
                        )
                        .await
                        {
                            Ok(trans) => {
                                let _ = tx.send(WorkerEvent::ManualInputResolved {
                                    sent_id: req.sent_id.clone(),
                                });
                                break Some(trans);
                            }
                            Err(e) => {
                                emit(
                                    LogLevel::Warning,
                                    format!(
                                        " └─ 재번역 실패: {e} (직접 입력하거나 다시 재번역할 수 있습니다.)"
                                    ),
                                );
                                let _ = tx.send(WorkerEvent::ManualRetryFailed {
                                    sent_id: req.sent_id.clone(),
                                });
                                repaint.request_repaint();
                            }
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break None,
                    Err(_) => {}
                }
            };

            if let Some(final_text) = resolved_text {
                let _ = tx.send(WorkerEvent::ManualInputResolved {
                    sent_id: req.sent_id.clone(),
                });
                {
                    let mut doc = doc_lock.write().unwrap();
                    doc.update_sentence(&req.filename, &req.sent_id, final_text.clone(), true);
                }
                save_doc_checkpoint(&doc_lock, &source_path);
                emit(LogLevel::Success, format!(" └─ 적용 완료: {final_text}"));
                let _ = tx.send(WorkerEvent::SentenceRealtime {
                    filename: req.filename.clone(),
                    sent_id: req.sent_id.clone(),
                });
                let pct = 0.80 + (((idx + 1) as f32 / total_manual as f32) * 0.15);
                let _ = tx.send(WorkerEvent::TranslationProgress(pct));
                repaint.request_repaint();
            }
        }
    }

    // Stage 4: Build final EPUB
    emit(
        LogLevel::Info,
        "\n[4단계] 문장 배치를 유지하며 최종 EPUB 파일을 생성합니다...".to_string(),
    );
    let was_cancelled = cancel.load(Ordering::Relaxed);
    if was_cancelled {
        emit(
            LogLevel::Warning,
            "[알림] 작업이 중단되었으나 현재까지 번역된 내용을 바탕으로 파일을 생성합니다."
                .to_string(),
        );
    }

    let save_mode = BilingualSaveMode::ApplyConfig(cfg.bilingual.clone());
    let doc_snapshot = doc_lock.read().unwrap().clone();
    let _ = tx.send(WorkerEvent::TokenSpeed(None));
    match save_epub(&doc_snapshot, &output_path, &save_mode, &[]) {
        Ok(()) => {
            let _ = tx.send(WorkerEvent::TranslationProgress(1.0));
            if was_cancelled {
                emit(
                    LogLevel::Warning,
                    "\n번역 작업이 사용자에 의해 중단되었습니다.".to_string(),
                );
            } else {
                delete_checkpoint(&source_path);
                emit(
                    LogLevel::Success,
                    format!(
                        "\n모든 작업이 완료되었습니다. 경로: {}",
                        output_path.display()
                    ),
                );
            }
            let _ = tx.send(WorkerEvent::TranslationFinished {
                output_path: Some(output_path),
                cancelled: was_cancelled,
                error: None,
            });
        }
        Err(e) => {
            emit(LogLevel::Error, format!("EPUB 생성 중 치명적 오류 발생: {e}"));
            let _ = tx.send(WorkerEvent::TranslationFinished {
                output_path: None,
                cancelled: was_cancelled,
                error: Some(e),
            });
        }
    }
    repaint.request_repaint();
}

#[allow(clippy::too_many_arguments)]
async fn run_generic_backend_pipeline(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<EpubDocument>>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    manual_rx: &mut UnboundedReceiver<ManualAction>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let emit = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };

    let fail_finish = |msg: String| {
        emit(LogLevel::Error, msg.clone());
        let _ = tx.send(WorkerEvent::TranslationFinished {
            output_path: None,
            cancelled: false,
            error: Some(msg),
        });
        repaint.request_repaint();
    };

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            fail_finish(format!("클라이언트 초기화 실패: {e}"));
            return;
        }
    };

    let mut openai_keys = KeyPool::new(cfg.openai.api_keys.clone(), cfg.openai.cooldown_secs);
    let mut local_endpoint: Option<(String, String)> = None;
    let max_chunk_tokens: usize;

    match cfg.translation_provider {
        TranslationProvider::Api => {
            if cfg.openai.api_keys.is_empty() {
                fail_finish("등록된 OpenAI API 키가 없습니다.".to_string());
                return;
            }
            max_chunk_tokens = cfg.openai.max_chunk_tokens;
        }
        TranslationProvider::Local => {
            if cfg.local.use_external_server {
                let url = cfg.local.external_server_url.trim().to_string();
                let model = cfg.local.external_model_name.trim().to_string();
                if url.is_empty() || model.is_empty() {
                    fail_finish("외부 로컬 서버 URL과 모델명을 입력하세요.".to_string());
                    return;
                }
                local_endpoint = Some((url, model));
            } else {
                let Some(exe_path) = detect_llama_server_exe(&cfg.local.llama_server_path) else {
                    fail_finish(
                        "llama-server.exe를 찾지 못했습니다. 설정 → 로컬 상단에서 파일 찾기 또는 자동 설치를 진행하세요."
                            .to_string(),
                    );
                    return;
                };
                let scanned = scan_gguf_files(&resolve_models_dir(&cfg.local));
                let Some((path, label, is_moe, size_gb)) =
                    resolve_active_model_path(&cfg.local, &scanned)
                else {
                    fail_finish("선택된 로컬 GGUF 모델 파일이 없습니다.".to_string());
                    return;
                };
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                    )
                    .await
                {
                    p
                } else {
                    match local_server
                        .load_model(
                            &cfg.local,
                            &hw,
                            path,
                            label,
                            is_moe,
                            size_gb,
                            cancel.clone(),
                            tx.clone(),
                            repaint.clone(),
                        )
                        .await
                    {
                        Ok((p, _)) => p,
                        Err(e) => {
                            fail_finish(format!("로컬 모델 로드 실패: {e}"));
                            return;
                        }
                    }
                };
                local_endpoint = Some((format!("http://127.0.0.1:{port}/v1"), "local".to_string()));
            }
            max_chunk_tokens = cfg
                .local
                .max_chunk_tokens
                .min((cfg.local.context_size * 45 / 100).max(512));
        }
        TranslationProvider::Cli => {
            let tool = cfg.cli.tool;
            if detect_cli_binary(tool, cfg.cli.path_for(tool)).is_none() {
                fail_finish(format!("{} 실행 파일을 찾지 못했습니다.", tool.label()));
                return;
            }
            max_chunk_tokens = cfg.cli.chunk_tokens_for(tool);
        }
    }

    let (source_path, all_items) = {
        let doc = doc_lock.read().unwrap();
        let mut items = Vec::new();
        for ch in &doc.chapters {
            let raw_items: Vec<(String, String)> = ch
                .elements
                .iter()
                .filter_map(|el| match el {
                    ChapterElement::Text(p) => Some(p.sentences.iter()),
                    ChapterElement::Image { .. } => None,
                })
                .flatten()
                .map(|s| (s.sent_id.clone(), s.orig_ai_html.clone()))
                .collect();
            let ch_total = raw_items.len();
            for (i, (sent_id, original)) in raw_items.into_iter().enumerate() {
                items.push(SentenceWorkItem {
                    filename: ch.filename.clone(),
                    sent_id,
                    original,
                    idx_in_chapter: i + 1,
                    total_in_chapter: ch_total,
                });
            }
        }
        (doc.source_path.clone(), items)
    };

    let output_path = derive_translated_path(&source_path);
    let total_lines = all_items.len();
    let preprocessed_originals: Vec<String> = all_items
        .iter()
        .map(|it| compress_repetition(&it.original))
        .collect();
    let line_weights: Vec<f64> = all_items
        .iter()
        .map(|it| line_tokens(&it.original))
        .collect();
    let total_weight: f64 = line_weights.iter().sum();

    let mut skip = SkipArray::new(total_lines);
    let mut done_lines = 0usize;
    let mut done_weight = 0.0_f64;

    {
        let mut doc = doc_lock.write().unwrap();
        for (idx, item) in all_items.iter().enumerate() {
            if find_completed_sentence(&doc, &item.filename, &item.sent_id).is_some() {
                skip.mark_done(idx);
                done_lines += 1;
                done_weight += line_weights[idx];
            } else if !item.original.chars().any(|c| c.is_alphanumeric()) {
                let replaced = apply_quote_style(&item.original, cfg.style.convert_quotes);
                doc.update_sentence(&item.filename, &item.sent_id, replaced, false);
                skip.mark_done(idx);
                done_lines += 1;
                done_weight += line_weights[idx];
            }
        }
    }

    emit(
        LogLevel::Info,
        format!(
            "\n[1단계] 번역 시작 (총 {total_lines}줄 · 완료 {done_lines}줄 · 방식: {})",
            cfg.active_backend_summary()
        ),
    );

    let mut deferred_retry: Vec<DeferredRetryItem> = Vec::new();
    let mut deferred_manual: Vec<DeferredRetryItem> = Vec::new();
    let mut line_attempts = vec![0u8; total_lines];
    let mut batch_num = 0usize;
    let mut consecutive_errors = 0usize;
    let mut zero_parse_streak = 0usize;
    let mut retry_max_lines: Option<usize> = None;

    while !skip.is_all_done() && !cancel.load(Ordering::Relaxed) {
        let next_is_retry = skip
            .first_pending()
            .map(|idx| line_attempts[idx] > 0)
            .unwrap_or(false);
        let stage_cap = if next_is_retry {
            max_chunk_tokens.min(2048)
        } else {
            max_chunk_tokens
        };
        let mut chunk = if next_is_retry {
            skip.build_chunk_filtered(&preprocessed_originals, stage_cap, |idx| {
                line_attempts[idx] > 0
            })
        } else {
            skip.build_chunk(&preprocessed_originals, stage_cap)
        };
        if let Some(max_l) = retry_max_lines {
            chunk.truncate(max_l.max(1));
        }
        if chunk.is_empty() {
            break;
        }
        batch_num += 1;

        let (prev_ctx_limit, next_ctx_limit) = if zero_parse_streak > 0 || next_is_retry {
            (0, 0)
        } else {
            match cfg.translation_provider {
                TranslationProvider::Api => {
                    (cfg.openai.prev_context_lines, cfg.openai.next_context_lines)
                }
                TranslationProvider::Local => {
                    (cfg.local.prev_context_lines, cfg.local.next_context_lines)
                }
                TranslationProvider::Cli => {
                    (cfg.cli.prev_context_lines, cfg.cli.next_context_lines)
                }
            }
        };
        let first_idx = chunk[0].0;
        let last_idx = chunk.last().map(|&(i, _)| i).unwrap_or(first_idx);
        let context_pairs = collect_prev_context(
            &doc_lock,
            &all_items,
            &preprocessed_originals,
            first_idx,
            prev_ctx_limit,
        );
        let lookahead_lines =
            collect_lookahead_lines(&preprocessed_originals, last_idx, next_ctx_limit);

        let batch_lines: Vec<String> = chunk.iter().map(|(_, s)| s.clone()).collect();
        let (messages, ctx_cnt) = build_translation_prompt(
            &cfg.user_note,
            &cfg.style,
            &context_pairs,
            &batch_lines,
            &lookahead_lines,
            false,
        );
        let approx_tokens: f64 = chunk.iter().map(|&(idx, _)| line_weights[idx]).sum();
        emit(
            LogLevel::Info,
            format!(
                "\n[배치 {batch_num}] {} · {}줄 (약 {:.0}토큰)",
                cfg.active_backend_summary(),
                chunk.len(),
                approx_tokens
            ),
        );
        emit(LogLevel::Info, "-".repeat(40));

        let mut parser = XmlLineStreamParser::new(ctx_cnt);
        let mut completed_in_call = 0usize;
        let mut seq_cursor = 0usize;
        let mut completed_indices: HashSet<usize> = HashSet::new();
        let mut touched_files: HashSet<String> = HashSet::new();

        let mut apply_events = |events: Vec<StreamLineEvent>| -> bool {
            for ev in events {
                match ev {
                    StreamLineEvent::ChapterSeparator => return false,
                    StreamLineEvent::Translated { rel_idx, text } => {
                        let slot = match rel_idx {
                            Some(r) => {
                                seq_cursor = r.saturating_add(1);
                                r
                            }
                            None => {
                                while seq_cursor < chunk.len()
                                    && completed_indices.contains(&chunk[seq_cursor].0)
                                {
                                    seq_cursor += 1;
                                }
                                let r = seq_cursor;
                                seq_cursor += 1;
                                r
                            }
                        };
                        let Some(&(global_idx, _)) = chunk.get(slot) else {
                            continue;
                        };
                        if completed_indices.contains(&global_idx) {
                            continue;
                        }
                        let item = &all_items[global_idx];
                        let cleaned =
                            apply_quote_style(&clean_ruby_and_parens(&text), cfg.style.convert_quotes);
                        if is_obviously_untranslated(&item.original, &cleaned) {
                            continue;
                        }
                        skip.mark_done(global_idx);
                        completed_indices.insert(global_idx);
                        completed_in_call += 1;
                        done_lines += 1;
                        done_weight += line_weights[global_idx];
                        touched_files.insert(item.filename.clone());
                        {
                            let mut doc = doc_lock.write().unwrap();
                            doc.update_sentence(
                                &item.filename,
                                &item.sent_id,
                                cleaned.clone(),
                                false,
                            );
                        }
                        let idx_str = format!("[{}/{}]", item.idx_in_chapter, item.total_in_chapter);
                        let pad = " ".repeat(idx_str.len());
                        let _ = tx.send(WorkerEvent::Log {
                            level: LogLevel::Info,
                            text: format!("{idx_str} [원문] {}", item.original),
                        });
                        let _ = tx.send(WorkerEvent::Log {
                            level: LogLevel::Success,
                            text: format!("{pad} [번역] {cleaned}"),
                        });
                        let _ = tx.send(WorkerEvent::SentenceRealtime {
                            filename: item.filename.clone(),
                            sent_id: item.sent_id.clone(),
                        });
                        if completed_in_call.is_multiple_of(25) {
                            save_doc_checkpoint(&doc_lock, &source_path);
                            let pct = if total_weight > 0.0 {
                                (done_weight / total_weight) as f32 * 0.80
                            } else {
                                0.0
                            };
                            let _ = tx.send(WorkerEvent::TranslationProgress(pct.clamp(0.0, 0.80)));
                        }
                        repaint.request_repaint();
                    }
                }
            }
            true
        };

        let mut speed_meter = TokenSpeedMeter::new();
        let call_res: Result<(FinishCategory, String), GeminiCallError> =
            match cfg.translation_provider {
                TranslationProvider::Api => {
                    let Some((_, api_key, wait)) = openai_keys.reserve_next_key_at(Instant::now())
                    else {
                        break;
                    };
                    if !wait.is_zero() && sleep_cancelable(wait, &cancel).await {
                        break;
                    }
                    let temp = if (cfg.openai.base_temp - 1.0).abs() < 0.005 {
                        None
                    } else {
                        Some(cfg.openai.base_temp)
                    };
                    call_openai_compat_stream(
                        &client,
                        &cfg.openai.base_url,
                        Some(&api_key),
                        &cfg.openai.model,
                        &messages,
                        true,
                        temp,
                        16384,
                        false,
                        Some(Duration::from_secs(30)),
                        &cancel,
                        |delta| {
                            speed_meter.on_delta(delta, &tx, &repaint);
                            apply_events(parser.feed_chunk(delta))
                        },
                        |msg| emit(LogLevel::Debug, msg),
                    )
                    .await
                    .map(|r| (r.category, r.raw_text))
                }
                TranslationProvider::Local => {
                    let (url, model) = local_endpoint
                        .as_ref()
                        .map(|(u, m)| (u.as_str(), m.as_str()))
                        .unwrap_or(("http://127.0.0.1:18080/v1", "local"));
                    let local_max_out = (cfg.local.context_size / 2).clamp(1024, 8192);
                    let call_temp = if zero_parse_streak > 0 {
                        (cfg.local.temperature + 0.12 * (zero_parse_streak.min(3) as f32)).min(1.2)
                    } else {
                        cfg.local.temperature
                    };
                    call_openai_compat_stream(
                        &client,
                        url,
                        None,
                        model,
                        &messages,
                        true,
                        Some(call_temp),
                        local_max_out,
                        true,
                        None,
                        &cancel,
                        |delta| {
                            speed_meter.on_delta(delta, &tx, &repaint);
                            apply_events(parser.feed_chunk(delta))
                        },
                        |msg| emit(LogLevel::Debug, msg),
                    )
                    .await
                    .map(|r| (r.category, r.raw_text))
                }
                TranslationProvider::Cli => {
                    let tool = cfg.cli.tool;
                    let model = cfg.cli.model_for(tool);
                    let effort = cfg.cli.effort_for(tool, model);
                    call_cli_stream(
                        tool,
                        cfg.cli.path_for(tool),
                        model,
                        &effort,
                        &messages,
                        cfg.cli.timeout_secs,
                        &cancel,
                        |delta| {
                            speed_meter.on_delta(delta, &tx, &repaint);
                            apply_events(parser.feed_chunk(delta))
                        },
                    )
                    .await
                    .map(|out| {
                        if out.input_tokens > 0 || out.output_tokens > 0 {
                            let _ = tx.send(WorkerEvent::CliTokensRecorded {
                                tool,
                                input_tokens: out.input_tokens,
                                output_tokens: out.output_tokens,
                            });
                        }
                        (FinishCategory::Ok, out.text)
                    })
                }
            };
        speed_meter.finish_batch(&tx, &repaint);

        if matches!(&call_res, Ok((FinishCategory::Ok, _))) {
            let tail = parser.finish();
            if !tail.is_empty() {
                apply_events(tail);
            }
        }

        if completed_in_call > 0 {
            save_doc_checkpoint(&doc_lock, &source_path);
            for fname in &touched_files {
                let _ = tx.send(WorkerEvent::ChapterUpdated(fname.clone()));
            }
            let pct = if total_weight > 0.0 {
                (done_weight / total_weight) as f32 * 0.80
            } else {
                0.80
            };
            let _ = tx.send(WorkerEvent::TranslationProgress(pct.clamp(0.0, 0.80)));
            repaint.request_repaint();
        }

        match call_res {
            Ok((FinishCategory::Ok, ref raw_text)) => {
                consecutive_errors = 0;
                if completed_in_call == 0 {
                    zero_parse_streak += 1;
                    let preview: String = raw_text
                        .chars()
                        .take(120)
                        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                        .collect();
                    emit(
                        LogLevel::Warning,
                        format!(
                            "[경고] 응답에서 번역 줄을 파싱하지 못했습니다 (수신 {}자): {preview}",
                            raw_text.chars().count()
                        ),
                    );
                    if chunk.len() > 2 && zero_parse_streak < 6 {
                        let next_cap = (chunk.len() / 2).max(1);
                        retry_max_lines = Some(next_cap);
                        emit(
                            LogLevel::Info,
                            format!(
                                " └─ 문맥 제거 후 청크 축소 재시도 ({}줄 → {next_cap}줄)",
                                chunk.len()
                            ),
                        );
                        continue;
                    }
                    let mut moved_any = false;
                    for &(global_idx, _) in &chunk {
                        if !completed_indices.contains(&global_idx) {
                            line_attempts[global_idx] = line_attempts[global_idx].saturating_add(1);
                            if line_attempts[global_idx] >= 3 {
                                let it = &all_items[global_idx];
                                deferred_retry.push(DeferredRetryItem {
                                    filename: it.filename.clone(),
                                    sent_id: it.sent_id.clone(),
                                    original: it.original.clone(),
                                });
                                skip.mark_done(global_idx);
                                moved_any = true;
                            }
                        }
                    }
                    if moved_any {
                        zero_parse_streak = 0;
                        retry_max_lines = None;
                    }
                } else {
                    zero_parse_streak = 0;
                    retry_max_lines = None;
                    for &(global_idx, _) in &chunk {
                        if !completed_indices.contains(&global_idx) {
                            line_attempts[global_idx] = line_attempts[global_idx].saturating_add(1);
                            if line_attempts[global_idx] >= 3 {
                                let it = &all_items[global_idx];
                                deferred_retry.push(DeferredRetryItem {
                                    filename: it.filename.clone(),
                                    sent_id: it.sent_id.clone(),
                                    original: it.original.clone(),
                                });
                                skip.mark_done(global_idx);
                            }
                        }
                    }
                }
            }
            Ok((FinishCategory::Censored, _)) => {
                for &(global_idx, _) in &chunk {
                    if !completed_indices.contains(&global_idx) {
                        let it = &all_items[global_idx];
                        deferred_retry.push(DeferredRetryItem {
                            filename: it.filename.clone(),
                            sent_id: it.sent_id.clone(),
                            original: it.original.clone(),
                        });
                        skip.mark_done(global_idx);
                    }
                }
            }
            Ok(_) | Err(GeminiCallError::Transient(_)) | Err(GeminiCallError::TtftTimeout) => {
                consecutive_errors += 1;
                let reason = match &call_res {
                    Err(GeminiCallError::Transient(msg)) => msg.as_str(),
                    Err(GeminiCallError::TtftTimeout) => "응답 시간 초과",
                    Ok(_) => "서버 오류",
                    _ => "일시 오류",
                };
                emit(
                    LogLevel::Warning,
                    format!("[일시 오류] 재시도 ({consecutive_errors}/4): {reason}"),
                );
                if consecutive_errors >= 4 {
                    emit(LogLevel::Error, "[중단] 연속 오류 한도 초과".to_string());
                    break;
                }
                if sleep_cancelable(Duration::from_secs(3), &cancel).await {
                    break;
                }
            }
            Err(GeminiCallError::RateLimited(msg)) => {
                consecutive_errors += 1;
                emit(LogLevel::Warning, format!("[요청 제한] 6초 대기: {msg}"));
                if consecutive_errors >= 5 || sleep_cancelable(Duration::from_secs(6), &cancel).await
                {
                    break;
                }
            }
            Err(GeminiCallError::Cancelled) => {
                emit(LogLevel::Warning, "[알림] 사용자 요청으로 중단됨".to_string());
                break;
            }
            Err(GeminiCallError::DailyQuota(msg)) | Err(GeminiCallError::Fatal(msg)) => {
                emit(LogLevel::Error, format!("[오류] 번역 중단: {msg}"));
                break;
            }
        }
    }

    if !cancel.load(Ordering::Relaxed) {
        while let Some(idx) = skip.first_pending() {
            let it = &all_items[idx];
            deferred_retry.push(DeferredRetryItem {
                filename: it.filename.clone(),
                sent_id: it.sent_id.clone(),
                original: it.original.clone(),
            });
            skip.mark_done(idx);
        }
    }

    if !cancel.load(Ordering::Relaxed) && !deferred_retry.is_empty() {
        emit(
            LogLevel::Info,
            format!("\n[2단계] 미완료 {}문장 단독 복구 시도", deferred_retry.len()),
        );
        for item in &deferred_retry {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let (messages, ctx_cnt) = build_translation_prompt(
                &cfg.user_note,
                &cfg.style,
                &[],
                &[compress_repetition(&item.original)],
                &[],
                false,
            );
            let mut parser = XmlLineStreamParser::new(ctx_cnt);
            let mut parsed: Option<String> = None;
            let res: Result<(), GeminiCallError> = match cfg.translation_provider {
                TranslationProvider::Api => {
                    if let Some((_, key, wait)) = openai_keys.reserve_next_key_at(Instant::now()) {
                        if !wait.is_zero() && sleep_cancelable(wait, &cancel).await {
                            break;
                        }
                        call_openai_compat_stream(
                            &client,
                            &cfg.openai.base_url,
                            Some(&key),
                            &cfg.openai.model,
                            &messages,
                            false,
                            Some(0.2),
                            2048,
                            false,
                            None,
                            &cancel,
                            |delta| {
                                for ev in parser.feed_chunk(delta) {
                                    if let StreamLineEvent::Translated { text, .. } = ev {
                                        parsed = Some(text);
                                    }
                                }
                                true
                            },
                            |_| {},
                        )
                        .await
                        .map(|_| ())
                    } else {
                        Err(GeminiCallError::Fatal("API 키 없음".to_string()))
                    }
                }
                TranslationProvider::Local => {
                    let (url, model) = local_endpoint
                        .as_ref()
                        .map(|(u, m)| (u.as_str(), m.as_str()))
                        .unwrap_or(("http://127.0.0.1:18080/v1", "local"));
                    call_openai_compat_stream(
                        &client,
                        url,
                        None,
                        model,
                        &messages,
                        false,
                        Some(0.2),
                        2048,
                        true,
                        None,
                        &cancel,
                        |delta| {
                            for ev in parser.feed_chunk(delta) {
                                if let StreamLineEvent::Translated { text, .. } = ev {
                                    parsed = Some(text);
                                }
                            }
                            true
                        },
                        |_| {},
                    )
                    .await
                    .map(|_| ())
                }
                TranslationProvider::Cli => {
                    let tool = cfg.cli.tool;
                    let model = cfg.cli.model_for(tool);
                    let effort = cfg.cli.effort_for(tool, model);
                    call_cli_stream(
                        tool,
                        cfg.cli.path_for(tool),
                        model,
                        &effort,
                        &messages,
                        cfg.cli.timeout_secs,
                        &cancel,
                        |delta| {
                            for ev in parser.feed_chunk(delta) {
                                if let StreamLineEvent::Translated { text, .. } = ev {
                                    parsed = Some(text);
                                }
                            }
                            true
                        },
                    )
                    .await
                    .map(|out| {
                        if out.input_tokens > 0 || out.output_tokens > 0 {
                            let _ = tx.send(WorkerEvent::CliTokensRecorded {
                                tool,
                                input_tokens: out.input_tokens,
                                output_tokens: out.output_tokens,
                            });
                        }
                    })
                }
            };
            if res.is_ok() && parsed.is_none() {
                for ev in parser.finish() {
                    if let StreamLineEvent::Translated { text, .. } = ev {
                        parsed = Some(text);
                    }
                }
            }
            if let Some(raw) = parsed {
                let cleaned = apply_quote_style(&clean_ruby_and_parens(&raw), cfg.style.convert_quotes);
                if !is_obviously_untranslated(&item.original, &cleaned) {
                    doc_lock.write().unwrap().update_sentence(
                        &item.filename,
                        &item.sent_id,
                        cleaned.clone(),
                        false,
                    );
                    let _ = tx.send(WorkerEvent::SentenceRealtime {
                        filename: item.filename.clone(),
                        sent_id: item.sent_id.clone(),
                    });
                    emit(LogLevel::Success, format!(" └─ [복구] {cleaned}"));
                    continue;
                }
            }
            if cfg.enable_manual_input {
                deferred_manual.push(item.clone());
                doc_lock
                    .write()
                    .unwrap()
                    .mark_sentence_failed(&item.filename, &item.sent_id);
            } else {
                doc_lock.write().unwrap().update_sentence(
                    &item.filename,
                    &item.sent_id,
                    item.original.clone(),
                    false,
                );
            }
        }
        save_doc_checkpoint(&doc_lock, &source_path);
    }

    if !cancel.load(Ordering::Relaxed) && !deferred_manual.is_empty() {
        let total_manual = deferred_manual.len();
        emit(LogLevel::Info, "\n[3단계] 수동 번역 대기".to_string());
        for (idx, req) in deferred_manual.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            {
                let doc = doc_lock.read().unwrap();
                if find_completed_sentence(&doc, &req.filename, &req.sent_id).is_some() {
                    continue;
                }
            }
            let _ = tx.send(WorkerEvent::RequestManualInput {
                sent_id: req.sent_id.clone(),
                filename: req.filename.clone(),
                original: req.original.clone(),
            });
            repaint.request_repaint();

            let resolved_text = loop {
                if cancel.load(Ordering::Relaxed) {
                    break None;
                }
                {
                    let doc = doc_lock.read().unwrap();
                    if let Some(edited) = find_completed_sentence(&doc, &req.filename, &req.sent_id)
                    {
                        break Some(edited);
                    }
                }
                match tokio::time::timeout(Duration::from_millis(200), manual_rx.recv()).await {
                    Ok(Some(ManualAction::Input { sent_id, text })) if sent_id == req.sent_id => {
                        break Some(text);
                    }
                    Ok(Some(ManualAction::Retry { sent_id })) if sent_id == req.sent_id => {
                        emit(LogLevel::Info, " └─ [수동 단계] 재번역 시도 중...".to_string());
                        match retranslate_single_sentence(
                            cfg.clone(),
                            doc_lock.clone(),
                            local_server.clone(),
                            hw.clone(),
                            req.filename.clone(),
                            req.sent_id.clone(),
                            0.25,
                            tx.clone(),
                            repaint.clone(),
                        )
                        .await
                        {
                            Ok(trans) => {
                                let _ = tx.send(WorkerEvent::ManualInputResolved {
                                    sent_id: req.sent_id.clone(),
                                });
                                break Some(trans);
                            }
                            Err(e) => {
                                emit(
                                    LogLevel::Warning,
                                    format!(
                                        " └─ 재번역 실패: {e} (직접 입력하거나 다시 재번역할 수 있습니다.)"
                                    ),
                                );
                                let _ = tx.send(WorkerEvent::ManualRetryFailed {
                                    sent_id: req.sent_id.clone(),
                                });
                                repaint.request_repaint();
                            }
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break None,
                    Err(_) => {}
                }
            };
            if let Some(final_text) = resolved_text {
                let _ = tx.send(WorkerEvent::ManualInputResolved {
                    sent_id: req.sent_id.clone(),
                });
                doc_lock.write().unwrap().update_sentence(
                    &req.filename,
                    &req.sent_id,
                    final_text,
                    true,
                );
                save_doc_checkpoint(&doc_lock, &source_path);
                let _ = tx.send(WorkerEvent::SentenceRealtime {
                    filename: req.filename.clone(),
                    sent_id: req.sent_id.clone(),
                });
                let pct = 0.80 + (((idx + 1) as f32 / total_manual as f32) * 0.15);
                let _ = tx.send(WorkerEvent::TranslationProgress(pct));
                repaint.request_repaint();
            }
        }
    }

    emit(LogLevel::Info, "\n[4단계] EPUB 생성 중".to_string());
    let was_cancelled = cancel.load(Ordering::Relaxed);
    let save_mode = BilingualSaveMode::ApplyConfig(cfg.bilingual.clone());
    let doc_snapshot = doc_lock.read().unwrap().clone();
    let _ = tx.send(WorkerEvent::TokenSpeed(None));
    match save_epub(&doc_snapshot, &output_path, &save_mode, &[]) {
        Ok(()) => {
            let _ = tx.send(WorkerEvent::TranslationProgress(1.0));
            if !was_cancelled {
                delete_checkpoint(&source_path);
                emit(
                    LogLevel::Success,
                    format!("완료: {}", output_path.display()),
                );
            } else {
                emit(LogLevel::Warning, "중단됨 (현재 결과 저장 완료)".to_string());
            }
            let _ = tx.send(WorkerEvent::TranslationFinished {
                output_path: Some(output_path),
                cancelled: was_cancelled,
                error: None,
            });
        }
        Err(e) => {
            emit(LogLevel::Error, format!("EPUB 저장 오류: {e}"));
            let _ = tx.send(WorkerEvent::TranslationFinished {
                output_path: None,
                cancelled: was_cancelled,
                error: Some(e),
            });
        }
    }
    repaint.request_repaint();
}

#[allow(clippy::too_many_arguments)]
async fn run_standalone_retry_queue(
    client: &reqwest::Client,
    key_pool: &mut KeyPool,
    blacklist: &mut ModelKeyBlacklist,
    cfg: &AppConfig,
    models: &[ModelProfile],
    deferred_retry: &[DeferredRetryItem],
    deferred_manual: &mut Vec<DeferredRetryItem>,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    source_path: &std::path::Path,
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
) {
    let emit = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };

    let ordered = ordered_models_lite_first(models, true);
    let originals: Vec<String> = deferred_retry
        .iter()
        .map(|it| compress_repetition(&it.original))
        .collect();
    let mut retry_skip = SkipArray::new(deferred_retry.len());
    for (idx, item) in deferred_retry.iter().enumerate() {
        let doc = doc_lock.read().unwrap();
        if find_completed_sentence(&doc, &item.filename, &item.sent_id).is_some() {
            retry_skip.mark_done(idx);
        }
    }

    let mut stage_idx = 2usize; // Start at 1024-token non-streaming bypass
    let mut attempts = vec![0u8; deferred_retry.len()];

    while !retry_skip.is_all_done() && !cancel.load(Ordering::Relaxed) {
        let Some((profile, _key_idx, api_key, wait, _)) =
            select_next_model_and_key(&ordered, key_pool, blacklist)
        else {
            break;
        };
        if !wait.is_zero() && sleep_cancelable(wait, cancel).await {
            break;
        }
        let cap = BYPASS_STAGES[stage_idx].max_tokens;
        let chunk = retry_skip.build_chunk(&originals, cap);
        if chunk.is_empty() {
            break;
        }
        emit(
            LogLevel::Info,
            format!(
                "[2단계 복구] {} · {}문장 시도 (Lite 우선)",
                profile.id,
                chunk.len()
            ),
        );
        let batch_lines: Vec<String> = chunk.iter().map(|(_, s)| s.clone()).collect();
        let thinking_opt = if profile.thinking_level.eq_ignore_ascii_case("default") {
            None
        } else {
            Some(profile.thinking_level.as_str())
        };
        let (messages, ctx_cnt) = build_translation_prompt(
            &cfg.user_note,
            &cfg.style,
            &[],
            &batch_lines,
            &[],
            false,
        );
        let call_temp = compute_retry_temp(&profile, stage_idx);

        let mut parser = XmlLineStreamParser::new(ctx_cnt);
        let mut parsed_pairs = Vec::new();
        let call_res = call_gemini_stream(
            client,
            &api_key,
            &profile.id,
            &messages,
            false,
            call_temp,
            profile.top_p,
            thinking_opt,
            8192,
            None,
            cancel,
            |delta| {
                for ev in parser.feed_chunk(delta) {
                    if let StreamLineEvent::Translated { rel_idx, text } = ev {
                        parsed_pairs.push((rel_idx, text));
                    }
                }
                true
            },
            |_| {},
        )
        .await;
        if matches!(
            &call_res,
            Ok(res)
                if res.category == FinishCategory::Ok
                    && res.finish_reason.eq_ignore_ascii_case("STOP")
        ) {
            for ev in parser.finish() {
                if let StreamLineEvent::Translated { rel_idx, text } = ev {
                    parsed_pairs.push((rel_idx, text));
                }
            }
        }

        let mut solved = HashSet::new();
        let mut touched = HashSet::new();
        let mut seq = 0usize;
        for (rel_opt, raw) in parsed_pairs {
            let slot = match rel_opt {
                Some(r) => {
                    seq = r + 1;
                    r
                }
                None => {
                    let r = seq;
                    seq += 1;
                    r
                }
            };
            let Some(&(r_idx, _)) = chunk.get(slot) else {
                continue;
            };
            if solved.contains(&r_idx) {
                continue;
            }
            let item = &deferred_retry[r_idx];
            let cleaned = apply_quote_style(&clean_ruby_and_parens(&raw), cfg.style.convert_quotes);
            if is_obviously_untranslated(&item.original, &cleaned) {
                continue;
            }
            solved.insert(r_idx);
            retry_skip.mark_done(r_idx);
            touched.insert(item.filename.clone());
            {
                let mut doc = doc_lock.write().unwrap();
                doc.update_sentence(&item.filename, &item.sent_id, cleaned.clone(), false);
            }
            emit(LogLevel::Success, format!(" └─ [복구 완료] {cleaned}"));
            let _ = tx.send(WorkerEvent::SentenceRealtime {
                filename: item.filename.clone(),
                sent_id: item.sent_id.clone(),
            });
        }

        match call_res {
            Ok(res) if res.category == FinishCategory::Ok => {
                for &(r_idx, _) in &chunk {
                    if !solved.contains(&r_idx) {
                        attempts[r_idx] = attempts[r_idx].saturating_add(1);
                        if attempts[r_idx] >= 2 {
                            retry_skip.mark_done(r_idx);
                            let item = &deferred_retry[r_idx];
                            if cfg.enable_manual_input {
                                deferred_manual.push(item.clone());
                                doc_lock
                                    .write()
                                    .unwrap()
                                    .mark_sentence_failed(&item.filename, &item.sent_id);
                            } else {
                                doc_lock.write().unwrap().update_sentence(
                                    &item.filename,
                                    &item.sent_id,
                                    item.original.clone(),
                                    false,
                                );
                            }
                        }
                    }
                }
            }
            Ok(res) if res.category == FinishCategory::Censored => {
                if stage_idx + 1 < BYPASS_STAGES.len() {
                    stage_idx += 1;
                } else {
                    for &(r_idx, _) in &chunk {
                        if !solved.contains(&r_idx) {
                            retry_skip.mark_done(r_idx);
                            let item = &deferred_retry[r_idx];
                            if cfg.enable_manual_input {
                                deferred_manual.push(item.clone());
                                doc_lock
                                    .write()
                                    .unwrap()
                                    .mark_sentence_failed(&item.filename, &item.sent_id);
                            }
                        }
                    }
                }
            }
            Err(GeminiCallError::Cancelled) => break,
            Err(GeminiCallError::DailyQuota(_)) => {
                blacklist.mark_hourly_failed(&api_key, &profile.id);
            }
            Err(GeminiCallError::RateLimited(msg)) => {
                blacklist.mark_session_rate_limited(&api_key, &profile.id);
                emit(
                    LogLevel::Warning,
                    format!(
                        "[Rate Limit] 2단계 모델({})을 이번 세션에서 제외하고 전환합니다: {msg}",
                        profile.id
                    ),
                );
            }
            _ => {
                blacklist.mark_session_failed(&api_key, &profile.id);
            }
        }

        save_doc_checkpoint(doc_lock, source_path);
        for fname in touched {
            let _ = tx.send(WorkerEvent::ChapterUpdated(fname));
        }
        repaint.request_repaint();
    }

    // Any remaining deferred items not resolved go to manual queue if enabled
    while let Some(r_idx) = retry_skip.first_pending() {
        retry_skip.mark_done(r_idx);
        let item = &deferred_retry[r_idx];
        if cfg.enable_manual_input {
            if !deferred_manual
                .iter()
                .any(|m| m.filename == item.filename && m.sent_id == item.sent_id)
            {
                deferred_manual.push(item.clone());
                doc_lock
                    .write()
                    .unwrap()
                    .mark_sentence_failed(&item.filename, &item.sent_id);
            }
        } else {
            doc_lock.write().unwrap().update_sentence(
                &item.filename,
                &item.sent_id,
                item.original.clone(),
                false,
            );
        }
    }
}

async fn sleep_cancelable(total: Duration, cancel: &Arc<AtomicBool>) -> bool {
    let step = Duration::from_millis(100);
    let mut elapsed = Duration::ZERO;
    while elapsed < total {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let d = (total - elapsed).min(step);
        tokio::time::sleep(d).await;
        elapsed += d;
    }
    cancel.load(Ordering::Relaxed)
}

fn collect_prev_context(
    doc_lock: &Arc<RwLock<EpubDocument>>,
    all_items: &[SentenceWorkItem],
    preprocessed_originals: &[String],
    first_idx: usize,
    max_lines: usize,
) -> Vec<(String, String)> {
    if max_lines == 0 {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    let doc = doc_lock.read().unwrap();
    for prev_i in (0..first_idx).rev() {
        if preprocessed_originals[prev_i].trim().is_empty() {
            continue;
        }
        let prev_it = &all_items[prev_i];
        if let Some(prev_trans) =
            find_completed_sentence(&doc, &prev_it.filename, &prev_it.sent_id)
        {
            pairs.push((preprocessed_originals[prev_i].clone(), prev_trans));
            if pairs.len() >= max_lines {
                break;
            }
        }
    }
    pairs.reverse();
    pairs
}

fn collect_lookahead_lines(
    preprocessed_originals: &[String],
    last_idx: usize,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in preprocessed_originals.iter().skip(last_idx.saturating_add(1)) {
        if line.trim().is_empty() {
            continue;
        }
        out.push(line.clone());
        if out.len() >= max_lines {
            break;
        }
    }
    out
}

fn find_completed_sentence(doc: &EpubDocument, filename: &str, sent_id: &str) -> Option<String> {
    for ch in &doc.chapters {
        if ch.filename != filename {
            continue;
        }
        for el in &ch.elements {
            if let ChapterElement::Text(p) = el {
                for s in &p.sentences {
                    if s.sent_id == sent_id
                        && s.status == SentenceStatus::Completed
                        && !s.trans.is_empty()
                    {
                        return Some(s.trans.clone());
                    }
                }
            }
        }
    }
    None
}

pub fn save_doc_checkpoint(doc_lock: &Arc<RwLock<EpubDocument>>, source_path: &std::path::Path) {
    let doc = doc_lock.read().unwrap();
    let total = doc.total_sentences();
    let mut completed = HashMap::new();
    let mut failed = HashSet::new();
    for ch in &doc.chapters {
        for el in &ch.elements {
            if let ChapterElement::Text(p) = el {
                for s in &p.sentences {
                    match s.status {
                        SentenceStatus::Completed if !s.trans.is_empty() => {
                            completed.insert(s.sent_id.clone(), s.trans.clone());
                        }
                        SentenceStatus::Failed => {
                            failed.insert(s.sent_id.clone());
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let _ = save_checkpoint(source_path, total, &completed, &failed);
}

pub fn derive_translated_path(source_path: &std::path::Path) -> PathBuf {
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let new_name = format!("{stem}_translated.epub");
    source_path.with_file_name(new_name)
}

pub fn derive_edited_path(source_path: &std::path::Path) -> PathBuf {
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let new_name = format!("{stem}_edited.epub");
    source_path.with_file_name(new_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ordered_models_for_turn_prioritizes_censor_resilient() {
        let m1 = ModelProfile {
            id: "normal".to_string(),
            censor_resilient: false,
            ..Default::default()
        };
        let m2 = ModelProfile {
            id: "resilient".to_string(),
            censor_resilient: true,
            ..Default::default()
        };
        let input = vec![m1, m2];
        let before = ordered_models_for_turn(&input, false);
        assert_eq!(before[0].id, "normal");
        let after = ordered_models_for_turn(&input, true);
        assert_eq!(after[0].id, "resilient");
        assert_eq!(after[1].id, "normal");
    }

    #[test]
    fn test_ordered_models_lite_first() {
        let f1 = ModelProfile {
            id: "gemini-3.7-flash".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            ..Default::default()
        };
        let f2 = ModelProfile {
            id: "gemini-3-flash-preview".to_string(),
            censor_resilient: true,
            prefer_for_nouns: false,
            ..Default::default()
        };
        let l1 = ModelProfile {
            id: "gemini-3.5-flash-lite".to_string(),
            censor_resilient: true,
            prefer_for_nouns: true,
            ..Default::default()
        };
        let l2 = ModelProfile {
            id: "gemini-3.1-flash-lite".to_string(),
            censor_resilient: false,
            prefer_for_nouns: true,
            ..Default::default()
        };
        let input = vec![f1, f2, l1, l2];
        let ordered = ordered_models_lite_first(&input, false);
        assert_eq!(
            ordered.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![
                "gemini-3.5-flash-lite",
                "gemini-3.1-flash-lite",
                "gemini-3.7-flash",
                "gemini-3-flash-preview",
            ]
        );
    }

    #[test]
    fn test_ttft_timeout_uniform_10s() {
        assert_eq!(
            ttft_timeout_for_model("gemini-3.5-flash-lite", Some("minimal"), 2000.0),
            Duration::from_secs(10)
        );
        assert_eq!(
            ttft_timeout_for_model("gemini-3.5-flash-lite", Some("minimal"), 18_000.0),
            Duration::from_secs(10)
        );
        assert_eq!(
            ttft_timeout_for_model("gemini-3.7-flash", Some("low"), 3000.0),
            Duration::from_secs(10)
        );
        assert_eq!(
            ttft_timeout_for_model("gemini-3-flash-preview", Some("high"), 20_000.0),
            Duration::from_secs(10)
        );
        assert_eq!(
            ttft_timeout_for_model("gemini-4-hydrogen", None, 20_000.0),
            Duration::from_secs(10)
        );
    }
}
