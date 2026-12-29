use crate::ai::cli_runner::{call_cli_stream, detect_cli_binary};
use crate::ai::engine::{
    apply_quote_style, build_translation_prompt, clean_ruby_and_parens, compress_repetition,
    estimate_tokens, format_glossary_note, is_obviously_untranslated, line_tokens,
    should_use_prefill, ModelKeyBlacklist, SkipArray, StreamLineEvent, XmlLineStreamParser,
    BYPASS_STAGES,
};
use crate::ai::gemini::{build_http_client, call_gemini_stream, FinishCategory, GeminiCallError};
use crate::ai::hardware::HardwareInfo;
use crate::ai::local_llm::{
    detect_llama_server_exe, resolve_active_model_path, resolve_mmproj_for_model, resolve_models_dir,
    scan_gguf_files, LocalServerManager,
};
use crate::ai::openai_compat::call_openai_compat_stream;
use crate::ai::rate_limit::KeyPool;
use crate::ai::vision::{translate_illustration_text, VisionOutcome};
use crate::epub::save_epub;
use crate::library;
use crate::models::{
    ApiProvider, AppConfig, BilingualSaveMode, ChapterElement, EpubDocument, GlossaryCategory,
    GlossaryEntry, LogLevel, ModelProfile, NovelDocument, SentenceStatus, TranslationProvider,
    TranslationStyleConfig, WorkerEvent, WorkProfile,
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
    work_glossary: Vec<GlossaryEntry>,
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
    let note_text = if !work_glossary.is_empty() {
        let rel = library::select_relevant_glossary(&work_glossary, &compressed_orig, 24);
        format_glossary_note(&rel, "")
    } else {
        cfg.user_note.clone()
    };
    let (messages, ctx_cnt) = build_translation_prompt(
        &note_text,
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
                    None,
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
                    if let Some(v) = resolve_active_model_path(&cfg.local, &scanned) {
                        v
                    } else if let Some((_, p, lbl, _)) =
                        local_server.active_loaded_endpoint().await
                    {
                        let sz = std::fs::metadata(&p)
                            .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                            .unwrap_or(6.0);
                        let low = lbl.to_ascii_lowercase();
                        (p, lbl, low.contains("a4b") || low.contains("moe"), sz)
                    } else {
                        return Err("선택된 로컬 GGUF 모델 파일이 없습니다.".to_string());
                    };
                let mmproj = resolve_mmproj_for_model(&cfg.local, &path, &scanned);
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                        mmproj.as_deref(),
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
                Some(cfg.local.top_p),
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
    work_glossary: Vec<GlossaryEntry>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    pause_for_priority: Arc<AtomicBool>,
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
            work_glossary,
            local_server,
            hw,
            cancel,
            pause_for_priority,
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
        let note_text = if !work_glossary.is_empty() {
            let combined_ctx = format!(
                "{}\n{}\n{}",
                context_pairs
                    .iter()
                    .map(|(o, _)| o.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                batch_lines.join("\n"),
                lookahead_lines.join("\n")
            );
            let rel = library::select_relevant_glossary(&work_glossary, &combined_ctx, 36);
            format_glossary_note(&rel, "")
        } else {
            cfg.user_note.clone()
        };
        let (messages, ctx_cnt) = build_translation_prompt(
            &note_text,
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

    if pause_for_priority.load(Ordering::Relaxed) {
        save_doc_checkpoint(&doc_lock, &source_path);
        let _ = tx.send(WorkerEvent::TokenSpeed(None));
        let _ = tx.send(WorkerEvent::TranslationPausedForPriority);
        repaint.request_repaint();
        return;
    }

    // Any still-pending items (e.g. if all keys were exhausted) go to deferred_retry unless cancelled
    if pause_for_priority.load(Ordering::Relaxed) {
        save_doc_checkpoint(&doc_lock, &source_path);
        let _ = tx.send(WorkerEvent::TokenSpeed(None));
        let _ = tx.send(WorkerEvent::TranslationPausedForPriority);
        repaint.request_repaint();
        return;
    }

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
                            work_glossary.clone(),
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

    // Illustration vision translation pass (optional)
    if cfg.translate_illustrations && !cancel.load(Ordering::Relaxed) {
        run_illustration_translation_pass(
            &cfg,
            &client,
            &doc_lock,
            &source_path,
            &local_server,
            &hw,
            &cancel,
            &tx,
            &repaint,
        )
        .await;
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
    work_glossary: Vec<GlossaryEntry>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    pause_for_priority: Arc<AtomicBool>,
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
                let mmproj = resolve_mmproj_for_model(&cfg.local, &path, &scanned);
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                        mmproj.as_deref(),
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
        let note_text = if !work_glossary.is_empty() {
            let combined_ctx = format!(
                "{}\n{}\n{}",
                context_pairs
                    .iter()
                    .map(|(o, _)| o.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                batch_lines.join("\n"),
                lookahead_lines.join("\n")
            );
            let rel = library::select_relevant_glossary(&work_glossary, &combined_ctx, 36);
            format_glossary_note(&rel, "")
        } else {
            cfg.user_note.clone()
        };
        let (messages, ctx_cnt) = build_translation_prompt(
            &note_text,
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
                        None,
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
                    let local_max_out = cfg.local.max_output_tokens.clamp(1024, 16384);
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
                        Some(cfg.local.top_p),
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

    if pause_for_priority.load(Ordering::Relaxed) {
        save_doc_checkpoint(&doc_lock, &source_path);
        let _ = tx.send(WorkerEvent::TokenSpeed(None));
        let _ = tx.send(WorkerEvent::TranslationPausedForPriority);
        repaint.request_repaint();
        return;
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
                            None,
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
                        Some(cfg.local.top_p),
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
                            work_glossary.clone(),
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

    if cfg.translate_illustrations && !cancel.load(Ordering::Relaxed) {
        run_illustration_translation_pass(
            &cfg,
            &client,
            &doc_lock,
            &source_path,
            &local_server,
            &hw,
            &cancel,
            &tx,
            &repaint,
        )
        .await;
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
    let mut image_translations = HashMap::new();
    for ch in &doc.chapters {
        for el in &ch.elements {
            match el {
                ChapterElement::Text(p) => {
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
                ChapterElement::Image {
                    src_path,
                    ocr_translation: Some(t),
                    ..
                } if !t.trim().is_empty() => {
                    image_translations.insert(format!("{}::{}", ch.filename, src_path), t.clone());
                }
                ChapterElement::Image { .. } => {}
            }
        }
    }
    let _ = save_checkpoint(source_path, total, &completed, &failed, &image_translations);
}

#[allow(clippy::too_many_arguments)]
pub async fn run_illustration_translation_pass(
    cfg: &AppConfig,
    client: &reqwest::Client,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    source_path: &std::path::Path,
    local_server: &LocalServerManager,
    hw: &HardwareInfo,
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
) {
    let emit = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };
    if cfg.translation_provider == TranslationProvider::Cli {
        emit(
            LogLevel::Info,
            "[삽화] CLI 모드는 이미지 비전 번역을 건너뜁니다.".to_string(),
        );
        return;
    }

    let targets: Vec<(String, usize, String, Vec<u8>)> = {
        let doc = doc_lock.read().unwrap();
        let mut list = Vec::new();
        for ch in &doc.chapters {
            for (el_idx, el) in ch.elements.iter().enumerate() {
                if let ChapterElement::Image {
                    src_path,
                    bytes,
                    ocr_translation: None,
                } = el
                {
                    if !bytes.is_empty() {
                        list.push((ch.filename.clone(), el_idx, src_path.clone(), bytes.clone()));
                    }
                }
            }
        }
        list
    };
    if targets.is_empty() {
        return;
    }

    let total = targets.len();
    emit(
        LogLevel::Info,
        format!("\n[삽화] 이미지 내 일본어 텍스트 검사 시작 ({total}장)"),
    );

    for (i, (filename, el_idx, src_path, bytes)) in targets.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match translate_illustration_text(cfg, client, local_server, hw, &bytes, cancel, tx, repaint)
            .await
        {
            Ok(VisionOutcome::Translated(ko)) => {
                {
                    let mut doc = doc_lock.write().unwrap();
                    if let Some(ch) = doc.chapters.iter_mut().find(|c| c.filename == filename) {
                        if let Some(ChapterElement::Image { ocr_translation, .. }) =
                            ch.elements.get_mut(el_idx)
                        {
                            *ocr_translation = Some(ko.clone());
                        }
                    }
                }
                save_doc_checkpoint(doc_lock, source_path);
                let _ = tx.send(WorkerEvent::IllustrationTranslated {
                    filename: filename.clone(),
                    el_idx,
                    result: Ok(Some(ko.clone())),
                });
                let preview: String = ko
                    .chars()
                    .take(40)
                    .map(|c| if c == '\n' { ' ' } else { c })
                    .collect();
                emit(
                    LogLevel::Success,
                    format!(" └─ [삽화 {}/{total}] {src_path} → {preview}", i + 1),
                );
            }
            Ok(VisionOutcome::NoText) => {
                emit(
                    LogLevel::Debug,
                    format!(" └─ [삽화 {}/{total}] 텍스트 없음 ({src_path})", i + 1),
                );
            }
            Ok(VisionOutcome::Skipped(reason)) => {
                if reason.contains("mmproj") || reason.contains("이미지 입력") {
                    emit(LogLevel::Warning, format!(" └─ [삽화 중단] {reason}"));
                    break;
                }
                emit(
                    LogLevel::Debug,
                    format!(" └─ [삽화 {}/{total}] 건너뜀 ({reason})", i + 1),
                );
            }
            Err(e) => {
                if e == "취소됨" {
                    break;
                }
                emit(
                    LogLevel::Warning,
                    format!(" └─ [삽화 {}/{total}] 번역 실패 ({src_path}): {e}", i + 1),
                );
            }
        }
        let pct = 0.95 + (((i + 1) as f32 / total as f32) * 0.03);
        let _ = tx.send(WorkerEvent::TranslationProgress(pct.clamp(0.95, 0.98)));
        repaint.request_repaint();
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_standalone_epub_illustrations(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<EpubDocument>>,
    source_path: PathBuf,
    save_epub_path: Option<PathBuf>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let total = doc_lock
        .read()
        .unwrap()
        .chapters
        .iter()
        .flat_map(|c| c.elements.iter())
        .filter(|el| matches!(el, ChapterElement::Image { bytes, ocr_translation: None, .. } if !bytes.is_empty()))
        .count();
    if total == 0 {
        let _ = tx.send(WorkerEvent::Log {
            level: LogLevel::Info,
            text: "[삽화] 새로 번역할 삽화 이미지가 없습니다.".to_string(),
        });
        let _ = tx.send(WorkerEvent::EpubIllustrationsFinished {
            done_count: 0,
            total: 0,
            error: None,
        });
        repaint.request_repaint();
        return;
    }

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::EpubIllustrationsFinished {
                done_count: 0,
                total,
                error: Some(e),
            });
            repaint.request_repaint();
            return;
        }
    };

    run_illustration_translation_pass(
        &cfg,
        &client,
        &doc_lock,
        &source_path,
        &local_server,
        &hw,
        &cancel,
        &tx,
        &repaint,
    )
    .await;

    let done_count = doc_lock
        .read()
        .unwrap()
        .chapters
        .iter()
        .flat_map(|c| c.elements.iter())
        .filter(|el| {
            matches!(
                el,
                ChapterElement::Image {
                    ocr_translation: Some(t),
                    ..
                } if !t.trim().is_empty()
            )
        })
        .count();

    let mut save_err = None;
    if let Some(out_path) = save_epub_path {
        let snap = doc_lock.read().unwrap().clone();
        if let Err(e) = save_epub(&snap, &out_path, &BilingualSaveMode::KeepCurrent, &[]) {
            save_err = Some(format!("EPUB 저장 실패: {e}"));
        } else {
            let _ = tx.send(WorkerEvent::Log {
                level: LogLevel::Success,
                text: format!("[삽화] EPUB 반영 완료: {}", out_path.display()),
            });
        }
    }

    let _ = tx.send(WorkerEvent::EpubIllustrationsFinished {
        done_count,
        total,
        error: save_err,
    });
    repaint.request_repaint();
}

#[allow(clippy::too_many_arguments)]
pub async fn retranslate_single_illustration(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<EpubDocument>>,
    source_path: PathBuf,
    persist_epub_path: Option<PathBuf>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    filename: String,
    el_idx: usize,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let bytes_opt = {
        let doc = doc_lock.read().unwrap();
        doc.chapters
            .iter()
            .find(|c| c.filename == filename)
            .and_then(|c| c.elements.get(el_idx))
            .and_then(|el| match el {
                ChapterElement::Image { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
    };
    let Some(bytes) = bytes_opt else {
        let _ = tx.send(WorkerEvent::IllustrationTranslated {
            filename,
            el_idx,
            result: Err("이미지를 찾지 못했습니다.".to_string()),
        });
        repaint.request_repaint();
        return;
    };
    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::IllustrationTranslated {
                filename,
                el_idx,
                result: Err(e),
            });
            repaint.request_repaint();
            return;
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let res =
        translate_illustration_text(&cfg, &client, &local_server, &hw, &bytes, &cancel, &tx, &repaint)
            .await;
    let payload = match res {
        Ok(VisionOutcome::Translated(ko)) => {
            {
                let mut doc = doc_lock.write().unwrap();
                if let Some(ch) = doc.chapters.iter_mut().find(|c| c.filename == filename) {
                    if let Some(ChapterElement::Image { ocr_translation, .. }) =
                        ch.elements.get_mut(el_idx)
                    {
                        *ocr_translation = Some(ko.clone());
                    }
                }
            }
            save_doc_checkpoint(&doc_lock, &source_path);
            if let Some(out_path) = persist_epub_path {
                let snap = doc_lock.read().unwrap().clone();
                if let Err(e) = save_epub(&snap, &out_path, &BilingualSaveMode::KeepCurrent, &[]) {
                    let _ = tx.send(WorkerEvent::Log {
                        level: LogLevel::Warning,
                        text: format!("[삽화] EPUB 저장 실패: {e}"),
                    });
                }
            }
            Ok(Some(ko))
        }
        Ok(VisionOutcome::NoText) => Ok(None),
        Ok(VisionOutcome::Skipped(msg)) => Err(msg),
        Err(e) => Err(e),
    };
    let _ = tx.send(WorkerEvent::IllustrationTranslated {
        filename,
        el_idx,
        result: payload,
    });
    repaint.request_repaint();
}

#[allow(clippy::too_many_arguments)]
async fn call_active_backend_once<F>(
    cfg: &AppConfig,
    client: &reqwest::Client,
    local_server: &LocalServerManager,
    hw: &HardwareInfo,
    messages: &[crate::ai::engine::PromptMessage],
    stream: bool,
    temp_boost: f32,
    max_tokens: usize,
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
    mut on_delta: F,
) -> Result<String, GeminiCallError>
where
    F: FnMut(&str) -> bool,
{
    match cfg.translation_provider {
        TranslationProvider::Api => match cfg.api_provider {
            ApiProvider::Gemini => {
                let profile = cfg
                    .active_model_profiles()
                    .into_iter()
                    .next()
                    .ok_or_else(|| GeminiCallError::Fatal("활성화된 Gemini 모델이 없습니다.".to_string()))?;
                let api_key = cfg
                    .api_keys
                    .first()
                    .ok_or_else(|| GeminiCallError::Fatal("등록된 Gemini API 키가 없습니다.".to_string()))?;
                let temp = (profile.base_temp + temp_boost).min(1.5);
                let thinking_opt = if profile.thinking_level.eq_ignore_ascii_case("default") {
                    None
                } else {
                    Some(profile.thinking_level.as_str())
                };
                call_gemini_stream(
                    client,
                    api_key,
                    &profile.id,
                    messages,
                    stream,
                    Some(temp),
                    profile.top_p,
                    thinking_opt,
                    max_tokens,
                    if stream {
                        Some(Duration::from_secs(15))
                    } else {
                        None
                    },
                    cancel,
                    |d| on_delta(d),
                    |_| {},
                )
                .await
                .map(|r| r.raw_text)
            }
            ApiProvider::ChatGpt => {
                let api_key = cfg
                    .openai
                    .api_keys
                    .first()
                    .ok_or_else(|| GeminiCallError::Fatal("등록된 OpenAI API 키가 없습니다.".to_string()))?;
                let temp = (cfg.openai.base_temp + temp_boost).min(1.5);
                call_openai_compat_stream(
                    client,
                    &cfg.openai.base_url,
                    Some(api_key.as_str()),
                    &cfg.openai.model,
                    messages,
                    stream,
                    Some(temp),
                    None,
                    max_tokens,
                    false,
                    if stream {
                        Some(Duration::from_secs(30))
                    } else {
                        None
                    },
                    cancel,
                    |d| on_delta(d),
                    |_| {},
                )
                .await
                .map(|r| r.raw_text)
            }
        },
        TranslationProvider::Local => {
            let (url, model) = if cfg.local.use_external_server {
                let u = cfg.local.external_server_url.trim().to_string();
                let m = cfg.local.external_model_name.trim().to_string();
                if u.is_empty() || m.is_empty() {
                    return Err(GeminiCallError::Fatal(
                        "외부 로컬 서버 URL과 모델명을 입력하세요.".to_string(),
                    ));
                }
                (u, m)
            } else {
                let exe_path = detect_llama_server_exe(&cfg.local.llama_server_path)
                    .ok_or_else(|| GeminiCallError::Fatal("llama-server.exe를 찾지 못했습니다.".to_string()))?;
                let scanned = scan_gguf_files(&resolve_models_dir(&cfg.local));
                let (path, label, is_moe, size_gb) =
                    if let Some(v) = resolve_active_model_path(&cfg.local, &scanned) {
                        v
                    } else if let Some((_, p, lbl, _)) =
                        local_server.active_loaded_endpoint().await
                    {
                        let sz = std::fs::metadata(&p)
                            .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                            .unwrap_or(6.0);
                        let low = lbl.to_ascii_lowercase();
                        (p, lbl, low.contains("a4b") || low.contains("moe"), sz)
                    } else {
                        return Err(GeminiCallError::Fatal(
                            "선택된 로컬 GGUF 모델 파일이 없습니다.".to_string(),
                        ));
                    };
                let mmproj = resolve_mmproj_for_model(&cfg.local, &path, &scanned);
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                        mmproj.as_deref(),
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
                        .await
                        .map_err(GeminiCallError::Fatal)?
                        .0
                };
                (format!("http://127.0.0.1:{port}/v1"), "local".to_string())
            };
            let temp = (cfg.local.temperature + temp_boost).min(1.2);
            let out_cap = max_tokens.min(cfg.local.max_output_tokens.clamp(1024, 16384));
            call_openai_compat_stream(
                client,
                &url,
                None,
                &model,
                messages,
                stream,
                Some(temp),
                Some(cfg.local.top_p),
                out_cap,
                true,
                None,
                cancel,
                |d| on_delta(d),
                |_| {},
            )
            .await
            .map(|r| r.raw_text)
        }
        TranslationProvider::Cli => {
            let tool = cfg.cli.tool;
            if detect_cli_binary(tool, cfg.cli.path_for(tool)).is_none() {
                return Err(GeminiCallError::Fatal(format!(
                    "{} 실행 파일을 찾지 못했습니다.",
                    tool.label()
                )));
            }
            let model = cfg.cli.model_for(tool);
            let effort = cfg.cli.effort_for(tool, model);
            call_cli_stream(
                tool,
                cfg.cli.path_for(tool),
                model,
                &effort,
                messages,
                cfg.cli.timeout_secs,
                cancel,
                |d| on_delta(d),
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
                out.text
            })
        }
    }
}

fn active_chunk_and_context(cfg: &AppConfig) -> (usize, usize, usize) {
    match cfg.translation_provider {
        TranslationProvider::Api => match cfg.api_provider {
            ApiProvider::Gemini => {
                let tok = cfg
                    .active_model_profiles()
                    .first()
                    .map(|p| p.max_chunk_tokens)
                    .unwrap_or(8192);
                (tok, cfg.prev_context_lines, cfg.next_context_lines)
            }
            ApiProvider::ChatGpt => (
                cfg.openai.max_chunk_tokens,
                cfg.openai.prev_context_lines,
                cfg.openai.next_context_lines,
            ),
        },
        TranslationProvider::Local => (
            cfg.local
                .max_chunk_tokens
                .min((cfg.local.context_size * 45 / 100).max(512)),
            cfg.local.prev_context_lines,
            cfg.local.next_context_lines,
        ),
        TranslationProvider::Cli => (
            cfg.cli.chunk_tokens_for(cfg.cli.tool),
            cfg.cli.prev_context_lines,
            cfg.cli.next_context_lines,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn retranslate_epub_paragraph(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<EpubDocument>>,
    work_glossary: Vec<GlossaryEntry>,
    source_path: Option<PathBuf>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    filename: String,
    tag_id: String,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let extracted = {
        let doc = doc_lock.read().unwrap();
        doc.chapters
            .iter()
            .find(|c| c.filename == filename)
            .and_then(|ch| {
                let flat: Vec<(String, String, String, Option<String>)> = ch
                    .elements
                    .iter()
                    .filter_map(|el| match el {
                        ChapterElement::Text(p) => Some(p.sentences.iter()),
                        ChapterElement::Image { .. } => None,
                    })
                    .flatten()
                    .map(|s| {
                        let done = (s.status == SentenceStatus::Completed && !s.trans.is_empty())
                            .then(|| s.trans.clone());
                        (s.tag_id.clone(), s.sent_id.clone(), s.orig_ai_html.clone(), done)
                    })
                    .collect();
                let indices: Vec<usize> = flat
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (tid, _, _, _))| (tid == &tag_id).then_some(i))
                    .collect();
                let (&first, &last) = (indices.first()?, indices.last()?);
                let targets: Vec<(String, String)> = indices
                    .iter()
                    .map(|&i| (flat[i].1.clone(), flat[i].2.clone()))
                    .collect();
                let mut prev = Vec::new();
                for (_, _, o, t_opt) in flat[..first].iter().rev() {
                    if let Some(t) = t_opt {
                        prev.push((compress_repetition(o), t.clone()));
                        if prev.len() >= 3 {
                            break;
                        }
                    }
                }
                prev.reverse();
                let mut next = Vec::new();
                for (_, _, o, _) in flat[last + 1..].iter() {
                    if !o.trim().is_empty() {
                        next.push(compress_repetition(o));
                        if next.len() >= 2 {
                            break;
                        }
                    }
                }
                Some((targets, prev, next))
            })
    };

    let Some((targets, prev, next)) = extracted else {
        let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
            filename,
            result: Err("문단을 찾지 못했습니다.".to_string()),
        });
        repaint.request_repaint();
        return;
    };

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
                filename,
                result: Err(e),
            });
            repaint.request_repaint();
            return;
        }
    };
    let batch_lines: Vec<String> = targets.iter().map(|(_, o)| compress_repetition(o)).collect();
    let note_text = if !work_glossary.is_empty() {
        let rel = library::select_relevant_glossary(&work_glossary, &batch_lines.join("\n"), 24);
        format_glossary_note(&rel, "")
    } else {
        cfg.user_note.clone()
    };
    let (messages, ctx_cnt) =
        build_translation_prompt(&note_text, &cfg.style, &prev, &batch_lines, &next, false);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut parser = XmlLineStreamParser::new(ctx_cnt);
    let mut results: Vec<(Option<usize>, String)> = Vec::new();
    let call_res = call_active_backend_once(
        &cfg,
        &client,
        &local_server,
        &hw,
        &messages,
        false,
        0.15,
        4096,
        &cancel,
        &tx,
        &repaint,
        |d| {
            for ev in parser.feed_chunk(d) {
                if let StreamLineEvent::Translated { rel_idx, text } = ev {
                    results.push((rel_idx, text));
                }
            }
            true
        },
    )
    .await;
    if let Err(e) = call_res {
        let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
            filename,
            result: Err(format!("{e:?}")),
        });
        repaint.request_repaint();
        return;
    }
    for ev in parser.finish() {
        if let StreamLineEvent::Translated { rel_idx, text } = ev {
            results.push((rel_idx, text));
        }
    }

    let mut updated = 0usize;
    let mut cursor = 0usize;
    let mut done_slots = HashSet::new();
    for (rel_opt, raw) in results {
        let slot = match rel_opt {
            Some(r) => {
                cursor = r + 1;
                r
            }
            None => {
                while cursor < targets.len() && done_slots.contains(&cursor) {
                    cursor += 1;
                }
                let r = cursor;
                cursor += 1;
                r
            }
        };
        if done_slots.contains(&slot) {
            continue;
        }
        let Some((sent_id, orig)) = targets.get(slot) else {
            continue;
        };
        let cleaned = apply_quote_style(&clean_ruby_and_parens(&raw), cfg.style.convert_quotes);
        if is_obviously_untranslated(orig, &cleaned) {
            continue;
        }
        done_slots.insert(slot);
        doc_lock
            .write()
            .unwrap()
            .update_sentence(&filename, sent_id, cleaned, false);
        let _ = tx.send(WorkerEvent::SentenceRealtime {
            filename: filename.clone(),
            sent_id: sent_id.clone(),
        });
        updated += 1;
    }
    if updated > 0 {
        if let Some(src) = source_path.as_deref() {
            save_doc_checkpoint(&doc_lock, src);
        }
    }
    let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
        filename,
        result: if updated > 0 {
            Ok(updated)
        } else {
            Err("번역된 문장이 반환되지 않았습니다.".to_string())
        },
    });
    repaint.request_repaint();
}

