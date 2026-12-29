use crate::models::{AppConfig, NarrationTone, StylePreset, TranslationProvider};
use crate::session::SessionCheckpoint;
use crate::ui::theme::{
    action_button, font_medium, hairline_divider, progress_track, status_dot_label, ButtonVariant,
    ACCENT, BG_DISABLED, BG_INPUT, HAIRLINE_SOLID, RADIUS_CONTROL, SUCCESS, TEXT_DISABLED,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use egui::{CornerRadius, CursorIcon, Frame, Id, Margin, Pos2, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2};
use std::path::PathBuf;

pub struct TranslateViewState<'a> {
    pub config: &'a mut AppConfig,
    pub selected_file: &'a Option<PathBuf>,
    pub checkpoint: &'a Option<SessionCheckpoint>,
    pub progress: f32,
    pub tok_per_sec: Option<f32>,
    pub is_translating: bool,
    pub is_extracting_nouns: bool,
    pub backend_ready: bool,
    pub backend_ready_hint: &'a str,
    pub backend_summary: &'a str,
    pub has_active_doc: bool,
    pub is_dragging_file: bool,
}

pub enum TranslateAction {
    PickFile,
    ClearCheckpoint,
    ExtractNouns,
    StopNounExtraction,
    StartTranslation,
    ResumeOrRetry,
    StopTranslation,
    OpenDirectEdit,
    OpenBackendSettings,
    ConfigChanged,
}

