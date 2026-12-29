use crate::ai::translator::save_doc_checkpoint;
use crate::models::{ChapterElement, EpubDocument, SentenceStatus};
use crate::ui::theme::{
    action_button, action_button_sized, font_jp, font_medium, lerp_color, paint_svg_in_rect,
    segmented_control, singleline_input, ButtonVariant, IconKind, ACCENT, BG_BASE, BG_CARD,
    BG_CHROME, BG_RAISED, BORDER_STRONG, ERROR, ERROR_TINT, HAIRLINE_SOLID, RADIUS_PILL, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::{
    Color32, ColorImage, CornerRadius, CursorIcon, Frame, Id, Key, Margin, Modifiers, Pos2,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui,
    Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectEditSource {
    Translate,
    Edit,
}

#[derive(Clone)]
enum DirectRow {
    Sentence {
        sent_id: String,
        orig: String,
        trans: String,
        status: SentenceStatus,
        edited_by_user: bool,
    },
    Image {
        chapter_idx: usize,
        el_idx: usize,
        cache_key: String,
        dims: (u32, u32),
    },
}

pub struct DirectEditState {
    pub is_open: bool,
    pub source: DirectEditSource,
    pub selected_chapter_idx: usize,
    pub only_failures: bool,
    pub search_query: String,
    pub editing_sent_id: Option<String>,
    pub editing_buffer: String,
    pub focus_edit_pending: bool,
    pub scroll_to_row_idx: Option<usize>,
    pub scroll_to_sent_id: Option<String>,
    pub pending_jump_pos: Option<(String, String)>,
    pub failed_jump_cursor: usize,
    pub highlight_sent: Option<(String, Instant)>,
    pub copied_sent: Option<(String, Instant)>,
    pub row_heights: HashMap<(String, usize), f32>,
    pub layout_sig_w: u32,
    pub image_dims: HashMap<String, (u32, u32)>,
    pub image_textures: HashMap<String, TextureHandle>,
}

impl Default for DirectEditState {
    fn default() -> Self {
        Self {
            is_open: false,
            source: DirectEditSource::Translate,
            selected_chapter_idx: 0,
            only_failures: false,
            search_query: String::new(),
            editing_sent_id: None,
            editing_buffer: String::new(),
            focus_edit_pending: false,
            scroll_to_row_idx: None,
            scroll_to_sent_id: None,
            pending_jump_pos: None,
            failed_jump_cursor: 0,
            highlight_sent: None,
            copied_sent: None,
            row_heights: HashMap::new(),
            layout_sig_w: 0,
            image_dims: HashMap::new(),
            image_textures: HashMap::new(),
        }
    }
}

pub fn show_direct_edit_viewport(
    ctx: &egui::Context,
    state: &mut DirectEditState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    checkpoint_source: Option<&PathBuf>,
    last_translated_pos: Option<&(String, String)>,
    pending_manual_pos: Option<&(String, String)>,
) {
    if !state.is_open {
        return;
    }

    let vp_id = ViewportId::from_hash_of("epub_translator_direct_edit");
    let builder = ViewportBuilder::default()
        .with_title("직접 편집")
        .with_inner_size([1300.0, 760.0])
        .with_min_inner_size([960.0, 580.0])
        .with_decorations(false)
        .with_icon(crate::build_app_icon());

    ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _class| {
        if vp_ctx.input(|i| i.viewport().close_requested()) {
            state.is_open = false;
            return;
        }

        let (
            chapters_meta,
            current_filename,
            rows,
            chapter_fail_count,
            total_done,
            total_all,
            total_fail,
            translating_target,
            has_failed_cycle,
        ) = {
            let doc = doc_lock.read().unwrap();
            let total_done = doc.completed_sentences();
            let total_all = doc.total_sentences();
            let total_fail = doc.failed_sentences();

            if let Some((jump_fname, jump_sid)) = state.pending_jump_pos.take() {
                if let Some(ch_idx) = doc.chapters.iter().position(|c| c.filename == jump_fname) {
                    state.selected_chapter_idx = ch_idx;
                    state.only_failures = false;
                    state.search_query.clear();
                    state.editing_sent_id = None;
                    state.scroll_to_sent_id = Some(jump_sid);
                }
            }

            let all_failed_targets: Vec<(usize, String)> = doc
                .chapters
                .iter()
                .enumerate()
                .flat_map(|(ch_idx, ch)| {
                    ch.elements.iter().flat_map(move |el| match el {
                        ChapterElement::Text(p) => p
                            .sentences
                            .iter()
                            .filter(|s| s.status == SentenceStatus::Failed)
                            .map(move |s| (ch_idx, s.sent_id.clone()))
                            .collect::<Vec<_>>(),
                        ChapterElement::Image { .. } => Vec::new(),
                    })
                })
                .collect();

            let manual_target = pending_manual_pos.and_then(|(fname, sid)| {
                doc.chapters
                    .iter()
                    .position(|c| c.filename == *fname)
                    .map(|ch_idx| (ch_idx, sid.clone()))
            });
            let failed_cycle = manual_target.is_none() && !all_failed_targets.is_empty();

            let target_pos: Option<(usize, String)> = manual_target
                .or_else(|| {
                    if !all_failed_targets.is_empty() {
                        Some(
                            all_failed_targets
                                [state.failed_jump_cursor % all_failed_targets.len()]
                            .clone(),
                        )
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    last_translated_pos.and_then(|(fname, sid)| {
                        doc.chapters
                            .iter()
                            .position(|c| c.filename == *fname)
                            .map(|ch_idx| (ch_idx, sid.clone()))
                    })
                })
                .or_else(|| {
                    doc.chapters.iter().enumerate().rev().find_map(|(ch_idx, ch)| {
                        ch.elements.iter().rev().find_map(|el| match el {
                            ChapterElement::Text(p) => p
                                .sentences
                                .iter()
                                .rev()
                                .find(|s| s.status == SentenceStatus::Completed)
                                .map(|s| (ch_idx, s.sent_id.clone())),
                            ChapterElement::Image { .. } => None,
                        })
                    })
                });
            let meta: Vec<(String, usize)> = doc
                .chapters
                .iter()
                .map(|ch| {
                    let fails = ch
                        .elements
                        .iter()
                        .filter_map(|el| match el {
                            ChapterElement::Text(p) => Some(p.sentences.iter()),
                            ChapterElement::Image { .. } => None,
                        })
                        .flatten()
                        .filter(|s| s.status == SentenceStatus::Failed)
                        .count();
                    (ch.filename.clone(), fails)
                })
                .collect();

            if state.selected_chapter_idx >= meta.len() && !meta.is_empty() {
                state.selected_chapter_idx = 0;
            }

            let mut cur_rows = Vec::new();
            let mut cur_fname = String::new();
            let mut cur_fails = 0usize;

            if let Some(ch) = doc.chapters.get(state.selected_chapter_idx) {
                cur_fname = ch.filename.clone();
                cur_fails = meta
                    .get(state.selected_chapter_idx)
                    .map(|(_, f)| *f)
                    .unwrap_or(0);

                let ch_idx = state.selected_chapter_idx;
                let q = state.search_query.trim().to_ascii_lowercase();
                for (el_idx, el) in ch.elements.iter().enumerate() {
                    match el {
                        ChapterElement::Image { src_path, bytes, .. } => {
                            if !state.only_failures && q.is_empty() {
                                let cache_key = format!("{}:{}:{}", ch.filename, el_idx, src_path);
                                let dims = *state
                                    .image_dims
                                    .entry(cache_key.clone())
                                    .or_insert_with(|| probe_image_dims(bytes));
                                cur_rows.push(DirectRow::Image {
                                    chapter_idx: ch_idx,
                                    el_idx,
                                    cache_key,
                                    dims,
                                });
                            }
                        }
                        ChapterElement::Text(p) => {
                            for s in &p.sentences {
                                if state.only_failures && s.status != SentenceStatus::Failed {
                                    continue;
                                }
                                if !q.is_empty() {
                                    let in_orig = s.orig_display.to_ascii_lowercase().contains(&q);
                                    let in_trans = s.trans.to_ascii_lowercase().contains(&q);
                                    if !in_orig && !in_trans {
                                        continue;
                                    }
                                }
                                cur_rows.push(DirectRow::Sentence {
                                    sent_id: s.sent_id.clone(),
                                    orig: s.orig_display.clone(),
                                    trans: s.trans.clone(),
                                    status: s.status,
                                    edited_by_user: s.edited_by_user,
                                });
                            }
                        }
                    }
                }
            }
            (
                meta,
                cur_fname,
                cur_rows,
                cur_fails,
                total_done,
                total_all,
                total_fail,
                target_pos,
                failed_cycle,
            )
        };

        if let Some(target_sid) = state.scroll_to_sent_id.take() {
            if let Some(target_idx) = rows.iter().position(|r| {
                matches!(r, DirectRow::Sentence { sent_id, .. } if sent_id == &target_sid)
            }) {
                state.scroll_to_row_idx = Some(target_idx);
                state.highlight_sent = Some((target_sid, Instant::now()));
            }
        }

        let mut pending_save: Option<(String, String)> = None;

        // 1. Custom Frameless Warm Charcoal Titlebar (38px)
        egui::TopBottomPanel::top("de_titlebar")
            .exact_height(38.0)
            .frame(
                Frame::new()
                    .fill(BG_CHROME)
                    .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                    .inner_margin(Margin::symmetric(12, 5)),
            )
            .show(vp_ctx, |ui| {
                ui.horizontal(|ui| {
                    let (mark_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    paint_svg_in_rect(ui, mark_rect, IconKind::BookMark, 16.0, ACCENT);
                    ui.label(
                        RichText::new("직접 편집")
                            .font(font_medium(13.0))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!("{total_done}/{total_all} · 실패 {total_fail}"))
                            .monospace()
                            .size(11.5)
                            .color(if total_fail > 0 { ERROR } else { TEXT_MUTED }),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Close
                        let (close_rect, close_resp) =
                            ui.allocate_exact_size(Vec2::new(30.0, 24.0), Sense::click());
                        if close_resp.hovered() {
                            vp_ctx.set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let close_t = vp_ctx.animate_bool_with_time(
                            Id::new("de_close_h"),
                            close_resp.hovered(),
                            0.10,
                        );
                        ui.painter().rect_filled(
                            close_rect,
                            CornerRadius::same(RADIUS_PILL),
                            lerp_color(
                                Color32::TRANSPARENT,
                                Color32::from_rgb(0xB8, 0x3B, 0x3B),
                                close_t,
                            ),
                        );
                        paint_svg_in_rect(
                            ui,
                            close_rect,
                            IconKind::Close,
                            12.0,
                            lerp_color(TEXT_SECONDARY, Color32::WHITE, close_t),
                        );
                        if close_resp.clicked() {
                            state.is_open = false;
                        }

                        // Maximize toggle
                        let is_max = vp_ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        let (max_rect, max_resp) =
                            ui.allocate_exact_size(Vec2::new(28.0, 24.0), Sense::click());
                        if max_resp.hovered() {
                            vp_ctx.set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let max_t = vp_ctx.animate_bool_with_time(
                            Id::new("de_max_h"),
                            max_resp.hovered(),
                            0.10,
                        );
                        ui.painter().rect_filled(
                            max_rect,
                            CornerRadius::same(RADIUS_PILL),
                            lerp_color(Color32::TRANSPARENT, BG_RAISED, max_t),
                        );
                        paint_svg_in_rect(
                            ui,
                            max_rect,
                            IconKind::Maximize,
                            12.0,
                            lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, max_t),
                        );
                        if max_resp.clicked() {
                            vp_ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
                        }

                        // Minimize
                        let (min_rect, min_resp) =
                            ui.allocate_exact_size(Vec2::new(28.0, 24.0), Sense::click());
                        if min_resp.hovered() {
                            vp_ctx.set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let min_t = vp_ctx.animate_bool_with_time(
                            Id::new("de_min_h"),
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
                            12.0,
                            lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, min_t),
                        );
                        if min_resp.clicked() {
                            vp_ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                        }

                        let drag_w = ui.available_width().max(20.0);
                        let (_drag_rect, drag_resp) = ui.allocate_exact_size(
                            Vec2::new(drag_w, 24.0),
                            Sense::click_and_drag(),
                        );
                        if drag_resp.drag_started() || drag_resp.is_pointer_button_down_on() {
                            vp_ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    });
                });
            });

        // 2. Left Chapter Sidebar with Pinned Non-Clipping Footer
        egui::SidePanel::left("de_chapters_panel")
            .resizable(false)
            .exact_width(236.0)
            .frame(
                Frame::new()
                    .fill(BG_CHROME)
                    .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                    .inner_margin(Margin::same(12)),
            )
            .show(vp_ctx, |ui| {
                egui::TopBottomPanel::top("de_sidebar_header")
                    .frame(
                        Frame::new()
                            .fill(BG_CHROME)
                            .inner_margin(Margin {
                                top: 0,
                                bottom: 8,
                                left: 0,
                                right: 0,
                            }),
                    )
                    .show_separator_line(false)
                    .show_inside(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("챕터")
                                    .font(font_medium(13.0))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{}", chapters_meta.len()))
                                        .monospace()
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                );
                            });
                        });
                    });

                egui::TopBottomPanel::bottom("de_sidebar_footer")
                    .frame(
                        Frame::new()
                            .fill(BG_CHROME)
                            .inner_margin(Margin {
                                top: 6,
                                bottom: 0,
                                left: 0,
                                right: 0,
                            }),
                    )
                    .show_separator_line(false)
                    .show_inside(ui, |ui| {
                        ui.separator();
                        ui.add_space(6.0);
                        if action_button_sized(
                            ui,
                            "de_goto_translating",
                            translating_target.is_some(),
                            ButtonVariant::Secondary,
                            "번역 위치로 이동",
                            ui.available_width(),
                        )
                        .on_hover_text("수동·수정 필요 문장 또는 현재 번역 위치로 이동")
                        .clicked()
                        {
                            if let Some((ch_idx, sid)) = translating_target.clone() {
                                if has_failed_cycle {
                                    state.failed_jump_cursor =
                                        state.failed_jump_cursor.wrapping_add(1);
                                }
                                state.selected_chapter_idx = ch_idx;
                                state.only_failures = false;
                                state.search_query.clear();
                                state.editing_sent_id = None;
                                state.scroll_to_sent_id = Some(sid);
                                vp_ctx.request_repaint();
                            }
                        }
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("현재 챕터 실패 {chapter_fail_count}개"))
                                .size(11.5)
                                .color(if chapter_fail_count > 0 {
                                    ERROR
                                } else {
                                    TEXT_MUTED
                                }),
                        );
                        ui.add_space(6.0);
                        if action_button_sized(
                            ui,
                            "de_goto_fail",
                            chapter_fail_count > 0,
                            ButtonVariant::Danger,
                            "실패 위치로 이동",
                            ui.available_width(),
                        )
                        .clicked()
                        {
                            if let Some(target_idx) = rows.iter().position(|r| {
                                matches!(
                                    r,
                                    DirectRow::Sentence {
                                        status: SentenceStatus::Failed,
                                        ..
                                    }
                                )
                            }) {
                                state.scroll_to_row_idx = Some(target_idx);
                                if let DirectRow::Sentence { sent_id, .. } = &rows[target_idx] {
                                    state.highlight_sent = Some((sent_id.clone(), Instant::now()));
                                }
                            }
                        }
                    });

                egui::CentralPanel::default()
                    .frame(Frame::new().fill(BG_CHROME).inner_margin(Margin::ZERO))
                    .show_inside(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("de_chapter_scroll")
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (idx, (fname, fail_cnt)) in chapters_meta.iter().enumerate() {
                                    let short = fname.rsplit('/').next().unwrap_or(fname);
                                    let selected = idx == state.selected_chapter_idx;

                                    let resp = Frame::new()
                                        .fill(if selected {
                                            BG_RAISED
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .corner_radius(CornerRadius::same(RADIUS_PILL))
                                        .inner_margin(Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                if *fail_cnt > 0 {
                                                    let (dot_rect, _) = ui.allocate_exact_size(
                                                        Vec2::splat(8.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(
                                                        dot_rect.center(),
                                                        3.0,
                                                        ERROR,
                                                    );
                                                }
                                                let label_color = if *fail_cnt > 0 {
                                                    ERROR
                                                } else if selected {
                                                    TEXT_PRIMARY
                                                } else {
                                                    TEXT_SECONDARY
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(short)
                                                            .font(if selected {
                                                                font_medium(12.5)
                                                            } else {
                                                                egui::FontId::proportional(12.5)
                                                            })
                                                            .color(label_color),
                                                    )
                                                    .truncate(),
                                                );
                                                if *fail_cnt > 0 {
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "{fail_cnt}"
                                                                ))
                                                                .monospace()
                                                                .size(11.0)
                                                                .color(ERROR),
                                                            );
                                                        },
                                                    );
                                                }
                                            });
                                        })
                                        .response
                                        .interact(Sense::click());

                                    if resp.hovered() {
                                        vp_ctx.set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    if resp.clicked() {
                                        state.selected_chapter_idx = idx;
                                        state.editing_sent_id = None;
                                        state.scroll_to_row_idx = Some(0);
                                    }
                                }
                            });
                    });
            });

        // 3. Central Table Editor
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_BASE).inner_margin(Margin::same(16)))
            .show(vp_ctx, |ui| {
                // Toolbar (clean alignment, non-overlapping search)
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if current_filename.is_empty() {
                            "선택된 챕터 없음"
                        } else {
                            current_filename.as_str()
                        })
                        .font(font_medium(13.5))
                        .color(TEXT_PRIMARY),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        singleline_input(ui, true, &mut state.search_query, "검색", 190.0);
                        let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_svg_in_rect(ui, icon_r, IconKind::Search, 14.0, TEXT_MUTED);

                        ui.add_space(10.0);
                        ui.allocate_ui(Vec2::new(140.0, 34.0), |ui| {
                            if let Some(new_idx) = segmented_control(
                                ui,
                                "de_filter_seg",
                                true,
                                if state.only_failures { 1 } else { 0 },
                                &["전체", "실패만"],
                            ) {
                                state.only_failures = new_idx == 1;
                            }
                        });
                    });
                });
                ui.add_space(10.0);

                // Table Column Header (Hairline bottom divider)
                ui.columns(2, |cols| {
                    cols[0].label(
                        RichText::new("원문")
                            .font(font_medium(12.0))
                            .color(TEXT_MUTED),
                    );
                    cols[1].horizontal(|ui| {
                        ui.label(
                            RichText::new("번역문")
                                .font(font_medium(12.0))
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new("Enter 저장 · Shift+Enter 줄바꿈 · Esc 취소")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });
                });
                ui.add_space(4.0);
                ui.separator();

                // Zero-drift virtualized table scroll
                let table_w = ui.available_width();
                let table_w_u32 = table_w.round() as u32;
                if state.layout_sig_w != table_w_u32 {
                    state.row_heights.clear();
                    state.layout_sig_w = table_w_u32;
                }

                let row_heights_est: Vec<f32> = rows
                    .iter()
                    .enumerate()
                    .map(|(row_idx, row)| {
                        state
                            .row_heights
                            .get(&(current_filename.clone(), row_idx))
                            .copied()
                            .unwrap_or_else(|| estimate_direct_row_height(row, table_w))
                    })
                    .collect();

                let mut offsets = Vec::with_capacity(row_heights_est.len() + 1);
                let mut acc = 0.0_f32;
                for &h in &row_heights_est {
                    offsets.push(acc);
                    acc += h;
                }
                offsets.push(acc);

                let avail_scroll_h = ui.available_height().max(120.0);
                let mut scroll_area = ScrollArea::vertical()
                    .id_salt(("de_content_scroll", state.selected_chapter_idx))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .auto_shrink([false, false]);
                if let Some(target_idx) = state.scroll_to_row_idx.take() {
                    if target_idx < rows.len() {
                        let target_y = (offsets[target_idx] - avail_scroll_h * 0.35).max(0.0);
                        scroll_area = scroll_area.vertical_scroll_offset(target_y);
                    }
                }

                scroll_area.show_viewport(ui, |ui, viewport| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let buffer_px = 320.0_f32;
                    let vis_min = (viewport.min.y - buffer_px).max(0.0);
                    let vis_max = viewport.max.y + buffer_px;

                    let first_vis = row_heights_est
                        .iter()
                        .enumerate()
                        .position(|(i, &h)| offsets[i] + h >= vis_min)
                        .unwrap_or(rows.len());
                    let last_vis_excl = row_heights_est
                        .iter()
                        .enumerate()
                        .skip(first_vis)
                        .find(|(i, _)| offsets[*i] > vis_max)
                        .map(|(i, _)| i)
                        .unwrap_or(rows.len());

                    let top_skip_h = offsets.get(first_vis).copied().unwrap_or(0.0);
                    if top_skip_h > 0.0 {
                        ui.allocate_exact_size(Vec2::new(table_w, top_skip_h), Sense::hover());
                    }

                    let mut above_delta = 0.0_f32;
                    for row_idx in first_vis..last_vis_excl {
                        let prev_h = row_heights_est[row_idx];
                        let row_top = offsets[row_idx];
                        let row_resp = render_row_item(
                            vp_ctx,
                            ui,
                            &rows[row_idx],
                            state,
                            doc_lock,
                            &mut pending_save,
                        );
                        let actual_h = row_resp.height();
                        if (actual_h - prev_h).abs() > 0.5 {
                            state
                                .row_heights
                                .insert((current_filename.clone(), row_idx), actual_h);
                            if row_top + prev_h <= viewport.min.y {
                                above_delta += actual_h - prev_h;
                            }
                        }
                    }

                    let rendered_end_y = offsets.get(last_vis_excl).copied().unwrap_or(acc);
                    let bottom_skip_h = (acc - rendered_end_y).max(0.0);
                    if bottom_skip_h > 0.0 {
                        ui.allocate_exact_size(Vec2::new(table_w, bottom_skip_h), Sense::hover());
                    }

                    if above_delta.abs() > 0.5 {
                        ui.scroll_with_delta(Vec2::new(0.0, -above_delta));
                    }
                });
            });

        // Frameless outer border
        let screen_rect = vp_ctx.screen_rect();
        vp_ctx
            .layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                Id::new("de_window_outer_border"),
            ))
            .rect_stroke(
                screen_rect,
                CornerRadius::ZERO,
                Stroke::new(1.0_f32, BORDER_STRONG),
                StrokeKind::Inside,
            );

        if let Some((sent_id, new_text)) = pending_save {
            if !current_filename.is_empty() {
                {
                    let mut doc = doc_lock.write().unwrap();
                    doc.update_sentence(&current_filename, &sent_id, new_text, true);
                }
                if state.source == DirectEditSource::Translate {
                    if let Some(src_path) = checkpoint_source {
                        save_doc_checkpoint(doc_lock, src_path);
                    }
                }
                state.row_heights.retain(|(ch, _), _| ch != &current_filename);
            }
            state.editing_sent_id = None;
            state.editing_buffer.clear();
        }
    });
}