#[allow(clippy::too_many_arguments)]
async fn call_novel_backend_once<F>(
    cfg: &AppConfig,
    client: &reqwest::Client,
    local_endpoint: Option<&(String, String)>,
    local_server: &LocalServerManager,
    hw: &HardwareInfo,
    messages: &[crate::ai::engine::PromptMessage],
    stream: bool,
    temp_boost: f32,
    max_tokens: usize,
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
    mut on_delta: F,
) -> Result<String, GeminiCallError>
where
    F: FnMut(&str) -> bool,
{
    if cfg.translation_provider == TranslationProvider::Local {
        let Some((url, model)) = local_endpoint else {
            return call_active_backend_once(
                cfg,
                client,
                local_server,
                hw,
                messages,
                stream,
                temp_boost,
                max_tokens,
                cancel,
                tx,
                repaint,
                on_delta,
            )
            .await;
        };
        let temp = (cfg.local.temperature + temp_boost).min(1.2);
        let out_cap = max_tokens.min(cfg.local.max_output_tokens.clamp(1024, 16384));
        return call_openai_compat_stream(
            client,
            url,
            None,
            model,
            messages,
            stream,
            Some(temp),
            Some(cfg.local.top_p),
            out_cap,
            true,
            None,
            cancel,
            |d| on_delta(d),
            |_| {},
        )
        .await
        .map(|r| r.raw_text);
    }
    call_active_backend_once(
        cfg,
        client,
        local_server,
        hw,
        messages,
        stream,
        temp_boost,
        max_tokens,
        cancel,
        tx,
        repaint,
        on_delta,
    )
    .await
}