pub fn render_translate_view(
    ui: &mut Ui,
    state: TranslateViewState<'_>,
) -> Vec<TranslateAction> {
    let mut actions = Vec::new();
    let busy = state.is_translating || state.is_extracting_nouns;

    egui::TopBottomPanel::bottom("tr_bottom_dock_panel")
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.add_space(10.0);
            hairline_divider(ui);
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                ui.set_height(32.0);
                ui.label(RichText::new("번역 방식").size(12.5).color(TEXT_SECONDARY));
                ui.add_space(12.0);
                for (prov, lbl) in [
                    (TranslationProvider::Local, "로컬"),
                    (TranslationProvider::Cli, "CLI"),
                    (TranslationProvider::Api, "API"),
                ] {
                    let active = state.config.translation_provider == prov;
                    let font_id = if active {
                        font_medium(12.5)
                    } else {
                        egui::FontId::proportional(12.5)
                    };
                    let fg = if busy {
                        TEXT_DISABLED
                    } else if active {
                        TEXT_PRIMARY
                    } else {
                        TEXT_MUTED
                    };
                    let g = ui
                        .painter()
                        .layout_no_wrap(lbl.to_string(), font_id.clone(), fg);
                    let w = g.size().x + 8.0;
                    let (r, resp) = ui.allocate_exact_size(
                        Vec2::new(w, 24.0),
                        if busy { Sense::hover() } else { Sense::click() },
                    );
                    if !busy && resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let draw_fg = if !busy && resp.hovered() && !active {
                        TEXT_SECONDARY
                    } else {
                        fg
                    };
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        lbl,
                        font_id,
                        draw_fg,
                    );
                    if active {
                        ui.painter().line_segment(
                            [
                                Pos2::new(r.left() + 3.0, r.bottom() - 1.0),
                                Pos2::new(r.right() - 3.0, r.bottom() - 1.0),
                            ],
                            Stroke::new(1.5_f32, if busy { TEXT_DISABLED } else { ACCENT }),
                        );
                    }
                    let _ = Id::new(("tr_prov_quick", prov as u8));
                    if !busy && resp.clicked() && !active {
                        state.config.translation_provider = prov;
                        actions.push(TranslateAction::ConfigChanged);
                    }
                    ui.add_space(6.0);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(
                        ui,
                        "tr_open_backend_settings",
                        !busy,
                        ButtonVariant::Secondary,
                        "세부 설정",
                    )
                    .clicked()
                    {
                        actions.push(TranslateAction::OpenBackendSettings);
                    }
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(state.backend_summary)
                                .monospace()
                                .size(11.5)
                                .color(TEXT_MUTED),
                        )
                        .truncate(),
                    );
                });
            });

            ui.add_space(10.0);
            hairline_divider(ui);
            ui.add_space(10.0);
            let pct = (state.progress * 100.0).clamp(0.0, 100.0);
            let status_label = if state.is_translating {
                "번역 중"
            } else if state.is_extracting_nouns {
                "고유명사 추출 중"
            } else if pct >= 99.9 {
                "완료"
            } else if state.checkpoint.is_some() {
                "이어서 시작 대기"
            } else {
                "대기 중"
            };
            let right_label = match (state.is_translating, state.tok_per_sec) {
                (true, Some(tps)) => format!("{tps:.1} tok/s · {pct:.0}%"),
                _ => format!("{pct:.0}%"),
            };
            progress_track(
                ui,
                "tr_main_prog",
                state.progress,
                status_label,
                &right_label,
            );

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let can_start = !busy && state.selected_file.is_some() && state.backend_ready;
                let start_label = if state.checkpoint.is_some() {
                    "이어서 번역"
                } else {
                    "번역 시작"
                };
                if action_button(
                    ui,
                    "tr_start",
                    can_start,
                    ButtonVariant::Primary,
                    start_label,
                )
                .clicked()
                {
                    actions.push(TranslateAction::StartTranslation);
                }

                let can_retry = (state.is_translating || state.has_active_doc)
                    && state.selected_file.is_some()
                    && state.backend_ready
                    && !state.is_extracting_nouns;
                if action_button(
                    ui,
                    "tr_retry",
                    can_retry,
                    ButtonVariant::Secondary,
                    "다시 시도",
                )
                .clicked()
                {
                    actions.push(TranslateAction::ResumeOrRetry);
                }

                if action_button(
                    ui,
                    "tr_stop",
                    state.is_translating || state.is_extracting_nouns,
                    ButtonVariant::Danger,
                    "중지",
                )
                .clicked()
                {
                    if state.is_extracting_nouns {
                        actions.push(TranslateAction::StopNounExtraction);
                    } else {
                        actions.push(TranslateAction::StopTranslation);
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(
                        ui,
                        "tr_direct_edit",
                        state.has_active_doc,
                        ButtonVariant::Secondary,
                        "직접 편집",
                    )
                    .clicked()
                    {
                        actions.push(TranslateAction::OpenDirectEdit);
                    }

                    if !state.backend_ready {
                        status_dot_label(ui, state.backend_ready_hint, WARNING, TEXT_SECONDARY);
                    } else if state.is_translating {
                        status_dot_label(ui, "읽기 탭에서 확인 가능", SUCCESS, TEXT_SECONDARY);
                    }
                });
            });
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE)
        .show_inside(ui, |ui| {
            ui.label(
                RichText::new("번역")
                    .font(font_medium(20.0))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(16.0);

            if state.is_dragging_file {
                let drop_rect = ui.available_rect_before_wrap();
                ui.painter().rect_stroke(
                    drop_rect,
                    CornerRadius::same(RADIUS_CONTROL),
                    Stroke::new(1.0_f32, ACCENT),
                    egui::StrokeKind::Inside,
                );
            }

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let file_title = state
                        .selected_file
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "EPUB 파일을 선택하거나 끌어다 놓으세요".to_string());
                    let sub_info = state
                        .selected_file
                        .as_ref()
                        .and_then(|p| std::fs::metadata(p).ok())
                        .map(|m| format_file_size(m.len()))
                        .unwrap_or_else(|| ".epub".to_string());

                    ui.add(
                        egui::Label::new(
                            RichText::new(file_title)
                                .font(font_medium(13.5))
                                .color(if state.selected_file.is_some() {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_SECONDARY
                                }),
                        )
                        .truncate(),
                    );
                    ui.label(
                        RichText::new(sub_info)
                            .monospace()
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_lbl = if state.selected_file.is_some() {
                        "파일 변경"
                    } else {
                        "파일 선택"
                    };
                    if action_button(ui, "tr_pick", !busy, ButtonVariant::Secondary, btn_lbl)
                        .clicked()
                    {
                        actions.push(TranslateAction::PickFile);
                    }
                });
            });

            if let Some(cp) = state.checkpoint {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let pct = (cp.progress_ratio() * 100.0).round();
                    status_dot_label(
                        ui,
                        &format!(
                            "이전 기록 {pct:.0}% ({}/{}) · {}",
                            cp.completed.len(),
                            cp.total_sentences,
                            cp.updated_at
                        ),
                        WARNING,
                        TEXT_SECONDARY,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if action_button(ui, "tr_cp_clear", !busy, ButtonVariant::Ghost, "초기화")
                            .clicked()
                        {
                            actions.push(TranslateAction::ClearCheckpoint);
                        }
                    });
                });
            }

            ui.add_space(14.0);
            hairline_divider(ui);
            ui.add_space(14.0);

            let rem_h = ui.available_height();
            let editor_h = (rem_h - 110.0).max(72.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("번역 노트")
                            .font(font_medium(13.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("고유명사, 말투 규칙")
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if state.is_extracting_nouns {
                        if action_button(
                            ui,
                            "tr_extract_stop",
                            true,
                            ButtonVariant::Danger,
                            "추출 중지",
                        )
                        .clicked()
                        {
                            actions.push(TranslateAction::StopNounExtraction);
                        }
                    } else if action_button(
                        ui,
                        "tr_extract",
                        !busy && state.selected_file.is_some() && state.backend_ready,
                        ButtonVariant::Secondary,
                        "고유명사 추출",
                    )
                    .clicked()
                    {
                        actions.push(TranslateAction::ExtractNouns);
                    }
                });
            });
            ui.add_space(6.0);

            // Compact inline style & narration tone bar
            ui.horizontal(|ui| {
                ui.set_height(26.0);
                ui.label(RichText::new("문체").size(12.0).color(TEXT_SECONDARY));
                ui.add_space(4.0);
                for preset in [
                    StylePreset::Standard,
                    StylePreset::LightNovel,
                    StylePreset::Literary,
                    StylePreset::Literal,
                    StylePreset::Custom,
                ] {
                    let active = state.config.style.preset == preset;
                    let font_id = if active {
                        font_medium(12.0)
                    } else {
                        egui::FontId::proportional(12.0)
                    };
                    let fg = if busy {
                        TEXT_DISABLED
                    } else if active {
                        TEXT_PRIMARY
                    } else {
                        TEXT_MUTED
                    };
                    let lbl = preset.short_label();
                    let g = ui.painter().layout_no_wrap(lbl.to_string(), font_id.clone(), fg);
                    let (r, mut resp) = ui.allocate_exact_size(
                        Vec2::new(g.size().x + 6.0, 22.0),
                        if busy { Sense::hover() } else { Sense::click() },
                    );
                    if !busy && resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let draw_fg = if !busy && resp.hovered() && !active {
                        TEXT_SECONDARY
                    } else {
                        fg
                    };
                    ui.painter().text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        lbl,
                        font_id,
                        draw_fg,
                    );
                    if active {
                        ui.painter().line_segment(
                            [
                                Pos2::new(r.left() + 2.0, r.bottom() - 1.0),
                                Pos2::new(r.right() - 2.0, r.bottom() - 1.0),
                            ],
                            Stroke::new(1.5_f32, if busy { TEXT_DISABLED } else { ACCENT }),
                        );
                    }
                    resp = resp.on_hover_text(format!("{}: {}", preset.label(), preset.description()));
                    if !busy && resp.clicked() && !active {
                        state.config.style.preset = preset;
                        actions.push(TranslateAction::ConfigChanged);
                    }
                    ui.add_space(2.0);
                }

                let tone_disabled = busy || state.config.style.preset == StylePreset::Custom;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for tone in [
                        NarrationTone::Formal,
                        NarrationTone::Polite,
                        NarrationTone::Plain,
                    ] {
                        let active = state.config.style.narration_tone == tone;
                        let font_id = if active && !tone_disabled {
                            font_medium(12.0)
                        } else {
                            egui::FontId::proportional(12.0)
                        };
                        let fg = if tone_disabled {
                            TEXT_DISABLED
                        } else if active {
                            TEXT_PRIMARY
                        } else {
                            TEXT_MUTED
                        };
                        let lbl = tone.label();
                        let g = ui.painter().layout_no_wrap(lbl.to_string(), font_id.clone(), fg);
                        let (r, mut resp) = ui.allocate_exact_size(
                            Vec2::new(g.size().x + 6.0, 22.0),
                            if tone_disabled {
                                Sense::hover()
                            } else {
                                Sense::click()
                            },
                        );
                        if !tone_disabled && resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let draw_fg = if !tone_disabled && resp.hovered() && !active {
                            TEXT_SECONDARY
                        } else {
                            fg
                        };
                        ui.painter().text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            lbl,
                            font_id,
                            draw_fg,
                        );
                        if active && !tone_disabled {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(r.left() + 2.0, r.bottom() - 1.0),
                                    Pos2::new(r.right() - 2.0, r.bottom() - 1.0),
                                ],
                                Stroke::new(1.5_f32, ACCENT),
                            );
                        }
                        resp = resp.on_hover_text(tone.sample());
                        if !tone_disabled && resp.clicked() && !active {
                            state.config.style.narration_tone = tone;
                            actions.push(TranslateAction::ConfigChanged);
                        }
                        ui.add_space(2.0);
                    }
                });
            });
            ui.add_space(6.0);

            Frame::new()
                .fill(if !busy { BG_INPUT } else { BG_DISABLED })
                .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("tr_note_scroll")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .max_height(editor_h)
                        .min_scrolled_height(editor_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let inner_w = ui.available_width();
                            let resp = ui.add_enabled(
                                !busy,
                                TextEdit::multiline(&mut state.config.user_note)
                                    .frame(false)
                                    .hint_text("예) かぐや -> 가구야")
                                    .desired_width(f32::INFINITY)
                                    .min_size(Vec2::new(inner_w, editor_h)),
                            );
                            if resp.changed() {
                                actions.push(TranslateAction::ConfigChanged);
                            }
                        });
                });
        });

    actions
}

fn format_file_size(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.2} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
