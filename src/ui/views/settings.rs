use crate::ai::cli_runner::detect_cli_binary;
use crate::ai::hardware::{
    evaluate_model_fit, lookup_artifact, recommend_local_model, HardwareInfo, PRESET_FAMILIES,
};
use crate::ai::local_llm::{
    find_artifact_local_path, format_bytes_short, format_eta, resolve_models_dir,
};
use crate::models::{
    default_model_profiles, ApiProvider, AppConfig, BilingualMode, CliTool, LocalModelFamily,
    LocalQuant, LocalServerStatus, ModelProfile, ScannedGgufModel, TranslationProvider,
};
use crate::ui::theme::{
    action_button, action_button_icon, action_button_sized, font_jp, font_medium,
    hairline_divider, icon_button, paint_svg_in_rect, progress_track, section_header,
    singleline_input, singleline_input_password, status_dot_label, toggle_switch, underline_tabs,
    ButtonVariant, IconKind, ACCENT, ACCENT_SOFT, BG_HOVER, BG_INPUT, BORDER_STRONG,
    CONTROL_HEIGHT, ERROR, HAIRLINE_SOLID, RADIUS_CONTROL, SUCCESS, TEXT_DISABLED, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, OpenUrl, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Backend,
}

#[derive(Debug, Clone)]
pub struct LocalDownloadState {
    pub target_label: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: f64,
    pub eta_secs: Option<u64>,
}

pub struct SettingsViewState<'a> {
    pub active_tab: &'a mut SettingsTab,
    pub config: &'a mut AppConfig,
    pub selected_model_idx: &'a mut usize,
    pub dragging_model_idx: &'a mut Option<usize>,
    pub new_custom_model_input: &'a mut String,
    pub remote_model_defaults: &'a [ModelProfile],
    pub new_api_key_input: &'a mut String,
    pub show_api_keys: &'a mut bool,
    pub is_testing_api: bool,
    pub is_syncing_models: bool,
    pub models_sync_status: &'a Option<Result<String, String>>,
    pub new_openai_key_input: &'a mut String,
    pub show_openai_keys: &'a mut bool,
    pub is_testing_openai: bool,
    pub hardware_info: &'a HardwareInfo,
    pub scanned_gguf_files: &'a [ScannedGgufModel],
    pub local_server_status: &'a LocalServerStatus,
    pub local_download: &'a Option<LocalDownloadState>,
    pub local_last_message: &'a Option<Result<String, String>>,
    pub is_checking_external: bool,
    pub external_server_status: &'a Option<Result<String, String>>,
    pub is_checking_cli: bool,
    pub cli_check_status: &'a Option<(CliTool, Result<String, String>)>,
    pub busy_translating: bool,
}

pub enum SettingsAction {
    SettingsChanged,
    VerifyApiKeys,
    SyncRemoteModels,
    VerifyOpenAiKeys,
    RefreshHardware,
    ApplyHardwareRecommendation,
    DownloadLocalModel,
    CancelLocalDownload,
    LoadLocalModel,
    CancelLocalLoad,
    UnloadLocalModel,
    DeleteLocalModel,
    PickModelsDir,
    RescanModelsDir,
    CheckExternalServer,
    CheckCli(CliTool),
    PickCliBinary(CliTool),
}

const OPENAI_MODEL_PRESETS: [&str; 5] = [
    "gpt-5.4",
    "gpt-5.4-mini",
    "gpt-5.4-nano",
    "gpt-4.1",
    "gpt-4.1-mini",
];

pub fn render_settings_view(ui: &mut Ui, mut state: SettingsViewState<'_>) -> Vec<SettingsAction> {
    let mut actions = Vec::new();
    let locked = state.busy_translating;
    let mut changed = false;

    ui.label(
        RichText::new("설정")
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(12.0);

    let tab_idx = match *state.active_tab {
        SettingsTab::General => 0,
        SettingsTab::Backend => 1,
    };
    if let Some(new_idx) = underline_tabs(ui, "set_main_tabs", true, tab_idx, &["일반 설정", "번역 방식"]) {
        *state.active_tab = if new_idx == 1 {
            SettingsTab::Backend
        } else {
            SettingsTab::General
        };
    }
    ui.add_space(20.0);

    match *state.active_tab {
        SettingsTab::General => render_general_tab(ui, state.config, locked, &mut changed),
        SettingsTab::Backend => {
            render_backend_tab(ui, &mut actions, &mut state, locked, &mut changed);
        }
    }

    if changed {
        state.config.sync_legacy_fields();
        actions.push(SettingsAction::SettingsChanged);
    }
    actions
}

fn render_general_tab(ui: &mut Ui, cfg: &mut AppConfig, locked: bool, changed: &mut bool) {
    section_header(ui, "EPUB 병기 출력");
    let mode_idx = match cfg.bilingual.mode {
        BilingualMode::Off => 0,
        BilingualMode::TransAboveOrig => 1,
        BilingualMode::OrigAboveTrans => 2,
    };
    if let Some(new_idx) = underline_tabs(
        ui,
        "set_bi_seg",
        !locked,
        mode_idx,
        &["끄기", "번역문 위 · 원문 아래", "원문 위 · 번역문 아래"],
    ) {
        cfg.bilingual.mode = match new_idx {
            1 => BilingualMode::TransAboveOrig,
            2 => BilingualMode::OrigAboveTrans,
            _ => BilingualMode::Off,
        };
        *changed = true;
    }

    ui.add_space(16.0);
    let bi_total_w = ui.available_width();
    let bi_gap = 24.0_f32;
    let bi_left_w = ((bi_total_w - bi_gap) * 0.52).floor().max(220.0);
    let bi_right_w = (bi_total_w - bi_gap - bi_left_w).max(200.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            Vec2::new(bi_left_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(bi_left_w);
                ui.horizontal(|ui| {
                    ui.set_height(28.0);
                    ui.label(RichText::new("원문 크기").size(12.5).color(TEXT_SECONDARY));
                    ui.add_space(8.0);
                    if ui
                        .add_enabled(
                            !locked,
                            egui::Slider::new(&mut cfg.bilingual.orig_font_size_em, 0.70..=1.00)
                                .fixed_decimals(2)
                                .suffix("em"),
                        )
                        .changed()
                    {
                        *changed = true;
                    }
                });
                ui.add_space(10.0);
                if toggle_switch(
                    ui,
                    "set_ruby_toggle",
                    !locked,
                    &mut cfg.bilingual.preserve_ruby_in_orig,
                    "병기 원문에 후리가나(<ruby>) 보존",
                ) {
                    *changed = true;
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.set_height(CONTROL_HEIGHT);
                    ui.label(RichText::new("원문 색상").size(12.5).color(TEXT_SECONDARY));
                    for (name, hex, c) in [
                        ("진한 회색", "#555555", Color32::from_rgb(0x55, 0x55, 0x55)),
                        ("표준 회색", "#666666", Color32::from_rgb(0x66, 0x66, 0x66)),
                        ("연한 회색", "#777777", Color32::from_rgb(0x77, 0x77, 0x77)),
                        ("슬레이트", "#4A5568", Color32::from_rgb(0x4A, 0x55, 0x68)),
                    ] {
                        let active = cfg.bilingual.orig_color_hex.eq_ignore_ascii_case(hex);
                        let (swatch_r, resp) = ui.allocate_exact_size(
                            Vec2::splat(20.0),
                            if locked { Sense::hover() } else { Sense::click() },
                        );
                        ui.painter().circle_filled(swatch_r.center(), 7.0, c);
                        if active {
                            ui.painter().circle_stroke(
                                swatch_r.center(),
                                9.5,
                                Stroke::new(1.5_f32, ACCENT),
                            );
                        }
                        if resp.on_hover_text(name).clicked() && !locked {
                            cfg.bilingual.orig_color_hex = hex.to_string();
                            *changed = true;
                        }
                    }
                    if singleline_input(
                        ui,
                        !locked,
                        &mut cfg.bilingual.orig_color_hex,
                        "#666666",
                        80.0,
                    )
                    .changed()
                    {
                        *changed = true;
                    }
                });
            },
        );
        ui.add_space(bi_gap);
        ui.allocate_ui_with_layout(
            Vec2::new(bi_right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(bi_right_w);
                ui.label(
                    RichText::new("Kobo · Kindle 미리보기")
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                Frame::new()
                    .fill(Color32::from_rgb(0xF2, 0xF2, 0xF2))
                    .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                    .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let orig_color = parse_preview_hex(&cfg.bilingual.orig_color_hex);
                        let orig_size = 13.5 * cfg.bilingual.orig_font_size_em;
                        let trans_line = RichText::new("「여기부터는 폐허 탐방의 본편입니다.」")
                            .size(13.5)
                            .color(Color32::from_rgb(0x11, 0x11, 0x11));
                        let orig_text = if cfg.bilingual.preserve_ruby_in_orig {
                            "「ここから先は廃墟(はいきょ)めぐりの本編(ほんぺん)です。」"
                        } else {
                            "「ここから先は廃墟めぐりの本編です。」"
                        };
                        let orig_line = RichText::new(orig_text)
                            .font(font_jp(orig_size))
                            .color(orig_color);

                        match cfg.bilingual.mode {
                            BilingualMode::Off => {
                                ui.label(trans_line);
                            }
                            BilingualMode::TransAboveOrig => {
                                ui.label(trans_line);
                                ui.add_space(3.0);
                                ui.label(orig_line);
                            }
                            BilingualMode::OrigAboveTrans => {
                                ui.label(orig_line);
                                ui.add_space(3.0);
                                ui.label(trans_line);
                            }
                        }
                    });
            },
        );
    });

    ui.add_space(20.0);
    hairline_divider(ui);
    ui.add_space(20.0);

    section_header(ui, "번역 동작");
    if toggle_switch(
        ui,
        "set_manual_toggle",
        !locked,
        &mut cfg.enable_manual_input,
        "재시도 실패 시 로그창에서 수동 번역 입력",
    ) {
        *changed = true;
    }
}

