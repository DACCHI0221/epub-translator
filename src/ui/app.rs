use crate::ai::cli_runner::{
    detect_cli_binary, fetch_live_agy_models, inspect_cli_status, install_cli_tool, login_cli_tool,
};
use crate::ai::engine::build_translation_prompt;
use crate::ai::gemini::{build_http_client, verify_api_key};
use crate::ai::hardware::{detect_hardware, lookup_artifact, recommend_local_model, HardwareInfo};
use crate::ai::local_llm::{
    default_models_dir, detect_llama_server_exe, download_llama_runtime_only,
    download_runtime_and_model, find_artifact_local_path, is_ollama_blob_path,
    resolve_active_model_path, resolve_models_dir, scan_gguf_files, LocalServerManager,
};
use crate::ai::noun_extractor::run_noun_extraction;
use crate::ai::openai_compat::verify_openai_compatible;
use crate::ai::translator::{
    derive_edited_path, retranslate_single_sentence, run_translation_pipeline, save_doc_checkpoint,
    ManualAction,
};
use crate::config::{load_config, resolve_portable_root, save_config};
use crate::epub::{load_epub, save_epub};
use crate::models::{
    default_cli_model_catalog, default_model_profiles, default_openai_models, ApiProvider,
    AppConfig, BilingualConfig, BilingualSaveMode, ChapterElement, CliModelCatalog,
    CliSessionTokens, CliTool, CliToolStatusInfo, EpubDocument, LocalServerStatus, LogEntry,
    LogLevel, ModelProfile, OpenAiModelPreset, ReleaseInfo, ScannedGgufModel, TranslationProvider,
    WorkerEvent, APP_VERSION,
};
use crate::session::{delete_checkpoint, load_checkpoint, SessionCheckpoint};
use crate::ui::direct_edit::{show_direct_edit_viewport, DirectEditSource, DirectEditState};
use crate::ui::theme::{
    action_button, ease_out_cubic, font_jp, font_medium, icon_button, install_fonts_and_theme,
    lerp_color, nav_item, paint_svg_in_rect, singleline_input, status_dot_label, underline_tabs,
    ButtonVariant, IconKind, ACCENT, ACCENT_SOFT, BG_BASE, BG_CARD, BG_CHROME, BG_INPUT, BG_RAISED,
    BORDER_STRONG, CONTROL_HEIGHT, ERROR, HAIRLINE_SOLID, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL,
    SUCCESS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use crate::ui::views::changelog::{render_changelog_view, ChangelogAction, ChangelogViewState};
use crate::ui::views::edit::{render_edit_view, EditAction, EditOutputChoice, EditViewState};
use crate::ui::views::guide::render_guide_view;
use crate::ui::views::reader::{render_reader_view, ReaderAction, ReaderState};
use crate::ui::views::settings::{
    render_settings_view, LocalDownloadState, SettingsAction, SettingsTab, SettingsViewState,
};
use crate::ui::views::translate::{
    render_translate_view, TranslateAction, TranslateViewState,
};
use crate::updater::{
    apply_staged_update_and_exit, download_update, fetch_releases, fetch_remote_models_catalog,
    merge_remote_profiles,
};
use chrono::Local;
use egui::{
    Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modifiers, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Vec2, ViewportCommand,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainView {
    Translate,
    Reader,
    Edit,
    Settings,
    Changelog,
    Guide,
}

pub struct EpubTranslatorApp {
    rt: tokio::runtime::Runtime,
    tx: UnboundedSender<WorkerEvent>,
    rx: UnboundedReceiver<WorkerEvent>,

    config: AppConfig,
    settings_tab: SettingsTab,
    selected_model_idx: usize,
    dragging_model_idx: Option<usize>,
    new_custom_model_input: String,
    remote_model_defaults: Vec<ModelProfile>,
    remote_openai_models: Vec<OpenAiModelPreset>,
    remote_cli_models: CliModelCatalog,
    is_refreshing_agy_models: bool,
    new_api_key_input: String,
    show_api_keys: bool,
    is_syncing_models: bool,
    models_sync_status: Option<Result<String, String>>,
    new_openai_key_input: String,
    show_openai_keys: bool,
    is_testing_openai: bool,
    hardware_info: HardwareInfo,
    scanned_gguf_files: Vec<ScannedGgufModel>,
    local_server: LocalServerManager,
    local_server_status: LocalServerStatus,
    local_download: Option<LocalDownloadState>,
    local_download_cancel: Option<Arc<AtomicBool>>,
    local_load_cancel: Option<Arc<AtomicBool>>,
    local_last_message: Option<Result<String, String>>,
    is_checking_external: bool,
    external_server_status: Option<Result<String, String>>,
    cli_statuses: HashMap<CliTool, CliToolStatusInfo>,
    cli_checking_tools: HashSet<CliTool>,
    cli_installing_tool: Option<CliTool>,
    cli_logging_in_tool: Option<CliTool>,
    cli_action_message: Option<(CliTool, Result<String, String>)>,
    cli_session_tokens: HashMap<CliTool, CliSessionTokens>,
    cli_auto_checked: HashSet<CliTool>,
    current_tok_per_sec: Option<f32>,
    retranslating_sent: Option<(String, String)>,
    manual_retrying: bool,
    active_tab: MainView,
    tab_changed_at: Option<Instant>,
    log_open_on_translate: bool,
    log_open_on_other: bool,

    logs: Vec<LogEntry>,
    log_row_heights: Vec<f32>,
    log_wrap_width_px: u32,
    log_file_path: PathBuf,
    log_sel_anchor: Option<(usize, usize)>,
    log_sel_head: Option<(usize, usize)>,
    log_selecting: bool,
    last_translated_pos: Option<(String, String)>,

    // Translate state
    selected_file: Option<PathBuf>,
    checkpoint: Option<SessionCheckpoint>,
    progress: f32,
    is_translating: bool,
    is_extracting_nouns: bool,
    is_testing_api: bool,
    translate_doc: Option<Arc<RwLock<EpubDocument>>>,
    translate_cancel: Option<Arc<AtomicBool>>,
    noun_extract_cancel: Option<Arc<AtomicBool>>,
    noun_extract_handle: Option<tokio::task::JoinHandle<()>>,
    manual_tx: Option<UnboundedSender<ManualAction>>,
    pending_manual: Option<(String, String, String)>,
    manual_input_text: String,
    refresh_after_cancel: bool,

    // Reader state
    reader_state: ReaderState,
    reader_standalone_doc: Option<Arc<RwLock<EpubDocument>>>,

    // Edit state
    edit_file_path: Option<PathBuf>,
    is_loading_edit: bool,
    is_saving_edit: bool,
    edit_doc: Option<Arc<RwLock<EpubDocument>>>,
    rule_find: String,
    rule_replace: String,
    replace_rules: Vec<(String, String)>,
    edit_output_choice: EditOutputChoice,
    edit_bilingual_cfg: BilingualConfig,

    // Direct Edit viewport
    direct_edit: DirectEditState,

    // Updater
    is_checking_update: bool,
    has_checked_update: bool,
    is_downloading_update: bool,
    download_progress: f32,
    update_ready_to_apply: bool,
    latest_is_newer: bool,
    banner_dismissed: bool,
    releases: Vec<ReleaseInfo>,
    update_error: Option<String>,
    initial_update_triggered: bool,

    // Dialogs
    close_confirm_open: bool,
    notice_modal: Option<(String, String)>,
    prompt_preview_open: bool,
    prompt_preview_tab: u8,
}

impl EpubTranslatorApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts_and_theme(&cc.egui_ctx);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let (tx, rx) = unbounded_channel();

        let mut config = load_config();
        let hardware_info = detect_hardware();
        let mut config_dirty = false;
        if !config.local.auto_recommended_applied {
            let rec = recommend_local_model(&hardware_info);
            config.local.model_family = rec.family;
            config.local.quant = rec.quant;
            config.local.auto_recommended_applied = true;
            config_dirty = true;
        }
        if config.local.models_dir.trim().is_empty()
            && scan_gguf_files(&default_models_dir()).is_empty()
        {
            if let Ok(env_dir) = std::env::var("OLLAMA_MODELS") {
                let p = PathBuf::from(env_dir.trim());
                if p.is_dir() {
                    config.local.models_dir = p.to_string_lossy().into_owned();
                    config_dirty = true;
                }
            }
        }
        if config_dirty {
            let _ = save_config(&config);
        }
        let scanned_gguf_files = scan_gguf_files(&resolve_models_dir(&config.local));
        let local_server = LocalServerManager::new();
        {
            let srv_for_panic = local_server.clone();
            crate::ai::win_process::register_panic_cleanup(move || srv_for_panic.shutdown_now());
        }
        let edit_bilingual_cfg = config.bilingual.clone();
        let log_open_on_translate = config.show_log_panel;
        let mut reader_state = ReaderState::default();
        reader_state.apply_saved_prefs(
            config.reader_font_size,
            config.reader_line_height,
            config.reader_paragraph_spacing,
            config.reader_spread_zero_one,
            config.reader_spread_rtl,
        );

        let log_file_path = resolve_portable_root().join("logs").join(format!(
            "translation_log_{}.txt",
            Local::now().format("%Y%m%d_%H%M%S")
        ));

        Self {
            rt,
            tx,
            rx,
            config,
            settings_tab: SettingsTab::General,
            selected_model_idx: 0,
            dragging_model_idx: None,
            new_custom_model_input: String::new(),
            remote_model_defaults: default_model_profiles(),
            remote_openai_models: default_openai_models(),
            remote_cli_models: default_cli_model_catalog(),
            is_refreshing_agy_models: false,
            new_api_key_input: String::new(),
            show_api_keys: false,
            is_syncing_models: false,
            models_sync_status: None,
            new_openai_key_input: String::new(),
            show_openai_keys: false,
            is_testing_openai: false,
            hardware_info,
            scanned_gguf_files,
            local_server,
            local_server_status: LocalServerStatus::Stopped,
            local_download: None,
            local_download_cancel: None,
            local_load_cancel: None,
            local_last_message: None,
            is_checking_external: false,
            external_server_status: None,
            cli_statuses: HashMap::new(),
            cli_checking_tools: HashSet::new(),
            cli_installing_tool: None,
            cli_logging_in_tool: None,
            cli_action_message: None,
            cli_session_tokens: HashMap::new(),
            cli_auto_checked: HashSet::new(),
            current_tok_per_sec: None,
            retranslating_sent: None,
            manual_retrying: false,
            active_tab: MainView::Translate,
            tab_changed_at: None,
            log_open_on_translate,
            log_open_on_other: false,
            logs: Vec::new(),
            log_row_heights: Vec::new(),
            log_wrap_width_px: 0,
            log_file_path,
            log_sel_anchor: None,
            log_sel_head: None,
            log_selecting: false,
            last_translated_pos: None,
            selected_file: None,
            checkpoint: None,
            progress: 0.0,
            is_translating: false,
            is_extracting_nouns: false,
            is_testing_api: false,
            translate_doc: None,
            translate_cancel: None,
            noun_extract_cancel: None,
            noun_extract_handle: None,
            manual_tx: None,
            pending_manual: None,
            manual_input_text: String::new(),
            refresh_after_cancel: false,
            reader_state,
            reader_standalone_doc: None,
            edit_file_path: None,
            is_loading_edit: false,
            is_saving_edit: false,
            edit_doc: None,
            rule_find: String::new(),
            rule_replace: String::new(),
            replace_rules: Vec::new(),
            edit_output_choice: EditOutputChoice::KeepCurrent,
            edit_bilingual_cfg,
            direct_edit: DirectEditState::default(),
            is_checking_update: false,
            has_checked_update: false,
            is_downloading_update: false,
            download_progress: 0.0,
            update_ready_to_apply: false,
            latest_is_newer: false,
            banner_dismissed: false,
            releases: Vec::new(),
            update_error: None,
            initial_update_triggered: false,
            close_confirm_open: false,
            notice_modal: None,
            prompt_preview_open: false,
            prompt_preview_tab: 0,
        }
    }

    fn is_log_visible(&self) -> bool {
        if self.pending_manual.is_some() {
            return true;
        }
        match self.active_tab {
            MainView::Translate => self.log_open_on_translate,
            _ => self.log_open_on_other,
        }
    }

    fn toggle_log_panel(&mut self) {
        match self.active_tab {
            MainView::Translate => {
                self.log_open_on_translate = !self.log_open_on_translate;
                self.config.show_log_panel = self.log_open_on_translate;
                self.persist_config();
            }
            _ => {
                self.log_open_on_other = !self.log_open_on_other;
            }
        }
    }

    fn switch_tab(&mut self, tab: MainView) {
        if self.active_tab != tab {
            self.active_tab = tab;
            self.tab_changed_at = Some(Instant::now());
        }
    }

    fn set_reader_fullscreen(&mut self, ctx: &egui::Context, enable: bool) {
        if self.reader_state.is_fullscreen == enable {
            return;
        }
        self.reader_state.is_fullscreen = enable;
        self.reader_state.row_heights.clear();
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(enable));
        if !enable {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(1180.0, 740.0)));
        }
    }

    fn start_remote_models_sync(&mut self, ctx: &egui::Context, force_apply: bool) {
        if self.is_syncing_models {
            return;
        }
        self.is_syncing_models = true;
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            match fetch_remote_models_catalog().await {
                Ok(catalog) => {
                    let _ = tx.send(WorkerEvent::RemoteModelsFetched {
                        catalog: Some(catalog),
                        error: None,
                        force_apply,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::RemoteModelsFetched {
                        catalog: None,
                        error: Some(e),
                        force_apply,
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_agy_models_refresh(&mut self, ctx: &egui::Context) {
        if self.is_refreshing_agy_models {
            return;
        }
        self.is_refreshing_agy_models = true;
        let custom_path = self.config.cli.agy_path.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            match fetch_live_agy_models(&custom_path).await {
                Ok(models) => {
                    let _ = tx.send(WorkerEvent::AgyModelsRefreshed {
                        models: Some(models),
                        error: None,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::AgyModelsRefreshed {
                        models: None,
                        error: Some(e),
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn all_keys_verified(&self) -> bool {
        !self.config.api_keys.is_empty()
            && self
                .config
                .api_keys
                .iter()
                .all(|k| *self.config.verified_keys.get(k).unwrap_or(&false))
    }

    fn is_active_backend_ready(&self) -> (bool, String) {
        match self.config.translation_provider {
            TranslationProvider::Api => match self.config.api_provider {
                ApiProvider::Gemini => {
                    if !self.all_keys_verified() {
                        (false, "설정에서 Gemini API 키 확인 필요".to_string())
                    } else if self.config.active_model_profiles().is_empty() {
                        (false, "설정에서 Gemini 모델 활성화 필요".to_string())
                    } else {
                        (true, String::new())
                    }
                }
                ApiProvider::ChatGpt => {
                    let ok = !self.config.openai.api_keys.is_empty()
                        && self
                            .config
                            .openai
                            .api_keys
                            .iter()
                            .all(|k| *self.config.openai.verified_keys.get(k).unwrap_or(&false));
                    if !ok {
                        (false, "설정에서 OpenAI API 키 확인 필요".to_string())
                    } else if self.config.openai.model.trim().is_empty() {
                        (false, "설정에서 ChatGPT 모델 선택 필요".to_string())
                    } else {
                        (true, String::new())
                    }
                }
            },
            TranslationProvider::Local => {
                if self.config.local.use_external_server {
                    let ok = !self.config.local.external_server_url.trim().is_empty()
                        && !self.config.local.external_model_name.trim().is_empty();
                    if ok {
                        (true, String::new())
                    } else {
                        (false, "설정에서 외부 서버 URL·모델명 입력 필요".to_string())
                    }
                } else if detect_llama_server_exe(&self.config.local.llama_server_path).is_none() {
                    (false, "설정에서 llama-server 설치/지정 필요".to_string())
                } else if resolve_active_model_path(&self.config.local, &self.scanned_gguf_files)
                    .is_some()
                {
                    (true, String::new())
                } else {
                    (false, "설정에서 로컬 모델 다운로드 필요".to_string())
                }
            }
            TranslationProvider::Cli => {
                let tool = self.config.cli.tool;
                if detect_cli_binary(tool, self.config.cli.path_for(tool)).is_some() {
                    (true, String::new())
                } else {
                    (
                        false,
                        format!("{} CLI 설치 확인 필요", tool.label()),
                    )
                }
            }
        }
    }

    fn rescan_local_models(&mut self) {
        let dir = resolve_models_dir(&self.config.local);
        self.scanned_gguf_files = scan_gguf_files(&dir);
    }

    fn start_openai_verification(&mut self, ctx: &egui::Context) {
        self.persist_config();
        let keys = self.config.openai.api_keys.clone();
        if keys.is_empty() {
            self.notice_modal = Some(("안내".to_string(), "OpenAI API 키를 입력하세요.".to_string()));
            return;
        }
        let base_url = self.config.openai.base_url.clone();
        self.is_testing_openai = true;
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let mut results = HashMap::new();
            match build_http_client() {
                Ok(client) => {
                    for (i, key) in keys.iter().enumerate() {
                        match verify_openai_compatible(&client, &base_url, Some(key)).await {
                            Ok(detail) => {
                                let _ = tx.send(WorkerEvent::Log {
                                    level: LogLevel::Success,
                                    text: format!("OpenAI Key {}: {detail}", i + 1),
                                });
                                results.insert(key.clone(), true);
                            }
                            Err(e) => {
                                let _ = tx.send(WorkerEvent::Log {
                                    level: LogLevel::Error,
                                    text: format!("OpenAI Key {} 오류: {e}", i + 1),
                                });
                                results.insert(key.clone(), false);
                            }
                        }
                        repaint.request_repaint();
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::Log {
                        level: LogLevel::Error,
                        text: format!("HTTP 클라이언트 오류: {e}"),
                    });
                }
            }
            let _ = tx.send(WorkerEvent::OpenAiTestFinished(results));
            repaint.request_repaint();
        });
    }

    fn start_cli_status_refresh(&mut self, ctx: &egui::Context, tool: CliTool) {
        if !self.cli_checking_tools.insert(tool) {
            return;
        }
        self.cli_auto_checked.insert(tool);
        let custom_path = self.config.cli.path_for(tool).to_string();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let info = inspect_cli_status(tool, &custom_path).await;
            let _ = tx.send(WorkerEvent::CliStatusRefreshed { tool, info });
            repaint.request_repaint();
        });
    }

    fn start_cli_install(&mut self, ctx: &egui::Context, tool: CliTool) {
        if self.cli_installing_tool.is_some() {
            return;
        }
        self.cli_installing_tool = Some(tool);
        self.cli_action_message = Some((tool, Ok("설치 진행 중...".to_string())));
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            match install_cli_tool(tool).await {
                Ok(message) => {
                    let _ = tx.send(WorkerEvent::CliInstallFinished {
                        tool,
                        ok: true,
                        message,
                    });
                }
                Err(message) => {
                    let _ = tx.send(WorkerEvent::CliInstallFinished {
                        tool,
                        ok: false,
                        message,
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_cli_login(&mut self, ctx: &egui::Context, tool: CliTool) {
        if self.cli_logging_in_tool.is_some() {
            return;
        }
        self.persist_config();
        self.cli_logging_in_tool = Some(tool);
        self.cli_action_message = Some((tool, Ok("로그인 창에서 인증을 진행하세요...".to_string())));
        let custom_path = self.config.cli.path_for(tool).to_string();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            match login_cli_tool(tool, &custom_path).await {
                Ok(message) => {
                    let _ = tx.send(WorkerEvent::CliLoginFinished {
                        tool,
                        ok: true,
                        message,
                    });
                }
                Err(message) => {
                    let _ = tx.send(WorkerEvent::CliLoginFinished {
                        tool,
                        ok: false,
                        message,
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_external_server_check(&mut self, ctx: &egui::Context) {
        self.persist_config();
        self.is_checking_external = true;
        self.external_server_status = None;
        let url = self.config.local.external_server_url.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let res = match build_http_client() {
                Ok(client) => verify_openai_compatible(&client, &url, None).await,
                Err(e) => Err(e),
            };
            match res {
                Ok(detail) => {
                    let _ = tx.send(WorkerEvent::ExternalServerCheckFinished { ok: true, detail });
                }
                Err(detail) => {
                    let _ = tx.send(WorkerEvent::ExternalServerCheckFinished { ok: false, detail });
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_llama_runtime_install(&mut self, ctx: &egui::Context) {
        if self.local_download.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.local_download_cancel = Some(cancel.clone());
        self.local_last_message = None;
        self.local_download = Some(LocalDownloadState {
            target_label: "llama-server (Vulkan)".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            speed_bps: 0.0,
            eta_secs: None,
        });
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            download_llama_runtime_only(cancel, tx, repaint).await;
        });
    }

    fn start_local_download(&mut self, ctx: &egui::Context) {
        if self.local_download.is_some() {
            return;
        }
        let Some(artifact) = lookup_artifact(self.config.local.model_family, self.config.local.quant)
        else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.local_download_cancel = Some(cancel.clone());
        self.local_last_message = None;
        self.local_download = Some(LocalDownloadState {
            target_label: artifact.full_label(),
            downloaded_bytes: 0,
            total_bytes: None,
            speed_bps: 0.0,
            eta_secs: None,
        });
        let local_cfg = self.config.local.clone();
        let art = *artifact;
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            download_runtime_and_model(local_cfg, art, cancel, tx, repaint).await;
        });
    }

    fn start_local_load(&mut self, ctx: &egui::Context) {
        self.rescan_local_models();
        let Some((path, label, is_moe, size_gb)) =
            resolve_active_model_path(&self.config.local, &self.scanned_gguf_files)
        else {
            self.local_last_message = Some(Err("선택된 모델 파일이 없습니다.".to_string()));
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.local_load_cancel = Some(cancel.clone());
        self.local_last_message = None;
        let manager = self.local_server.clone();
        let local_cfg = self.config.local.clone();
        let hw = self.hardware_info.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let _ = manager
                .load_model(&local_cfg, &hw, path, label, is_moe, size_gb, cancel, tx, repaint)
                .await;
        });
    }

    fn start_local_unload(&mut self, ctx: &egui::Context) {
        if let Some(c) = self.local_load_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        let manager = self.local_server.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            manager.unload_model(&tx, &repaint).await;
        });
    }

    fn delete_selected_local_model(&mut self) {
        let Some(art) = lookup_artifact(self.config.local.model_family, self.config.local.quant)
        else {
            return;
        };
        let Some(path) = find_artifact_local_path(&self.config.local, art, &self.scanned_gguf_files)
        else {
            return;
        };
        if let LocalServerStatus::Loaded { model_path, .. } = &self.local_server_status {
            if model_path == &path {
                self.local_last_message = Some(Err("로드 중인 모델은 먼저 언로드하세요.".to_string()));
                return;
            }
        }
        if is_ollama_blob_path(&path, &self.scanned_gguf_files) {
            self.local_last_message = Some(Err(
                "Ollama 저장소 blob 파일은 여기서 삭제할 수 없습니다 (ollama rm 사용)."
                    .to_string(),
            ));
            return;
        }
        match fs::remove_file(&path) {
            Ok(()) => {
                self.local_last_message = Some(Ok(format!("삭제됨: {}", art.file_name)));
                self.rescan_local_models();
            }
            Err(e) => {
                self.local_last_message = Some(Err(format!("삭제 실패: {e}")));
            }
        }
    }

    fn push_log(&mut self, level: LogLevel, text: String) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        if let Some(parent) = self.log_file_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut file_opt = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_file_path)
            .ok();
        for line in text.split('\n') {
            if let Some(f) = file_opt.as_mut() {
                let _ = writeln!(f, "[{ts}] {line}");
            }
            self.logs.push(LogEntry {
                timestamp: ts.clone(),
                level: level.clone(),
                text: line.to_string(),
            });
        }
        if self.logs.len() > 20_000 {
            let excess = self.logs.len() - 15_000;
            self.logs.drain(..excess);
            let drain_h = excess.min(self.log_row_heights.len());
            self.log_row_heights.drain(..drain_h);
            self.log_sel_anchor = None;
            self.log_sel_head = None;
            self.log_selecting = false;
        }
    }

    fn save_logs_to_txt_dialog(&mut self) {
        let default_name = format!(
            "epub_translator_log_{}.txt",
            Local::now().format("%Y%m%d_%H%M%S")
        );
        if let Some(dest) = rfd::FileDialog::new()
            .add_filter("Text Files", &["txt"])
            .set_file_name(default_name)
            .save_file()
        {
            let mut out = String::new();
            for entry in &self.logs {
                out.push_str(&format!("[{}] {}\n", entry.timestamp, entry.text));
            }
            match fs::write(&dest, out) {
                Ok(()) => self.push_log(
                    LogLevel::Success,
                    format!("[로그 저장] TXT 파일로 저장 완료: {}", dest.display()),
                ),
                Err(e) => self.push_log(
                    LogLevel::Error,
                    format!("[로그 저장 실패] {e}"),
                ),
            }
        }
    }

    fn persist_config(&mut self) {
        if let Err(e) = save_config(&self.config) {
            self.push_log(LogLevel::Error, format!("설정 저장 실패: {e}"));
        }
    }

    fn select_translate_file(&mut self, path: PathBuf) {
        self.checkpoint = load_checkpoint(&path);
        self.selected_file = Some(path.clone());
        self.last_translated_pos = None;
        if let Some(cp) = &self.checkpoint {
            self.progress = cp.progress_ratio();
            self.push_log(
                LogLevel::Info,
                format!(
                    "[체크포인트] 이전 진행률 {:.0}% ({}/{}) 복구 가능",
                    cp.progress_ratio() * 100.0,
                    cp.completed.len(),
                    cp.total_sentences
                ),
            );
        } else {
            self.progress = 0.0;
        }
    }

    fn open_reader_file(&mut self, path: PathBuf) {
        match load_epub(&path, true) {
            Ok(doc) => {
                self.reader_standalone_doc = Some(Arc::new(RwLock::new(doc)));
                self.reader_state.reset_for_new_doc();
            }
            Err(e) => {
                self.notice_modal = Some(("열기 실패".to_string(), format!("EPUB 로드 실패: {e}")));
            }
        }
    }

    fn start_update_check(&mut self, ctx: &egui::Context) {
        if self.is_checking_update {
            return;
        }
        self.is_checking_update = true;
        self.update_error = None;
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            match fetch_releases().await {
                Ok((newer, releases)) => {
                    let _ = tx.send(WorkerEvent::UpdateCheckFinished {
                        latest_is_newer: newer,
                        releases,
                        error: None,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::UpdateCheckFinished {
                        latest_is_newer: false,
                        releases: Vec::new(),
                        error: Some(e),
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_update_download(&mut self, ctx: &egui::Context) {
        if self.is_downloading_update {
            return;
        }
        let Some(latest) = self.releases.first() else {
            return;
        };
        let Some(exe_url) = latest.exe_download_url.clone() else {
            self.notice_modal = Some((
                "업데이트 안내".to_string(),
                "최신 릴리즈에서 Windows 실행 파일(.exe)을 찾지 못했습니다. GitHub 릴리즈 페이지를 확인해주세요.".to_string(),
            ));
            return;
        };
        let sha_url = latest.sha256_url.clone();
        self.is_downloading_update = true;
        self.download_progress = 0.0;
        let tx = self.tx.clone();
        let repaint = ctx.clone();

        self.rt.spawn(async move {
            let tx_prog = tx.clone();
            let rep_prog = repaint.clone();
            let res = download_update(&exe_url, sha_url.as_deref(), move |p| {
                let _ = tx_prog.send(WorkerEvent::UpdateDownloadProgress(p));
                rep_prog.request_repaint();
            })
            .await;

            match res {
                Ok(_) => {
                    let _ = tx.send(WorkerEvent::UpdateDownloadFinished {
                        ready_to_apply: true,
                        error: None,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::UpdateDownloadFinished {
                        ready_to_apply: false,
                        error: Some(e),
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn start_api_verification(&mut self, ctx: &egui::Context) {
        self.persist_config();
        let keys = self.config.api_keys.clone();
        if keys.is_empty() {
            self.notice_modal = Some((
                "안내".to_string(),
                "API 키를 하나 이상 입력해주세요.".to_string(),
            ));
            return;
        }
        self.is_testing_api = true;
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let _ = tx.send(WorkerEvent::Log {
                level: LogLevel::Info,
                text: "API 키 검증을 시작합니다...".to_string(),
            });
            repaint.request_repaint();

            let mut results = HashMap::new();
            match build_http_client() {
                Ok(client) => {
                    for (i, key) in keys.iter().enumerate() {
                        match verify_api_key(&client, key).await {
                            Ok(()) => {
                                let _ = tx.send(WorkerEvent::Log {
                                    level: LogLevel::Success,
                                    text: format!(
                                        "Key {} : 정상 작동 확인 (유효한 API 키입니다)",
                                        i + 1
                                    ),
                                });
                                results.insert(key.clone(), true);
                            }
                            Err(e) => {
                                let _ = tx.send(WorkerEvent::Log {
                                    level: LogLevel::Error,
                                    text: format!(
                                        "Key {} : 유효하지 않은 API 키입니다.\n오류 내용: {e}",
                                        i + 1
                                    ),
                                });
                                results.insert(key.clone(), false);
                            }
                        }
                        repaint.request_repaint();
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::Log {
                        level: LogLevel::Error,
                        text: format!("HTTP 클라이언트 초기화 실패: {e}"),
                    });
                }
            }
            let _ = tx.send(WorkerEvent::Log {
                level: LogLevel::Info,
                text: "API 키 검증이 완료되었습니다.\n".to_string(),
            });
            let _ = tx.send(WorkerEvent::ApiTestFinished(results));
            repaint.request_repaint();
        });
    }

    fn start_noun_extraction(&mut self, ctx: &egui::Context) {
        if self.is_extracting_nouns {
            return;
        }
        let Some(path) = self.selected_file.clone() else {
            self.notice_modal = Some((
                "안내".to_string(),
                "고유 명사를 추출할 EPUB 파일을 먼저 선택해주세요.".to_string(),
            ));
            return;
        };
        self.persist_config();
        self.is_extracting_nouns = true;
        self.push_log(LogLevel::Info, "=".repeat(35));
        let cancel = Arc::new(AtomicBool::new(false));
        self.noun_extract_cancel = Some(cancel.clone());
        let cfg = self.config.clone();
        let local_server = self.local_server.clone();
        let hw = self.hardware_info.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();

        let handle = self.rt.spawn(async move {
            run_noun_extraction(cfg, path, local_server, hw, cancel, tx, repaint).await;
        });
        self.noun_extract_handle = Some(handle);
    }

    fn stop_noun_extraction(&mut self) {
        if !self.is_extracting_nouns {
            return;
        }
        if let Some(c) = self.noun_extract_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        if let Some(handle) = self.noun_extract_handle.take() {
            handle.abort();
        }
        self.is_extracting_nouns = false;
        self.push_log(
            LogLevel::Warning,
            "[고유명사 추출] 사용자 요청으로 추출을 강제 중단했습니다.".to_string(),
        );
        self.push_log(LogLevel::Info, "=".repeat(55));
    }

    fn start_translation(&mut self, ctx: &egui::Context, resume_from_existing_doc: bool) {
        self.persist_config();
        let Some(path) = self.selected_file.clone() else {
            self.notice_modal = Some(("안내".to_string(), "EPUB 파일을 선택해주세요.".to_string()));
            return;
        };
        if self.config.translation_provider == TranslationProvider::Api
            && self.config.api_provider == ApiProvider::Gemini
            && self.config.active_model_profiles().is_empty()
        {
            self.notice_modal = Some((
                "안내".to_string(),
                "설정 탭에서 사용할 모델을 하나 이상 활성화해주세요.".to_string(),
            ));
            return;
        }

        let doc_lock = if resume_from_existing_doc {
            if let Some(existing) = &self.translate_doc {
                existing.clone()
            } else {
                return;
            }
        } else {
            self.push_log(
                LogLevel::Info,
                "\n[준비] 전체 문서 구조를 선행 분석 중입니다...".to_string(),
            );
            let mut doc = match load_epub(&path, false) {
                Ok(d) => d,
                Err(e) => {
                    self.push_log(LogLevel::Error, format!("EPUB 로드 실패: {e}"));
                    self.notice_modal = Some(("오류".to_string(), format!("EPUB 로드 실패: {e}")));
                    return;
                }
            };
            if let Some(cp) = &self.checkpoint {
                doc.apply_checkpoint(&cp.completed, &cp.failed_ids);
                self.push_log(
                    LogLevel::Info,
                    format!(
                        "[체크포인트] {}개 완료 문장을 복원하여 이어서 번역을 시작합니다.",
                        cp.completed.len()
                    ),
                );
            }
            let arc = Arc::new(RwLock::new(doc));
            self.translate_doc = Some(arc.clone());
            self.last_translated_pos = None;
            self.reader_state.reset_for_new_doc();
            arc
        };

        self.is_translating = true;
        self.pending_manual = None;
        self.refresh_after_cancel = false;
        if !resume_from_existing_doc && self.checkpoint.is_none() {
            self.progress = 0.0;
        }

        self.push_log(LogLevel::Info, "=".repeat(55));
        self.push_log(LogLevel::Info, "번역 작업을 시작합니다.".to_string());
        if !self.config.user_note.trim().is_empty() {
            self.push_log(
                LogLevel::Info,
                format!("[적용된 번역 노트]\n{}", self.config.user_note.trim()),
            );
        }
        self.push_log(LogLevel::Info, "=".repeat(55));

        let cancel = Arc::new(AtomicBool::new(false));
        let (manual_tx, mut manual_rx) = unbounded_channel();
        self.translate_cancel = Some(cancel.clone());
        self.manual_tx = Some(manual_tx);
        self.current_tok_per_sec = None;
        self.manual_retrying = false;

        let cfg = self.config.clone();
        let local_server = self.local_server.clone();
        let hw = self.hardware_info.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();

        self.rt.spawn(async move {
            run_translation_pipeline(
                cfg,
                doc_lock,
                local_server,
                hw,
                cancel,
                &mut manual_rx,
                tx,
                repaint,
            )
            .await;
        });
    }

    fn load_edit_file(&mut self, ctx: &egui::Context) {
        let Some(path) = self.edit_file_path.clone() else {
            return;
        };
        self.is_loading_edit = true;
        self.push_log(
            LogLevel::Info,
            format!(
                "\n[준비] 선택하신 EPUB ({}) 파일을 편집용으로 분석 중입니다...",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
        );
        let tx = self.tx.clone();
        let repaint = ctx.clone();

        self.rt.spawn_blocking(move || {
            match load_epub(&path, true) {
                Ok(doc) => {
                    let _ = tx.send(WorkerEvent::EditLoaded { doc });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::EditLoadFailed(e));
                }
            }
            repaint.request_repaint();
        });
    }

    fn save_edited_file(&mut self, ctx: &egui::Context) {
        let Some(doc_lock) = self.edit_doc.clone() else {
            return;
        };
        let Some(src_path) = self.edit_file_path.clone() else {
            return;
        };
        let out_path = derive_edited_path(&src_path);
        let rules = self.replace_rules.clone();
        let save_mode = match self.edit_output_choice {
            EditOutputChoice::KeepCurrent => BilingualSaveMode::KeepCurrent,
            EditOutputChoice::ApplyStyle => {
                BilingualSaveMode::ApplyConfig(self.edit_bilingual_cfg.clone())
            }
            EditOutputChoice::StripOriginal => BilingualSaveMode::StripOriginal,
        };

        self.is_saving_edit = true;
        self.push_log(
            LogLevel::Info,
            "\n단어 치환 규칙과 직접 수정한 내용을 병합해 저장을 시작합니다...".to_string(),
        );
        let tx = self.tx.clone();
        let repaint = ctx.clone();

        self.rt.spawn_blocking(move || {
            let doc_snapshot = doc_lock.read().unwrap().clone();
            match save_epub(&doc_snapshot, &out_path, &save_mode, &rules) {
                Ok(()) => {
                    let _ = tx.send(WorkerEvent::EditSaved {
                        output_path: Some(out_path),
                        error: None,
                    });
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::EditSaved {
                        output_path: None,
                        error: Some(e),
                    });
                }
            }
            repaint.request_repaint();
        });
    }

    fn drain_worker_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::Log { level, text } => self.push_log(level, text),
                WorkerEvent::ApiTestFinished(results) => {
                    self.is_testing_api = false;
                    for (k, v) in results {
                        self.config.verified_keys.insert(k, v);
                    }
                    self.persist_config();
                }
                WorkerEvent::TranslationProgress(p) => {
                    self.progress = p;
                }
                WorkerEvent::TokenSpeed(tps) => {
                    self.current_tok_per_sec = tps;
                }
                WorkerEvent::SingleRetranslateFinished {
                    filename,
                    sent_id,
                    result,
                } => {
                    if self.retranslating_sent.as_ref().map(|(f, s)| f == &filename && s == &sent_id)
                        == Some(true)
                    {
                        self.retranslating_sent = None;
                    }
                    match result {
                        Ok(text) => {
                            let active_doc = self
                                .translate_doc
                                .clone()
                                .or_else(|| self.reader_standalone_doc.clone())
                                .or_else(|| self.edit_doc.clone());
                            if let Some(doc_lock) = &active_doc {
                                doc_lock.write().unwrap().update_sentence(
                                    &filename,
                                    &sent_id,
                                    text.clone(),
                                    false,
                                );
                                if let Some(ch_idx) = doc_lock
                                    .read()
                                    .unwrap()
                                    .chapters
                                    .iter()
                                    .position(|c| c.filename == filename)
                                {
                                    self.reader_state.invalidate_chapter_heights(ch_idx);
                                }
                            }
                            if self.translate_doc.is_some() {
                                if let (Some(doc_lock), Some(src)) =
                                    (&self.translate_doc, &self.selected_file)
                                {
                                    save_doc_checkpoint(doc_lock, src);
                                }
                            }
                            self.direct_edit.row_heights.retain(|(ch, _), _| ch != &filename);
                            self.push_log(LogLevel::Success, format!("[재번역] {text}"));
                        }
                        Err(err) => {
                            self.push_log(LogLevel::Error, format!("[재번역 실패] {err}"));
                        }
                    }
                }
                WorkerEvent::ManualInputResolved { sent_id } => {
                    if self
                        .pending_manual
                        .as_ref()
                        .is_some_and(|(sid, _, _)| sid == &sent_id)
                    {
                        self.pending_manual = None;
                        self.manual_input_text.clear();
                        self.manual_retrying = false;
                    }
                }
                WorkerEvent::ManualRetryFailed { sent_id } => {
                    if self
                        .pending_manual
                        .as_ref()
                        .is_some_and(|(sid, _, _)| sid == &sent_id)
                    {
                        self.manual_retrying = false;
                    }
                }
                WorkerEvent::ChapterUpdated(fname) => {
                    self.direct_edit.row_heights.retain(|(ch, _), _| ch != &fname);
                    if let Some(doc_lock) = &self.translate_doc {
                        if let Some(ch_idx) = doc_lock
                            .read()
                            .unwrap()
                            .chapters
                            .iter()
                            .position(|c| c.filename == fname)
                        {
                            self.reader_state.invalidate_chapter_heights(ch_idx);
                        }
                    }
                }
                WorkerEvent::SentenceRealtime {
                    filename: fname,
                    sent_id,
                } => {
                    self.last_translated_pos = Some((fname.clone(), sent_id));
                    self.direct_edit.row_heights.retain(|(ch, _), _| ch != &fname);
                    if let Some(doc_lock) = &self.translate_doc {
                        if let Some(ch_idx) = doc_lock
                            .read()
                            .unwrap()
                            .chapters
                            .iter()
                            .position(|c| c.filename == fname)
                        {
                            self.reader_state.invalidate_chapter_heights(ch_idx);
                        }
                    }
                }
                WorkerEvent::RequestManualInput {
                    sent_id,
                    filename,
                    original,
                } => {
                    self.last_translated_pos = Some((filename.clone(), sent_id.clone()));
                    self.reader_state.pending_jump_pos =
                        Some((filename.clone(), sent_id.clone()));
                    self.direct_edit.pending_jump_pos =
                        Some((filename.clone(), sent_id.clone()));
                    self.pending_manual = Some((sent_id, filename, original.clone()));
                    self.manual_input_text.clear();
                    self.manual_retrying = false;
                    self.push_log(
                        LogLevel::Warning,
                        "\n[수동 입력 필요] 재시도 실패로 진행이 대기 중입니다.".to_string(),
                    );
                    self.push_log(LogLevel::Info, format!("원문: {original}"));
                    self.push_log(
                        LogLevel::Info,
                        "하단에서 직접 입력하거나 재번역할 수 있습니다.".to_string(),
                    );
                }
                WorkerEvent::TranslationFinished {
                    output_path,
                    cancelled,
                    error,
                } => {
                    self.is_translating = false;
                    self.current_tok_per_sec = None;
                    self.manual_retrying = false;
                    self.pending_manual = None;
                    self.manual_tx = None;

                    if self.refresh_after_cancel {
                        self.refresh_after_cancel = false;
                        self.start_translation(ctx, true);
                        continue;
                    }

                    if let Some(err) = error {
                        self.notice_modal = Some(("오류".to_string(), err));
                    } else if let Some(out) = output_path {
                        self.edit_file_path = Some(out.clone());
                        if !cancelled {
                            self.checkpoint = None;
                            self.switch_tab(MainView::Edit);
                            self.push_log(
                                LogLevel::Success,
                                "\n수정 탭으로 완료된 파일이 전달되었습니다.".to_string(),
                            );
                        } else {
                            if let Some(src) = &self.selected_file {
                                self.checkpoint = load_checkpoint(src);
                            }
                            self.push_log(
                                LogLevel::Warning,
                                "\n작업이 중단되었습니다. 다시 시도로 이어서 번역하거나 수정 탭에서 검수할 수 있습니다."
                                    .to_string(),
                            );
                        }
                    }
                }
                WorkerEvent::EditLoaded { doc } => {
                    self.is_loading_edit = false;
                    if let Some(mode) = doc.detected_bilingual {
                        self.edit_bilingual_cfg.mode = mode;
                        self.edit_output_choice = EditOutputChoice::KeepCurrent;
                    }
                    self.edit_doc = Some(Arc::new(RwLock::new(doc)));
                    self.push_log(
                        LogLevel::Success,
                        "편집용 파일 로드가 완료되었습니다.".to_string(),
                    );
                }
                WorkerEvent::EditLoadFailed(err) => {
                    self.is_loading_edit = false;
                    self.push_log(LogLevel::Error, format!("EPUB 편집용 로드 중 오류: {err}"));
                    self.notice_modal = Some(("로드 실패".to_string(), err));
                }
                WorkerEvent::EditSaved { output_path, error } => {
                    self.is_saving_edit = false;
                    if let Some(err) = error {
                        self.push_log(LogLevel::Error, format!("저장 중 오류 발생: {err}"));
                        self.notice_modal = Some(("저장 오류".to_string(), err));
                    } else if let Some(out) = output_path {
                        self.edit_file_path = Some(out.clone());
                        self.push_log(
                            LogLevel::Success,
                            format!("저장 완료: {}", out.display()),
                        );
                        self.notice_modal = Some((
                            "저장 완료".to_string(),
                            format!("수정 사항이 저장되었습니다.\n{}", out.display()),
                        ));
                    }
                }
                WorkerEvent::NounsExtracted { result, error } => {
                    self.noun_extract_handle = None;
                    self.noun_extract_cancel = None;
                    if !self.is_extracting_nouns {
                        continue;
                    }
                    self.is_extracting_nouns = false;
                    if let Some(res_text) = result {
                        let trimmed = self.config.user_note.trim().to_string();
                        if trimmed.is_empty() {
                            self.config.user_note = res_text;
                        } else {
                            self.config.user_note = format!("{trimmed}\n\n{res_text}");
                        }
                        self.persist_config();
                        self.notice_modal = Some((
                            "추출 완료".to_string(),
                            "추출된 고유 명사가 번역 노트에 입력되었습니다.".to_string(),
                        ));
                    } else if let Some(err) = error {
                        self.notice_modal = Some(("추출 오류".to_string(), err));
                    }
                    self.push_log(LogLevel::Info, "=".repeat(55));
                }
                WorkerEvent::UpdateCheckFinished {
                    latest_is_newer,
                    releases,
                    error,
                } => {
                    self.is_checking_update = false;
                    self.has_checked_update = true;
                    self.latest_is_newer = latest_is_newer;
                    if !releases.is_empty() {
                        self.releases = releases;
                    }
                    self.update_error = error.clone();
                    if latest_is_newer {
                        if let Some(r) = self.releases.first() {
                            self.push_log(
                                LogLevel::Info,
                                format!("[업데이트] 새 버전 {} 출시됨", r.tag_name),
                            );
                        }
                    } else if error.is_none() {
                        self.push_log(LogLevel::Info, "[버전 확인] 최신 버전입니다.".to_string());
                    }
                }
                WorkerEvent::UpdateDownloadProgress(p) => {
                    self.download_progress = p;
                }
                WorkerEvent::UpdateDownloadFinished {
                    ready_to_apply,
                    error,
                } => {
                    self.is_downloading_update = false;
                    self.update_ready_to_apply = ready_to_apply;
                    if let Some(err) = error {
                        self.notice_modal = Some(("업데이트 실패".to_string(), err));
                    } else if ready_to_apply {
                        self.push_log(
                            LogLevel::Success,
                            "[업데이트] 다운로드 완료. 재실행하여 적용할 수 있습니다.".to_string(),
                        );
                    }
                }
                WorkerEvent::RemoteModelsFetched {
                    catalog,
                    error,
                    force_apply,
                } => {
                    self.is_syncing_models = false;
                    if let Some(cat) = catalog {
                        let remote_models = cat.gemini_models;
                        self.remote_openai_models = cat.openai_models;
                        self.remote_cli_models = cat.cli_models;
                        let status_msg = format!("GitHub 동기화 ({}개)", remote_models.len());
                        self.models_sync_status = Some(Ok(status_msg));
                        self.remote_model_defaults = remote_models.clone();
                        let reset_to_remote =
                            force_apply || !self.config.models_custom_override;
                        let merged = merge_remote_profiles(
                            &self.config.model_profiles,
                            remote_models,
                            reset_to_remote,
                        );
                        let changed_list = merged != self.config.model_profiles
                            || (force_apply && self.config.models_custom_override);
                        self.config.model_profiles = merged;
                        if force_apply {
                            self.config.models_custom_override = false;
                        }
                        self.config.sync_legacy_fields();
                        if !self.config.model_profiles.is_empty()
                            && self.selected_model_idx >= self.config.model_profiles.len()
                        {
                            self.selected_model_idx = self.config.model_profiles.len() - 1;
                        }
                        if changed_list {
                            self.persist_config();
                        }
                        if force_apply {
                            self.push_log(
                                LogLevel::Success,
                                format!(
                                    "[모델 동기화] GitHub에서 {}개 모델과 권장 설정을 적용했습니다.",
                                    self.config.model_profiles.len()
                                ),
                            );
                        }
                    } else if let Some(err) = error {
                        self.models_sync_status = Some(Err(err.clone()));
                        if force_apply {
                            self.push_log(
                                LogLevel::Warning,
                                format!("[모델 동기화] GitHub 조회 실패: {err}"),
                            );
                            self.notice_modal = Some(("동기화 실패".to_string(), err));
                        }
                    }
                }
                WorkerEvent::AgyModelsRefreshed { models, error } => {
                    self.is_refreshing_agy_models = false;
                    if let Some(list) = models {
                        let cnt = list.len();
                        self.remote_cli_models.agy = list;
                        self.cli_action_message = Some((
                            CliTool::Agy,
                            Ok(format!("모델 {cnt}개 갱신됨")),
                        ));
                    } else if let Some(err) = error {
                        self.cli_action_message = Some((CliTool::Agy, Err(err)));
                    }
                }
                WorkerEvent::OpenAiTestFinished(results) => {
                    self.is_testing_openai = false;
                    for (k, v) in results {
                        self.config.openai.verified_keys.insert(k, v);
                    }
                    self.persist_config();
                }
                WorkerEvent::CliStatusRefreshed { tool, info } => {
                    self.cli_checking_tools.remove(&tool);
                    self.cli_statuses.insert(tool, info);
                }
                WorkerEvent::CliInstallFinished { tool, ok, message } => {
                    if self.cli_installing_tool == Some(tool) {
                        self.cli_installing_tool = None;
                    }
                    self.push_log(
                        if ok { LogLevel::Success } else { LogLevel::Error },
                        format!("[CLI 설치] {message}"),
                    );
                    self.cli_action_message = Some((
                        tool,
                        if ok { Ok(message) } else { Err(message) },
                    ));
                    if ok {
                        self.start_cli_status_refresh(ctx, tool);
                    }
                }
                WorkerEvent::CliLoginFinished { tool, ok, message } => {
                    if self.cli_logging_in_tool == Some(tool) {
                        self.cli_logging_in_tool = None;
                    }
                    self.push_log(
                        if ok { LogLevel::Success } else { LogLevel::Warning },
                        format!("[CLI 로그인] {message}"),
                    );
                    self.cli_action_message = Some((
                        tool,
                        if ok { Ok(message) } else { Err(message) },
                    ));
                    if ok {
                        self.start_cli_status_refresh(ctx, tool);
                        if tool == CliTool::Agy && self.remote_cli_models.agy.is_empty() {
                            self.start_agy_models_refresh(ctx);
                        }
                    }
                }
                WorkerEvent::CliTokensRecorded {
                    tool,
                    input_tokens,
                    output_tokens,
                } => {
                    let entry = self.cli_session_tokens.entry(tool).or_default();
                    entry.input_tokens = entry.input_tokens.saturating_add(input_tokens);
                    entry.output_tokens = entry.output_tokens.saturating_add(output_tokens);
                }
                WorkerEvent::LocalDownloadProgress {
                    target_label,
                    downloaded_bytes,
                    total_bytes,
                    speed_bps,
                    eta_secs,
                } => {
                    self.local_download = Some(LocalDownloadState {
                        target_label,
                        downloaded_bytes,
                        total_bytes,
                        speed_bps,
                        eta_secs,
                    });
                }
                WorkerEvent::LocalDownloadFinished {
                    ok,
                    cancelled,
                    message,
                } => {
                    self.local_download = None;
                    self.local_download_cancel = None;
                    self.rescan_local_models();
                    if ok {
                        self.local_last_message = Some(Ok(message));
                    } else if cancelled {
                        self.local_last_message = Some(Ok(message));
                    } else {
                        self.local_last_message = Some(Err(message));
                    }
                }
                WorkerEvent::LocalServerStateChanged(status) => {
                    if !matches!(status, LocalServerStatus::Starting { .. }) {
                        self.local_load_cancel = None;
                    }
                    self.local_server_status = status;
                }
                WorkerEvent::ExternalServerCheckFinished { ok, detail } => {
                    self.is_checking_external = false;
                    self.external_server_status = Some(if ok { Ok(detail) } else { Err(detail) });
                }
            }
        }
    }

    fn submit_manual_input(&mut self) {
        let text = self.manual_input_text.trim().to_string();
        if text.is_empty() {
            self.notice_modal = Some(("안내".to_string(), "번역 문장을 입력해주세요.".to_string()));
            return;
        }
        if let Some((sent_id, fname, _)) = self.pending_manual.take() {
            self.manual_retrying = false;
            if let Some(doc_lock) = &self.translate_doc {
                {
                    let mut doc = doc_lock.write().unwrap();
                    doc.update_sentence(&fname, &sent_id, text.clone(), true);
                }
                if let Some(src) = &self.selected_file {
                    save_doc_checkpoint(doc_lock, src);
                }
            }
            if let Some(tx) = &self.manual_tx {
                let _ = tx.send(ManualAction::Input { sent_id, text });
            }
            self.manual_input_text.clear();
        }
    }

    fn retry_manual_input(&mut self) {
        if self.manual_retrying {
            return;
        }
        let Some((sent_id, _, _)) = self.pending_manual.clone() else {
            return;
        };
        if let Some(tx) = &self.manual_tx {
            self.manual_retrying = true;
            let _ = tx.send(ManualAction::Retry { sent_id });
        }
    }

    fn start_single_retranslate(
        &mut self,
        ctx: &egui::Context,
        doc_lock: Arc<RwLock<EpubDocument>>,
        filename: String,
        sent_id: String,
    ) {
        if self.retranslating_sent.is_some() {
            return;
        }
        self.retranslating_sent = Some((filename.clone(), sent_id.clone()));
        let cfg = self.config.clone();
        let local_server = self.local_server.clone();
        let hw = self.hardware_info.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();
        self.rt.spawn(async move {
            let result = retranslate_single_sentence(
                cfg,
                doc_lock,
                local_server,
                hw,
                filename.clone(),
                sent_id.clone(),
                0.0,
                tx.clone(),
                repaint.clone(),
            )
            .await;
            let _ = tx.send(WorkerEvent::SingleRetranslateFinished {
                filename,
                sent_id,
                result,
            });
            repaint.request_repaint();
        });
    }

    fn request_app_close(&mut self, ctx: &egui::Context) {
        if self.is_translating || self.is_extracting_nouns {
            self.close_confirm_open = true;
        } else {
            if let Some(c) = self.local_download_cancel.take() {
                c.store(true, Ordering::Relaxed);
            }
            if let Some(c) = self.local_load_cancel.take() {
                c.store(true, Ordering::Relaxed);
            }
            self.local_server.shutdown_now();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

impl eframe::App for EpubTranslatorApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(c) = self.local_download_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        if let Some(c) = self.local_load_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.local_server.shutdown_now();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.initial_update_triggered {
            self.initial_update_triggered = true;
            self.start_update_check(ctx);
            self.start_remote_models_sync(ctx, false);
        }

        self.drain_worker_events(ctx);

        if self.active_tab == MainView::Reader {
            let toggle_fs = self.reader_state.lightbox.is_none()
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11));
            let exit_fs_esc = self.reader_state.is_fullscreen
                && self.reader_state.lightbox.is_none()
                && !self.reader_state.settings_popover_open
                && self.reader_state.editing_sent_id.is_none()
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            if toggle_fs {
                let target = !self.reader_state.is_fullscreen;
                self.set_reader_fullscreen(ctx, target);
            } else if exit_fs_esc {
                self.set_reader_fullscreen(ctx, false);
            }
        } else if self.reader_state.is_fullscreen {
            self.set_reader_fullscreen(ctx, false);
        }

        let is_dragging_file = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let dropped_files = ctx.input(|i| i.raw.dropped_files.clone());
        for df in dropped_files {
            if let Some(path) = df.path {
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("epub"))
                    .unwrap_or(false)
                {
                    if self.active_tab == MainView::Reader {
                        self.open_reader_file(path);
                    } else if self.active_tab == MainView::Edit
                        && !self.is_loading_edit
                        && !self.is_saving_edit
                    {
                        self.edit_file_path = Some(path);
                    } else if !self.is_translating && !self.is_extracting_nouns {
                        self.select_translate_file(path);
                        self.switch_tab(MainView::Translate);
                    }
                }
            }
        }

        if ctx.input(|i| i.viewport().close_requested())
            && (self.is_translating || self.is_extracting_nouns)
            && !self.close_confirm_open
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.close_confirm_open = true;
        }

        let reader_fs = self.active_tab == MainView::Reader && self.reader_state.is_fullscreen;

        // 1. Warm Charcoal Custom Titlebar (40px, hidden in fullscreen Reader)
        if !reader_fs {
            egui::TopBottomPanel::top("custom_titlebar")
            .exact_height(40.0)
            .frame(
                Frame::new()
                    .fill(BG_CHROME)
                    .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                    .inner_margin(Margin::symmetric(14, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (mark_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    paint_svg_in_rect(ui, mark_rect, IconKind::BookMark, 18.0, ACCENT);
                    ui.label(
                        RichText::new("EPUB 번역기")
                            .font(font_medium(13.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!("v{APP_VERSION}"))
                            .monospace()
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Close button
                        let (close_rect, close_resp) =
                            ui.allocate_exact_size(Vec2::new(32.0, 26.0), Sense::click());
                        if close_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let close_t = ctx.animate_bool_with_time(
                            Id::new("tb_close_h"),
                            close_resp.hovered(),
                            0.10,
                        );
                        ui.painter().rect_filled(
                            close_rect,
                            CornerRadius::same(RADIUS_PILL),
                            lerp_color(Color32::TRANSPARENT, Color32::from_rgb(0xB8, 0x3B, 0x3B), close_t),
                        );
                        paint_svg_in_rect(
                            ui,
                            close_rect,
                            IconKind::Close,
                            13.0,
                            lerp_color(TEXT_SECONDARY, Color32::WHITE, close_t),
                        );
                        if close_resp.clicked() {
                            self.request_app_close(ctx);
                        }

                        // Minimize button
                        let (min_rect, min_resp) =
                            ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
                        if min_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let min_t = ctx.animate_bool_with_time(
                            Id::new("tb_min_h"),
                            min_resp.hovered(),
                            0.10,
                        );
                        ui.painter().rect_filled(
                            min_rect,
                            CornerRadius::same(RADIUS_PILL),
                            lerp_color(Color32::TRANSPARENT, BG_RAISED, min_t),
                        );
                        paint_svg_in_rect(
                            ui,
                            min_rect,
                            IconKind::Minimize,
                            13.0,
                            lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, min_t),
                        );
                        if min_resp.clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                        }

                        ui.add_space(4.0);

                        // Log drawer toggle
                        let log_vis = self.is_log_visible();
                        let (log_rect, log_resp) =
                            ui.allocate_exact_size(Vec2::new(28.0, 26.0), Sense::click());
                        if log_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let log_bg = if log_vis {
                            BG_RAISED
                        } else if log_resp.hovered() {
                            BG_CARD
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(log_rect, CornerRadius::same(RADIUS_PILL), log_bg);
                        paint_svg_in_rect(
                            ui,
                            log_rect,
                            IconKind::Terminal,
                            14.0,
                            if log_vis { TEXT_PRIMARY } else { TEXT_MUTED },
                        );
                        if log_resp
                            .on_hover_text(if log_vis { "로그 숨기기" } else { "로그 보기" })
                            .clicked()
                        {
                            self.toggle_log_panel();
                        }

                        ui.add_space(6.0);

                        if self.is_translating || self.is_extracting_nouns {
                            status_dot_label(
                                ui,
                                if self.is_translating {
                                    "번역 중"
                                } else {
                                    "추출 중"
                                },
                                ACCENT,
                                TEXT_SECONDARY,
                            );
                        }

                        let drag_w = ui.available_width().max(20.0);
                        let (_drag_rect, drag_resp) = ui.allocate_exact_size(
                            Vec2::new(drag_w, 26.0),
                            Sense::click_and_drag(),
                        );
                        if drag_resp.drag_started() || drag_resp.is_pointer_button_down_on() {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    });
                });
            });

        // 2. Left Sidebar (collapsible 180px <-> 56px, icons + hover tooltips when collapsed)
        let target_sidebar_w = if self.config.sidebar_collapsed {
            56.0_f32
        } else {
            180.0_f32
        };
        let anim_sidebar_w = ctx.animate_value_with_time(
            Id::new("sidebar_width"),
            target_sidebar_w,
            0.14,
        );
        let collapsed_visual = anim_sidebar_w < 105.0;
        let sidebar_margin = if collapsed_visual { 8 } else { 12 };

        egui::SidePanel::left("main_sidebar")
            .exact_width(anim_sidebar_w)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_CHROME)
                    .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                    .inner_margin(Margin::same(sidebar_margin)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(28.0);
                    let toggle_icon = if self.config.sidebar_collapsed {
                        IconKind::SidebarExpand
                    } else {
                        IconKind::SidebarCollapse
                    };
                    let toggle_tip = if self.config.sidebar_collapsed {
                        "사이드바 펼치기"
                    } else {
                        "사이드바 접기"
                    };
                    if collapsed_visual {
                        ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                            if icon_button(
                                ui,
                                "sidebar_collapse_toggle",
                                true,
                                toggle_icon,
                                Vec2::new(34.0, 28.0),
                                toggle_tip,
                            )
                            .clicked()
                            {
                                self.config.sidebar_collapsed = !self.config.sidebar_collapsed;
                                self.persist_config();
                            }
                        });
                    } else {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(
                                ui,
                                "sidebar_collapse_toggle",
                                true,
                                toggle_icon,
                                Vec2::new(28.0, 28.0),
                                toggle_tip,
                            )
                            .clicked()
                            {
                                self.config.sidebar_collapsed = !self.config.sidebar_collapsed;
                                self.persist_config();
                            }
                        });
                    }
                });
                ui.add_space(6.0);

                let nav_items = [
                    (MainView::Translate, IconKind::NavTranslate, "번역", false),
                    (MainView::Reader, IconKind::NavReader, "읽기", false),
                    (MainView::Edit, IconKind::NavEdit, "수정", false),
                    (MainView::Settings, IconKind::NavSettings, "설정", false),
                    (
                        MainView::Changelog,
                        IconKind::NavChangelog,
                        "업데이트",
                        self.latest_is_newer,
                    ),
                    (MainView::Guide, IconKind::NavGuide, "안내", false),
                ];

                let mut active_center_y = None;
                let mut sidebar_left_x = 0.0_f32;
                let mut clicked_tab = None;

                for (tab, icon, label, dot) in nav_items {
                    let locked_during_translate =
                        self.is_translating && matches!(tab, MainView::Edit | MainView::Settings);
                    let is_sel = self.active_tab == tab;
                    let (resp, rect) = nav_item(
                        ui,
                        label,
                        icon,
                        label,
                        is_sel,
                        !locked_during_translate,
                        dot,
                        collapsed_visual,
                    );
                    if is_sel {
                        active_center_y = Some(rect.center().y);
                        sidebar_left_x = rect.left();
                    }
                    if resp.clicked() && !locked_during_translate {
                        clicked_tab = Some(tab);
                    }
                    ui.add_space(3.0);
                }
                if let Some(tab) = clicked_tab {
                    self.switch_tab(tab);
                }

                if let Some(target_y) = active_center_y {
                    let anim_y = ctx.animate_value_with_time(
                        Id::new("sidebar_active_rail_y"),
                        target_y,
                        0.15,
                    );
                    let rail_rect = Rect::from_center_size(
                        Pos2::new(sidebar_left_x + 2.0, anim_y),
                        Vec2::new(2.5, 16.0),
                    );
                    ui.painter()
                        .rect_filled(rail_rect, CornerRadius::same(2), ACCENT);
                }

                if !collapsed_visual {
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                        ui.label(
                            RichText::new("DACCHI0221")
                                .monospace()
                                .size(10.5)
                                .color(TEXT_MUTED),
                        );
                    });
                }
            });

        // 3. Right Log Drawer (auto-shown on Translate tab; auto-hidden on other tabs unless toggled)
        let target_log_w = if self.is_log_visible() {
            332.0_f32
        } else {
            0.0_f32
        };
        let anim_log_w =
            ctx.animate_value_with_time(Id::new("log_panel_width"), target_log_w, 0.16);
        if anim_log_w > 24.0 {
            egui::SidePanel::right("log_panel")
                .exact_width(anim_log_w)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(BG_CHROME)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                        .inner_margin(Margin::same(12)),
                )
                .show(ctx, |ui| {
                    egui::TopBottomPanel::top("log_panel_header")
                        .frame(
                            Frame::new()
                                .fill(BG_CHROME)
                                .inner_margin(Margin {
                                    top: 0,
                                    bottom: 6,
                                    left: 0,
                                    right: 0,
                                }),
                        )
                        .show_separator_line(false)
                        .show_inside(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.set_height(CONTROL_HEIGHT);
                                ui.label(
                                    RichText::new("작업 로그")
                                        .font(font_medium(13.0))
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if action_button(
                                            ui,
                                            "log_clear",
                                            !self.logs.is_empty(),
                                            ButtonVariant::Ghost,
                                            "지우기",
                                        )
                                        .clicked()
                                        {
                                            self.logs.clear();
                                            self.log_row_heights.clear();
                                            self.log_sel_anchor = None;
                                            self.log_sel_head = None;
                                            self.log_selecting = false;
                                        }
                                        ui.add_space(4.0);
                                        if action_button(
                                            ui,
                                            "log_save_txt",
                                            !self.logs.is_empty(),
                                            ButtonVariant::Ghost,
                                            "TXT 저장",
                                        )
                                        .on_hover_text(format!(
                                            "자동 저장: {}\n클릭하여 별도 .txt 파일로 저장",
                                            self.log_file_path.display()
                                        ))
                                        .clicked()
                                        {
                                            self.save_logs_to_txt_dialog();
                                        }
                                    },
                                );
                            });
                        });

                    egui::TopBottomPanel::bottom("log_panel_footer")
                        .frame(
                            Frame::new()
                                .fill(BG_CHROME)
                                .inner_margin(Margin {
                                    top: 8,
                                    bottom: 0,
                                    left: 0,
                                    right: 0,
                                }),
                        )
                        .show_separator_line(false)
                        .show_inside(ui, |ui| {
                            let manual_active = self.pending_manual.is_some();
                            if let Some((_, _, ref orig)) = self.pending_manual {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(orig)
                                            .font(font_jp(11.5))
                                            .color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(orig);
                                ui.add_space(4.0);
                            }
                            ui.horizontal(|ui| {
                                ui.set_height(CONTROL_HEIGHT);
                                let retry_btn_w = 58.0;
                                let submit_btn_w = 48.0;
                                let spacing = 8.0 * 2.0;
                                let edit_w = (ui.available_width() - retry_btn_w - submit_btn_w - spacing)
                                    .max(60.0);
                                let input_enabled = manual_active && !self.manual_retrying;
                                let resp = singleline_input(
                                    ui,
                                    input_enabled,
                                    &mut self.manual_input_text,
                                    if self.manual_retrying {
                                        "재번역 중..."
                                    } else if manual_active {
                                        "수동 번역 입력"
                                    } else {
                                        "재시도 실패 시 수동 입력"
                                    },
                                    edit_w,
                                );
                                if input_enabled
                                    && resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    self.submit_manual_input();
                                }
                                let retry_label = if self.manual_retrying { "중..." } else { "재번역" };
                                if action_button(
                                    ui,
                                    "manual_retry",
                                    input_enabled,
                                    ButtonVariant::Secondary,
                                    retry_label,
                                )
                                .clicked()
                                {
                                    self.retry_manual_input();
                                }
                                if action_button(
                                    ui,
                                    "manual_submit",
                                    input_enabled,
                                    ButtonVariant::Primary,
                                    "입력",
                                )
                                .clicked()
                                {
                                    self.submit_manual_input();
                                }
                            });
                        });

                    egui::CentralPanel::default()
                        .frame(
                            Frame::new()
                                .fill(BG_INPUT)
                                .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                                .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                                .inner_margin(Margin::same(10)),
                        )
                        .show_inside(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt("main_log_scroll")
                                .stick_to_bottom(true)
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                )
                                .show_viewport(ui, |ui, viewport| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    let wrap_w = (332.0_f32 - 24.0 - 20.0 - 16.0).max(120.0);
                                    let wrap_px = wrap_w.round() as u32;
                                    if self.log_wrap_width_px != wrap_px {
                                        self.log_row_heights.clear();
                                        self.log_wrap_width_px = wrap_px;
                                    }
                                    if self.log_row_heights.len() > self.logs.len() {
                                        self.log_row_heights.truncate(self.logs.len());
                                    }
                                    if self.log_row_heights.len() < self.logs.len() {
                                        let start = self.log_row_heights.len();
                                        for entry in &self.logs[start..] {
                                            let h = if entry.text.trim().is_empty() {
                                                8.0_f32
                                            } else {
                                                let line_txt =
                                                    format!("[{}] {}", entry.timestamp, entry.text);
                                                let g_h = ui.fonts(|f| {
                                                    f.layout(
                                                        line_txt,
                                                        egui::FontId::monospace(11.0),
                                                        TEXT_SECONDARY,
                                                        wrap_w,
                                                    )
                                                    .size()
                                                    .y
                                                });
                                                g_h.ceil().max(14.0) + 3.0
                                            };
                                            self.log_row_heights.push(h);
                                        }
                                    }

                                    let n = self.logs.len();
                                    if n == 0 {
                                        ui.allocate_exact_size(
                                            Vec2::new(wrap_w, 16.0),
                                            Sense::hover(),
                                        );
                                        return;
                                    }

                                    let mut offsets = Vec::with_capacity(n + 1);
                                    let mut acc = 0.0_f32;
                                    offsets.push(0.0);
                                    for &h in &self.log_row_heights {
                                        acc += h;
                                        offsets.push(acc);
                                    }

                                    let vis_min = (viewport.min.y - 60.0).max(0.0);
                                    let vis_max = viewport.max.y + 60.0;
                                    let first_vis = offsets[..n]
                                        .partition_point(|&y| y < vis_min)
                                        .saturating_sub(1);
                                    let last_vis_excl =
                                        offsets[..n].partition_point(|&y| y <= vis_max).min(n);

                                    let top_skip = offsets[first_vis];
                                    if top_skip > 0.0 {
                                        ui.allocate_exact_size(
                                            Vec2::new(wrap_w, top_skip),
                                            Sense::hover(),
                                        );
                                    }

                                    let clip_rect = ui.clip_rect();
                                    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                                    let primary_pressed =
                                        ui.input(|i| i.pointer.primary_pressed());
                                    let primary_down = ui.input(|i| i.pointer.primary_down());
                                    if !primary_down {
                                        self.log_selecting = false;
                                    } else if primary_pressed {
                                        if let Some(pp) = pointer_pos {
                                            if clip_rect.contains(pp) {
                                                self.log_selecting = true;
                                            } else {
                                                self.log_sel_anchor = None;
                                                self.log_sel_head = None;
                                                self.log_selecting = false;
                                            }
                                        }
                                    }

                                    type VisLogRow =
                                        (usize, Rect, Option<(Arc<egui::Galley>, Color32)>);
                                    let mut vis_galleys: Vec<VisLogRow> =
                                        Vec::with_capacity(last_vis_excl.saturating_sub(first_vis));

                                    for idx in first_vis..last_vis_excl {
                                        let entry = &self.logs[idx];
                                        let row_h = self.log_row_heights[idx];
                                        let (rect, row_resp) = ui.allocate_exact_size(
                                            Vec2::new(wrap_w, row_h),
                                            Sense::click_and_drag(),
                                        );
                                        if row_resp.hovered() {
                                            ctx.set_cursor_icon(CursorIcon::Text);
                                        }
                                        let g_opt = if !entry.text.trim().is_empty() {
                                            let color = match entry.level {
                                                LogLevel::Info => TEXT_SECONDARY,
                                                LogLevel::Success => SUCCESS,
                                                LogLevel::Warning => WARNING,
                                                LogLevel::Error => ERROR,
                                                LogLevel::Debug => TEXT_MUTED,
                                            };
                                            let line_txt =
                                                format!("[{}] {}", entry.timestamp, entry.text);
                                            let galley = ui.fonts(|f| {
                                                f.layout(
                                                    line_txt,
                                                    egui::FontId::monospace(11.0),
                                                    color,
                                                    wrap_w,
                                                )
                                            });
                                            Some((galley, color))
                                        } else {
                                            None
                                        };
                                        vis_galleys.push((idx, rect, g_opt));
                                    }

                                    // Hit-test pointer for click-drag text selection across rows
                                    if self.log_selecting {
                                        if let Some(pp) = pointer_pos {
                                            if !vis_galleys.is_empty() {
                                                let hit_pos = if let Some((idx, rect, g_opt)) =
                                                    vis_galleys
                                                        .iter()
                                                        .find(|(_, r, _)| pp.y >= r.top() && pp.y <= r.bottom())
                                                {
                                                    let ch = g_opt
                                                        .as_ref()
                                                        .map(|(g, _)| {
                                                            g.cursor_from_pos(pp - rect.min)
                                                                .ccursor
                                                                .index
                                                        })
                                                        .unwrap_or(0);
                                                    (*idx, ch)
                                                } else if pp.y < vis_galleys[0].1.top() {
                                                    (vis_galleys[0].0, 0)
                                                } else {
                                                    let last = vis_galleys.last().unwrap();
                                                    let end_ch = last
                                                        .2
                                                        .as_ref()
                                                        .map(|(g, _)| g.text().chars().count())
                                                        .unwrap_or(0);
                                                    (last.0, end_ch)
                                                };
                                                if primary_pressed {
                                                    self.log_sel_anchor = Some(hit_pos);
                                                }
                                                self.log_sel_head = Some(hit_pos);
                                            }
                                        }
                                    }

                                    let sel_ordered = match (self.log_sel_anchor, self.log_sel_head)
                                    {
                                        (Some(a), Some(b)) if a != b => {
                                            if a <= b {
                                                Some((a, b))
                                            } else {
                                                Some((b, a))
                                            }
                                        }
                                        _ => None,
                                    };
                                    let sel_fill =
                                        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 56);

                                    for (idx, rect, g_opt) in vis_galleys {
                                        if let Some((galley, color)) = g_opt {
                                            if let Some(((s_idx, s_ch), (e_idx, e_ch))) =
                                                sel_ordered
                                            {
                                                if idx >= s_idx && idx <= e_idx {
                                                    let line_len = galley.text().chars().count();
                                                    let c0 = if idx == s_idx { s_ch } else { 0 };
                                                    let c1 =
                                                        if idx == e_idx { e_ch } else { line_len };
                                                    if c0 < c1 {
                                                        let mut row_c0 = 0usize;
                                                        for row in &galley.rows {
                                                            let r_len = row.glyphs.len()
                                                                + usize::from(row.ends_with_newline);
                                                            let row_c1 = row_c0 + r_len;
                                                            let ov0 = c0.max(row_c0);
                                                            let ov1 = c1.min(row_c1);
                                                            if ov0 < ov1 {
                                                                let x0 = if ov0 <= row_c0 {
                                                                    row.rect.left()
                                                                } else {
                                                                    galley
                                                                        .pos_from_ccursor(
                                                                            egui::text::CCursor::new(ov0),
                                                                        )
                                                                        .left()
                                                                };
                                                                let x1 = if ov1 >= row_c1 {
                                                                    row.rect.right()
                                                                } else {
                                                                    galley
                                                                        .pos_from_ccursor(
                                                                            egui::text::CCursor::new(ov1),
                                                                        )
                                                                        .left()
                                                                };
                                                                let hi_rect = Rect::from_min_max(
                                                                    rect.min
                                                                        + Vec2::new(x0, row.rect.top()),
                                                                    rect.min
                                                                        + Vec2::new(
                                                                            x1.max(x0),
                                                                            row.rect.bottom(),
                                                                        ),
                                                                );
                                                                ui.painter().rect_filled(
                                                                    hi_rect,
                                                                    CornerRadius::same(2),
                                                                    sel_fill,
                                                                );
                                                            }
                                                            row_c0 = row_c1;
                                                        }
                                                    }
                                                }
                                            }
                                            ui.painter().galley(rect.min, galley, color);
                                        }
                                    }

                                    if let (Some(a), Some(b)) =
                                        (self.log_sel_anchor, self.log_sel_head)
                                    {
                                        if a != b && !ctx.wants_keyboard_input() {
                                            let copy_req = ctx.input(|i| {
                                                i.events.iter().any(|e| {
                                                    matches!(e, egui::Event::Copy)
                                                }) || (i.modifiers.command
                                                    && i.key_pressed(Key::C))
                                            });
                                            if copy_req {
                                                let txt =
                                                    extract_log_selection(&self.logs, a, b);
                                                if !txt.is_empty() {
                                                    ctx.copy_text(txt);
                                                }
                                            }
                                        }
                                    }

                                    let bottom_skip = (acc - offsets[last_vis_excl]).max(0.0);
                                    if bottom_skip > 0.0 {
                                        ui.allocate_exact_size(
                                            Vec2::new(wrap_w, bottom_skip),
                                            Sense::hover(),
                                        );
                                    }
                                });
                        });
                });
        }
        } // end if !reader_fs

        // 4. Central Workspace
        let central_margin = if reader_fs {
            Margin::symmetric(18, 10)
        } else {
            Margin::same(20)
        };
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_BASE).inner_margin(central_margin))
            .show(ctx, |ui| {
                if let Some(t0) = self.tab_changed_at {
                    let elapsed = t0.elapsed().as_secs_f32();
                    if elapsed < 0.12 {
                        let pad = (1.0 - ease_out_cubic(elapsed / 0.12)) * 6.0;
                        ui.add_space(pad);
                        ctx.request_repaint();
                    } else {
                        self.tab_changed_at = None;
                    }
                }

                if !reader_fs
                    && (self.latest_is_newer || self.update_ready_to_apply)
                    && !self.banner_dismissed
                {
                    let latest_tag = self
                        .releases
                        .first()
                        .map(|r| r.tag_name.clone())
                        .unwrap_or_else(|| "새 버전".to_string());
                    Frame::new()
                        .fill(ACCENT_SOFT)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                status_dot_label(
                                    ui,
                                    &format!("새 버전 {latest_tag} 이 출시되었습니다"),
                                    ACCENT,
                                    TEXT_PRIMARY,
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if action_button(
                                            ui,
                                            "bn_close",
                                            true,
                                            ButtonVariant::Ghost,
                                            "닫기",
                                        )
                                        .clicked()
                                        {
                                            self.banner_dismissed = true;
                                        }
                                        if self.update_ready_to_apply {
                                            if action_button(
                                                ui,
                                                "bn_apply",
                                                true,
                                                ButtonVariant::Primary,
                                                "재실행하여 적용",
                                            )
                                            .clicked()
                                            {
                                                apply_staged_update_and_exit();
                                            }
                                        } else if action_button(
                                            ui,
                                            "bn_dl",
                                            !self.is_downloading_update,
                                            ButtonVariant::Primary,
                                            if self.is_downloading_update {
                                                "다운로드 중..."
                                            } else {
                                                "업데이트"
                                            },
                                        )
                                        .clicked()
                                        {
                                            self.start_update_download(ctx);
                                        }
                                        if action_button(
                                            ui,
                                            "bn_log",
                                            true,
                                            ButtonVariant::Secondary,
                                            "변경 내역",
                                        )
                                        .clicked()
                                        {
                                            self.switch_tab(MainView::Changelog);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(10.0);
                }

                match self.active_tab {
                    MainView::Translate => {
                        let (backend_ready, backend_ready_hint) = self.is_active_backend_ready();
                        let backend_summary = self.config.active_backend_summary();
                        let actions = render_translate_view(
                            ui,
                            TranslateViewState {
                                config: &mut self.config,
                                selected_file: &self.selected_file,
                                checkpoint: &self.checkpoint,
                                progress: self.progress,
                                tok_per_sec: self.current_tok_per_sec,
                                is_translating: self.is_translating,
                                is_extracting_nouns: self.is_extracting_nouns,
                                backend_ready,
                                backend_ready_hint: &backend_ready_hint,
                                backend_summary: &backend_summary,
                                has_active_doc: self.translate_doc.is_some(),
                                is_dragging_file,
                            },
                        );
                        for act in actions {
                            match act {
                                TranslateAction::PickFile => {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("EPUB Files", &["epub"])
                                        .pick_file()
                                    {
                                        self.select_translate_file(p);
                                    }
                                }
                                TranslateAction::ClearCheckpoint => {
                                    if let Some(p) = &self.selected_file {
                                        delete_checkpoint(p);
                                    }
                                    self.checkpoint = None;
                                    self.progress = 0.0;
                                    self.push_log(
                                        LogLevel::Info,
                                        "[체크포인트] 이전 진행 기록이 초기화되었습니다.".to_string(),
                                    );
                                }
                                TranslateAction::ExtractNouns => {
                                    self.start_noun_extraction(ctx);
                                }
                                TranslateAction::StopNounExtraction => {
                                    self.stop_noun_extraction();
                                }
                                TranslateAction::StartTranslation => {
                                    self.start_translation(ctx, false);
                                }
                                TranslateAction::ResumeOrRetry => {
                                    if self.is_translating {
                                        self.refresh_after_cancel = true;
                                        if let Some(c) = &self.translate_cancel {
                                            c.store(true, Ordering::Relaxed);
                                        }
                                        self.push_log(
                                            LogLevel::Warning,
                                            "\n[다시 시도] 현재 통신을 끊고 멈춘 부분부터 즉시 다시 시작합니다..."
                                                .to_string(),
                                        );
                                    } else {
                                        self.start_translation(ctx, true);
                                    }
                                }
                                TranslateAction::StopTranslation => {
                                    self.refresh_after_cancel = false;
                                    if let Some(c) = &self.translate_cancel {
                                        c.store(true, Ordering::Relaxed);
                                    }
                                    self.push_log(
                                        LogLevel::Warning,
                                        "\n중지 요청됨. 현재 작업 마무리 후 안전하게 종료합니다."
                                            .to_string(),
                                    );
                                }
                                TranslateAction::OpenDirectEdit => {
                                    self.direct_edit.source = DirectEditSource::Translate;
                                    self.direct_edit.is_open = true;
                                }
                                TranslateAction::OpenBackendSettings => {
                                    self.settings_tab = SettingsTab::Backend;
                                    self.switch_tab(MainView::Settings);
                                }
                                TranslateAction::ConfigChanged => {
                                    self.persist_config();
                                }
                            }
                        }
                    }
                    MainView::Reader => {
                        let active_doc = self
                            .translate_doc
                            .clone()
                            .or_else(|| self.reader_standalone_doc.clone())
                            .or_else(|| self.edit_doc.clone());
                        let cp_src = if self.translate_doc.is_some() {
                            self.selected_file.as_ref()
                        } else {
                            None
                        };
                        let rd_last_pos = if self.translate_doc.is_some() {
                            self.last_translated_pos.as_ref()
                        } else {
                            None
                        };
                        let rd_manual_pos_owned = if self.translate_doc.is_some() {
                            self.pending_manual
                                .as_ref()
                                .map(|(sid, fname, _)| (fname.clone(), sid.clone()))
                        } else {
                            None
                        };
                        let (backend_ready, _) = self.is_active_backend_ready();
                        let actions = render_reader_view(
                            ui,
                            &mut self.reader_state,
                            active_doc.as_ref(),
                            cp_src,
                            self.is_translating,
                            self.current_tok_per_sec,
                            self.retranslating_sent.as_ref(),
                            backend_ready,
                            rd_last_pos,
                            rd_manual_pos_owned.as_ref(),
                        );
                        for act in actions {
                            match act {
                                ReaderAction::PickFileToRead => {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("EPUB Files", &["epub"])
                                        .pick_file()
                                    {
                                        self.open_reader_file(p);
                                    }
                                }
                                ReaderAction::ToggleFullscreen => {
                                    let target = !self.reader_state.is_fullscreen;
                                    self.set_reader_fullscreen(ctx, target);
                                }
                                ReaderAction::PreferencesChanged => {
                                    self.config.reader_font_size = self.reader_state.font_size;
                                    self.config.reader_line_height = self.reader_state.line_height;
                                    self.config.reader_paragraph_spacing =
                                        self.reader_state.paragraph_spacing;
                                    self.config.reader_spread_zero_one =
                                        self.reader_state.spread_zero_one;
                                    self.config.reader_spread_rtl = self.reader_state.spread_rtl;
                                    self.persist_config();
                                }
                                ReaderAction::RetranslateSentence { filename, sent_id } => {
                                    if let Some(doc_lock) = active_doc.clone() {
                                        self.start_single_retranslate(
                                            ctx,
                                            doc_lock,
                                            filename,
                                            sent_id,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        ScrollArea::vertical()
                            .id_salt(("main_content_scroll", self.active_tab as u8))
                            .auto_shrink([false, false])
                            .show(ui, |ui| match self.active_tab {
                                MainView::Translate | MainView::Reader => {}
                                MainView::Edit => {
                                    let detected_bi = self
                                        .edit_doc
                                        .as_ref()
                                        .and_then(|d| d.read().unwrap().detected_bilingual);
                                    let actions = render_edit_view(
                                        ui,
                                        EditViewState {
                                            edit_file_path: &self.edit_file_path,
                                            is_loading: self.is_loading_edit,
                                            is_saving: self.is_saving_edit,
                                            has_loaded_doc: self.edit_doc.is_some(),
                                            detected_bilingual: detected_bi,
                                            rule_find: &mut self.rule_find,
                                            rule_replace: &mut self.rule_replace,
                                            replace_rules: &mut self.replace_rules,
                                            output_choice: &mut self.edit_output_choice,
                                            style_cfg: &mut self.edit_bilingual_cfg,
                                        },
                                    );
                                    for act in actions {
                                        match act {
                                            EditAction::PickFile => {
                                                if let Some(p) = rfd::FileDialog::new()
                                                    .add_filter("EPUB Files", &["epub"])
                                                    .pick_file()
                                                {
                                                    self.edit_file_path = Some(p);
                                                }
                                            }
                                            EditAction::LoadFile => self.load_edit_file(ctx),
                                            EditAction::OpenDirectEdit => {
                                                self.direct_edit.source = DirectEditSource::Edit;
                                                self.direct_edit.is_open = true;
                                            }
                                            EditAction::SaveEdited => self.save_edited_file(ctx),
                                        }
                                    }
                                }
                                MainView::Settings => {
                                    if self.settings_tab == SettingsTab::Backend
                                        && self.config.translation_provider
                                            == TranslationProvider::Cli
                                    {
                                        let active_tool = self.config.cli.tool;
                                        if !self.cli_auto_checked.contains(&active_tool) {
                                            self.start_cli_status_refresh(ctx, active_tool);
                                        }
                                    }
                                    let actions = render_settings_view(
                                        ui,
                                        SettingsViewState {
                                            active_tab: &mut self.settings_tab,
                                            config: &mut self.config,
                                            selected_model_idx: &mut self.selected_model_idx,
                                            dragging_model_idx: &mut self.dragging_model_idx,
                                            new_custom_model_input: &mut self.new_custom_model_input,
                                            remote_model_defaults: &self.remote_model_defaults,
                                            remote_openai_models: &self.remote_openai_models,
                                            remote_cli_models: &self.remote_cli_models,
                                            is_refreshing_agy_models: self.is_refreshing_agy_models,
                                            new_api_key_input: &mut self.new_api_key_input,
                                            show_api_keys: &mut self.show_api_keys,
                                            is_testing_api: self.is_testing_api,
                                            is_syncing_models: self.is_syncing_models,
                                            models_sync_status: &self.models_sync_status,
                                            new_openai_key_input: &mut self.new_openai_key_input,
                                            show_openai_keys: &mut self.show_openai_keys,
                                            is_testing_openai: self.is_testing_openai,
                                            hardware_info: &self.hardware_info,
                                            scanned_gguf_files: &self.scanned_gguf_files,
                                            local_server_status: &self.local_server_status,
                                            local_download: &self.local_download,
                                            local_last_message: &self.local_last_message,
                                            is_checking_external: self.is_checking_external,
                                            external_server_status: &self.external_server_status,
                                            cli_statuses: &self.cli_statuses,
                                            cli_checking_tools: &self.cli_checking_tools,
                                            cli_installing_tool: self.cli_installing_tool,
                                            cli_logging_in_tool: self.cli_logging_in_tool,
                                            cli_action_message: &self.cli_action_message,
                                            cli_session_tokens: &self.cli_session_tokens,
                                            busy_translating: self.is_translating,
                                        },
                                    );
                                    for act in actions {
                                        match act {
                                            SettingsAction::SettingsChanged => {
                                                self.persist_config()
                                            }
                                            SettingsAction::VerifyApiKeys => {
                                                self.start_api_verification(ctx)
                                            }
                                            SettingsAction::SyncRemoteModels => {
                                                self.start_remote_models_sync(ctx, true)
                                            }
                                            SettingsAction::VerifyOpenAiKeys => {
                                                self.start_openai_verification(ctx)
                                            }
                                            SettingsAction::RefreshHardware => {
                                                self.hardware_info = detect_hardware();
                                            }
                                            SettingsAction::ApplyHardwareRecommendation => {
                                                let rec = recommend_local_model(&self.hardware_info);
                                                self.config.local.model_family = rec.family;
                                                self.config.local.quant = rec.quant;
                                                self.config.local.auto_recommended_applied = true;
                                                self.persist_config();
                                            }
                                            SettingsAction::DownloadLocalModel => {
                                                self.start_local_download(ctx);
                                            }
                                            SettingsAction::CancelLocalDownload => {
                                                if let Some(c) = &self.local_download_cancel {
                                                    c.store(true, Ordering::Relaxed);
                                                }
                                            }
                                            SettingsAction::LoadLocalModel => {
                                                self.start_local_load(ctx);
                                            }
                                            SettingsAction::CancelLocalLoad => {
                                                if let Some(c) = &self.local_load_cancel {
                                                    c.store(true, Ordering::Relaxed);
                                                }
                                            }
                                            SettingsAction::UnloadLocalModel => {
                                                self.start_local_unload(ctx);
                                            }
                                            SettingsAction::DeleteLocalModel => {
                                                self.delete_selected_local_model();
                                            }
                                            SettingsAction::PickModelsDir => {
                                                let cur = resolve_models_dir(&self.config.local);
                                                if let Some(dir) = rfd::FileDialog::new()
                                                    .set_directory(cur)
                                                    .pick_folder()
                                                {
                                                    self.config.local.models_dir =
                                                        dir.to_string_lossy().into_owned();
                                                    self.persist_config();
                                                    self.rescan_local_models();
                                                }
                                            }
                                            SettingsAction::RescanModelsDir => {
                                                self.rescan_local_models();
                                            }
                                            SettingsAction::CheckExternalServer => {
                                                self.start_external_server_check(ctx);
                                            }
                                            SettingsAction::CheckCli(tool) => {
                                                self.persist_config();
                                                self.cli_action_message = None;
                                                self.start_cli_status_refresh(ctx, tool);
                                            }
                                            SettingsAction::InstallCli(tool) => {
                                                self.start_cli_install(ctx, tool);
                                            }
                                            SettingsAction::LoginCli(tool) => {
                                                self.start_cli_login(ctx, tool);
                                            }
                                            SettingsAction::PickCliBinary(tool) => {
                                                if let Some(p) = rfd::FileDialog::new()
                                                    .add_filter("Executable", &["exe", "cmd", "bat"])
                                                    .pick_file()
                                                {
                                                    *self.config.cli.path_for_mut(tool) =
                                                        p.to_string_lossy().into_owned();
                                                    self.persist_config();
                                                    self.cli_auto_checked.remove(&tool);
                                                    self.start_cli_status_refresh(ctx, tool);
                                                }
                                            }
                                            SettingsAction::RefreshAgyModels => {
                                                self.start_agy_models_refresh(ctx);
                                            }
                                            SettingsAction::InstallLlamaRuntime => {
                                                self.start_llama_runtime_install(ctx);
                                            }
                                            SettingsAction::PickLlamaServerBinary => {
                                                if let Some(p) = rfd::FileDialog::new()
                                                    .add_filter("Executable", &["exe"])
                                                    .pick_file()
                                                {
                                                    self.config.local.llama_server_path =
                                                        p.to_string_lossy().into_owned();
                                                    self.persist_config();
                                                }
                                            }
                                            SettingsAction::OpenPromptPreview => {
                                                self.prompt_preview_open = true;
                                            }
                                        }
                                    }
                                }
                                MainView::Changelog => {
                                    let actions = render_changelog_view(
                                        ui,
                                        ChangelogViewState {
                                            is_checking: self.is_checking_update,
                                            has_checked: self.has_checked_update,
                                            is_downloading: self.is_downloading_update,
                                            download_progress: self.download_progress,
                                            update_ready_to_apply: self.update_ready_to_apply,
                                            latest_is_newer: self.latest_is_newer,
                                            releases: &self.releases,
                                            error: &self.update_error,
                                        },
                                    );
                                    for act in actions {
                                        match act {
                                            ChangelogAction::CheckUpdates => {
                                                self.start_update_check(ctx)
                                            }
                                            ChangelogAction::DownloadLatestUpdate => {
                                                self.start_update_download(ctx)
                                            }
                                            ChangelogAction::ApplyUpdateNow => {
                                                self.local_server.shutdown_now();
                                                apply_staged_update_and_exit()
                                            }
                                        }
                                    }
                                }
                                MainView::Guide => {
                                    render_guide_view(ui);
                                }
                            });
                    }
                }
            });

        // Subtle 1px outer border around entire frameless window (omitted in fullscreen Reader)
        if !reader_fs {
            let screen_rect = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                Id::new("window_outer_border"),
            ))
            .rect_stroke(
                screen_rect,
                CornerRadius::ZERO,
                Stroke::new(1.0_f32, BORDER_STRONG),
                StrokeKind::Inside,
            );
        }

        // 5. Separate OS Window for Direct Edit
        if self.direct_edit.is_open {
            let active_doc = match self.direct_edit.source {
                DirectEditSource::Translate => self.translate_doc.clone(),
                DirectEditSource::Edit => self.edit_doc.clone(),
            };
            if let Some(doc_lock) = active_doc {
                let cp_src = self.selected_file.as_ref();
                let de_last_pos = if self.direct_edit.source == DirectEditSource::Translate {
                    self.last_translated_pos.as_ref()
                } else {
                    None
                };
                let de_manual_pos_owned =
                    if self.direct_edit.source == DirectEditSource::Translate {
                        self.pending_manual
                            .as_ref()
                            .map(|(sid, fname, _)| (fname.clone(), sid.clone()))
                    } else {
                        None
                    };
                show_direct_edit_viewport(
                    ctx,
                    &mut self.direct_edit,
                    &doc_lock,
                    cp_src,
                    de_last_pos,
                    de_manual_pos_owned.as_ref(),
                );
            } else {
                self.direct_edit.is_open = false;
            }
        }

        // 6. Notice Modal
        if let Some((title, msg)) = self.notice_modal.clone() {
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .auto_sized()
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                        .corner_radius(CornerRadius::same(RADIUS_CARD))
                        .inner_margin(Margin::same(18)),
                )
                .show(ctx, |ui| {
                    ui.set_min_width(300.0);
                    ui.set_max_width(420.0);
                    ui.add(egui::Label::new(RichText::new(msg).color(TEXT_PRIMARY)).wrap());
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if action_button(ui, "modal_ok", true, ButtonVariant::Primary, "확인")
                                .clicked()
                            {
                                self.notice_modal = None;
                            }
                        });
                    });
                });
        }

        // 6b. Actual Prompt Preview Modal
        if self.prompt_preview_open {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.prompt_preview_open = false;
            }
            let sample_lines: Vec<String> = self
                .translate_doc
                .as_ref()
                .map(|doc_lock| {
                    let doc = doc_lock.read().unwrap();
                    let mut out = Vec::new();
                    for ch in &doc.chapters {
                        for el in &ch.elements {
                            if let ChapterElement::Text(p) = el {
                                for s in &p.sentences {
                                    if !s.orig_ai_html.trim().is_empty() {
                                        out.push(s.orig_ai_html.clone());
                                        if out.len() >= 3 {
                                            return out;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    out
                })
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| {
                    vec![
                        "「もういいの？」".to_string(),
                        "彼女は静かに顔を上げ、こちらを見つめた。".to_string(),
                        "『まだ足りない』と心の中でつぶやいた。".to_string(),
                    ]
                });
            let (msgs, _) = build_translation_prompt(
                &self.config.user_note,
                &self.config.style,
                &[],
                &sample_lines,
                &[],
                false,
            );
            let sys_txt = msgs.first().map(|m| m.content.as_str()).unwrap_or("");
            let user_txt = msgs.get(1).map(|m| m.content.as_str()).unwrap_or("");
            let active_txt = if self.prompt_preview_tab == 1 {
                user_txt
            } else {
                sys_txt
            };

            egui::Window::new("실제 번역 프롬프트")
                .collapsible(false)
                .resizable(false)
                .fixed_size(Vec2::new(680.0, 480.0))
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                        .corner_radius(CornerRadius::same(RADIUS_CARD))
                        .inner_margin(Margin::same(16)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        if let Some(new_tab) = underline_tabs(
                            ui,
                            "prompt_preview_tabs",
                            true,
                            self.prompt_preview_tab as usize,
                            &["System 프롬프트", "User 입력"],
                        ) {
                            self.prompt_preview_tab = new_tab as u8;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if action_button(
                                ui,
                                "prompt_preview_close",
                                true,
                                ButtonVariant::Ghost,
                                "닫기",
                            )
                            .clicked()
                            {
                                self.prompt_preview_open = false;
                            }
                            if action_button(
                                ui,
                                "prompt_preview_copy",
                                true,
                                ButtonVariant::Secondary,
                                "복사",
                            )
                            .clicked()
                            {
                                ctx.copy_text(active_txt.to_string());
                            }
                        });
                    });
                    ui.add_space(10.0);
                    Frame::new()
                        .fill(BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt("prompt_preview_scroll")
                                .max_height(390.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(active_txt)
                                                .monospace()
                                                .size(11.5)
                                                .color(TEXT_PRIMARY),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                });
        }

        // 7. Close Confirmation Modal
        if self.close_confirm_open {
            egui::Window::new("종료 확인")
                .collapsible(false)
                .resizable(false)
                .auto_sized()
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                        .corner_radius(CornerRadius::same(RADIUS_CARD))
                        .inner_margin(Margin::same(18)),
                )
                .show(ctx, |ui| {
                    ui.set_min_width(300.0);
                    ui.set_max_width(380.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "현재 백그라운드에서 작업이 진행 중입니다.\n종료할까요?",
                            )
                            .color(TEXT_PRIMARY),
                        )
                        .wrap(),
                    );
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if action_button(ui, "close_yes", true, ButtonVariant::Danger, "종료")
                                .clicked()
                            {
                                if let Some(c) = &self.translate_cancel {
                                    c.store(true, Ordering::Relaxed);
                                }
                                if let Some(c) = self.noun_extract_cancel.take() {
                                    c.store(true, Ordering::Relaxed);
                                }
                                if let Some(h) = self.noun_extract_handle.take() {
                                    h.abort();
                                }
                                self.is_translating = false;
                                self.is_extracting_nouns = false;
                                self.close_confirm_open = false;
                                if let Some(c) = self.local_download_cancel.take() {
                                    c.store(true, Ordering::Relaxed);
                                }
                                if let Some(c) = self.local_load_cancel.take() {
                                    c.store(true, Ordering::Relaxed);
                                }
                                self.local_server.shutdown_now();
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            if action_button(
                                ui,
                                "close_no",
                                true,
                                ButtonVariant::Secondary,
                                "취소",
                            )
                            .clicked()
                            {
                                self.close_confirm_open = false;
                            }
                        });
                    });
                });
        }
    }
}