fn try_plain_single_line_fallback(raw: &str, orig: &str, convert_quotes: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("<main") || trimmed.contains("<p") {
        return None;
    }
    let non_empty_lines = trimmed.lines().filter(|l| !l.trim().is_empty()).count();
    if non_empty_lines == 0 || non_empty_lines > 3 {
        return None;
    }
    let cleaned = apply_quote_style(&clean_ruby_and_parens(trimmed), convert_quotes);
    if cleaned.trim().is_empty() || is_obviously_untranslated(orig, &cleaned) {
        return None;
    }
    Some(cleaned)
}

#[allow(clippy::too_many_arguments)]
async fn translate_novel_doc_core(
    cfg: &AppConfig,
    doc_lock: &Arc<RwLock<NovelDocument>>,
    work_glossary: &[GlossaryEntry],
    style_override: Option<&TranslationStyleConfig>,
    local_server: &LocalServerManager,
    hw: &HardwareInfo,
    cancel: &Arc<AtomicBool>,
    tx: &UnboundedSender<WorkerEvent>,
    repaint: &egui::Context,
    emit_finish: bool,
) -> (usize, bool, Option<String>) {
    let emit = |level: LogLevel, text: String| {
        let _ = tx.send(WorkerEvent::Log { level, text });
        repaint.request_repaint();
    };
    let doc_id_early = doc_lock.read().unwrap().id.clone();
    let fail_now = |msg: String| -> (usize, bool, Option<String>) {
        emit(LogLevel::Error, format!("[웹/TXT] {msg}"));
        let _ = tx.send(WorkerEvent::TokenSpeed(None));
        if emit_finish {
            let _ = tx.send(WorkerEvent::NovelTranslationFinished {
                doc_id: doc_id_early.clone(),
                cancelled: false,
                error: Some(msg.clone()),
            });
            repaint.request_repaint();
        }
        (0, false, Some(msg))
    };

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => return fail_now(e),
    };

    // Pre-resolve local endpoint ONCE before starting the batch loop
    let local_endpoint: Option<(String, String)> = match cfg.translation_provider {
        TranslationProvider::Local => {
            if cfg.local.use_external_server {
                let u = cfg.local.external_server_url.trim().to_string();
                let m = cfg.local.external_model_name.trim().to_string();
                if u.is_empty() || m.is_empty() {
                    return fail_now("외부 로컬 서버 URL과 모델명을 입력하세요.".to_string());
                }
                Some((u, m))
            } else {
                let Some(exe_path) = detect_llama_server_exe(&cfg.local.llama_server_path) else {
                    return fail_now("llama-server.exe를 찾지 못했습니다.".to_string());
                };
                let scanned = scan_gguf_files(&resolve_models_dir(&cfg.local));
                let (path, label, is_moe, size_gb) =
                    if let Some(v) = resolve_active_model_path(&cfg.local, &scanned) {
                        v
                    } else if let Some((_, p, lbl, _)) =
                        local_server.active_loaded_endpoint().await
                    {
                        let sz = std::fs::metadata(&p)
                            .map(|m| m.len() as f64 / (1024.0 * 1024.0 * 1024.0))
                            .unwrap_or(6.0);
                        let low = lbl.to_ascii_lowercase();
                        (p, lbl, low.contains("a4b") || low.contains("moe"), sz)
                    } else {
                        return fail_now("선택된 로컬 GGUF 모델 파일이 없습니다.".to_string());
                    };
                let mmproj = resolve_mmproj_for_model(&cfg.local, &path, &scanned);
                let port = if let Some(p) = local_server
                    .loaded_port_for(
                        &path,
                        &exe_path,
                        cfg.local.context_size,
                        cfg.local.gpu_layers,
                        mmproj.as_deref(),
                    )
                    .await
                {
                    p
                } else {
                    match local_server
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
                        .await
                    {
                        Ok((p, _)) => p,
                        Err(e) => return fail_now(format!("로컬 모델 로드 실패: {e}")),
                    }
                };
                Some((format!("http://127.0.0.1:{port}/v1"), "local".to_string()))
            }
        }
        TranslationProvider::Cli => {
            let tool = cfg.cli.tool;
            if detect_cli_binary(tool, cfg.cli.path_for(tool)).is_none() {
                return fail_now(format!("{} 실행 파일을 찾지 못했습니다.", tool.label()));
            }
            None
        }
        TranslationProvider::Api => None,
    };

    let style = style_override.unwrap_or(&cfg.style);
    let (doc_id, doc_title, items) = {
        let doc = doc_lock.read().unwrap();
        let mut list = Vec::new();
        for p in &doc.paragraphs {
            if p.is_blank_separator {
                continue;
            }
            for s in &p.sentences {
                list.push((s.sent_id.clone(), s.orig_raw.clone(), s.status, s.trans.clone()));
            }
        }
        (doc.id.clone(), doc.title.clone(), list)
    };
    let total = items.len();
    let originals: Vec<String> = items.iter().map(|(_, o, _, _)| compress_repetition(o)).collect();
    let mut skip = SkipArray::new(total);
    let mut done_count = 0usize;
    for (i, (sid, orig, st, tr)) in items.iter().enumerate() {
        if *st == SentenceStatus::Completed && !tr.trim().is_empty() {
            skip.mark_done(i);
            done_count += 1;
        } else if !orig.chars().any(|c| c.is_alphanumeric()) {
            let replaced = apply_quote_style(orig, style.convert_quotes);
            doc_lock.write().unwrap().update_sentence(sid, replaced, false);
            skip.mark_done(i);
            done_count += 1;
        }
    }

    emit(
        LogLevel::Info,
        format!(
            "[웹/TXT] 번역 시작 ({doc_title} · 총 {total}줄 · 완료 {done_count}줄 · 방식: {})",
            cfg.active_backend_summary()
        ),
    );

    let (max_chunk_tokens, base_prev_limit, base_next_limit) = active_chunk_and_context(cfg);
    let mut line_attempts = vec![0u8; total];
    let mut deferred_indices: Vec<usize> = Vec::new();
    let mut consecutive_errors = 0usize;
    let mut zero_parse_streak = 0usize;
    let mut retry_max_lines: Option<usize> = None;
    let mut batch_num = 0usize;
    let mut last_error: Option<String> = None;

    while !skip.is_all_done() && !cancel.load(Ordering::Relaxed) {
        let mut chunk = skip.build_chunk(&originals, max_chunk_tokens);
        if let Some(max_l) = retry_max_lines {
            chunk.truncate(max_l.max(1));
        }
        if chunk.is_empty() {
            break;
        }
        batch_num += 1;

        let (prev_limit, next_limit) = if zero_parse_streak > 0 {
            (0, 0)
        } else {
            (base_prev_limit, base_next_limit)
        };
        let first_idx = chunk[0].0;
        let last_idx = chunk.last().map(|&(i, _)| i).unwrap_or(first_idx);
        let mut prev_pairs = Vec::new();
        if prev_limit > 0 {
            let doc = doc_lock.read().unwrap();
            for pi in (0..first_idx).rev() {
                if originals[pi].trim().is_empty() {
                    continue;
                }
                let sid = &items[pi].0;
                if let Some(tr) = doc.paragraphs.iter().flat_map(|p| p.sentences.iter()).find(|s| {
                    &s.sent_id == sid
                        && s.status == SentenceStatus::Completed
                        && !s.trans.trim().is_empty()
                }) {
                    prev_pairs.push((originals[pi].clone(), tr.trans.clone()));
                    if prev_pairs.len() >= prev_limit {
                        break;
                    }
                }
            }
            prev_pairs.reverse();
        }
        let lookahead: Vec<String> = originals
            .iter()
            .skip(last_idx + 1)
            .filter(|l| !l.trim().is_empty())
            .take(next_limit)
            .cloned()
            .collect();
        let batch_lines: Vec<String> = chunk.iter().map(|(_, s)| s.clone()).collect();
        let combined_ctx = format!(
            "{}\n{}\n{}",
            prev_pairs.iter().map(|(o, _)| o.as_str()).collect::<Vec<_>>().join("\n"),
            batch_lines.join("\n"),
            lookahead.join("\n")
        );
        let relevant = library::select_relevant_glossary(work_glossary, &combined_ctx, 36);
        let note = format_glossary_note(&relevant, &cfg.user_note);
        let (messages, ctx_cnt) =
            build_translation_prompt(&note, style, &prev_pairs, &batch_lines, &lookahead, false);

        emit(
            LogLevel::Info,
            format!(
                "\n[배치 {batch_num}] {} · {}줄",
                cfg.active_backend_summary(),
                chunk.len()
            ),
        );

        let mut parser = XmlLineStreamParser::new(ctx_cnt);
        let mut completed_in_call = 0usize;
        let mut seq_cursor = 0usize;
        let mut done_in_batch = HashSet::new();
        let mut speed_meter = TokenSpeedMeter::new();

        let mut apply_events = |events: Vec<StreamLineEvent>| -> bool {
            for ev in events {
                if let StreamLineEvent::Translated { rel_idx, text } = ev {
                    let slot = match rel_idx {
                        Some(r) => {
                            seq_cursor = r.saturating_add(1);
                            r
                        }
                        None => {
                            while seq_cursor < chunk.len()
                                && done_in_batch.contains(&chunk[seq_cursor].0)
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
                    if done_in_batch.contains(&global_idx) {
                        continue;
                    }
                    let (ref sid, ref orig, _, _) = items[global_idx];
                    let cleaned =
                        apply_quote_style(&clean_ruby_and_parens(&text), style.convert_quotes);
                    if is_obviously_untranslated(orig, &cleaned) {
                        continue;
                    }
                    skip.mark_done(global_idx);
                    done_in_batch.insert(global_idx);
                    completed_in_call += 1;
                    done_count += 1;
                    doc_lock.write().unwrap().update_sentence(sid, cleaned.clone(), false);
                    let idx_str = format!("[{done_count}/{total}]");
                    let pad = " ".repeat(idx_str.len());
                    let _ = tx.send(WorkerEvent::Log {
                        level: LogLevel::Info,
                        text: format!("{idx_str} [원문] {orig}"),
                    });
                    let _ = tx.send(WorkerEvent::Log {
                        level: LogLevel::Success,
                        text: format!("{pad} [번역] {cleaned}"),
                    });
                    let _ = tx.send(WorkerEvent::NovelSentenceUpdated {
                        doc_id: doc_id.clone(),
                        sent_id: sid.clone(),
                    });
                    if total > 0 {
                        let _ = tx.send(WorkerEvent::TranslationProgress(
                            (done_count as f32 / total as f32).clamp(0.0, 1.0),
                        ));
                    }
                    repaint.request_repaint();
                }
            }
            true
        };

        let temp_boost = if cfg.translation_provider == TranslationProvider::Local
            && zero_parse_streak > 0
        {
            0.12 * (zero_parse_streak.min(3) as f32)
        } else {
            0.0
        };
        let call_res = call_novel_backend_once(
            cfg,
            &client,
            local_endpoint.as_ref(),
            local_server,
            hw,
            &messages,
            true,
            temp_boost,
            8192,
            cancel,
            tx,
            repaint,
            |delta| {
                speed_meter.on_delta(delta, tx, repaint);
                apply_events(parser.feed_chunk(delta))
            },
        )
        .await;
        speed_meter.finish_batch(tx, repaint);

        match call_res {
            Ok(ref raw_text) => {
                consecutive_errors = 0;
                let tail = parser.finish();
                if !tail.is_empty() {
                    apply_events(tail);
                }
                if completed_in_call == 0 && chunk.len() == 1 {
                    let global_idx = chunk[0].0;
                    let (ref sid, ref orig, _, _) = items[global_idx];
                    if let Some(cleaned) =
                        try_plain_single_line_fallback(raw_text, orig, style.convert_quotes)
                    {
                        skip.mark_done(global_idx);
                        done_in_batch.insert(global_idx);
                        completed_in_call += 1;
                        done_count += 1;
                        doc_lock.write().unwrap().update_sentence(sid, cleaned.clone(), false);
                        emit(LogLevel::Success, format!("[{done_count}/{total}] [번역] {cleaned}"));
                        let _ = tx.send(WorkerEvent::NovelSentenceUpdated {
                            doc_id: doc_id.clone(),
                            sent_id: sid.clone(),
                        });
                    }
                }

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
                        if !done_in_batch.contains(&global_idx) {
                            line_attempts[global_idx] = line_attempts[global_idx].saturating_add(1);
                            if line_attempts[global_idx] >= 3 {
                                deferred_indices.push(global_idx);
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
                        if !done_in_batch.contains(&global_idx) {
                            line_attempts[global_idx] = line_attempts[global_idx].saturating_add(1);
                            if line_attempts[global_idx] >= 3 {
                                deferred_indices.push(global_idx);
                                skip.mark_done(global_idx);
                            }
                        }
                    }
                }
            }
            Err(GeminiCallError::Cancelled) => {
                emit(LogLevel::Warning, "[웹/TXT] 사용자 요청으로 중단됨".to_string());
                break;
            }
            Err(GeminiCallError::Fatal(msg)) | Err(GeminiCallError::DailyQuota(msg)) => {
                emit(LogLevel::Error, format!("[오류] 번역 중단: {msg}"));
                last_error = Some(msg);
                break;
            }
            Err(GeminiCallError::RateLimited(msg)) => {
                consecutive_errors += 1;
                emit(LogLevel::Warning, format!("[요청 제한] 6초 대기: {msg}"));
                last_error = Some(msg);
                if consecutive_errors >= 5 || sleep_cancelable(Duration::from_secs(6), cancel).await
                {
                    break;
                }
            }
            Err(e) => {
                consecutive_errors += 1;
                let msg = format!("{e:?}");
                emit(
                    LogLevel::Warning,
                    format!("[웹/TXT] 호출 오류 ({consecutive_errors}/4): {msg}"),
                );
                last_error = Some(msg);
                if consecutive_errors >= 4 {
                    break;
                }
                if sleep_cancelable(Duration::from_secs(3), cancel).await {
                    break;
                }
            }
        }

        if completed_in_call > 0 {
            let snapshot = doc_lock.read().unwrap().clone();
            let _ = library::save_cached_episode(&snapshot);
        }
    }

    // Stage 2: solo recovery for deferred lines (no context, mild temp boost, plain-text fallback)
    if !cancel.load(Ordering::Relaxed) && !deferred_indices.is_empty() {
        emit(
            LogLevel::Info,
            format!("\n[웹/TXT] 미완료 {}문장 단독 복구 시도", deferred_indices.len()),
        );
        for global_idx in deferred_indices {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let (ref sid, ref orig, _, _) = items[global_idx];
            let relevant = library::select_relevant_glossary(work_glossary, orig, 20);
            let note = format_glossary_note(&relevant, &cfg.user_note);
            let (messages, ctx_cnt) =
                build_translation_prompt(&note, style, &[], &[originals[global_idx].clone()], &[], false);
            let mut parser = XmlLineStreamParser::new(ctx_cnt);
            let mut parsed: Option<String> = None;
            let res = call_novel_backend_once(
                cfg,
                &client,
                local_endpoint.as_ref(),
                local_server,
                hw,
                &messages,
                false,
                0.2,
                2048,
                cancel,
                tx,
                repaint,
                |d| {
                    for ev in parser.feed_chunk(d) {
                        if let StreamLineEvent::Translated { text, .. } = ev {
                            if parsed.is_none() {
                                parsed = Some(text);
                            }
                        }
                    }
                    true
                },
            )
            .await;
            if let Ok(ref raw_text) = res {
                if parsed.is_none() {
                    for ev in parser.finish() {
                        if let StreamLineEvent::Translated { text, .. } = ev {
                            parsed = Some(text);
                            break;
                        }
                    }
                }
                let cleaned_opt = parsed
                    .map(|raw| apply_quote_style(&clean_ruby_and_parens(&raw), style.convert_quotes))
                    .filter(|c| !is_obviously_untranslated(orig, c))
                    .or_else(|| try_plain_single_line_fallback(raw_text, orig, style.convert_quotes));
                if let Some(cleaned) = cleaned_opt {
                    done_count += 1;
                    doc_lock.write().unwrap().update_sentence(sid, cleaned.clone(), false);
                    emit(LogLevel::Success, format!(" └─ [복구] {cleaned}"));
                    let _ = tx.send(WorkerEvent::NovelSentenceUpdated {
                        doc_id: doc_id.clone(),
                        sent_id: sid.clone(),
                    });
                    continue;
                }
            }
            doc_lock
                .write()
                .unwrap()
                .mark_sentence_status(sid, SentenceStatus::Failed);
        }
    }

    let snapshot = doc_lock.read().unwrap().clone();
    let _ = library::save_cached_episode(&snapshot);
    let _ = tx.send(WorkerEvent::TokenSpeed(None));
    let cancelled = cancel.load(Ordering::Relaxed);
    if emit_finish {
        let _ = tx.send(WorkerEvent::NovelTranslationFinished {
            doc_id,
            cancelled,
            error: last_error.clone(),
        });
        repaint.request_repaint();
    }
    (done_count, cancelled, last_error)
}

#[allow(clippy::too_many_arguments)]
pub async fn run_novel_translation_pipeline(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<NovelDocument>>,
    work_glossary: Vec<GlossaryEntry>,
    style_override: Option<TranslationStyleConfig>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let _ = translate_novel_doc_core(
        &cfg,
        &doc_lock,
        &work_glossary,
        style_override.as_ref(),
        &local_server,
        &hw,
        &cancel,
        &tx,
        &repaint,
        true,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
pub async fn run_batch_episodes_pipeline(
    cfg: AppConfig,
    work: WorkProfile,
    episode_ids: Vec<String>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let total = episode_ids.len();
    let client = match crate::web::build_web_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::NovelBatchFinished {
                work_id: work.id,
                completed: 0,
                total,
                cancelled: false,
                error: Some(e),
            });
            repaint.request_repaint();
            return;
        }
    };
    let mut completed = 0usize;
    let mut last_err = None;
    for (idx, ep_id) in episode_ids.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(ep) = work.episodes.iter().find(|e| e.episode_id == ep_id) else {
            continue;
        };
        let _ = tx.send(WorkerEvent::NovelBatchProgress {
            work_id: work.id.clone(),
            index: idx + 1,
            total,
            title: ep.title.clone(),
        });
        repaint.request_repaint();

        let doc = if let Some(cached) = library::load_cached_episode(&work.id, &ep.episode_id) {
            cached
        } else {
            match crate::web::fetch_episode(&client, &ep.url, Some(&work.id)).await {
                Ok(mut fetched) => {
                    fetched.doc.work_id = Some(work.id.clone());
                    fetched.doc.episode_id = Some(ep.episode_id.clone());
                    if fetched.doc.title.trim().is_empty() {
                        fetched.doc.title = ep.title.clone();
                    }
                    let _ = library::save_cached_episode(&fetched.doc);
                    fetched.doc
                }
                Err(e) => {
                    last_err = Some(format!("{} 수신 실패: {e}", ep.title));
                    continue;
                }
            }
        };

        let doc_lock = Arc::new(RwLock::new(doc));
        let (_, cancelled, err) = translate_novel_doc_core(
            &cfg,
            &doc_lock,
            &work.glossary,
            Some(&work.style),
            &local_server,
            &hw,
            &cancel,
            &tx,
            &repaint,
            false,
        )
        .await;
        if let Some(e) = err {
            last_err = Some(e);
        } else if !cancelled {
            completed += 1;
        }
        if cancelled {
            break;
        }
    }

    let _ = tx.send(WorkerEvent::NovelBatchFinished {
        work_id: work.id,
        completed,
        total,
        cancelled: cancel.load(Ordering::Relaxed),
        error: last_err,
    });
    repaint.request_repaint();
}

