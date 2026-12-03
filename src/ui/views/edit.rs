use crate::models::{BilingualConfig, BilingualMode};
use crate::ui::theme::{
    action_button, font_medium, section_surface, segmented_control, singleline_input,
    status_dot_label, ButtonVariant, ACCENT, BG_INPUT, HAIRLINE_SOLID, RADIUS_CONTROL, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::{CornerRadius, Frame, Margin, RichText, ScrollArea, Stroke, Ui};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOutputChoice {
    KeepCurrent,
    ApplyStyle,
    StripOriginal,
}

pub struct EditViewState<'a> {
    pub edit_file_path: &'a Option<PathBuf>,
    pub is_loading: bool,
    pub is_saving: bool,
    pub has_loaded_doc: bool,
    pub detected_bilingual: Option<BilingualMode>,
    pub rule_find: &'a mut String,
    pub rule_replace: &'a mut String,
    pub replace_rules: &'a mut Vec<(String, String)>,
    pub output_choice: &'a mut EditOutputChoice,
    pub style_cfg: &'a mut BilingualConfig,
}

pub enum EditAction {
    PickFile,
    LoadFile,
    OpenDirectEdit,
    SaveEdited,
}

pub fn render_edit_view(ui: &mut Ui, state: EditViewState<'_>) -> Vec<EditAction> {
    let mut actions = Vec::new();
    let busy = state.is_loading || state.is_saving;

    ui.label(
        RichText::new("수정")
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(12.0);

    // 1. Target File Surface
    section_surface(ui, "대상 파일", |ui| {
        ui.horizontal(|ui| {
            let label = state
                .edit_file_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "선택된 파일 없음".to_string());
            let color = if state.edit_file_path.is_some() {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            };

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let load_text = if state.is_loading {
                    "불러오는 중..."
                } else if state.has_loaded_doc {
                    "다시 불러오기"
                } else {
                    "불러오기"
                };
                if action_button(
                    ui,
                    "ed_load",
                    !busy && state.edit_file_path.is_some(),
                    if state.has_loaded_doc {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Primary
                    },
                    load_text,
                )
                .clicked()
                {
                    actions.push(EditAction::LoadFile);
                }
                if action_button(ui, "ed_pick", !busy, ButtonVariant::Secondary, "파일 선택")
                    .clicked()
                {
                    actions.push(EditAction::PickFile);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(label).font(font_medium(13.0)).color(color))
                            .truncate(),
                    );
                });
            });
        });

        if state.has_loaded_doc {
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if let Some(mode) = state.detected_bilingual {
                    status_dot_label(
                        ui,
                        &format!("병기 EPUB ({}) · 치환은 번역문에만 적용", mode.label()),
                        ACCENT,
                        TEXT_SECONDARY,
                    );
                } else {
                    status_dot_label(ui, "일반 EPUB 준비됨", SUCCESS, TEXT_SECONDARY);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(
                        ui,
                        "ed_open_de",
                        !busy,
                        ButtonVariant::Secondary,
                        "직접 편집",
                    )
                    .clicked()
                    {
                        actions.push(EditAction::OpenDirectEdit);
                    }
                });
            });
        }
    });

    ui.add_space(12.0);

    // 2. Full-Width Word Replacement Table
    section_surface(ui, "단어 치환 규칙", |ui| {
        ui.horizontal(|ui| {
            let input_w = ((ui.available_width() - 190.0) * 0.5).max(160.0);
            singleline_input(
                ui,
                !busy,
                state.rule_find,
                "기존 단어 (예: 엠마)",
                input_w,
            );
            ui.label(RichText::new("→").color(TEXT_MUTED));
            singleline_input(
                ui,
                !busy,
                state.rule_replace,
                "바꿀 단어 (예: 에마)",
                input_w,
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action_button(
                    ui,
                    "ed_clear_rules",
                    !busy && !state.replace_rules.is_empty(),
                    ButtonVariant::Ghost,
                    "비우기",
                )
                .clicked()
                {
                    state.replace_rules.clear();
                }
                if action_button(
                    ui,
                    "ed_add_rule",
                    !busy && !state.rule_find.trim().is_empty(),
                    ButtonVariant::Secondary,
                    "추가",
                )
                .clicked()
                {
                    let find_s = state.rule_find.trim().to_string();
                    let rep_s = state.rule_replace.trim().to_string();
                    if !find_s.is_empty() {
                        state.replace_rules.push((find_s, rep_s));
                        state.rule_find.clear();
                        state.rule_replace.clear();
                    }
                }
            });
        });

        ui.add_space(10.0);
        Frame::new()
            .fill(BG_INPUT)
            .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
            .corner_radius(CornerRadius::same(RADIUS_CONTROL))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(150.0);
                if state.replace_rules.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(58.0);
                        ui.label(
                            RichText::new("등록된 치환 규칙이 없습니다")
                                .size(12.5)
                                .color(TEXT_MUTED),
                        );
                    });
                } else {
                    let mut remove_idx = None;
                    ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for (idx, (find_s, rep_s)) in state.replace_rules.iter().enumerate() {
                            if idx > 0 {
                                ui.separator();
                            }
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(find_s)
                                        .size(12.5)
                                        .color(TEXT_SECONDARY),
                                );
                                ui.label(RichText::new("→").color(TEXT_MUTED));
                                ui.label(
                                    RichText::new(rep_s)
                                        .font(font_medium(12.5))
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if action_button(
                                            ui,
                                            &format!("ed_del_{idx}"),
                                            !busy,
                                            ButtonVariant::Ghost,
                                            "삭제",
                                        )
                                        .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    },
                                );
                            });
                        }
                    });
                    if let Some(idx) = remove_idx {
                        state.replace_rules.remove(idx);
                    }
                }
            });
    });

    ui.add_space(12.0);

    // 3. Bilingual Output Conversion (only when bilingual EPUB loaded)
    if state.has_loaded_doc && state.detected_bilingual.is_some() {
        section_surface(ui, "병기 저장 방식", |ui| {
            let cur_idx = match state.output_choice {
                EditOutputChoice::KeepCurrent => 0,
                EditOutputChoice::ApplyStyle => 1,
                EditOutputChoice::StripOriginal => 2,
            };
            if let Some(new_idx) = segmented_control(
                ui,
                "ed_save_mode_seg",
                !busy,
                cur_idx,
                &[
                    "현재 병기 유지",
                    "순서·스타일 변경",
                    "원문 제거 (번역문만)",
                ],
            ) {
                *state.output_choice = match new_idx {
                    1 => EditOutputChoice::ApplyStyle,
                    2 => EditOutputChoice::StripOriginal,
                    _ => EditOutputChoice::KeepCurrent,
                };
            }

            if *state.output_choice == EditOutputChoice::ApplyStyle {
                ui.add_space(10.0);
                let style_idx = if state.style_cfg.mode == BilingualMode::OrigAboveTrans {
                    1
                } else {
                    0
                };
                if let Some(new_s) = segmented_control(
                    ui,
                    "ed_order_seg",
                    !busy,
                    style_idx,
                    &["번역문 위 · 원문 아래", "원문 위 · 번역문 아래"],
                ) {
                    state.style_cfg.mode = if new_s == 1 {
                        BilingualMode::OrigAboveTrans
                    } else {
                        BilingualMode::TransAboveOrig
                    };
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("원문 크기").size(12.5).color(TEXT_SECONDARY));
                    ui.add(
                        egui::Slider::new(&mut state.style_cfg.orig_font_size_em, 0.70..=1.00)
                            .fixed_decimals(2)
                            .suffix("em"),
                    );
                });
            }
        });
        ui.add_space(12.0);
    }

    // 4. Primary Save CTA
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let save_label = if state.is_saving {
                "저장 중..."
            } else {
                "저장하기"
            };
            if action_button(
                ui,
                "ed_save",
                state.has_loaded_doc && !busy,
                ButtonVariant::Primary,
                save_label,
            )
            .clicked()
            {
                actions.push(EditAction::SaveEdited);
            }
        });
    });

    actions
}