fn render_backend_tab(
    ui: &mut Ui,
    actions: &mut Vec<SettingsAction>,
    state: &mut SettingsViewState<'_>,
    locked: bool,
    changed: &mut bool,
) {
    let prov_idx = match state.config.translation_provider {
        TranslationProvider::Api => 0,
        TranslationProvider::Local => 1,
        TranslationProvider::Cli => 2,
    };
    if let Some(new_idx) = underline_tabs(ui, "set_provider_tabs", !locked, prov_idx, &["API", "로컬", "CLI"]) {
        state.config.translation_provider = match new_idx {
            1 => TranslationProvider::Local,
            2 => TranslationProvider::Cli,
            _ => TranslationProvider::Api,
        };
        *changed = true;
    }
    ui.add_space(16.0);

    match state.config.translation_provider {
        TranslationProvider::Api => {
            let api_idx = match state.config.api_provider {
                ApiProvider::Gemini => 0,
                ApiProvider::ChatGpt => 1,
            };
            if let Some(new_api) =
                underline_tabs(ui, "set_api_tabs", !locked, api_idx, &["Gemini API", "ChatGPT"])
            {
                state.config.api_provider = if new_api == 1 {
                    ApiProvider::ChatGpt
                } else {
                    ApiProvider::Gemini
                };
                *changed = true;
            }
            ui.add_space(16.0);

            match state.config.api_provider {
                ApiProvider::Gemini => render_gemini_section(
                    ui,
                    actions,
                    state.config,
                    state.selected_model_idx,
                    state.dragging_model_idx,
                    state.new_custom_model_input,
                    state.remote_model_defaults,
                    state.new_api_key_input,
                    state.show_api_keys,
                    state.is_testing_api,
                    state.is_syncing_models,
                    state.models_sync_status,
                    locked,
                    changed,
                ),
                ApiProvider::ChatGpt => render_openai_section(
                    ui,
                    actions,
                    state.config,
                    state.new_openai_key_input,
                    state.show_openai_keys,
                    state.is_testing_openai,
                    locked,
                    changed,
                ),
            }
        }
        TranslationProvider::Local => render_local_section(
            ui,
            actions,
            state.config,
            state.hardware_info,
            state.scanned_gguf_files,
            state.local_server_status,
            state.local_download,
            state.local_last_message,
            state.is_checking_external,
            state.external_server_status,
            locked,
            changed,
        ),
        TranslationProvider::Cli => render_cli_section(
            ui,
            actions,
            state.config,
            state.is_checking_cli,
            state.cli_check_status,
            locked,
            changed,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_gemini_section(
    ui: &mut Ui,
    actions: &mut Vec<SettingsAction>,
    cfg: &mut AppConfig,
    selected_model_idx: &mut usize,
    dragging_model_idx: &mut Option<usize>,
    new_custom_model_input: &mut String,
    remote_model_defaults: &[ModelProfile],
    new_api_key_input: &mut String,
    show_api_keys: &mut bool,
    is_testing_api: bool,
    is_syncing_models: bool,
    models_sync_status: &Option<Result<String, String>>,
    locked: bool,
    changed: &mut bool,
) {
    let keys_editable = !locked && !is_testing_api;
    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new("Gemini API 키")
                .font(font_medium(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if action_button_icon(
                ui,
                "set_open_aistudio",
                true,
                ButtonVariant::Ghost,
                IconKind::ExternalLink,
                "AI Studio",
            )
            .clicked()
            {
                ui.ctx()
                    .open_url(OpenUrl::new_tab("https://aistudio.google.com/api-keys"));
            }
            let (eye_icon, eye_tip) = if *show_api_keys {
                (IconKind::EyeOff, "API 키 가리기")
            } else {
                (IconKind::Eye, "API 키 보기")
            };
            if icon_button(
                ui,
                "set_toggle_key_mask",
                true,
                eye_icon,
                Vec2::splat(CONTROL_HEIGHT),
                eye_tip,
            )
            .clicked()
            {
                *show_api_keys = !*show_api_keys;
            }
        });
    });
    ui.add_space(6.0);

    let mut verify_clicked = false;
    render_api_key_list(
        ui,
        "gem_keys",
        &mut cfg.api_keys,
        &mut cfg.verified_keys,
        new_api_key_input,
        *show_api_keys,
        keys_editable,
        is_testing_api,
        "Gemini API 키 입력",
        changed,
        &mut verify_clicked,
    );
    if verify_clicked {
        actions.push(SettingsAction::VerifyApiKeys);
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new("키별 대기 시간")
                .size(12.5)
                .color(TEXT_SECONDARY),
        );
        ui.add_space(8.0);
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.api_cooldown_secs)
                    .range(0.0..=60.0)
                    .speed(0.5)
                    .fixed_decimals(1)
                    .suffix("s"),
            )
            .changed()
        {
            *changed = true;
        }
    });

    ui.add_space(16.0);
    hairline_divider(ui);
    ui.add_space(16.0);

    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new("모델 우선순위")
                .font(font_medium(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sync_label = if is_syncing_models {
                "동기화 중"
            } else {
                "GitHub 동기화"
            };
            if action_button_icon(
                ui,
                "set_sync_models",
                !locked && !is_syncing_models,
                ButtonVariant::Secondary,
                IconKind::Refresh,
                sync_label,
            )
            .clicked()
            {
                actions.push(SettingsAction::SyncRemoteModels);
            }
            ui.add_space(8.0);
            let active_cnt = cfg.active_model_profiles().len();
            if is_syncing_models {
                status_dot_label(ui, "가져오는 중", ACCENT, TEXT_SECONDARY);
            } else if cfg.models_custom_override {
                status_dot_label(ui, &format!("{active_cnt}개 활성 · 사용자"), WARNING, TEXT_SECONDARY);
            } else if let Some(Ok(msg)) = models_sync_status {
                status_dot_label(ui, msg, SUCCESS, TEXT_SECONDARY);
            } else {
                status_dot_label(ui, &format!("{active_cnt}개 활성"), SUCCESS, TEXT_SECONDARY);
            }
        });
    });
    ui.add_space(8.0);

    let total_w = ui.available_width();
    let gap = 24.0_f32;
    let left_w = ((total_w - gap) * 0.50).floor().max(240.0);
    let right_w = (total_w - gap - left_w).max(240.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(left_w);
                render_model_blocks_column(
                    ui,
                    cfg,
                    selected_model_idx,
                    dragging_model_idx,
                    new_custom_model_input,
                    locked,
                    changed,
                );
            },
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_w);
                render_model_detail_column(
                    ui,
                    cfg,
                    *selected_model_idx,
                    remote_model_defaults,
                    locked,
                    changed,
                );
            },
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn render_openai_section(
    ui: &mut Ui,
    actions: &mut Vec<SettingsAction>,
    cfg: &mut AppConfig,
    new_key_input: &mut String,
    show_keys: &mut bool,
    is_testing: bool,
    locked: bool,
    changed: &mut bool,
) {
    let keys_editable = !locked && !is_testing;
    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new("OpenAI API 키")
                .font(font_medium(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if action_button_icon(
                ui,
                "set_open_openai",
                true,
                ButtonVariant::Ghost,
                IconKind::ExternalLink,
                "Platform",
            )
            .clicked()
            {
                ui.ctx()
                    .open_url(OpenUrl::new_tab("https://platform.openai.com/api-keys"));
            }
            let (eye_icon, eye_tip) = if *show_keys {
                (IconKind::EyeOff, "API 키 가리기")
            } else {
                (IconKind::Eye, "API 키 보기")
            };
            if icon_button(
                ui,
                "set_oai_mask",
                true,
                eye_icon,
                Vec2::splat(CONTROL_HEIGHT),
                eye_tip,
            )
            .clicked()
            {
                *show_keys = !*show_keys;
            }
        });
    });
    ui.add_space(6.0);

    let mut verify_clicked = false;
    render_api_key_list(
        ui,
        "oai_keys",
        &mut cfg.openai.api_keys,
        &mut cfg.openai.verified_keys,
        new_key_input,
        *show_keys,
        keys_editable,
        is_testing,
        "OpenAI API 키 입력",
        changed,
        &mut verify_clicked,
    );
    if verify_clicked {
        actions.push(SettingsAction::VerifyOpenAiKeys);
    }

    ui.add_space(16.0);
    hairline_divider(ui);
    ui.add_space(16.0);

    section_header(ui, "연결 및 모델");
    inline_row(ui, "Base URL", |ui| {
        let w = ui.available_width().min(360.0);
        if singleline_input(
            ui,
            !locked,
            &mut cfg.openai.base_url,
            "https://api.openai.com/v1",
            w,
        )
        .changed()
        {
            *changed = true;
        }
    });
    ui.add_space(8.0);
    inline_row(ui, "모델", |ui| {
        let w = ui.available_width().min(280.0);
        if singleline_input(ui, !locked, &mut cfg.openai.model, "gpt-5.4-mini", w).changed() {
            *changed = true;
        }
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        ui.add_space(120.0);
        for preset in OPENAI_MODEL_PRESETS {
            let active = cfg.openai.model.trim() == preset;
            let resp = ui.add(
                egui::Label::new(
                    RichText::new(preset)
                        .monospace()
                        .size(11.5)
                        .color(if active { TEXT_PRIMARY } else { TEXT_MUTED }),
                )
                .sense(if locked { Sense::hover() } else { Sense::click() }),
            );
            if !locked && resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if !locked && resp.clicked() {
                cfg.openai.model = preset.to_string();
                *changed = true;
            }
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(resp.rect.left(), resp.rect.bottom()),
                        Pos2::new(resp.rect.right(), resp.rect.bottom()),
                    ],
                    Stroke::new(1.5_f32, ACCENT),
                );
            }
            ui.add_space(8.0);
        }
    });

    ui.add_space(12.0);
    inline_row(ui, "기본 온도", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.openai.base_temp)
                    .range(0.0..=2.0)
                    .speed(0.05)
                    .fixed_decimals(2),
            )
            .changed()
        {
            *changed = true;
        }
    });
    ui.add_space(6.0);
    inline_row(ui, "최대 청크", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.openai.max_chunk_tokens)
                    .range(512..=65535)
                    .speed(512)
                    .suffix("t"),
            )
            .changed()
        {
            *changed = true;
        }
    });
    ui.add_space(6.0);
    inline_row(ui, "키별 대기 시간", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.openai.cooldown_secs)
                    .range(0.0..=60.0)
                    .speed(0.5)
                    .fixed_decimals(1)
                    .suffix("s"),
            )
            .changed()
        {
            *changed = true;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_local_section(
    ui: &mut Ui,
    actions: &mut Vec<SettingsAction>,
    cfg: &mut AppConfig,
    hw: &HardwareInfo,
    scanned: &[ScannedGgufModel],
    server_status: &LocalServerStatus,
    download: &Option<LocalDownloadState>,
    last_message: &Option<Result<String, String>>,
    is_checking_external: bool,
    external_status: &Option<Result<String, String>>,
    locked: bool,
    changed: &mut bool,
) {
    // 1. Hardware 1-line readout
    let rec = recommend_local_model(hw);
    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        ui.label(
            RichText::new(hw.summary_line())
                .monospace()
                .size(12.0)
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if action_button(
                ui,
                "loc_apply_rec",
                !locked,
                ButtonVariant::Secondary,
                "추천 적용",
            )
            .clicked()
            {
                actions.push(SettingsAction::ApplyHardwareRecommendation);
            }
            if icon_button(
                ui,
                "loc_hw_refresh",
                !locked,
                IconKind::Refresh,
                Vec2::splat(CONTROL_HEIGHT),
                "하드웨어 다시 감지",
            )
            .clicked()
            {
                actions.push(SettingsAction::RefreshHardware);
            }
        });
    });

    ui.add_space(6.0);
    if toggle_switch(
        ui,
        "loc_ext_toggle",
        !locked,
        &mut cfg.local.use_external_server,
        "외부 로컬 서버 사용 (Ollama · LM Studio)",
    ) {
        *changed = true;
    }

    ui.add_space(12.0);
    hairline_divider(ui);
    ui.add_space(14.0);

    if cfg.local.use_external_server {
        section_header(ui, "외부 로컬 서버");
        inline_row(ui, "서버 URL", |ui| {
            let w = ui.available_width().min(360.0);
            if singleline_input(
                ui,
                !locked,
                &mut cfg.local.external_server_url,
                "http://127.0.0.1:11434/v1",
                w,
            )
            .changed()
            {
                *changed = true;
            }
        });
        ui.add_space(8.0);
        inline_row(ui, "모델명", |ui| {
            let w = ui.available_width().min(300.0);
            if singleline_input(
                ui,
                !locked,
                &mut cfg.local.external_model_name,
                "예: gemma4:12b",
                w,
            )
            .changed()
            {
                *changed = true;
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let lbl = if is_checking_external {
                "확인 중"
            } else {
                "연결 확인"
            };
            if action_button(
                ui,
                "loc_ext_check",
                !locked && !is_checking_external,
                ButtonVariant::Primary,
                lbl,
            )
            .clicked()
            {
                actions.push(SettingsAction::CheckExternalServer);
            }
            if let Some(res) = external_status {
                ui.add_space(8.0);
                match res {
                    Ok(msg) => status_dot_label(ui, msg, SUCCESS, TEXT_SECONDARY),
                    Err(err) => status_dot_label(ui, err, ERROR, ERROR),
                }
            }
        });
    } else {
        // 2. Preset Gemma 4 + Translate Gemma 4 Sub E4B list
        section_header(ui, "모델");
        for (i, fam) in PRESET_FAMILIES.iter().enumerate() {
            let selected = cfg.local.model_family == *fam;
            let eff_q = if *fam == LocalModelFamily::TranslateGemma4SubE4B {
                LocalQuant::UdQ4KXl
            } else {
                cfg.local.quant
            };
            let Some(art) = lookup_artifact(*fam, eff_q) else {
                continue;
            };
            let local_path = find_artifact_local_path(&cfg.local, art, scanned);
            let installed = local_path.is_some();
            let fit = evaluate_model_fit(hw, *fam, eff_q);
            let is_loaded = matches!(
                (server_status, &local_path),
                (LocalServerStatus::Loaded { model_path, .. }, Some(lp)) if model_path == lp
            );
            let state_txt = if is_loaded {
                "로드됨"
            } else if installed {
                "설치됨"
            } else {
                ""
            };
            let right_meta = if state_txt.is_empty() {
                format!("{:.2} GB · {}", art.approx_size_gb, fit.label())
            } else {
                format!("{:.2} GB · {} · {state_txt}", art.approx_size_gb, fit.label())
            };
            let is_rec = rec.family == *fam && rec.quant == eff_q;
            if flat_selectable_row(
                ui,
                &format!("loc_fam_{i}"),
                art.display_name,
                &right_meta,
                selected,
                is_loaded || is_rec,
                !locked,
            ) {
                cfg.local.model_family = *fam;
                if *fam == LocalModelFamily::TranslateGemma4SubE4B {
                    cfg.local.quant = LocalQuant::UdQ4KXl;
                }
                *changed = true;
            }
            if i + 1 < PRESET_FAMILIES.len() {
                hairline_divider(ui);
            }
        }

        // Extra GGUF files found in user models dir
        let extra_ggufs: Vec<&ScannedGgufModel> = scanned
            .iter()
            .filter(|m| {
                let lower = m.file_name.to_ascii_lowercase();
                !PRESET_FAMILIES.iter().any(|fam| {
                    [LocalQuant::UdQ4KXl, LocalQuant::UdQ5KXl].iter().any(|q| {
                        lookup_artifact(*fam, *q)
                            .is_some_and(|a| a.file_name.to_ascii_lowercase() == lower)
                    })
                })
            })
            .collect();
        if !extra_ggufs.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("폴더에서 감지된 GGUF")
                    .size(11.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            for (idx, file) in extra_ggufs.iter().enumerate() {
                let selected = cfg.local.model_family == LocalModelFamily::CustomGguf
                    && std::path::Path::new(&cfg.local.custom_gguf_path) == file.path;
                let is_loaded = matches!(
                    server_status,
                    LocalServerStatus::Loaded { model_path, .. } if model_path == &file.path
                );
                let meta = if is_loaded {
                    format!("{} · 로드됨", format_bytes_short(file.size_bytes))
                } else {
                    format_bytes_short(file.size_bytes)
                };
                if flat_selectable_row(
                    ui,
                    &format!("loc_custom_{idx}"),
                    &file.file_name,
                    &meta,
                    selected,
                    is_loaded,
                    !locked,
                ) {
                    cfg.local.model_family = LocalModelFamily::CustomGguf;
                    cfg.local.custom_gguf_path = file.path.to_string_lossy().into_owned();
                    *changed = true;
                }
                if idx + 1 < extra_ggufs.len() {
                    hairline_divider(ui);
                }
            }
        }

        // 3. Quantization selector (UD-Q4_K_XL / UD-Q5_K_XL)
        if cfg.local.model_family.supports_q5() {
            ui.add_space(14.0);
            let q_idx = match cfg.local.quant {
                LocalQuant::UdQ4KXl => 0,
                LocalQuant::UdQ5KXl => 1,
            };
            if let Some(new_q) = underline_tabs(
                ui,
                "loc_quant_tabs",
                !locked,
                q_idx,
                &["UD-Q4_K_XL", "UD-Q5_K_XL"],
            ) {
                cfg.local.quant = if new_q == 1 {
                    LocalQuant::UdQ5KXl
                } else {
                    LocalQuant::UdQ4KXl
                };
                *changed = true;
            }
        }

        ui.add_space(14.0);

        // 4. Download / Load / Unload control bar
        if let Some(dl) = download {
            let ratio = dl
                .total_bytes
                .filter(|&t| t > 0)
                .map(|t| (dl.downloaded_bytes as f32 / t as f32).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let total_txt = dl
                .total_bytes
                .map(format_bytes_short)
                .unwrap_or_else(|| "확인 중".to_string());
            let speed_mb = dl.speed_bps / (1024.0 * 1024.0);
            let right = format!(
                "{} / {} · {:.1} MB/s · {}",
                format_bytes_short(dl.downloaded_bytes),
                total_txt,
                speed_mb,
                format_eta(dl.eta_secs)
            );
            progress_track(ui, "loc_dl_prog", ratio, &dl.target_label, &right);
            ui.add_space(8.0);
            if action_button(ui, "loc_dl_cancel", true, ButtonVariant::Danger, "중단").clicked() {
                actions.push(SettingsAction::CancelLocalDownload);
            }
        } else {
            let active_local_path = if cfg.local.model_family == LocalModelFamily::CustomGguf {
                let p = std::path::PathBuf::from(cfg.local.custom_gguf_path.trim());
                p.is_file().then_some(p)
            } else {
                lookup_artifact(cfg.local.model_family, cfg.local.quant)
                    .and_then(|a| find_artifact_local_path(&cfg.local, a, scanned))
            };
            let is_installed = active_local_path.is_some();
            let is_starting = matches!(server_status, LocalServerStatus::Starting { .. });
            let is_loaded_same = matches!(
                (server_status, &active_local_path),
                (LocalServerStatus::Loaded { model_path, .. }, Some(lp)) if model_path == lp
            );

            ui.horizontal(|ui| {
                ui.set_height(CONTROL_HEIGHT);
                if is_starting {
                    if action_button(
                        ui,
                        "loc_load_cancel",
                        true,
                        ButtonVariant::Danger,
                        "로드 중단",
                    )
                    .clicked()
                    {
                        actions.push(SettingsAction::CancelLocalLoad);
                    }
                    ui.add_space(8.0);
                    status_dot_label(ui, "서버 시작 중", ACCENT, TEXT_SECONDARY);
                } else if !is_installed && cfg.local.model_family != LocalModelFamily::CustomGguf {
                    if action_button(
                        ui,
                        "loc_dl_start",
                        !locked,
                        ButtonVariant::Primary,
                        "다운로드",
                    )
                    .clicked()
                    {
                        actions.push(SettingsAction::DownloadLocalModel);
                    }
                } else if is_loaded_same {
                    if action_button(
                        ui,
                        "loc_unload",
                        !locked,
                        ButtonVariant::Secondary,
                        "언로드",
                    )
                    .clicked()
                    {
                        actions.push(SettingsAction::UnloadLocalModel);
                    }
                    if let LocalServerStatus::Loaded { port, gpu_mode, .. } = server_status {
                        ui.add_space(8.0);
                        status_dot_label(
                            ui,
                            &format!("로드됨 · {gpu_mode} · :{port}"),
                            SUCCESS,
                            TEXT_PRIMARY,
                        );
                    }
                } else {
                    if action_button(
                        ui,
                        "loc_load",
                        !locked && is_installed,
                        ButtonVariant::Primary,
                        "모델 로드",
                    )
                    .clicked()
                    {
                        actions.push(SettingsAction::LoadLocalModel);
                    }
                    if matches!(server_status, LocalServerStatus::Loaded { .. })
                        && action_button(
                            ui,
                            "loc_unload_other",
                            !locked,
                            ButtonVariant::Secondary,
                            "언로드",
                        )
                        .clicked()
                    {
                        actions.push(SettingsAction::UnloadLocalModel);
                    }
                    if is_installed
                        && cfg.local.model_family != LocalModelFamily::CustomGguf
                        && action_button(
                            ui,
                            "loc_delete",
                            !locked,
                            ButtonVariant::Ghost,
                            "삭제",
                        )
                        .clicked()
                    {
                        actions.push(SettingsAction::DeleteLocalModel);
                    }
                }
            });
        }

        if let Some(msg_res) = last_message {
            ui.add_space(6.0);
            match msg_res {
                Ok(m) => ui.label(RichText::new(m).size(11.5).color(TEXT_SECONDARY)),
                Err(e) => ui.label(RichText::new(e).size(11.5).color(ERROR)),
            };
        }
        if let LocalServerStatus::Error(err) = server_status {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(11.5).color(ERROR));
        }

        ui.add_space(14.0);
        hairline_divider(ui);
        ui.add_space(14.0);

        // 5. Models folder row
        let dir_display = resolve_models_dir(&cfg.local).to_string_lossy().into_owned();
        ui.horizontal(|ui| {
            ui.set_height(CONTROL_HEIGHT);
            ui.label(RichText::new("모델 폴더").size(12.5).color(TEXT_SECONDARY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(ui, "loc_rescan", !locked, ButtonVariant::Ghost, "재스캔")
                    .clicked()
                {
                    actions.push(SettingsAction::RescanModelsDir);
                }
                if action_button(
                    ui,
                    "loc_pick_dir",
                    !locked,
                    ButtonVariant::Secondary,
                    "폴더 변경",
                )
                .clicked()
                {
                    actions.push(SettingsAction::PickModelsDir);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(dir_display)
                                .monospace()
                                .size(11.5)
                                .color(TEXT_MUTED),
                        )
                        .truncate(),
                    );
                });
            });
        });
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("컨텍스트").size(12.5).color(TEXT_SECONDARY));
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.local.context_size)
                    .range(2048..=131072)
                    .speed(1024),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(18.0);
        ui.label(RichText::new("최대 청크").size(12.5).color(TEXT_SECONDARY));
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.local.max_chunk_tokens)
                    .range(512..=65535)
                    .speed(256)
                    .suffix("t"),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(18.0);
        ui.label(RichText::new("온도").size(12.5).color(TEXT_SECONDARY));
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.local.temperature)
                    .range(0.0..=2.0)
                    .speed(0.05)
                    .fixed_decimals(2),
            )
            .changed()
        {
            *changed = true;
        }
    });
}