impl Drop for EpubTranslatorApp {
    fn drop(&mut self) {
        if let Some(c) = self.local_download_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        if let Some(c) = self.local_load_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.local_server.shutdown_now();
    }
}

fn extract_log_selection(logs: &[LogEntry], anchor: (usize, usize), head: (usize, usize)) -> String {
    if logs.is_empty() {
        return String::new();
    }
    let ((s_idx, s_ch), (e_idx, e_ch)) = if anchor <= head {
        (anchor, head)
    } else {
        (head, anchor)
    };
    let max_idx = logs.len() - 1;
    let from = s_idx.min(max_idx);
    let to = e_idx.min(max_idx);
    let mut parts = Vec::new();
    for (idx, entry) in logs.iter().enumerate().take(to + 1).skip(from) {
        let line = if entry.text.trim().is_empty() {
            String::new()
        } else {
            format!("[{}] {}", entry.timestamp, entry.text)
        };
        let chars: Vec<char> = line.chars().collect();
        let a = if idx == from { s_ch.min(chars.len()) } else { 0 };
        let b = if idx == to {
            e_ch.min(chars.len())
        } else {
            chars.len()
        };
        if a <= b {
            parts.push(chars[a..b].iter().collect::<String>());
        }
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_log_selection() {
        let logs = vec![
            LogEntry {
                timestamp: "01:02:03".to_string(),
                level: LogLevel::Info,
                text: "첫 번째 줄".to_string(),
            },
            LogEntry {
                timestamp: "01:02:04".to_string(),
                level: LogLevel::Success,
                text: "두 번째 줄".to_string(),
            },
        ];
        // Line 0: "[01:02:03] 첫 번째 줄"
        assert_eq!(extract_log_selection(&logs, (0, 0), (0, 10)), "[01:02:03]");
        assert_eq!(
            extract_log_selection(&logs, (1, 12), (0, 11)),
            "첫 번째 줄\n[01:02:04] 두"
        );
    }
}