fn render_row_item(
    ctx: &egui::Context,
    ui: &mut Ui,
    row: &DirectRow,
    state: &mut DirectEditState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    pending_save: &mut Option<(String, String)>,
) -> egui::Rect {
    match row {
        DirectRow::Image {
            chapter_idx,
            el_idx,
            cache_key,
            dims,
        } => {
            if !state.image_textures.contains_key(cache_key) {
                let bytes_opt = {
                    let doc = doc_lock.read().unwrap();
                    doc.chapters
                        .get(*chapter_idx)
                        .and_then(|c| c.elements.get(*el_idx))
                        .and_then(|el| match el {
                            ChapterElement::Image { bytes, .. } => Some(bytes.clone()),
                            _ => None,
                        })
                };
                let color_img = bytes_opt
                    .as_deref()
                    .map(decode_image_or_placeholder)
                    .unwrap_or_else(|| ColorImage::new([64, 64], Color32::from_rgb(20, 20, 20)));
                let tex = ctx.load_texture(cache_key.clone(), color_img, TextureOptions::LINEAR);
                state.image_textures.insert(cache_key.clone(), tex);
            }
            let disp_size = scaled_direct_image_size(*dims, ui.available_width());
            let tex_id = state.image_textures.get(cache_key).map(|t| t.id());

            let resp = Frame::new()
                .fill(BG_BASE)
                .inner_margin(Margin::symmetric(8, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.set_width(ui.available_width());
                    if let Some(id) = tex_id {
                        ui.columns(2, |cols| {
                            cols[0].image((id, disp_size));
                            cols[1].image((id, disp_size));
                        });
                    }
                })
                .response;
            ui.painter().line_segment(
                [
                    Pos2::new(resp.rect.left(), resp.rect.bottom()),
                    Pos2::new(resp.rect.right(), resp.rect.bottom()),
                ],
                Stroke::new(1.0_f32, HAIRLINE_SOLID),
            );
            resp.rect
        }
        DirectRow::Sentence {
            sent_id,
            orig,
            trans,
            status,
            edited_by_user,
        } => {
            let is_highlighted = state
                .highlight_sent
                .as_ref()
                .map(|(id, t)| id == sent_id && t.elapsed() < Duration::from_millis(1500))
                .unwrap_or(false);
            let is_editing = state.editing_sent_id.as_deref() == Some(sent_id.as_str());

            let row_rect_id = Id::new(("de_row_rect", sent_id));
            let hovered = ctx
                .data(|d| d.get_temp::<egui::Rect>(row_rect_id))
                .map(|r| ui.rect_contains_pointer(r))
                .unwrap_or(false);
            let hover_t = ctx.animate_bool_with_time(
                Id::new(("de_row_h", sent_id)),
                hovered && !is_editing,
                0.10,
            );

            let bg = if is_highlighted {
                ERROR_TINT
            } else if is_editing {
                BG_CARD
            } else {
                lerp_color(BG_BASE, BG_CARD, hover_t)
            };

            let frame_resp = Frame::new()
                .fill(bg)
                .inner_margin(Margin::symmetric(8, 10))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.set_width(ui.available_width());
                    // Reserve consistent minimum height so hover action slot NEVER changes row height
                    ui.set_min_height(26.0);

                    ui.columns(2, |cols| {
                        // Left column: Original Japanese with unified PretendardJP font
                        cols[0].add(
                            egui::Label::new(
                                RichText::new(orig)
                                    .font(font_jp(13.0))
                                    .color(TEXT_SECONDARY),
                            )
                            .wrap(),
                        );

                        // Right column: Fixed 92px action slot + text area
                        cols[1].horizontal_top(|ui| {
                            let action_slot_w = if is_editing { 112.0 } else { 92.0 };
                            let text_avail = (ui.available_width() - action_slot_w).max(120.0);

                            ui.vertical(|ui| {
                                ui.set_width(text_avail);
                                if is_editing {
                                    let edit_id = Id::new(("de_inline_edit", sent_id));
                                    let has_focus = ctx.memory(|m| m.has_focus(edit_id));
                                    let mut enter_save = false;
                                    let mut esc_cancel = false;
                                    if has_focus {
                                        enter_save = ui.input_mut(|i| {
                                            i.consume_key(Modifiers::NONE, Key::Enter)
                                        });
                                        esc_cancel = ui.input_mut(|i| {
                                            i.consume_key(Modifiers::NONE, Key::Escape)
                                        });
                                    }

                                    let edit_resp = ui.add(
                                        TextEdit::multiline(&mut state.editing_buffer)
                                            .id(edit_id)
                                            .desired_rows(2)
                                            .desired_width(f32::INFINITY)
                                            .frame(true),
                                    );
                                    if state.focus_edit_pending {
                                        edit_resp.request_focus();
                                        state.focus_edit_pending = false;
                                    }

                                    if enter_save {
                                        let trimmed = state.editing_buffer.trim().to_string();
                                        if !trimmed.is_empty() {
                                            *pending_save = Some((sent_id.clone(), trimmed));
                                        }
                                    } else if esc_cancel {
                                        state.editing_sent_id = None;
                                        state.editing_buffer.clear();
                                    }
                                } else {
                                    let (disp_txt, txt_color, is_jp_fallback) = match status {
                                        SentenceStatus::Pending => {
                                            (orig.as_str(), TEXT_MUTED, true)
                                        }
                                        SentenceStatus::Failed => (orig.as_str(), ERROR, true),
                                        SentenceStatus::Completed => {
                                            let c = if *edited_by_user {
                                                SUCCESS
                                            } else {
                                                TEXT_PRIMARY
                                            };
                                            (trans.as_str(), c, false)
                                        }
                                    };
                                    let rt = if is_jp_fallback {
                                        RichText::new(disp_txt).font(font_jp(13.0)).color(txt_color)
                                    } else {
                                        RichText::new(disp_txt).size(13.0).color(txt_color)
                                    };
                                    ui.add(egui::Label::new(rt).wrap());
                                }
                            });

                            // Fixed-height action slot: ALWAYS present (no layout shift on hover!)
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::TOP),
                                |ui| {
                                    if is_editing {
                                        if action_button(
                                            ui,
                                            &format!("de_done_{sent_id}"),
                                            true,
                                            ButtonVariant::Primary,
                                            "완료",
                                        )
                                        .clicked()
                                        {
                                            let trimmed = state.editing_buffer.trim().to_string();
                                            if !trimmed.is_empty() {
                                                *pending_save = Some((sent_id.clone(), trimmed));
                                            }
                                        }
                                        if action_button(
                                            ui,
                                            &format!("de_cancel_{sent_id}"),
                                            true,
                                            ButtonVariant::Ghost,
                                            "취소",
                                        )
                                        .clicked()
                                        {
                                            state.editing_sent_id = None;
                                            state.editing_buffer.clear();
                                        }
                                    } else {
                                        let is_copied = state
                                            .copied_sent
                                            .as_ref()
                                            .map(|(id, t)| {
                                                id == sent_id && t.elapsed() < Duration::from_secs(1)
                                            })
                                            .unwrap_or(false);
                                        let alpha = if is_copied { 1.0 } else { hover_t };
                                        let copy_lbl = if is_copied { "완료" } else { "복사" };

                                        if inline_text_action(
                                            ui,
                                            &format!("de_cp_{sent_id}"),
                                            copy_lbl,
                                            alpha,
                                            if is_copied { SUCCESS } else { TEXT_SECONDARY },
                                        )
                                        .clicked()
                                        {
                                            let txt = match status {
                                                SentenceStatus::Completed => trans.as_str(),
                                                _ => orig.as_str(),
                                            };
                                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                                let _ = cb.set_text(txt.to_string());
                                            }
                                            state.copied_sent =
                                                Some((sent_id.clone(), Instant::now()));
                                        }
                                        if inline_text_action(
                                            ui,
                                            &format!("de_ed_{sent_id}"),
                                            "수정",
                                            hover_t,
                                            TEXT_PRIMARY,
                                        )
                                        .clicked()
                                        {
                                            let init_val = match status {
                                                SentenceStatus::Completed => trans.clone(),
                                                _ => orig.clone(),
                                            };
                                            state.editing_sent_id = Some(sent_id.clone());
                                            state.editing_buffer = init_val;
                                            state.focus_edit_pending = true;
                                        }
                                    }
                                },
                            );
                        });
                    });
                });

            let rect = frame_resp.response.rect;
            ui.painter().line_segment(
                [egui::pos2(rect.left(), rect.bottom()), egui::pos2(rect.right(), rect.bottom())],
                Stroke::new(1.0_f32, HAIRLINE_SOLID),
            );
            ctx.data_mut(|d| d.insert_temp(row_rect_id, rect));
            rect
        }
    }
}