fn render_cli_section(
    ui: &mut Ui,
    actions: &mut Vec<SettingsAction>,
    cfg: &mut AppConfig,
    is_checking: bool,
    check_status: &Option<(CliTool, Result<String, String>)>,
    locked: bool,
    changed: &mut bool,
) {
    let cli_idx = match cfg.cli.tool {
        CliTool::ClaudeCode => 0,
        CliTool::Codex => 1,
        CliTool::Agy => 2,
    };
    if let Some(new_idx) =
        underline_tabs(ui, "set_cli_tabs", !locked, cli_idx, &["Claude Code", "Codex", "AGY"])
    {
        cfg.cli.tool = match new_idx {
            1 => CliTool::Codex,
            2 => CliTool::Agy,
            _ => CliTool::ClaudeCode,
        };
        *changed = true;
    }
    ui.add_space(16.0);

    let tool = cfg.cli.tool;
    let detected = detect_cli_binary(tool, cfg.cli.path_for(tool));

    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        match &detected {
            Some(path) => {
                status_dot_label(ui, &path.to_string_lossy(), SUCCESS, TEXT_SECONDARY);
            }
            None => {
                status_dot_label(ui, "미설치", ERROR, TEXT_MUTED);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let lbl = if is_checking { "확인 중" } else { "연결 확인" };
            if action_button(
                ui,
                "cli_check_btn",
                !locked && !is_checking,
                ButtonVariant::Primary,
                lbl,
            )
            .clicked()
            {
                actions.push(SettingsAction::CheckCli(tool));
            }
        });
    });

    if let Some((t, res)) = check_status {
        if *t == tool {
            ui.add_space(6.0);
            match res {
                Ok(msg) => ui.label(RichText::new(msg).size(11.5).color(SUCCESS)),
                Err(err) => ui.label(RichText::new(err).size(11.5).color(ERROR)),
            };
        }
    }

    ui.add_space(14.0);
    hairline_divider(ui);
    ui.add_space(14.0);

    inline_row(ui, "모델 (선택)", |ui| {
        let w = ui.available_width().min(300.0);
        if singleline_input(
            ui,
            !locked,
            cfg.cli.model_for_mut(tool),
            "비우면 기본 모델 사용",
            w,
        )
        .changed()
        {
            *changed = true;
        }
    });
    ui.add_space(8.0);
    inline_row(ui, "최대 청크", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut cfg.cli.max_chunk_tokens)
                    .range(512..=65535)
                    .speed(512)
                    .suffix("t"),
            )
            .changed()
        {
            *changed = true;
        }
    });
    ui.add_space(8.0);
    inline_row(ui, "실행 파일 (선택)", |ui| {
        let btn_w = 82.0_f32;
        let inp_w = (ui.available_width() - btn_w - 8.0).clamp(120.0, 320.0);
        if singleline_input(
            ui,
            !locked,
            cfg.cli.path_for_mut(tool),
            "자동 감지",
            inp_w,
        )
        .changed()
        {
            *changed = true;
        }
        if action_button(
            ui,
            "cli_pick_bin",
            !locked,
            ButtonVariant::Secondary,
            "파일 찾기",
        )
        .clicked()
        {
            actions.push(SettingsAction::PickCliBinary(tool));
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_api_key_list(
    ui: &mut Ui,
    id_salt: &str,
    keys: &mut Vec<String>,
    verified: &mut std::collections::HashMap<String, bool>,
    new_input: &mut String,
    show_keys: bool,
    editable: bool,
    is_testing: bool,
    placeholder: &str,
    changed: &mut bool,
    verify_clicked: &mut bool,
) {
    if keys.is_empty() {
        ui.label(
            RichText::new("등록된 키 없음")
                .size(12.0)
                .color(TEXT_MUTED),
        );
    } else {
        let mut remove_idx: Option<usize> = None;
        ScrollArea::vertical()
            .id_salt((id_salt, "scroll"))
            .max_height(120.0)
            .show(ui, |ui| {
                for idx in 0..keys.len() {
                    if idx > 0 {
                        hairline_divider(ui);
                    }
                    let key = &keys[idx];
                    let verified_opt = verified.get(key).copied();
                    let display_key = if show_keys {
                        key.clone()
                    } else {
                        mask_api_key(key)
                    };
                    ui.horizontal(|ui| {
                        ui.set_height(30.0);
                        let dot_color = match verified_opt {
                            Some(true) => SUCCESS,
                            Some(false) => ERROR,
                            None => TEXT_MUTED,
                        };
                        let (d_rect, _) =
                            ui.allocate_exact_size(Vec2::new(8.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(d_rect.center(), 2.5, dot_color);
                        ui.label(
                            RichText::new(format!("{}", idx + 1))
                                .monospace()
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(display_key)
                                    .monospace()
                                    .size(12.0)
                                    .color(TEXT_PRIMARY),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let del_resp = ui.add(
                                egui::Label::new(
                                    RichText::new("삭제")
                                        .size(11.5)
                                        .color(if editable { TEXT_SECONDARY } else { TEXT_DISABLED }),
                                )
                                .sense(if editable { Sense::click() } else { Sense::hover() }),
                            );
                            if editable && del_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if editable && del_resp.clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    });
                }
            });
        if let Some(idx) = remove_idx {
            let removed = keys.remove(idx);
            verified.remove(&removed);
            *changed = true;
        }
    }

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let verify_w = 72.0_f32;
        let add_w = 58.0_f32;
        let input_w = (ui.available_width() - add_w - verify_w - 16.0).max(120.0);
        let resp = singleline_input_password(
            ui,
            editable,
            new_input,
            placeholder,
            input_w,
            !show_keys,
        );
        let submit_enter =
            resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && editable;
        let clicked_add = action_button(
            ui,
            &format!("{id_salt}_add"),
            editable && !new_input.trim().is_empty(),
            ButtonVariant::Secondary,
            "추가",
        )
        .clicked();
        if (submit_enter || clicked_add) && append_api_keys_vec(keys, new_input) {
            new_input.clear();
            *changed = true;
        }
        let btn_txt = if is_testing { "확인 중" } else { "키 확인" };
        if action_button(
            ui,
            &format!("{id_salt}_verify"),
            editable && !keys.is_empty(),
            ButtonVariant::Primary,
            btn_txt,
        )
        .clicked()
        {
            *verify_clicked = true;
        }
    });
}

fn flat_selectable_row(
    ui: &mut Ui,
    _id_salt: &str,
    left_title: &str,
    right_meta: &str,
    selected: bool,
    emphasize_meta: bool,
    enabled: bool,
) -> bool {
    let w = ui.available_width().max(100.0);
    let h = 38.0_f32;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(w, h),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        if resp.hovered() && enabled {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_rgb(0x10, 0x10, 0x10));
        }
        if selected {
            ui.painter().rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
                CornerRadius::ZERO,
                ACCENT,
            );
        }
        let title_color = if !enabled {
            TEXT_DISABLED
        } else if selected {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let title_font = if selected {
            font_medium(13.0)
        } else {
            egui::FontId::proportional(13.0)
        };
        ui.painter().text(
            Pos2::new(rect.left() + 12.0, rect.center().y),
            Align2::LEFT_CENTER,
            left_title,
            title_font,
            title_color,
        );
        ui.painter().text(
            Pos2::new(rect.right() - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            right_meta,
            egui::FontId::monospace(11.5),
            if emphasize_meta {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            },
        );
    }
    enabled && resp.clicked()
}

fn inline_row(ui: &mut Ui, label: &str, add_ctrl: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        let (lbl_rect, _) = ui.allocate_exact_size(Vec2::new(112.0, CONTROL_HEIGHT), Sense::hover());
        ui.painter().text(
            Pos2::new(lbl_rect.left(), lbl_rect.center().y),
            Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.5),
            TEXT_SECONDARY,
        );
        add_ctrl(ui);
    });
}