#[allow(clippy::too_many_arguments)]
pub async fn retranslate_novel_sentence(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<NovelDocument>>,
    work_glossary: Vec<GlossaryEntry>,
    style_override: Option<TranslationStyleConfig>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    sent_id: String,
    temp_boost: f32,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) -> Result<String, String> {
    let style = style_override.unwrap_or_else(|| cfg.style.clone());
    let (doc_id, original, prev, next) = {
        let doc = doc_lock.read().unwrap();
        let flat: Vec<(String, String, Option<String>)> = doc
            .paragraphs
            .iter()
            .filter(|p| !p.is_blank_separator)
            .flat_map(|p| p.sentences.iter())
            .map(|s| {
                let done = (s.status == SentenceStatus::Completed && !s.trans.trim().is_empty())
                    .then(|| s.trans.clone());
                (s.sent_id.clone(), s.orig_raw.clone(), done)
            })
            .collect();
        let pos = flat
            .iter()
            .position(|(sid, _, _)| sid == &sent_id)
            .ok_or_else(|| "문장을 찾지 못했습니다.".to_string())?;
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
            if !o.trim().is_empty() {
                next.push(compress_repetition(o));
                if next.len() >= 2 {
                    break;
                }
            }
        }
        (doc.id.clone(), orig, prev, next)
    };
    let client = build_http_client()?;
    let relevant = library::select_relevant_glossary(&work_glossary, &original, 24);
    let note = format_glossary_note(&relevant, &cfg.user_note);
    let (messages, ctx_cnt) = build_translation_prompt(
        &note,
        &style,
        &prev,
        &[compress_repetition(&original)],
        &next,
        false,
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let mut parser = XmlLineStreamParser::new(ctx_cnt);
    let mut parsed = None;
    call_active_backend_once(
        &cfg,
        &client,
        &local_server,
        &hw,
        &messages,
        false,
        temp_boost,
        2048,
        &cancel,
        &tx,
        &repaint,
        |d| {
            for ev in parser.feed_chunk(d) {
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
    .map_err(|e| format!("{e:?}"))?;
    if parsed.is_none() {
        for ev in parser.finish() {
            if let StreamLineEvent::Translated { text, .. } = ev {
                parsed = Some(text);
                break;
            }
        }
    }
    let raw = parsed.ok_or_else(|| "응답에서 번역 줄을 파싱하지 못했습니다.".to_string())?;
    let cleaned = apply_quote_style(&clean_ruby_and_parens(&raw), style.convert_quotes);
    if cleaned.trim().is_empty() || is_obviously_untranslated(&original, &cleaned) {
        return Err("미번역 또는 불완전한 응답이 반환되었습니다.".to_string());
    }
    {
        let mut doc = doc_lock.write().unwrap();
        doc.update_sentence(&sent_id, cleaned.clone(), false);
        let _ = library::save_cached_episode(&doc);
    }
    let _ = tx.send(WorkerEvent::NovelSentenceUpdated { doc_id, sent_id });
    repaint.request_repaint();
    Ok(cleaned)
}

#[allow(clippy::too_many_arguments)]
pub async fn retranslate_novel_paragraph(
    cfg: AppConfig,
    doc_lock: Arc<RwLock<NovelDocument>>,
    work_glossary: Vec<GlossaryEntry>,
    style_override: Option<TranslationStyleConfig>,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    para_id: usize,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let style = style_override.unwrap_or_else(|| cfg.style.clone());
    let extracted = {
        let doc = doc_lock.read().unwrap();
        let flat: Vec<(usize, String, String, Option<String>)> = doc
            .paragraphs
            .iter()
            .filter(|p| !p.is_blank_separator)
            .flat_map(|p| {
                let pid = p.para_id;
                p.sentences.iter().map(move |s| {
                    let done = (s.status == SentenceStatus::Completed && !s.trans.trim().is_empty())
                        .then(|| s.trans.clone());
                    (pid, s.sent_id.clone(), s.orig_raw.clone(), done)
                })
            })
            .collect();
        let indices: Vec<usize> = flat
            .iter()
            .enumerate()
            .filter_map(|(i, (pid, _, _, _))| (*pid == para_id).then_some(i))
            .collect();
        if let (Some(&first), Some(&last)) = (indices.first(), indices.last()) {
            let targets: Vec<(String, String)> = indices
                .iter()
                .map(|&i| (flat[i].1.clone(), flat[i].2.clone()))
                .collect();
            let mut prev = Vec::new();
            for (_, _, o, t_opt) in flat[..first].iter().rev() {
                if let Some(t) = t_opt {
                    prev.push((compress_repetition(o), t.clone()));
                    if prev.len() >= 3 {
                        break;
                    }
                }
            }
            prev.reverse();
            let mut next = Vec::new();
            for (_, _, o, _) in flat[last + 1..].iter() {
                if !o.trim().is_empty() {
                    next.push(compress_repetition(o));
                    if next.len() >= 2 {
                        break;
                    }
                }
            }
            Some((doc.id.clone(), targets, prev, next))
        } else {
            None
        }
    };
    let Some((doc_id, targets, prev, next)) = extracted else {
        let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
            filename: String::new(),
            result: Err("문단을 찾지 못했습니다.".to_string()),
        });
        repaint.request_repaint();
        return;
    };
    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
                filename: doc_id,
                result: Err(e),
            });
            repaint.request_repaint();
            return;
        }
    };
    let batch_lines: Vec<String> = targets.iter().map(|(_, o)| compress_repetition(o)).collect();
    let combined = batch_lines.join("\n");
    let relevant = library::select_relevant_glossary(&work_glossary, &combined, 24);
    let note = format_glossary_note(&relevant, &cfg.user_note);
    let (messages, ctx_cnt) =
        build_translation_prompt(&note, &style, &prev, &batch_lines, &next, false);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut parser = XmlLineStreamParser::new(ctx_cnt);
    let mut results = Vec::new();
    let res = call_active_backend_once(
        &cfg,
        &client,
        &local_server,
        &hw,
        &messages,
        false,
        0.15,
        4096,
        &cancel,
        &tx,
        &repaint,
        |d| {
            for ev in parser.feed_chunk(d) {
                if let StreamLineEvent::Translated { rel_idx, text } = ev {
                    results.push((rel_idx, text));
                }
            }
            true
        },
    )
    .await;
    if let Err(e) = res {
        let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
            filename: doc_id,
            result: Err(format!("{e:?}")),
        });
        repaint.request_repaint();
        return;
    }
    for ev in parser.finish() {
        if let StreamLineEvent::Translated { rel_idx, text } = ev {
            results.push((rel_idx, text));
        }
    }
    let mut updated = 0usize;
    let mut cursor = 0usize;
    let mut done_slots = HashSet::new();
    for (rel_opt, raw) in results {
        let slot = match rel_opt {
            Some(r) => {
                cursor = r + 1;
                r
            }
            None => {
                while cursor < targets.len() && done_slots.contains(&cursor) {
                    cursor += 1;
                }
                let r = cursor;
                cursor += 1;
                r
            }
        };
        if done_slots.contains(&slot) {
            continue;
        }
        let Some((sid, orig)) = targets.get(slot) else {
            continue;
        };
        let cleaned = apply_quote_style(&clean_ruby_and_parens(&raw), style.convert_quotes);
        if is_obviously_untranslated(orig, &cleaned) {
            continue;
        }
        done_slots.insert(slot);
        doc_lock.write().unwrap().update_sentence(sid, cleaned, false);
        let _ = tx.send(WorkerEvent::NovelSentenceUpdated {
            doc_id: doc_id.clone(),
            sent_id: sid.clone(),
        });
        updated += 1;
    }
    if updated > 0 {
        let snap = doc_lock.read().unwrap().clone();
        let _ = library::save_cached_episode(&snap);
    }
    let _ = tx.send(WorkerEvent::ParagraphRetranslateFinished {
        filename: doc_id,
        result: if updated > 0 {
            Ok(updated)
        } else {
            Err("번역된 문장이 반환되지 않았습니다.".to_string())
        },
    });
    repaint.request_repaint();
}