fn inline_text_action(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    alpha: f32,
    base_color: Color32,
) -> egui::Response {
    let size = Vec2::new(40.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if alpha > 0.05 && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if alpha > 0.02 && ui.is_rect_visible(rect) {
        let bg_a = if resp.hovered() {
            (alpha * 255.0) as u8
        } else {
            0
        };
        if bg_a > 0 {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(RADIUS_PILL),
                Color32::from_rgba_unmultiplied(BG_RAISED.r(), BG_RAISED.g(), BG_RAISED.b(), bg_a),
            );
        }
        let fg_a = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
        let fg = Color32::from_rgba_unmultiplied(
            base_color.r(),
            base_color.g(),
            base_color.b(),
            fg_a,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.5),
            fg,
        );
    }
    let _ = id_salt;
    resp
}

fn scaled_direct_image_size(dims: (u32, u32), avail_w: f32) -> Vec2 {
    let w = dims.0.max(1) as f32;
    let h = dims.1.max(1) as f32;
    let max_w = 380.0_f32.min((avail_w * 0.44).max(160.0));
    let scale = if w > max_w { max_w / w } else { 1.0 };
    Vec2::new(w * scale, h * scale)
}

fn estimate_direct_row_height(row: &DirectRow, table_w: f32) -> f32 {
    match row {
        DirectRow::Image { dims, .. } => scaled_direct_image_size(*dims, table_w).y + 20.0,
        DirectRow::Sentence { orig, trans, .. } => {
            let col_w = ((table_w - 24.0) * 0.5).max(120.0);
            let orig_chars_per_line = (col_w / 11.5).max(8.0);
            let trans_w = (col_w - 92.0).max(100.0);
            let trans_chars_per_line = (trans_w / 10.5).max(8.0);
            let orig_lines = (orig.chars().count().max(1) as f32 / orig_chars_per_line).ceil();
            let trans_lines = (trans.chars().count().max(1) as f32 / trans_chars_per_line).ceil();
            let lines = orig_lines.max(trans_lines).max(1.0);
            (lines * 18.0 + 20.0).max(46.0)
        }
    }
}

fn probe_image_dims(bytes: &[u8]) -> (u32, u32) {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((320, 320))
}

fn decode_image_or_placeholder(bytes: &[u8]) -> ColorImage {
    if let Ok(img) = image::load_from_memory(bytes) {
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
    } else {
        ColorImage::new([64, 64], Color32::from_rgb(20, 20, 20))
    }
}
