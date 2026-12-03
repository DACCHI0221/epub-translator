use crate::models::{default_model_profiles, AppConfig, BilingualMode, ModelProfile};
use crate::ui::theme::{
    action_button, action_button_icon, action_button_sized, begin_equal_height_row,
    end_equal_height_row, equal_height_card, font_jp, font_medium, icon_button,
    paint_svg_in_rect, section_surface, segmented_control, singleline_input,
    singleline_input_password, status_dot_label, toggle_switch, ButtonVariant, IconKind, ACCENT,
    ACCENT_LIGHT, ACCENT_SOFT, BG_CARD, BG_DISABLED, BG_HOVER, BG_INPUT, BG_RAISED, BORDER_STRONG,
    CONTROL_HEIGHT, ERROR, HAIRLINE_SOLID, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, SUCCESS,
    TEXT_DISABLED, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Margin, OpenUrl, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

pub struct SettingsViewState<'a> {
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
    pub busy_translating: bool,
}

pub enum SettingsAction {
    SettingsChanged,
    VerifyApiKeys,
    SyncRemoteModels,
}

pub fn render_settings_view(ui: &mut Ui, state: SettingsViewState<'_>) -> Vec<SettingsAction> {
    let mut actions = Vec::new();
    let locked = state.busy_translating;
    let mut changed = false;

    ui.label(
        RichText::new("설정")
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(12.0);

    // 1. Top Equal-Height 2-Column Row: API Keys & Common Translation Options
    let (eq_prev_h, mut eq_max_h) = begin_equal_height_row(ui, "set_top_row_eq");
    let total_w = ui.available_width();
    let gap = 12.0_f32;
    let top_left_w = ((total_w - gap) * 0.56).floor().max(260.0);
    let top_right_w = (total_w - gap - top_left_w).max(220.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            Vec2::new(top_left_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(top_left_w);
                equal_height_card(ui, eq_prev_h, &mut eq_max_h, |ui| {
                    let keys_editable = !locked && !state.is_testing_api;

                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        ui.label(
                            RichText::new("API 키")
                                .font(font_medium(13.5))
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if action_button_icon(
                                ui,
                                "set_open_aistudio",
                                true,
                                ButtonVariant::Secondary,
                                IconKind::ExternalLink,
                                "AI Studio",
                            )
                            .on_hover_text("Google AI Studio API 키 발급 페이지 열기")
                            .clicked()
                            {
                                ui.ctx().open_url(OpenUrl::new_tab(
                                    "https://aistudio.google.com/api-keys",
                                ));
                            }
                            let (eye_icon, eye_tip) = if *state.show_api_keys {
                                (IconKind::EyeOff, "API 키 마스킹")
                            } else {
                                (IconKind::Eye, "API 키 보기")
                            };
                            if icon_button(
                                ui,
                                "set_toggle_key_mask",
                                true,
                                eye_icon,
                                Vec2::new(CONTROL_HEIGHT, CONTROL_HEIGHT),
                                eye_tip,
                            )
                            .clicked()
                            {
                                *state.show_api_keys = !*state.show_api_keys;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    let list_h = 84.0_f32;
                    Frame::new()
                        .fill(BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ScrollArea::vertical()
                                .id_salt("set_api_keys_list")
                                .max_height(list_h)
                                .min_scrolled_height(list_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if state.config.api_keys.is_empty() {
                                        ui.add_space(30.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                RichText::new("등록된 API 키가 없습니다")
                                                    .size(12.0)
                                                    .color(TEXT_MUTED),
                                            );
                                        });
                                    } else {
                                        let mut remove_idx: Option<usize> = None;
                                        let count = state.config.api_keys.len();
                                        for idx in 0..count {
                                            let key = &state.config.api_keys[idx];
                                            let verified_opt =
                                                state.config.verified_keys.get(key).copied();
                                            let display_key = if *state.show_api_keys {
                                                key.clone()
                                            } else {
                                                mask_api_key(key)
                                            };
                                            if idx > 0 {
                                                ui.add_space(4.0);
                                            }
                                            ui.horizontal(|ui| {
                                                let dot_color = match verified_opt {
                                                    Some(true) => SUCCESS,
                                                    Some(false) => ERROR,
                                                    None => TEXT_MUTED,
                                                };
                                                let (d_rect, _) = ui.allocate_exact_size(
                                                    Vec2::new(8.0, 18.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().circle_filled(
                                                    d_rect.center(),
                                                    3.0,
                                                    dot_color,
                                                );
                                                ui.label(
                                                    RichText::new(format!("#{}", idx + 1))
                                                        .size(11.0)
                                                        .color(TEXT_MUTED),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(display_key)
                                                            .size(11.5)
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let del_resp = ui.add(
                                                            egui::Label::new(
                                                                RichText::new("삭제")
                                                                    .size(11.5)
                                                                    .color(if keys_editable {
                                                                        TEXT_SECONDARY
                                                                    } else {
                                                                        TEXT_MUTED
                                                                    }),
                                                            )
                                                            .sense(if keys_editable {
                                                                Sense::click()
                                                            } else {
                                                                Sense::hover()
                                                            }),
                                                        );
                                                        if keys_editable && del_resp.hovered() {
                                                            ui.ctx().set_cursor_icon(
                                                                CursorIcon::PointingHand,
                                                            );
                                                        }
                                                        if keys_editable && del_resp.clicked() {
                                                            remove_idx = Some(idx);
                                                        }
                                                    },
                                                );
                                            });
                                        }
                                        if let Some(idx) = remove_idx {
                                            let removed = state.config.api_keys.remove(idx);
                                            state.config.verified_keys.remove(&removed);
                                            changed = true;
                                        }
                                    }
                                });
                        });

                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        let add_btn_w = 58.0_f32;
                        let input_w = (ui.available_width() - add_btn_w - 8.0).max(120.0);
                        let resp = singleline_input_password(
                            ui,
                            keys_editable,
                            state.new_api_key_input,
                            "Gemini API 키 입력 (Enter로 추가)",
                            input_w,
                            !*state.show_api_keys,
                        );
                        let submit_enter = resp.lost_focus()
                            && ui.input(|i| i.key_pressed(Key::Enter))
                            && keys_editable;
                        let clicked_add = action_button(
                            ui,
                            "set_add_api_key",
                            keys_editable && !state.new_api_key_input.trim().is_empty(),
                            ButtonVariant::Secondary,
                            "추가",
                        )
                        .clicked();
                        if (submit_enter || clicked_add)
                            && append_api_keys(state.config, state.new_api_key_input)
                        {
                            state.new_api_key_input.clear();
                            changed = true;
                        }
                    });

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        let btn_txt = if state.is_testing_api {
                            "확인 중..."
                        } else {
                            "키 확인"
                        };
                        if action_button(
                            ui,
                            "set_verify",
                            keys_editable && !state.config.api_keys.is_empty(),
                            ButtonVariant::Primary,
                            btn_txt,
                        )
                        .clicked()
                        {
                            actions.push(SettingsAction::VerifyApiKeys);
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let total = state.config.api_keys.len();
                            let verified_cnt = state
                                .config
                                .api_keys
                                .iter()
                                .filter(|k| *state.config.verified_keys.get(*k).unwrap_or(&false))
                                .count();
                            if total == 0 {
                                status_dot_label(ui, "키 없음", WARNING, TEXT_MUTED);
                            } else if verified_cnt == total {
                                status_dot_label(
                                    ui,
                                    &format!("{verified_cnt}/{total} 확인됨"),
                                    SUCCESS,
                                    TEXT_SECONDARY,
                                );
                            } else {
                                status_dot_label(
                                    ui,
                                    &format!("{verified_cnt}/{total} 확인됨"),
                                    ERROR,
                                    TEXT_SECONDARY,
                                );
                            }
                        });
                    });
                });
            },
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            Vec2::new(top_right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(top_right_w);
                equal_height_card(ui, eq_prev_h, &mut eq_max_h, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        ui.label(
                            RichText::new("공통 번역 옵션")
                                .font(font_medium(13.5))
                                .color(TEXT_PRIMARY),
                        );
                    });
                    ui.add_space(8.0);

                    metric_tile(ui, "키별 대기 시간", "동일 API 키 재사용 간격 (초)", |ui| {
                        if ui
                            .add_enabled(
                                !locked,
                                egui::DragValue::new(&mut state.config.api_cooldown_secs)
                                    .range(0.0..=60.0)
                                    .speed(0.5)
                                    .fixed_decimals(1)
                                    .suffix("s"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });
                    ui.add_space(10.0);

                    if toggle_switch(
                        ui,
                        "set_manual_toggle",
                        !locked,
                        &mut state.config.enable_manual_input,
                        "재시도 실패 시 로그창에서 수동 번역 입력",
                    ) {
                        changed = true;
                    }
                    ui.add_space(10.0);

                    Frame::new()
                        .fill(BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "• 모델별 온도·청크·Thinking 레벨은 아래에서 개별 조정합니다.",
                                )
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new("• 누락·재번역과 고유명사 추출은 Lite 지정 모델을 우선 사용합니다.")
                                    .size(11.5)
                                    .color(TEXT_SECONDARY),
                            );
                        });
                });
            },
        );
    });
    end_equal_height_row(ui, "set_top_row_eq", eq_prev_h, eq_max_h);

    ui.add_space(12.0);

    // 2. Model Priority Blocks & Per-Model Detail Editor
    section_surface(ui, "", |ui| {
        ui.horizontal(|ui| {
            ui.set_height(CONTROL_HEIGHT);
            ui.label(
                RichText::new("AI 모델 우선순위")
                    .font(font_medium(13.5))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("블럭 클릭으로 상세 편집 · 드래그로 호출 순서 변경")
                    .size(11.5)
                    .color(TEXT_MUTED),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let sync_label = if state.is_syncing_models {
                    "동기화 중..."
                } else {
                    "GitHub 동기화"
                };
                if action_button_icon(
                    ui,
                    "set_sync_models",
                    !locked && !state.is_syncing_models,
                    ButtonVariant::Secondary,
                    IconKind::Refresh,
                    sync_label,
                )
                .on_hover_text("GitHub(models.json)에서 최신 모델 목록·권장 설정을 가져옵니다")
                .clicked()
                {
                    actions.push(SettingsAction::SyncRemoteModels);
                }

                ui.add_space(6.0);
                let active_cnt = state.config.active_model_profiles().len();
                if state.is_syncing_models {
                    status_dot_label(ui, "가져오는 중", ACCENT, TEXT_SECONDARY);
                } else if state.config.models_custom_override {
                    status_dot_label(
                        ui,
                        &format!("사용자 설정 ({active_cnt}개 활성)"),
                        WARNING,
                        TEXT_SECONDARY,
                    );
                } else if let Some(Ok(msg)) = state.models_sync_status {
                    status_dot_label(ui, msg, SUCCESS, TEXT_SECONDARY);
                } else if let Some(Err(_)) = state.models_sync_status {
                    status_dot_label(
                        ui,
                        &format!("기본 목록 ({active_cnt}개 활성)"),
                        TEXT_MUTED,
                        TEXT_MUTED,
                    );
                } else {
                    status_dot_label(
                        ui,
                        &format!("{active_cnt}개 활성"),
                        SUCCESS,
                        TEXT_SECONDARY,
                    );
                }
            });
        });
        ui.add_space(10.0);

        let inner_total_w = ui.available_width();
        let inner_gap = 12.0_f32;
        let mod_left_w = ((inner_total_w - inner_gap) * 0.50).floor().max(240.0);
        let mod_right_w = (inner_total_w - inner_gap - mod_left_w).max(240.0);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                Vec2::new(mod_left_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(mod_left_w);
                    render_model_blocks_column(
                        ui,
                        state.config,
                        state.selected_model_idx,
                        state.dragging_model_idx,
                        state.new_custom_model_input,
                        locked,
                        &mut changed,
                    );
                },
            );
            ui.add_space(inner_gap);
            ui.allocate_ui_with_layout(
                Vec2::new(mod_right_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(mod_right_w);
                    render_model_detail_column(
                        ui,
                        state.config,
                        *state.selected_model_idx,
                        state.remote_model_defaults,
                        locked,
                        &mut changed,
                    );
                },
            );
        });
    });

    ui.add_space(12.0);

    // 3. Bilingual Output Settings
    section_surface(ui, "EPUB 원문·번역문 병기 출력", |ui| {
        let mode_idx = match state.config.bilingual.mode {
            BilingualMode::Off => 0,
            BilingualMode::TransAboveOrig => 1,
            BilingualMode::OrigAboveTrans => 2,
        };
        if let Some(new_idx) = segmented_control(
            ui,
            "set_bi_seg",
            !locked,
            mode_idx,
            &[
                "끄기 (번역문만)",
                "번역문 위 · 원문 아래",
                "원문 위 · 번역문 아래",
            ],
        ) {
            state.config.bilingual.mode = match new_idx {
                1 => BilingualMode::TransAboveOrig,
                2 => BilingualMode::OrigAboveTrans,
                _ => BilingualMode::Off,
            };
            changed = true;
        }

        ui.add_space(12.0);
        let bi_total_w = ui.available_width();
        let bi_gap = 12.0_f32;
        let bi_left_w = ((bi_total_w - bi_gap) * 0.50).floor().max(220.0);
        let bi_right_w = (bi_total_w - bi_gap - bi_left_w).max(220.0);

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
                        ui.add_space(6.0);
                        if ui
                            .add_enabled(
                                !locked,
                                egui::Slider::new(
                                    &mut state.config.bilingual.orig_font_size_em,
                                    0.70..=1.00,
                                )
                                .fixed_decimals(2)
                                .suffix("em"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });
                    ui.add_space(8.0);
                    if toggle_switch(
                        ui,
                        "set_ruby_toggle",
                        !locked,
                        &mut state.config.bilingual.preserve_ruby_in_orig,
                        "병기 원문에 후리가나(<ruby>) 보존",
                    ) {
                        changed = true;
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        ui.label(RichText::new("원문 색상").size(12.5).color(TEXT_SECONDARY));
                        for (name, hex, c) in [
                            ("진한 회색", "#555555", Color32::from_rgb(0x55, 0x55, 0x55)),
                            ("표준 회색", "#666666", Color32::from_rgb(0x66, 0x66, 0x66)),
                            ("연한 회색", "#777777", Color32::from_rgb(0x77, 0x77, 0x77)),
                            ("슬레이트", "#4A5568", Color32::from_rgb(0x4A, 0x55, 0x68)),
                        ] {
                            let active = state
                                .config
                                .bilingual
                                .orig_color_hex
                                .eq_ignore_ascii_case(hex);
                            let (swatch_r, resp) = ui.allocate_exact_size(
                                Vec2::splat(20.0),
                                if locked { Sense::hover() } else { Sense::click() },
                            );
                            ui.painter().circle_filled(swatch_r.center(), 7.5, c);
                            if active {
                                ui.painter().circle_stroke(
                                    swatch_r.center(),
                                    9.5,
                                    Stroke::new(1.5_f32, ACCENT),
                                );
                            }
                            if resp.on_hover_text(name).clicked() && !locked {
                                state.config.bilingual.orig_color_hex = hex.to_string();
                                changed = true;
                            }
                        }
                        if singleline_input(
                            ui,
                            !locked,
                            &mut state.config.bilingual.orig_color_hex,
                            "#666666",
                            80.0,
                        )
                        .changed()
                        {
                            changed = true;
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
                    Frame::new()
                        .fill(BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                        .corner_radius(CornerRadius::same(RADIUS_CARD))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new("Kobo · Kindle 미리보기")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            ui.add_space(6.0);
                            Frame::new()
                                .fill(Color32::from_rgb(0xEC, 0xE8, 0xDF))
                                .corner_radius(CornerRadius::same(RADIUS_PILL))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let orig_color =
                                        parse_preview_hex(&state.config.bilingual.orig_color_hex);
                                    let orig_size = 13.5 * state.config.bilingual.orig_font_size_em;
                                    let trans_line =
                                        RichText::new("「여기부터는 폐허 탐방의 본편입니다.」")
                                            .size(13.5)
                                            .color(Color32::from_rgb(0x1C, 0x1A, 0x18));
                                    let orig_text = if state.config.bilingual.preserve_ruby_in_orig {
                                        "「ここから先は廃墟(はいきょ)めぐりの本編(ほんぺん)です。」"
                                    } else {
                                        "「ここから先は廃墟めぐりの本編です。」"
                                    };
                                    let orig_line = RichText::new(orig_text)
                                        .font(font_jp(orig_size))
                                        .color(orig_color);

                                    match state.config.bilingual.mode {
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
                        });
                },
            );
        });
    });

    if changed {
        state.config.sync_legacy_fields();
        actions.push(SettingsAction::SettingsChanged);
    }
    actions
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

    // Assign display priority index (1..N) for enabled models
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
        let block_h = 54.0_f32;
        let (card_rect, _) = ui.allocate_exact_size(Vec2::new(block_w, block_h), Sense::hover());
        block_rects.push((idx, card_rect));

        // Right-side controls geometry (switch + optional delete button)
        let del_w = if p.is_custom { 24.0_f32 } else { 0.0_f32 };
        let switch_w = 34.0_f32;
        let right_pad = 10.0_f32;
        let controls_total_w = switch_w + if p.is_custom { del_w + 6.0 } else { 0.0 } + right_pad;

        // Interactive left/body region for selection & drag reordering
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

        // Toggle switch interaction rect
        let switch_center_x =
            card_rect.right() - right_pad - if p.is_custom { del_w + 6.0 } else { 0.0 } - switch_w * 0.5;
        let switch_rect =
            Rect::from_center_size(Pos2::new(switch_center_x, card_rect.center().y), Vec2::new(34.0, 18.0));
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

        // Optional delete button for user-added models
        let mut del_hovered = false;
        if p.is_custom {
            let del_rect = Rect::from_center_size(
                Pos2::new(card_rect.right() - right_pad - del_w * 0.5, card_rect.center().y),
                Vec2::splat(22.0),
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
            if !locked && del_resp.on_hover_text("커스텀 모델 제거").clicked() {
                remove_idx = Some(idx);
            }
        }

        // Paint block card
        let fill = if is_dragging {
            ACCENT_SOFT
        } else if is_selected {
            BG_RAISED
        } else if body_resp.hovered() {
            BG_HOVER
        } else if p.enabled {
            BG_INPUT
        } else {
            BG_DISABLED
        };
        let stroke_color = if is_dragging || is_selected {
            ACCENT
        } else {
            HAIRLINE_SOLID
        };
        ui.painter().rect(
            card_rect,
            CornerRadius::same(RADIUS_CONTROL),
            fill,
            Stroke::new(1.0_f32, stroke_color),
            StrokeKind::Inside,
        );

        // Grip icon
        let grip_rect = Rect::from_center_size(
            Pos2::new(card_rect.left() + 14.0, card_rect.center().y),
            Vec2::new(14.0, 14.0),
        );
        paint_svg_in_rect(
            ui,
            grip_rect,
            IconKind::GripVertical,
            13.0,
            if is_dragging || body_resp.hovered() {
                TEXT_SECONDARY
            } else {
                TEXT_MUTED
            },
        );

        // Rank pill
        let rank_rect = Rect::from_center_size(
            Pos2::new(card_rect.left() + 34.0, card_rect.center().y),
            Vec2::new(20.0, 20.0),
        );
        let rank_bg = if p.enabled { ACCENT_SOFT } else { BG_CARD };
        let rank_bd = if p.enabled { ACCENT } else { HAIRLINE_SOLID };
        let rank_txt = priority_ranks[idx]
            .map(|r| r.to_string())
            .unwrap_or_else(|| "–".to_string());
        ui.painter().rect(
            rank_rect,
            CornerRadius::same(RADIUS_PILL),
            rank_bg,
            Stroke::new(1.0_f32, rank_bd),
            StrokeKind::Inside,
        );
        ui.painter().text(
            rank_rect.center(),
            Align2::CENTER_CENTER,
            &rank_txt,
            font_medium(11.0),
            if p.enabled { ACCENT_LIGHT } else { TEXT_MUTED },
        );

        // Title + small tag + summary
        let text_left = card_rect.left() + 52.0;
        let title_color = if p.enabled { TEXT_PRIMARY } else { TEXT_MUTED };
        let title_galley = ui.painter().layout_no_wrap(
            p.label.clone(),
            font_medium(12.5),
            title_color,
        );
        ui.painter().galley(
            Pos2::new(text_left, card_rect.top() + 9.0),
            title_galley.clone(),
            title_color,
        );

        // Tag pill (Lite / 사용자)
        let tag_label = if p.prefer_for_nouns || p.id.to_ascii_lowercase().contains("lite") {
            Some(("Lite", ACCENT_LIGHT))
        } else if p.is_custom {
            Some(("사용자", TEXT_SECONDARY))
        } else {
            None
        };
        if let Some((tag_txt, tag_fg)) = tag_label {
            let tag_x = text_left + title_galley.size().x + 6.0;
            if tag_x + 36.0 < switch_rect.left() - 6.0 {
                let tag_rect = Rect::from_min_size(
                    Pos2::new(tag_x, card_rect.top() + 10.0),
                    Vec2::new(if tag_txt == "Lite" { 28.0 } else { 38.0 }, 15.0),
                );
                ui.painter().rect(
                    tag_rect,
                    CornerRadius::same(4),
                    BG_CARD,
                    Stroke::new(1.0_f32, HAIRLINE_SOLID),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    tag_rect.center(),
                    Align2::CENTER_CENTER,
                    tag_txt,
                    egui::FontId::proportional(10.0),
                    tag_fg,
                );
            }
        }

        let temp_txt = if (p.base_temp - 1.0).abs() < 0.005 {
            "기본".to_string()
        } else {
            format!("{:.2}", p.base_temp)
        };
        let summary = format!(
            "{} · {}t · 온도 {}",
            p.id, p.max_chunk_tokens, temp_txt
        );
        let max_sum_w = (switch_rect.left() - 8.0 - text_left).max(40.0);
        let sum_color = if p.enabled { TEXT_MUTED } else { TEXT_DISABLED };
        let sum_galley =
            ui.painter()
                .layout_no_wrap(summary, egui::FontId::proportional(11.0), sum_color);
        let sum_clip = Rect::from_min_size(
            Pos2::new(text_left, card_rect.top() + 30.0),
            Vec2::new(max_sum_w, 16.0),
        );
        ui.painter().with_clip_rect(sum_clip).galley(
            sum_clip.min,
            sum_galley,
            sum_color,
        );

        // Switch visual
        let sw_t = ui.ctx().animate_bool_with_time(
            Id::new(("mod_sw_anim", &p.id)),
            p.enabled,
            0.14,
        );
        let track_off = if locked { BG_DISABLED } else { BG_RAISED };
        let track_on = if locked { ACCENT_SOFT } else { ACCENT };
        let track_fill = crate::ui::theme::lerp_color(track_off, track_on, sw_t);
        ui.painter().rect(
            switch_rect,
            CornerRadius::same(9),
            track_fill,
            Stroke::new(1.0_f32, if p.enabled { ACCENT } else { BORDER_STRONG }),
            StrokeKind::Inside,
        );
        let knob_x = switch_rect.left() + 9.0 + sw_t * (switch_rect.width() - 18.0);
        ui.painter().circle_filled(
            Pos2::new(knob_x, switch_rect.center().y),
            6.5,
            if locked { TEXT_DISABLED } else { TEXT_PRIMARY },
        );

        // Optional delete icon
        if p.is_custom {
            let del_rect = Rect::from_center_size(
                Pos2::new(card_rect.right() - right_pad - del_w * 0.5, card_rect.center().y),
                Vec2::splat(22.0),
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

        if idx + 1 < count {
            ui.add_space(6.0);
        }
    }

    if let Some(s_idx) = started_drag_idx {
        *dragging_idx = Some(s_idx);
    }

    // Live drag-swap reordering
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

    // Add Custom Model Row
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let add_w = 68.0_f32;
        let inp_w = (ui.available_width() - add_w - 8.0).max(120.0);
        let resp = singleline_input(
            ui,
            !locked,
            custom_input,
            "모델 ID 직접 추가 (예: gemini-4-pro)",
            inp_w,
        );
        let submit_enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !locked;
        let can_add = !locked && !custom_input.trim().is_empty();
        let clicked_add =
            action_button_icon(ui, "set_add_custom_model", can_add, ButtonVariant::Secondary, IconKind::Plus, "추가")
                .clicked();
        if (submit_enter || clicked_add) && !custom_input.trim().is_empty() {
            let trimmed = custom_input.trim().to_string();
            if let Some(pos) = cfg.model_profiles.iter().position(|m| m.id == trimmed) {
                cfg.model_profiles[pos].enabled = true;
                *selected_idx = pos;
            } else {
                cfg.model_profiles.push(ModelProfile::custom_default(&trimmed));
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
        Frame::new()
            .fill(BG_INPUT)
            .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
            .corner_radius(CornerRadius::same(RADIUS_CONTROL))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("선택된 모델이 없습니다.").color(TEXT_MUTED));
            });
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

    Frame::new()
        .fill(BG_INPUT)
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Header: Model Label + Reset Button
            ui.horizontal(|ui| {
                ui.set_height(CONTROL_HEIGHT);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        RichText::new(&profile.label)
                            .font(font_medium(13.0))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(RichText::new(&profile.id).size(11.0).color(TEXT_MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button_sized(
                        ui,
                        "set_model_reset_default",
                        !locked,
                        ButtonVariant::Ghost,
                        "기본값 복원",
                        78.0,
                    )
                    .clicked()
                    {
                        if let Some(def) = default_match {
                            let keep_enabled = profile.enabled;
                            *profile = def;
                            profile.enabled = keep_enabled;
                        } else {
                            let custom = ModelProfile::custom_default(&model_id);
                            let keep_enabled = profile.enabled;
                            *profile = custom;
                            profile.enabled = keep_enabled;
                        }
                        cfg.models_custom_override = true;
                        *changed = true;
                    }
                });
            });

            ui.add_space(10.0);

            // 2x2 Parameter Grid
            let gw = ui.available_width();
            let g_gap = 8.0_f32;
            let cell_w = ((gw - g_gap) * 0.5).floor().max(90.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(cell_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(cell_w);
                        compact_param_tile(ui, "기본 온도", |ui| {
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
                    },
                );
                ui.add_space(g_gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(gw - cell_w - g_gap, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(gw - cell_w - g_gap);
                        compact_param_tile(ui, "Top-P", |ui| {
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
                    },
                );
            });

            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(cell_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(cell_w);
                        compact_param_tile(ui, "최대 청크", |ui| {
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
                    },
                );
                ui.add_space(g_gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(gw - cell_w - g_gap, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(gw - cell_w - g_gap);
                        compact_param_tile(ui, "재시도 폭", |ui| {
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
                    },
                );
            });

            ui.add_space(10.0);
            ui.label(RichText::new("Thinking 레벨").size(11.5).color(TEXT_MUTED));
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
            if let Some(new_idx) = segmented_control(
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

            ui.add_space(10.0);
            if toggle_switch(
                ui,
                &format!("set_model_nouns_{model_id}"),
                !locked,
                &mut profile.prefer_for_nouns,
                "고유명사 추출에 우선 사용 (Lite 계열 권장)",
            ) {
                cfg.models_custom_override = true;
                *changed = true;
            }
            ui.add_space(6.0);
            if toggle_switch(
                ui,
                &format!("set_model_censor_{model_id}"),
                !locked,
                &mut profile.censor_resilient,
                "검열 내성 모델 (차단 시 우회 재시도 우선 사용)",
            ) {
                cfg.models_custom_override = true;
                *changed = true;
            }
        });
}

fn compact_param_tile(ui: &mut Ui, title: &str, add_ctrl: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_PILL))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_height(22.0);
                ui.add(egui::Label::new(RichText::new(title).size(11.5).color(TEXT_SECONDARY)).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    add_ctrl(ui);
                });
            });
        });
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

fn append_api_keys(cfg: &mut AppConfig, raw: &str) -> bool {
    let mut added = false;
    for token in raw.split(|c: char| c == '\n' || c == '\r' || c == ',' || c.is_whitespace()) {
        let trimmed = token.trim();
        if !trimmed.is_empty() && !cfg.api_keys.iter().any(|k| k == trimmed) {
            cfg.api_keys.push(trimmed.to_string());
            added = true;
        }
    }
    added
}

fn metric_tile(ui: &mut Ui, title: &str, hint: &str, add_ctrl: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(BG_INPUT)
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        RichText::new(title)
                            .font(font_medium(12.0))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(RichText::new(hint).size(10.5).color(TEXT_MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    add_ctrl(ui);
                });
            });
        });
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
        let mut cfg = AppConfig::default();
        assert!(append_api_keys(&mut cfg, "key-one, key-two\nkey-one"));
        assert_eq!(cfg.api_keys, vec!["key-one", "key-two"]);
        assert!(!append_api_keys(&mut cfg, "  "));
    }
}