fn render_model_blocks_column(
    ui: &mut Ui,
    cfg: &mut AppConfig,
    selected_idx: &mut usize,
    dragging_idx: &mut Option<usize>,
    custom_input: &mut String,
    locked: bool,
    changed: &mut bool,
) {
    let count = cfg.model_profiles.len();
    if count > 0 && *selected_idx >= count {
        *selected_idx = count - 1;
    }

    let mut block_rects: Vec<(usize, Rect)> = Vec::with_capacity(count);
    let mut toggle_flip_idx: Option<usize> = None;
    let mut remove_idx: Option<usize> = None;
    let mut started_drag_idx: Option<usize> = None;
    let mut stopped_drag = false;

    let mut priority_ranks: Vec<Option<usize>> = Vec::with_capacity(count);
    let mut rank_counter = 0usize;
    for p in &cfg.model_profiles {
        if p.enabled {
            rank_counter += 1;
            priority_ranks.push(Some(rank_counter));
        } else {
            priority_ranks.push(None);
        }
    }

    for idx in 0..count {
        let p = &cfg.model_profiles[idx];
        let is_selected = idx == *selected_idx;
        let is_dragging = *dragging_idx == Some(idx);

        let block_w = ui.available_width();
        let block_h = 46.0_f32;
        let (card_rect, _) = ui.allocate_exact_size(Vec2::new(block_w, block_h), Sense::hover());
        block_rects.push((idx, card_rect));

        let del_w = if p.is_custom { 22.0_f32 } else { 0.0_f32 };
        let switch_w = 34.0_f32;
        let right_pad = 4.0_f32;
        let controls_total_w = switch_w + if p.is_custom { del_w + 6.0 } else { 0.0 } + right_pad;

        let body_rect = Rect::from_min_max(
            card_rect.min,
            Pos2::new(card_rect.right() - controls_total_w - 4.0, card_rect.bottom()),
        );
        let body_resp = ui.interact(
            body_rect,
            Id::new(("mod_blk", idx, &p.id)),
            if locked {
                Sense::click()
            } else {
                Sense::click_and_drag()
            },
        );
        if body_resp.clicked() {
            *selected_idx = idx;
        }
        if !locked && body_resp.drag_started() {
            *selected_idx = idx;
            started_drag_idx = Some(idx);
        }
        if body_resp.drag_stopped() {
            stopped_drag = true;
        }
        if !locked {
            if is_dragging || body_resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if body_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
        }

        let switch_center_x = card_rect.right()
            - right_pad
            - if p.is_custom { del_w + 6.0 } else { 0.0 }
            - switch_w * 0.5;
        let switch_rect = Rect::from_center_size(
            Pos2::new(switch_center_x, card_rect.center().y),
            Vec2::new(34.0, 18.0),
        );
        let sw_resp = ui.interact(
            switch_rect,
            Id::new(("mod_blk_sw", idx, &p.id)),
            if locked { Sense::hover() } else { Sense::click() },
        );
        if !locked && sw_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if !locked && sw_resp.clicked() {
            toggle_flip_idx = Some(idx);
        }

        let mut del_hovered = false;
        if p.is_custom {
            let del_rect = Rect::from_center_size(
                Pos2::new(card_rect.right() - right_pad - del_w * 0.5, card_rect.center().y),
                Vec2::splat(20.0),
            );
            let del_resp = ui.interact(
                del_rect,
                Id::new(("mod_blk_del", idx, &p.id)),
                if locked { Sense::hover() } else { Sense::click() },
            );
            del_hovered = del_resp.hovered();
            if !locked && del_hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if !locked && del_resp.clicked() {
                remove_idx = Some(idx);
            }
        }

        // Flat row with left indicator and bottom hairline (no box/rank pill/badges)
        if is_dragging {
            ui.painter()
                .rect_filled(card_rect, CornerRadius::ZERO, ACCENT_SOFT);
        } else if body_resp.hovered() {
            ui.painter()
                .rect_filled(card_rect, CornerRadius::ZERO, BG_HOVER);
        }
        if is_selected {
            ui.painter().rect_filled(
                Rect::from_min_size(card_rect.min, Vec2::new(2.0, card_rect.height())),
                CornerRadius::ZERO,
                ACCENT,
            );
        }
        ui.painter().line_segment(
            [
                Pos2::new(card_rect.left(), card_rect.bottom() - 0.5),
                Pos2::new(card_rect.right(), card_rect.bottom() - 0.5),
            ],
            Stroke::new(1.0_f32, HAIRLINE_SOLID),
        );

        let grip_rect = Rect::from_center_size(
            Pos2::new(card_rect.left() + 12.0, card_rect.center().y),
            Vec2::new(12.0, 12.0),
        );
        paint_svg_in_rect(
            ui,
            grip_rect,
            IconKind::GripVertical,
            12.0,
            if is_dragging || body_resp.hovered() {
                TEXT_SECONDARY
            } else {
                TEXT_MUTED
            },
        );

        let rank_txt = priority_ranks[idx]
            .map(|r| r.to_string())
            .unwrap_or_else(|| "–".to_string());
        ui.painter().text(
            Pos2::new(card_rect.left() + 28.0, card_rect.center().y),
            Align2::CENTER_CENTER,
            &rank_txt,
            egui::FontId::monospace(11.5),
            if p.enabled { TEXT_PRIMARY } else { TEXT_MUTED },
        );

        let text_left = card_rect.left() + 42.0;
        let title_color = if p.enabled { TEXT_PRIMARY } else { TEXT_MUTED };
        ui.painter().text(
            Pos2::new(text_left, card_rect.top() + 14.0),
            Align2::LEFT_CENTER,
            &p.label,
            font_medium(12.5),
            title_color,
        );

        let temp_txt = if (p.base_temp - 1.0).abs() < 0.005 {
            "기본".to_string()
        } else {
            format!("{:.2}", p.base_temp)
        };
        let summary = format!("{} · {}t · 온도 {}", p.id, p.max_chunk_tokens, temp_txt);
        let max_sum_w = (switch_rect.left() - 8.0 - text_left).max(40.0);
        let sum_color = if p.enabled { TEXT_MUTED } else { TEXT_DISABLED };
        let sum_galley =
            ui.painter()
                .layout_no_wrap(summary, egui::FontId::monospace(10.5), sum_color);
        let sum_clip = Rect::from_min_size(
            Pos2::new(text_left, card_rect.top() + 25.0),
            Vec2::new(max_sum_w, 16.0),
        );
        ui.painter()
            .with_clip_rect(sum_clip)
            .galley(sum_clip.min, sum_galley, sum_color);

        let sw_t = ui
            .ctx()
            .animate_bool_with_time(Id::new(("mod_sw_anim", &p.id)), p.enabled, 0.14);
        let track_off = if locked {
            BG_INPUT
        } else {
            Color32::from_rgb(0x1F, 0x1F, 0x1F)
        };
        let track_on = if locked { BORDER_STRONG } else { ACCENT };
        let track_fill = crate::ui::theme::lerp_color(track_off, track_on, sw_t);
        ui.painter().rect(
            switch_rect,
            CornerRadius::same(9),
            track_fill,
            Stroke::new(1.0_f32, if p.enabled { track_on } else { BORDER_STRONG }),
            StrokeKind::Inside,
        );
        let knob_x = switch_rect.left() + 9.0 + sw_t * (switch_rect.width() - 18.0);
        let knob_color = crate::ui::theme::lerp_color(
            Color32::from_rgb(0x88, 0x88, 0x88),
            Color32::BLACK,
            sw_t,
        );
        ui.painter()
            .circle_filled(Pos2::new(knob_x, switch_rect.center().y), 6.0, knob_color);

        if p.is_custom {
            let del_rect = Rect::from_center_size(
                Pos2::new(card_rect.right() - right_pad - del_w * 0.5, card_rect.center().y),
                Vec2::splat(20.0),
            );
            paint_svg_in_rect(
                ui,
                del_rect,
                IconKind::Close,
                12.0,
                if locked {
                    TEXT_DISABLED
                } else if del_hovered {
                    ERROR
                } else {
                    TEXT_MUTED
                },
            );
        }
    }

    if let Some(s_idx) = started_drag_idx {
        *dragging_idx = Some(s_idx);
    }

    if let Some(d_idx) = *dragging_idx {
        let primary_down = ui.input(|i| i.pointer.primary_down());
        if stopped_drag || !primary_down || locked {
            *dragging_idx = None;
        } else if let Some(pointer_pos) = ui.input(|i| i.pointer.interact_pos()) {
            let py = pointer_pos.y;
            let mut swap_target: Option<usize> = None;
            for &(cand_idx, rect) in &block_rects {
                if cand_idx < d_idx && py < rect.center().y {
                    swap_target = Some(cand_idx);
                    break;
                }
                if cand_idx > d_idx && py > rect.center().y {
                    swap_target = Some(cand_idx);
                }
            }
            if let Some(target_idx) = swap_target {
                if target_idx < cfg.model_profiles.len() && d_idx < cfg.model_profiles.len() {
                    cfg.model_profiles.swap(d_idx, target_idx);
                    *dragging_idx = Some(target_idx);
                    *selected_idx = target_idx;
                    cfg.models_custom_override = true;
                    *changed = true;
                }
            }
        }
    }

    if let Some(idx) = toggle_flip_idx {
        if let Some(p) = cfg.model_profiles.get_mut(idx) {
            p.enabled = !p.enabled;
            cfg.models_custom_override = true;
            *changed = true;
        }
    }

    if let Some(idx) = remove_idx {
        if idx < cfg.model_profiles.len() {
            cfg.model_profiles.remove(idx);
            if *selected_idx >= cfg.model_profiles.len() && !cfg.model_profiles.is_empty() {
                *selected_idx = cfg.model_profiles.len() - 1;
            }
            cfg.models_custom_override = true;
            *changed = true;
        }
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        let add_w = 64.0_f32;
        let inp_w = (ui.available_width() - add_w - 8.0).max(120.0);
        let resp = singleline_input(ui, !locked, custom_input, "모델 ID 추가", inp_w);
        let submit_enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !locked;
        let can_add = !locked && !custom_input.trim().is_empty();
        let clicked_add = action_button_icon(
            ui,
            "set_add_custom_model",
            can_add,
            ButtonVariant::Secondary,
            IconKind::Plus,
            "추가",
        )
        .clicked();
        if (submit_enter || clicked_add) && !custom_input.trim().is_empty() {
            let trimmed = custom_input.trim().to_string();
            if let Some(pos) = cfg.model_profiles.iter().position(|m| m.id == trimmed) {
                cfg.model_profiles[pos].enabled = true;
                *selected_idx = pos;
            } else {
                cfg.model_profiles
                    .push(ModelProfile::custom_default(&trimmed));
                *selected_idx = cfg.model_profiles.len().saturating_sub(1);
            }
            custom_input.clear();
            cfg.models_custom_override = true;
            *changed = true;
        }
    });
}