pub async fn extract_novel_glossary(
    cfg: AppConfig,
    work: WorkProfile,
    local_server: LocalServerManager,
    hw: HardwareInfo,
    cancel: Arc<AtomicBool>,
    tx: UnboundedSender<WorkerEvent>,
    repaint: egui::Context,
) {
    let mut sample = String::new();
    for ep in work.episodes.iter().take(8) {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                work_id: work.id,
                entries: Vec::new(),
                error: None,
            });
            repaint.request_repaint();
            return;
        }
        if let Some(doc) = library::load_cached_episode(&work.id, &ep.episode_id) {
            for p in &doc.paragraphs {
                for s in &p.sentences {
                    sample.push_str(&s.orig_raw);
                    sample.push('\n');
                    if sample.chars().count() >= 18_000 {
                        break;
                    }
                }
                if sample.chars().count() >= 18_000 {
                    break;
                }
            }
        }
        if sample.chars().count() >= 18_000 {
            break;
        }
    }
    if sample.trim().is_empty() {
        if let Some(first_ep) = work.episodes.first().filter(|e| !e.url.trim().is_empty()) {
            if let Ok(web_client) = crate::web::build_web_client() {
                if let Ok(fetched) =
                    crate::web::fetch_episode(&web_client, &first_ep.url, Some(&work.id)).await
                {
                    for p in &fetched.doc.paragraphs {
                        for s in &p.sentences {
                            sample.push_str(&s.orig_raw);
                            sample.push('\n');
                            if sample.chars().count() >= 18_000 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    if sample.trim().is_empty() {
        let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
            work_id: work.id,
            entries: Vec::new(),
            error: Some("용어집을 추출할 본문(캐시된 회차)이 없습니다.".to_string()),
        });
        repaint.request_repaint();
        return;
    }

    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                work_id: work.id,
                entries: Vec::new(),
                error: Some(e),
            });
            repaint.request_repaint();
            return;
        }
    };

    if cfg.translation_provider == TranslationProvider::Local {
        let candidates = crate::ai::noun_extractor::mine_local_noun_candidates(&sample);
        if candidates.is_empty() {
            let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                work_id: work.id,
                entries: Vec::new(),
                error: Some("추출된 고유명사 후보가 없습니다.".to_string()),
            });
            repaint.request_repaint();
            return;
        }
        let mut all_lines = Vec::new();
        for batch in candidates.chunks(35) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let prompt = format!(
                "Translate each Japanese proper noun into natural Korean.\nOutput ONLY lines in the exact format: original -> Korean\nNo bullets, explanations, or blank lines.\n\n{}",
                batch.join("\n")
            );
            let messages = vec![
                crate::ai::engine::PromptMessage {
                    role: "system".to_string(),
                    content: "You are a JP->KR proper noun translator. Output strictly 'JP -> KO' lines.".to_string(),
                },
                crate::ai::engine::PromptMessage {
                    role: "user".to_string(),
                    content: prompt,
                },
            ];
            match call_active_backend_once(
                &cfg,
                &client,
                &local_server,
                &hw,
                &messages,
                false,
                0.0,
                2048,
                &cancel,
                &tx,
                &repaint,
                |_| true,
            )
            .await
            {
                Ok(raw) => {
                    all_lines.extend(crate::ai::noun_extractor::parse_noun_translation_lines(&raw));
                }
                Err(GeminiCallError::Cancelled) => break,
                Err(e) => {
                    let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                        work_id: work.id,
                        entries: library::parse_note_lines_to_glossary(&all_lines.join("\n")),
                        error: Some(format!("{e:?}")),
                    });
                    repaint.request_repaint();
                    return;
                }
            }
        }
        let entries = library::parse_note_lines_to_glossary(&all_lines.join("\n"));
        let err = if entries.is_empty() && !cancel.load(Ordering::Relaxed) {
            Some("추출된 용어가 없습니다.".to_string())
        } else {
            None
        };
        let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
            work_id: work.id,
            entries,
            error: err,
        });
        repaint.request_repaint();
        return;
    }

    let prompt = format!(
        "Extract important proper nouns (characters, places, unique terms) from this Japanese web novel excerpt.\n\
Output ONLY a JSON array with objects: {{\"source_jp\":\"...\",\"target_ko\":\"...\",\"category\":\"character|place|term|other\",\"note\":\"short Korean note\"}}.\n\
No markdown or extra text.\n\n{}",
        sample.chars().take(12_000).collect::<String>()
    );
    let messages = vec![
        crate::ai::engine::PromptMessage {
            role: "system".to_string(),
            content: "You are a JP->KR glossary extractor. Return strict JSON array only.".to_string(),
        },
        crate::ai::engine::PromptMessage {
            role: "user".to_string(),
            content: prompt,
        },
    ];
    let res = call_active_backend_once(
        &cfg,
        &client,
        &local_server,
        &hw,
        &messages,
        false,
        0.0,
        4096,
        &cancel,
        &tx,
        &repaint,
        |_| true,
    )
    .await;
    match res {
        Ok(raw) => {
            let mut entries = parse_glossary_json_array(&raw);
            if entries.is_empty() {
                entries = library::parse_note_lines_to_glossary(&raw);
            }
            let err = if entries.is_empty() {
                Some("추출된 용어가 없습니다.".to_string())
            } else {
                None
            };
            let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                work_id: work.id,
                entries,
                error: err,
            });
        }
        Err(GeminiCallError::Cancelled) => {
            let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                work_id: work.id,
                entries: Vec::new(),
                error: None,
            });
        }
        Err(e) => {
            let _ = tx.send(WorkerEvent::NovelGlossaryExtracted {
                work_id: work.id,
                entries: Vec::new(),
                error: Some(format!("{e:?}")),
            });
        }
    }
    repaint.request_repaint();
}

fn parse_glossary_json_array(raw: &str) -> Vec<GlossaryEntry> {
    let Some(start) = raw.find('[') else {
        return Vec::new();
    };
    let Some(end) = raw.rfind(']') else {
        return Vec::new();
    };
    if end <= start {
        return Vec::new();
    }
    let slice = &raw[start..=end];
    let Ok(vals) = serde_json::from_str::<Vec<serde_json::Value>>(slice) else {
        return Vec::new();
    };
    vals.into_iter()
        .filter_map(|v| {
            let src = v.get("source_jp")?.as_str()?.trim().to_string();
            let dst = v.get("target_ko")?.as_str()?.trim().to_string();
            if src.is_empty() || dst.is_empty() {
                return None;
            }
            let cat = match v
                .get("category")
                .and_then(|c| c.as_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "character" | "인물" => GlossaryCategory::Character,
                "place" | "지명" => GlossaryCategory::Place,
                "other" | "기타" => GlossaryCategory::Other,
                _ => GlossaryCategory::Term,
            };
            let note = v
                .get("note")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            Some(GlossaryEntry {
                source_jp: src,
                target_ko: dst,
                category: cat,
                note,
                always_include: false,
            })
        })
        .collect()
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