fn render_model_detail_column(
    ui: &mut Ui,
    cfg: &mut AppConfig,
    selected_idx: usize,
    remote_defaults: &[ModelProfile],
    locked: bool,
    changed: &mut bool,
) {
    let Some(profile) = cfg.model_profiles.get_mut(selected_idx) else {
        ui.label(RichText::new("선택된 모델 없음").color(TEXT_MUTED));
        return;
    };

    let model_id = profile.id.clone();
    let defaults_pool = if remote_defaults.is_empty() {
        default_model_profiles()
    } else {
        remote_defaults.to_vec()
    };
    let default_match = defaults_pool
        .iter()
        .find(|d| d.id == model_id)
        .cloned()
        .or_else(|| {
            default_model_profiles()
                .into_iter()
                .find(|d| d.id == model_id)
        });

    ui.horizontal(|ui| {
        ui.set_height(CONTROL_HEIGHT);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                RichText::new(&profile.label)
                    .font(font_medium(13.5))
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(&profile.id)
                    .monospace()
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if action_button_sized(
                ui,
                "set_model_reset_default",
                !locked,
                ButtonVariant::Ghost,
                "기본값",
                64.0,
            )
            .clicked()
            {
                let keep_enabled = profile.enabled;
                if let Some(def) = default_match {
                    *profile = def;
                } else {
                    *profile = ModelProfile::custom_default(&model_id);
                }
                profile.enabled = keep_enabled;
                cfg.models_custom_override = true;
                *changed = true;
            }
        });
    });

    ui.add_space(8.0);
    hairline_divider(ui);
    ui.add_space(10.0);

    inline_row(ui, "기본 온도", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut profile.base_temp)
                    .range(0.0..=2.0)
                    .speed(0.05)
                    .fixed_decimals(2),
            )
            .changed()
        {
            cfg.models_custom_override = true;
            *changed = true;
        }
    });
    ui.add_space(4.0);
    inline_row(ui, "Top-P", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut profile.top_p)
                    .range(0.1..=1.0)
                    .speed(0.05)
                    .fixed_decimals(2),
            )
            .changed()
        {
            cfg.models_custom_override = true;
            *changed = true;
        }
    });
    ui.add_space(4.0);
    inline_row(ui, "최대 청크", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut profile.max_chunk_tokens)
                    .range(1024..=65535)
                    .speed(512)
                    .suffix("t"),
            )
            .changed()
        {
            cfg.models_custom_override = true;
            *changed = true;
        }
    });
    ui.add_space(4.0);
    inline_row(ui, "재시도 폭", |ui| {
        if ui
            .add_enabled(
                !locked,
                egui::DragValue::new(&mut profile.retry_temp)
                    .range(0.0..=1.0)
                    .speed(0.05)
                    .fixed_decimals(2),
            )
            .changed()
        {
            cfg.models_custom_override = true;
            *changed = true;
        }
    });

    ui.add_space(10.0);
    ui.label(RichText::new("Thinking").size(12.0).color(TEXT_SECONDARY));
    ui.add_space(4.0);

    let is_no_minimal_tier = model_id.contains("hydrogen")
        || model_id.contains("3.8-flash")
        || model_id.contains("3.7-flash")
        || model_id.contains("3.6-flash");
    let (options_vals, options_labels): (&[&str], &[&str]) = if is_no_minimal_tier {
        (&["default", "low", "medium", "high"], &["기본", "low", "medium", "high"])
    } else {
        (
            &["default", "minimal", "low", "medium", "high"],
            &["기본", "minimal", "low", "medium", "high"],
        )
    };
    let cur_t_idx = options_vals
        .iter()
        .position(|v| v.eq_ignore_ascii_case(&profile.thinking_level))
        .unwrap_or(0);
    if let Some(new_idx) = underline_tabs(
        ui,
        &format!("set_model_think_{model_id}"),
        !locked,
        cur_t_idx,
        options_labels,
    ) {
        profile.thinking_level = options_vals[new_idx].to_string();
        cfg.models_custom_override = true;
        *changed = true;
    }

    ui.add_space(12.0);
    if toggle_switch(
        ui,
        &format!("set_model_nouns_{model_id}"),
        !locked,
        &mut profile.prefer_for_nouns,
        "고유명사 추출 우선",
    ) {
        cfg.models_custom_override = true;
        *changed = true;
    }
    ui.add_space(8.0);
    if toggle_switch(
        ui,
        &format!("set_model_censor_{model_id}"),
        !locked,
        &mut profile.censor_resilient,
        "검열 내성 모델",
    ) {
        cfg.models_custom_override = true;
        *changed = true;
    }
}

pub fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 10 {
        return "••••••••".to_string();
    }
    let head: String = chars[..6].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}••••••••{tail}")
}

fn append_api_keys_vec(keys: &mut Vec<String>, raw: &str) -> bool {
    let mut added = false;
    for token in raw.split(|c: char| c == '\n' || c == '\r' || c == ',' || c.is_whitespace()) {
        let trimmed = token.trim();
        if !trimmed.is_empty() && !keys.iter().any(|k| k == trimmed) {
            keys.push(trimmed.to_string());
            added = true;
        }
    }
    added
}

fn parse_preview_hex(hex: &str) -> Color32 {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    Color32::from_rgb(0x66, 0x66, 0x66)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mask_api_key() {
        assert_eq!(mask_api_key("short"), "••••••••");
        assert_eq!(
            mask_api_key("AIzaSyAwjI4V0NfF--ULpQ98KabkrxuEX7EL7TI"),
            "AIzaSy••••••••L7TI"
        );
    }

    #[test]
    fn test_append_api_keys_dedup_and_split() {
        let mut keys = Vec::new();
        assert!(append_api_keys_vec(&mut keys, "key-one, key-two\nkey-one"));
        assert_eq!(keys, vec!["key-one", "key-two"]);
        assert!(!append_api_keys_vec(&mut keys, "  "));
    }
}
