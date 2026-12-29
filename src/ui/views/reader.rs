use crate::ai::translator::save_doc_checkpoint;
use crate::epub::parser::strip_html_tags;
use crate::models::{ChapterElement, EpubDocument, SentenceStatus};
use crate::ui::theme::{
    action_button, action_button_sized, font_jp, font_medium, icon_button,
    icon_segmented_control, paint_svg_in_rect, segmented_control, toggle_switch, ButtonVariant,
    IconKind, ACCENT, BG_BASE, BG_CARD, BG_CHROME, BG_RAISED, BORDER_STRONG, CONTROL_HEIGHT, ERROR,
    HAIRLINE_SOLID, ICON_BTN_SIZE, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Margin,
    Modifiers, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    TextureHandle, TextureOptions, Ui, UiBuilder, Vec2,
};
use std::collections::HashMap;
use std::io::Cursor;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderMode {
    #[default]
    ContinuousScroll,
    PageFlip,
}

#[derive(Debug, Clone)]
pub struct ImageLightboxState {
    pub cache_key: String,
    pub chapter_idx: usize,
    pub el_idx: usize,
    pub zoom: f32,
    pub pan: Vec2,
}

#[derive(Debug, Clone)]
pub struct ReaderContextMenu {
    pub pos: Pos2,
    pub chapter_filename: String,
    pub sent_id: String,
    pub current_text: String,
}

pub struct ReaderState {
    pub mode: ReaderMode,
    pub is_fullscreen: bool,
    pub show_bilingual: bool,
    pub font_size: f32,
    pub line_height: f32,
    pub paragraph_spacing: f32,
    pub spread_zero_one: bool,
    pub spread_rtl: bool,
    pub settings_popover_open: bool,
    pub lightbox: Option<ImageLightboxState>,
    pub selected_chapter_idx: usize,
    pub current_page_idx: usize,
    pub pending_scroll_to_chapter: Option<usize>,
    pub pending_scroll_to_item: Option<(usize, usize)>,
    pub pending_page_item: Option<usize>,
    pub pending_page_tail: bool,
    pub wheel_accum: f32,
    pub last_wheel_flip: Option<std::time::Instant>,
    pub last_wheel_input: Option<std::time::Instant>,
    pub editing_sent_id: Option<(String, String)>,
    pub editing_buffer: String,
    pub focus_edit_pending: bool,
    pub context_menu: Option<ReaderContextMenu>,
    pub pending_jump_pos: Option<(String, String)>,
    pub failed_jump_cursor: usize,
    pub row_heights: HashMap<(usize, usize), f32>,
    pub layout_sig: (u32, u32, u32, bool, u32),
    pub image_dims: HashMap<String, (u32, u32)>,
    pub image_textures: HashMap<String, TextureHandle>,
    pub content_version: u64,
}

impl Default for ReaderState {
    fn default() -> Self {
        Self {
            mode: ReaderMode::ContinuousScroll,
            is_fullscreen: false,
            show_bilingual: true,
            font_size: 16.0,
            line_height: 1.68,
            paragraph_spacing: 16.0,
            spread_zero_one: false,
            spread_rtl: false,
            settings_popover_open: false,
            lightbox: None,
            selected_chapter_idx: 0,
            current_page_idx: 0,
            pending_scroll_to_chapter: None,
            pending_scroll_to_item: None,
            pending_page_item: None,
            pending_page_tail: false,
            wheel_accum: 0.0,
            last_wheel_flip: None,
            last_wheel_input: None,
            editing_sent_id: None,
            editing_buffer: String::new(),
            focus_edit_pending: false,
            context_menu: None,
            pending_jump_pos: None,
            failed_jump_cursor: 0,
            row_heights: HashMap::new(),
            layout_sig: (160, 168, 160, true, 660),
            image_dims: HashMap::new(),
            image_textures: HashMap::new(),
            content_version: 0,
        }
    }
}

impl ReaderState {
    pub fn apply_saved_prefs(
        &mut self,
        font_size: f32,
        line_height: f32,
        paragraph_spacing: f32,
        spread_zero_one: bool,
        spread_rtl: bool,
    ) {
        self.font_size = font_size.clamp(13.0, 24.0);
        self.line_height = line_height.clamp(1.25, 2.30);
        self.paragraph_spacing = paragraph_spacing.clamp(6.0, 40.0);
        self.spread_zero_one = spread_zero_one;
        self.spread_rtl = spread_rtl;
    }

    pub fn reset_for_new_doc(&mut self) {
        self.selected_chapter_idx = 0;
        self.current_page_idx = 0;
        self.pending_scroll_to_chapter = Some(0);
        self.pending_scroll_to_item = None;
        self.pending_page_item = None;
        self.pending_page_tail = false;
        self.wheel_accum = 0.0;
        self.last_wheel_flip = None;
        self.last_wheel_input = None;
        self.editing_sent_id = None;
        self.editing_buffer.clear();
        self.context_menu = None;
        self.pending_jump_pos = None;
        self.failed_jump_cursor = 0;
        self.lightbox = None;
        self.row_heights.clear();
        self.image_dims.clear();
        self.image_textures.clear();
        self.content_version = self.content_version.wrapping_add(1);
    }

    pub fn invalidate_chapter_heights(&mut self, chapter_idx: usize) {
        self.row_heights.retain(|(ch, _), _| *ch != chapter_idx);
        self.content_version = self.content_version.wrapping_add(1);
    }
}

pub enum ReaderAction {
    PickFileToRead,
    ToggleFullscreen,
    PreferencesChanged,
    RetranslateSentence { filename: String, sent_id: String },
}

#[derive(Clone)]
struct ReaderSentence {
    sent_id: String,
    orig_display: String,
    trans: String,
    status: SentenceStatus,
}

#[derive(Clone)]
enum FlatItem {
    ChapterDivider {
        chapter_idx: usize,
        short_title: String,
    },
    Paragraph {
        chapter_idx: usize,
        chapter_filename: String,
        item_idx: usize,
        orig_display: String,
        sentences: Vec<ReaderSentence>,
    },
    Image {
        chapter_idx: usize,
        el_idx: usize,
        item_idx: usize,
        cache_key: String,
        dims: (u32, u32),
    },
}

impl FlatItem {
    fn key(&self) -> (usize, usize) {
        match self {
            FlatItem::ChapterDivider { chapter_idx, .. } => (*chapter_idx, usize::MAX),
            FlatItem::Paragraph {
                chapter_idx,
                item_idx,
                ..
            }
            | FlatItem::Image {
                chapter_idx,
                item_idx,
                ..
            } => (*chapter_idx, *item_idx),
        }
    }

    fn chapter_idx(&self) -> usize {
        match self {
            FlatItem::ChapterDivider { chapter_idx, .. }
            | FlatItem::Paragraph { chapter_idx, .. }
            | FlatItem::Image { chapter_idx, .. } => *chapter_idx,
        }
    }
}

pub fn render_reader_view(
    ui: &mut Ui,
    state: &mut ReaderState,
    active_doc: Option<&Arc<RwLock<EpubDocument>>>,
    checkpoint_source: Option<&PathBuf>,
    is_translating: bool,
    tok_per_sec: Option<f32>,
    retranslating_sent: Option<&(String, String)>,
    backend_ready: bool,
    last_translated_pos: Option<&(String, String)>,
    pending_manual_pos: Option<&(String, String)>,
) -> Vec<ReaderAction> {
    let mut actions = Vec::new();

    let Some(doc_lock) = active_doc else {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.30);
            ui.label(
                RichText::new("열린 책이 없습니다")
                    .font(font_medium(18.0))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "번역을 시작하면 실시간으로 이곳에서 읽거나, 기존 EPUB 파일을 바로 열어 감상할 수 있습니다.",
                )
                .size(13.0)
                .color(TEXT_SECONDARY),
            );
            ui.add_space(16.0);
            if action_button(ui, "rd_open_empty", true, ButtonVariant::Primary, "EPUB 열기")
                .clicked()
            {
                actions.push(ReaderAction::PickFileToRead);
            }
        });
        return actions;
    };

    // Snapshot metadata & lightweight item descriptors without cloning image bytes
    let (book_title, chapter_names, flat_items, done_cnt, total_cnt) = {
        let doc = doc_lock.read().unwrap();
        let title = doc
            .source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("EPUB")
            .to_string();
        let names: Vec<String> = doc.chapters.iter().map(|c| c.filename.clone()).collect();
        if state.selected_chapter_idx >= names.len() && !names.is_empty() {
            state.selected_chapter_idx = 0;
        }
        let done_cnt = doc.completed_sentences();
        let total_cnt = doc.total_sentences();

        let mut flat = Vec::new();
        for (ch_idx, ch) in doc.chapters.iter().enumerate() {
            let short = ch
                .filename
                .rsplit('/')
                .next()
                .unwrap_or(&ch.filename)
                .to_string();
            flat.push(FlatItem::ChapterDivider {
                chapter_idx: ch_idx,
                short_title: short,
            });
            let mut item_idx = 0usize;
            for (el_idx, el) in ch.elements.iter().enumerate() {
                match el {
                    ChapterElement::Image { src_path, bytes } => {
                        let cache_key = format!("rd:{}:{}:{}", ch.filename, el_idx, src_path);
                        let dims = *state
                            .image_dims
                            .entry(cache_key.clone())
                            .or_insert_with(|| probe_image_dims(bytes));
                        flat.push(FlatItem::Image {
                            chapter_idx: ch_idx,
                            el_idx,
                            item_idx,
                            cache_key,
                            dims,
                        });
                        item_idx += 1;
                    }
                    ChapterElement::Text(p) => {
                        let sentences: Vec<ReaderSentence> = p
                            .sentences
                            .iter()
                            .map(|s| ReaderSentence {
                                sent_id: s.sent_id.clone(),
                                orig_display: s.orig_display.clone(),
                                trans: strip_html_tags(&s.trans),
                                status: s.status,
                            })
                            .collect();
                        if !sentences.is_empty() {
                            flat.push(FlatItem::Paragraph {
                                chapter_idx: ch_idx,
                                chapter_filename: ch.filename.clone(),
                                item_idx,
                                orig_display: p.orig_display.clone(),
                                sentences,
                            });
                            item_idx += 1;
                        }
                    }
                }
            }
        }
        (title, names, flat, done_cnt, total_cnt)
    };

    let avail_w = ui.available_width();
    let spread_active = state.mode == ReaderMode::PageFlip && state.is_fullscreen && avail_w >= 960.0;
    let col_w = match state.mode {
        ReaderMode::ContinuousScroll => {
            if state.is_fullscreen {
                680.0_f32.min((avail_w - 48.0).max(320.0))
            } else {
                660.0_f32.min((avail_w - 32.0).max(320.0))
            }
        }
        ReaderMode::PageFlip => {
            if spread_active {
                let margin_w = (avail_w * 0.11).clamp(72.0, 160.0);
                let spread_w = (avail_w - margin_w * 2.0).max(640.0);
                let gutter_w = 56.0_f32;
                ((spread_w - gutter_w) * 0.5).clamp(280.0, 580.0)
            } else {
                640.0_f32.min((avail_w - 180.0).max(320.0))
            }
        }
    };

    let cur_sig = (
        (state.font_size * 10.0).round() as u32,
        (state.line_height * 100.0).round() as u32,
        (state.paragraph_spacing * 10.0).round() as u32,
        state.show_bilingual,
        col_w.round() as u32,
    );
    if state.layout_sig != cur_sig {
        state.row_heights.clear();
        state.layout_sig = cur_sig;
    }

    let scroll_anchor_id = Id::new("rd_top_visible_anchor");
    let page_anchor_id = Id::new("rd_page_top_anchor");
    let mut mode_switched: Option<ReaderMode> = None;
    let mut settings_btn_rect: Option<Rect> = None;

    let find_item_pos = |fname: &str, sid: &str| -> Option<(usize, usize)> {
        flat_items.iter().find_map(|item| match item {
            FlatItem::Paragraph {
                chapter_idx,
                chapter_filename,
                item_idx,
                sentences,
                ..
            } if chapter_filename == fname && sentences.iter().any(|s| s.sent_id == sid) => {
                Some((*chapter_idx, *item_idx))
            }
            _ => None,
        })
    };

    if let Some((jump_file, jump_sid)) = state.pending_jump_pos.take() {
        if let Some((ch_idx, item_idx)) = find_item_pos(&jump_file, &jump_sid) {
            state.selected_chapter_idx = ch_idx;
            state.editing_sent_id = None;
            state.wheel_accum = 0.0;
            if state.mode == ReaderMode::ContinuousScroll {
                state.pending_scroll_to_item = Some((ch_idx, item_idx));
            } else {
                state.pending_page_item = Some(item_idx);
                state.current_page_idx = 0;
            }
        }
    }

    let failed_targets: Vec<(usize, usize)> = flat_items
        .iter()
        .filter_map(|item| match item {
            FlatItem::Paragraph {
                chapter_idx,
                item_idx,
                sentences,
                ..
            } if sentences.iter().any(|s| s.status == SentenceStatus::Failed) => {
                Some((*chapter_idx, *item_idx))
            }
            _ => None,
        })
        .collect();

    let manual_target = pending_manual_pos.and_then(|(f, sid)| find_item_pos(f, sid));
    let has_failed_cycle = manual_target.is_none() && !failed_targets.is_empty();
    let translating_target: Option<(usize, usize)> = manual_target
        .or_else(|| {
            if !failed_targets.is_empty() {
                Some(failed_targets[state.failed_jump_cursor % failed_targets.len()])
            } else {
                None
            }
        })
        .or_else(|| last_translated_pos.and_then(|(f, sid)| find_item_pos(f, sid)))
        .or_else(|| {
            flat_items.iter().rev().find_map(|item| match item {
                FlatItem::Paragraph {
                    chapter_idx,
                    item_idx,
                    sentences,
                    ..
                } if sentences
                    .iter()
                    .any(|s| s.status == SentenceStatus::Completed) =>
                {
                    Some((*chapter_idx, *item_idx))
                }
                _ => None,
            })
        });

    // 1. Clean Minimal Top Reading Control Bar (CONTROL_HEIGHT = 32px)
    Frame::new()
        .fill(BG_BASE)
        .inner_margin(Margin::symmetric(2, 2))
        .show(ui, |ui| {
            let bar_w = ui.available_width();
            ui.set_width(bar_w);
            let compact_bar = bar_w < 780.0;
            let ultra_compact = bar_w < 640.0;
            let open_label = if compact_bar { "열기" } else { "EPUB 열기" };
            let right_cluster_w = if compact_bar { 206.0_f32 } else { 244.0_f32 };
            let left_budget = (bar_w - right_cluster_w - 8.0).max(160.0);
            let goto_label = if ultra_compact { "위치" } else { "번역 위치" };
            let progress_text = match (is_translating, compact_bar, tok_per_sec) {
                (true, false, Some(tps)) => format!("번역 중 · {done_cnt}/{total_cnt} · {tps:.1} tok/s"),
                (true, false, None) => format!("번역 중 · {done_cnt}/{total_cnt}"),
                (true, true, Some(tps)) => format!("{done_cnt}/{total_cnt} · {tps:.1} t/s"),
                _ => format!("{done_cnt}/{total_cnt}"),
            };
            let left_other_w = 32.0
                + 32.0
                + match (is_translating, compact_bar, tok_per_sec.is_some()) {
                    (true, false, true) => 188.0,
                    (true, false, false) => 112.0,
                    (true, true, true) => 126.0,
                    _ => 70.0,
                }
                + if ultra_compact { 52.0 } else { 76.0 }
                + 34.0;
            let combo_w = (left_budget - left_other_w).clamp(92.0, 230.0);

            ui.horizontal(|ui| {
                ui.set_height(CONTROL_HEIGHT);
                ui.allocate_ui_with_layout(
                    Vec2::new(left_budget, CONTROL_HEIGHT),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        let can_prev = state.selected_chapter_idx > 0;
                        if icon_button(
                            ui,
                            "rd_prev_ch",
                            can_prev,
                            IconKind::ChevronLeft,
                            Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                            "이전 챕터",
                        )
                        .clicked()
                            && can_prev
                        {
                            state.selected_chapter_idx -= 1;
                            state.current_page_idx = 0;
                            state.wheel_accum = 0.0;
                            state.editing_sent_id = None;
                            state.context_menu = None;
                            if state.mode == ReaderMode::ContinuousScroll {
                                state.pending_scroll_to_chapter =
                                    Some(state.selected_chapter_idx);
                            }
                        }

                        let cur_short = chapter_names
                            .get(state.selected_chapter_idx)
                            .map(|f| f.rsplit('/').next().unwrap_or(f.as_str()))
                            .unwrap_or("챕터 없음");
                        let combo_text = if combo_w < 165.0 {
                            cur_short.to_string()
                        } else {
                            format!("{}  ·  {}", book_title, cur_short)
                        };
                        let prev_combo_idx = state.selected_chapter_idx;
                        ui.scope(|ui| {
                            ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
                            egui::ComboBox::from_id_salt("rd_chapter_select")
                                .selected_text(combo_text)
                                .width(combo_w)
                                .show_ui(ui, |ui| {
                                    for (idx, fname) in chapter_names.iter().enumerate() {
                                        let short = fname.rsplit('/').next().unwrap_or(fname.as_str());
                                        ui.selectable_value(
                                            &mut state.selected_chapter_idx,
                                            idx,
                                            short,
                                        );
                                    }
                                });
                        });
                        if state.selected_chapter_idx != prev_combo_idx {
                            state.current_page_idx = 0;
                            state.wheel_accum = 0.0;
                            state.editing_sent_id = None;
                            state.context_menu = None;
                            if state.mode == ReaderMode::ContinuousScroll {
                                state.pending_scroll_to_chapter =
                                    Some(state.selected_chapter_idx);
                            }
                        }

                        let can_next = state.selected_chapter_idx + 1 < chapter_names.len();
                        if icon_button(
                            ui,
                            "rd_next_ch",
                            can_next,
                            IconKind::ChevronRight,
                            Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                            "다음 챕터",
                        )
                        .clicked()
                            && can_next
                        {
                            state.selected_chapter_idx += 1;
                            state.current_page_idx = 0;
                            state.wheel_accum = 0.0;
                            state.editing_sent_id = None;
                            state.context_menu = None;
                            if state.mode == ReaderMode::ContinuousScroll {
                                state.pending_scroll_to_chapter =
                                    Some(state.selected_chapter_idx);
                            }
                        }

                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(progress_text)
                                .size(11.5)
                                .color(if is_translating { ACCENT } else { TEXT_MUTED }),
                        );

                        ui.add_space(4.0);
                        if action_button(
                            ui,
                            "rd_goto_translating",
                            translating_target.is_some(),
                            if is_translating || has_failed_cycle || manual_target.is_some() {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            },
                            goto_label,
                        )
                        .on_hover_text("수동·수정 필요 문장 또는 현재 번역 위치로 이동")
                        .clicked()
                        {
                            if let Some((ch_idx, item_idx)) = translating_target {
                                if has_failed_cycle {
                                    state.failed_jump_cursor =
                                        state.failed_jump_cursor.wrapping_add(1);
                                }
                                state.selected_chapter_idx = ch_idx;
                                state.editing_sent_id = None;
                                state.wheel_accum = 0.0;
                                if state.mode == ReaderMode::ContinuousScroll {
                                    state.pending_scroll_to_item = Some((ch_idx, item_idx));
                                } else {
                                    state.pending_page_item = Some(item_idx);
                                    state.current_page_idx = 0;
                                }
                            }
                        }
                    },
                );

                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(
                        ui,
                        "rd_fullscreen",
                        true,
                        if state.is_fullscreen {
                            IconKind::ExitFullscreen
                        } else {
                            IconKind::Fullscreen
                        },
                        Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                        if state.is_fullscreen {
                            "전체화면 종료 (Esc / F11)"
                        } else {
                            "전체화면 (F11)"
                        },
                    )
                    .clicked()
                    {
                        actions.push(ReaderAction::ToggleFullscreen);
                    }

                    ui.add_space(4.0);
                    if action_button(
                        ui,
                        "rd_open_top",
                        true,
                        ButtonVariant::Secondary,
                        open_label,
                    )
                    .on_hover_text("EPUB 파일 열기")
                    .clicked()
                    {
                        actions.push(ReaderAction::PickFileToRead);
                    }

                    ui.add_space(4.0);
                    let set_resp = icon_button(
                        ui,
                        "rd_settings_popover_btn",
                        true,
                        IconKind::Sliders,
                        Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                        "읽기 설정 (글자·줄간격·문단간격·병기·양면)",
                    );
                    settings_btn_rect = Some(set_resp.rect);
                    if set_resp.clicked() {
                        state.settings_popover_open = !state.settings_popover_open;
                    }

                    ui.add_space(4.0);
                    let mode_idx = match state.mode {
                        ReaderMode::ContinuousScroll => 0,
                        ReaderMode::PageFlip => 1,
                    };
                    if let Some(new_idx) = icon_segmented_control(
                        ui,
                        "rd_mode_svg_seg",
                        mode_idx,
                        &[
                            (IconKind::ScrollMode, "연속 스크롤 모드"),
                            (
                                IconKind::PageMode,
                                "페이지 넘김 모드 (좌·우 여백 클릭 / ← →)",
                            ),
                        ],
                    ) {
                        let new_mode = if new_idx == 1 {
                            ReaderMode::PageFlip
                        } else {
                            ReaderMode::ContinuousScroll
                        };
                        if new_mode != state.mode {
                            mode_switched = Some(new_mode);
                        }
                    }
                });
            });
        });

    if let Some(new_mode) = mode_switched {
        match new_mode {
            ReaderMode::PageFlip => {
                if let Some((ch_idx, item_idx)) =
                    ui.ctx().data(|d| d.get_temp::<(usize, usize)>(scroll_anchor_id))
                {
                    if ch_idx < chapter_names.len() {
                        state.selected_chapter_idx = ch_idx;
                        if item_idx != usize::MAX {
                            state.pending_page_item = Some(item_idx);
                        }
                    }
                }
                state.current_page_idx = 0;
            }
            ReaderMode::ContinuousScroll => {
                if let Some((ch_idx, item_idx)) =
                    ui.ctx().data(|d| d.get_temp::<(usize, usize)>(page_anchor_id))
                {
                    if ch_idx == state.selected_chapter_idx {
                        state.pending_scroll_to_item = Some((ch_idx, item_idx));
                    } else {
                        state.pending_scroll_to_chapter = Some(state.selected_chapter_idx);
                    }
                } else {
                    state.pending_scroll_to_chapter = Some(state.selected_chapter_idx);
                }
            }
        }
        state.mode = new_mode;
        state.wheel_accum = 0.0;
        state.editing_sent_id = None;
        state.context_menu = None;
    }

    ui.add_space(4.0);
    ui.separator();

    let mut pending_save: Option<(String, String, String)> = None;
    let block_reader_keys = state.lightbox.is_some()
        || state.settings_popover_open
        || state.editing_sent_id.is_some()
        || state.context_menu.is_some();

    match state.mode {
        ReaderMode::ContinuousScroll => {
            render_continuous_scroll(
                ui,
                state,
                doc_lock,
                &flat_items,
                col_w,
                scroll_anchor_id,
                retranslating_sent,
                &mut pending_save,
            );
        }
        ReaderMode::PageFlip => {
            render_page_flip(
                ui,
                state,
                doc_lock,
                &chapter_names,
                &flat_items,
                col_w,
                page_anchor_id,
                block_reader_keys,
                retranslating_sent,
                &mut pending_save,
            );
        }
    }

    // 2. Floating Reading Settings Popover
    if state.settings_popover_open {
        render_settings_popover(ui.ctx(), state, settings_btn_rect, &mut actions);
    }

    // 2b. Right-Click Sentence Context Menu (편집 / 재번역)
    if state.context_menu.is_some() {
        render_context_menu(
            ui.ctx(),
            state,
            backend_ready,
            retranslating_sent.is_some(),
            &mut actions,
        );
    }

    // 3. Full-Viewport Image Lightbox
    if state.lightbox.is_some() {
        render_image_lightbox(ui.ctx(), state, doc_lock);
    }

    if let Some((ch_fname, sent_id, new_text)) = pending_save {
        if !ch_fname.is_empty() {
            {
                let mut doc = doc_lock.write().unwrap();
                doc.update_sentence(&ch_fname, &sent_id, new_text, true);
            }
            if let Some(src) = checkpoint_source {
                save_doc_checkpoint(doc_lock, src);
            }
            state.invalidate_chapter_heights(state.selected_chapter_idx);
        }
        state.editing_sent_id = None;
        state.editing_buffer.clear();
    }

    actions
}

fn render_context_menu(
    ctx: &egui::Context,
    state: &mut ReaderState,
    backend_ready: bool,
    is_retranslating_any: bool,
    actions: &mut Vec<ReaderAction>,
) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        state.context_menu = None;
        return;
    }
    let Some(menu) = state.context_menu.clone() else {
        return;
    };
    let menu_w = 140.0_f32;
    let screen = ctx.screen_rect();
    let anchor = Pos2::new(
        menu.pos
            .x
            .clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0)),
        menu.pos
            .y
            .clamp(8.0, (screen.bottom() - 80.0).max(8.0)),
    );

    let area_resp = egui::Area::new(Id::new("rd_sentence_ctx_menu"))
        .order(Order::Foreground)
        .fixed_pos(anchor)
        .constrain(true)
        .interactable(true)
        .show(ctx, |ui| {
            Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .corner_radius(CornerRadius::same(RADIUS_CARD))
                .inner_margin(Margin::same(4))
                .show(ui, |ui| {
                    let row_w = menu_w - 8.0;
                    ui.set_width(row_w);
                    ui.spacing_mut().item_spacing.y = 2.0;

                    let menu_row = |ui: &mut Ui, label: &str, enabled: bool| {
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(row_w, 30.0),
                            if enabled { Sense::click() } else { Sense::hover() },
                        );
                        if enabled && resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(RADIUS_CONTROL),
                                BG_RAISED,
                            );
                        }
                        let fg = if !enabled {
                            TEXT_MUTED
                        } else if resp.hovered() {
                            TEXT_PRIMARY
                        } else {
                            TEXT_SECONDARY
                        };
                        ui.painter().text(
                            Pos2::new(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(12.5),
                            fg,
                        );
                        resp
                    };

                    if menu_row(ui, "편집", true).clicked() {
                        state.editing_sent_id =
                            Some((menu.chapter_filename.clone(), menu.sent_id.clone()));
                        state.editing_buffer = menu.current_text.clone();
                        state.focus_edit_pending = true;
                        state.context_menu = None;
                    }

                    let can_retranslate = backend_ready && !is_retranslating_any;
                    let mut rt_resp = menu_row(ui, "재번역", can_retranslate);
                    if !backend_ready {
                        rt_resp = rt_resp.on_hover_text("설정에서 번역 백엔드를 먼저 준비하세요");
                    } else if is_retranslating_any {
                        rt_resp = rt_resp.on_hover_text("다른 문장 재번역 진행 중");
                    }
                    if can_retranslate && rt_resp.clicked() {
                        actions.push(ReaderAction::RetranslateSentence {
                            filename: menu.chapter_filename.clone(),
                            sent_id: menu.sent_id.clone(),
                        });
                        state.context_menu = None;
                    }
                });
        });

    let clicked_outside = ctx.input(|i| {
        if i.pointer.primary_clicked() || i.pointer.secondary_clicked() {
            if let Some(pos) = i.pointer.interact_pos() {
                return !area_resp.response.rect.contains(pos);
            }
        }
        false
    });
    if clicked_outside {
        state.context_menu = None;
    }
}

fn render_settings_popover(
    ctx: &egui::Context,
    state: &mut ReaderState,
    btn_rect: Option<Rect>,
    actions: &mut Vec<ReaderAction>,
) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        state.settings_popover_open = false;
        return;
    }

    let pop_w = 296.0_f32;
    let screen = ctx.screen_rect();
    let anchor_pos = if let Some(br) = btn_rect {
        Pos2::new(
            (br.right() - pop_w).clamp(12.0, (screen.right() - pop_w - 12.0).max(12.0)),
            br.bottom() + 6.0,
        )
    } else {
        Pos2::new((screen.right() - pop_w - 24.0).max(12.0), 56.0)
    };

    let area_resp = egui::Area::new(Id::new("rd_settings_popover_area"))
        .order(Order::Foreground)
        .fixed_pos(anchor_pos)
        .constrain(true)
        .interactable(true)
        .show(ctx, |ui| {
            Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .corner_radius(CornerRadius::same(RADIUS_CARD))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    let inner_w = pop_w - 28.0;
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    let mut prefs_changed = false;

                    ui.horizontal(|ui| {
                        ui.set_height(24.0);
                        ui.label(
                            RichText::new("읽기 설정")
                                .font(font_medium(13.5))
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if action_button_sized(
                                ui,
                                "rd_pop_reset",
                                true,
                                ButtonVariant::Ghost,
                                "초기화",
                                52.0,
                            )
                            .clicked()
                            {
                                state.font_size = 16.0;
                                state.line_height = 1.68;
                                state.paragraph_spacing = 16.0;
                                state.spread_zero_one = false;
                                state.spread_rtl = false;
                                prefs_changed = true;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    let prev_bi = state.show_bilingual;
                    toggle_switch(
                        ui,
                        "rd_pop_bilingual",
                        true,
                        &mut state.show_bilingual,
                        "원문 병기 표시",
                    );
                    if state.show_bilingual != prev_bi {
                        state.row_heights.clear();
                    }
                    ui.add_space(8.0);

                    // Font size stepper
                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);
                        ui.label(RichText::new("글자 크기").size(12.5).color(TEXT_SECONDARY));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if action_button_sized(
                                ui,
                                "rd_pop_fp",
                                state.font_size < 24.0,
                                ButtonVariant::Secondary,
                                "+",
                                32.0,
                            )
                            .clicked()
                            {
                                state.font_size = (state.font_size + 1.0).min(24.0);
                                prefs_changed = true;
                            }
                            ui.label(
                                RichText::new(format!("{:.0}px", state.font_size))
                                    .size(12.5)
                                    .color(TEXT_PRIMARY),
                            );
                            if action_button_sized(
                                ui,
                                "rd_pop_fm",
                                state.font_size > 13.0,
                                ButtonVariant::Secondary,
                                "-",
                                32.0,
                            )
                            .clicked()
                            {
                                state.font_size = (state.font_size - 1.0).max(13.0);
                                prefs_changed = true;
                            }
                        });
                    });
                    ui.add_space(6.0);

                    // Line height slider
                    ui.horizontal(|ui| {
                        ui.set_height(28.0);
                        ui.spacing_mut().slider_width = 128.0;
                        ui.label(RichText::new("줄 간격").size(12.5).color(TEXT_SECONDARY));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Slider::new(&mut state.line_height, 1.30..=2.20)
                                        .step_by(0.05)
                                        .fixed_decimals(2)
                                        .suffix("x"),
                                )
                                .changed()
                            {
                                prefs_changed = true;
                            }
                        });
                    });
                    ui.add_space(4.0);

                    // Paragraph spacing slider
                    ui.horizontal(|ui| {
                        ui.set_height(28.0);
                        ui.spacing_mut().slider_width = 128.0;
                        ui.label(RichText::new("문단 간격").size(12.5).color(TEXT_SECONDARY));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Slider::new(&mut state.paragraph_spacing, 6.0..=36.0)
                                        .step_by(1.0)
                                        .fixed_decimals(0)
                                        .suffix("px"),
                                )
                                .changed()
                            {
                                prefs_changed = true;
                            }
                        });
                    });

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.label(
                        RichText::new("전체화면 양면 보기")
                            .font(font_medium(12.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);

                    ui.label(RichText::new("짝맞춤 순서").size(11.5).color(TEXT_MUTED));
                    ui.add_space(4.0);
                    if let Some(idx) = segmented_control(
                        ui,
                        "rd_pop_spread_offset",
                        true,
                        if state.spread_zero_one { 1 } else { 0 },
                        &["1-2 (기본)", "0-1 (표지 단독)"],
                    ) {
                        state.spread_zero_one = idx == 1;
                        prefs_changed = true;
                    }

                    ui.add_space(8.0);
                    ui.label(RichText::new("페이지 방향").size(11.5).color(TEXT_MUTED));
                    ui.add_space(4.0);
                    if let Some(idx) = segmented_control(
                        ui,
                        "rd_pop_spread_dir",
                        true,
                        if state.spread_rtl { 1 } else { 0 },
                        &["좌 → 우 (일반)", "우 → 좌 (역순)"],
                    ) {
                        state.spread_rtl = idx == 1;
                        prefs_changed = true;
                    }

                    if prefs_changed {
                        state.row_heights.clear();
                        actions.push(ReaderAction::PreferencesChanged);
                    }
                });
        });

    let clicked_outside = ctx.input(|i| {
        if i.pointer.any_pressed() {
            if let Some(pos) = i.pointer.interact_pos() {
                let in_pop = area_resp.response.rect.contains(pos);
                let in_btn = btn_rect.map(|r| r.contains(pos)).unwrap_or(false);
                return !in_pop && !in_btn;
            }
        }
        false
    });
    if clicked_outside {
        state.settings_popover_open = false;
    }
}

fn render_image_lightbox(
    ctx: &egui::Context,
    state: &mut ReaderState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        state.lightbox = None;
        return;
    }

    let Some(mut lb) = state.lightbox.clone() else {
        return;
    };

    if !state.image_textures.contains_key(&lb.cache_key) {
        let bytes_opt = {
            let doc = doc_lock.read().unwrap();
            doc.chapters
                .get(lb.chapter_idx)
                .and_then(|c| c.elements.get(lb.el_idx))
                .and_then(|el| match el {
                    ChapterElement::Image { bytes, .. } => Some(bytes.clone()),
                    _ => None,
                })
        };
        let color_img = bytes_opt
            .as_deref()
            .map(decode_image_or_placeholder)
            .unwrap_or_else(|| ColorImage::new([64, 64], Color32::from_rgb(20, 20, 20)));
        let tex = ctx.load_texture(lb.cache_key.clone(), color_img, TextureOptions::LINEAR);
        state.image_textures.insert(lb.cache_key.clone(), tex);
    }

    let Some(tex) = state.image_textures.get(&lb.cache_key).cloned() else {
        state.lightbox = None;
        return;
    };

    let screen = ctx.screen_rect();
    let mut should_close = false;

    egui::Area::new(Id::new("rd_image_lightbox_overlay"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());

            // Backdrop dimmer + capture clicks/scroll
            let bg_resp = ui.interact(screen, Id::new("rd_lb_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 242),
            );

            // Mouse wheel zoom
            let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
            if scroll_y.abs() > 0.5 {
                let factor = (1.0 + scroll_y * 0.0025).clamp(0.75, 1.35);
                let old_zoom = lb.zoom;
                let new_zoom = (old_zoom * factor).clamp(0.5, 5.0);
                if (new_zoom - old_zoom).abs() > 0.001 {
                    let ratio = new_zoom / old_zoom;
                    lb.pan *= ratio;
                    lb.zoom = new_zoom;
                }
            }

            // Compute image fitted display rect
            let raw_size = tex.size_vec2().max(Vec2::splat(1.0));
            let fit_area = screen.shrink(56.0).size().max(Vec2::splat(160.0));
            let base_scale = (fit_area.x / raw_size.x).min(fit_area.y / raw_size.y);
            let disp_size = raw_size * base_scale * lb.zoom;
            let img_rect = Rect::from_center_size(screen.center() + lb.pan, disp_size);

            let img_resp = ui.interact(img_rect, Id::new("rd_lb_img_drag"), Sense::click_and_drag());
            if img_resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                lb.pan += img_resp.drag_delta();
            } else if img_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
            if img_resp.double_clicked() {
                if (lb.zoom - 1.0).abs() < 0.15 {
                    lb.zoom = 2.2;
                } else {
                    lb.zoom = 1.0;
                    lb.pan = Vec2::ZERO;
                }
            }

            egui::Image::new((tex.id(), disp_size))
                .corner_radius(CornerRadius::same(RADIUS_PILL))
                .paint_at(ui, img_rect);

            // Top-right close button
            let close_rect = Rect::from_min_size(
                Pos2::new(screen.right() - 52.0, screen.top() + 16.0),
                Vec2::splat(36.0),
            );
            let close_resp = ui.interact(close_rect, Id::new("rd_lb_close"), Sense::click());
            if close_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            ui.painter().rect(
                close_rect,
                CornerRadius::same(RADIUS_CONTROL),
                if close_resp.hovered() {
                    Color32::from_rgb(0xB8, 0x3B, 0x3B)
                } else {
                    BG_CARD
                },
                Stroke::new(1.0_f32, BORDER_STRONG),
                StrokeKind::Inside,
            );
            paint_svg_in_rect(
                ui,
                close_rect,
                IconKind::Close,
                16.0,
                if close_resp.hovered() {
                    Color32::WHITE
                } else {
                    TEXT_PRIMARY
                },
            );
            if close_resp.clicked() {
                should_close = true;
            }

            // Bottom centered zoom bar
            let bar_size = Vec2::new(236.0, 44.0);
            let bar_rect = Rect::from_center_size(
                Pos2::new(screen.center().x, screen.bottom() - 36.0),
                bar_size,
            );
            let _bar_guard = ui.interact(bar_rect, Id::new("rd_lb_bar_block"), Sense::click());
            ui.scope_builder(UiBuilder::new().max_rect(bar_rect), |ui| {
                Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(CONTROL_HEIGHT);
                            if icon_button(
                                ui,
                                "rd_lb_zout",
                                lb.zoom > 0.55,
                                IconKind::ZoomOut,
                                Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                                "축소",
                            )
                            .clicked()
                            {
                                lb.zoom = (lb.zoom / 1.25).max(0.5);
                            }

                            ui.allocate_ui(Vec2::new(56.0, CONTROL_HEIGHT), |ui| {
                                ui.centered_and_justified(|ui| {
                                    ui.label(
                                        RichText::new(format!("{:.0}%", lb.zoom * 100.0))
                                            .size(12.5)
                                            .color(TEXT_PRIMARY),
                                    );
                                });
                            });

                            if icon_button(
                                ui,
                                "rd_lb_zin",
                                lb.zoom < 4.9,
                                IconKind::ZoomIn,
                                Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                                "확대",
                            )
                            .clicked()
                            {
                                lb.zoom = (lb.zoom * 1.25).min(5.0);
                            }

                            if action_button_sized(
                                ui,
                                "rd_lb_fit",
                                true,
                                ButtonVariant::Ghost,
                                "맞추기",
                                62.0,
                            )
                            .clicked()
                            {
                                lb.zoom = 1.0;
                                lb.pan = Vec2::ZERO;
                            }
                        });
                    });
            });

            if bg_resp.clicked() {
                if let Some(pos) = ctx.pointer_interact_pos() {
                    if !img_rect.contains(pos)
                        && !bar_rect.contains(pos)
                        && !close_rect.contains(pos)
                    {
                        should_close = true;
                    }
                }
            }
        });

    if should_close {
        state.lightbox = None;
    } else {
        state.lightbox = Some(lb);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_continuous_scroll(
    ui: &mut Ui,
    state: &mut ReaderState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    flat_items: &[FlatItem],
    col_w: f32,
    scroll_anchor_id: Id,
    retranslating_sent: Option<&(String, String)>,
    pending_save: &mut Option<(String, String, String)>,
) {
    let avail_w = ui.available_width();
    let side_pad = ((avail_w - col_w) * 0.5).max(8.0);

    let est_heights: Vec<f32> = flat_items
        .iter()
        .map(|item| {
            let key = item.key();
            state.row_heights.get(&key).copied().unwrap_or_else(|| {
                estimate_flat_item_height(
                    item,
                    col_w,
                    state.font_size,
                    state.line_height,
                    state.paragraph_spacing,
                    state.show_bilingual,
                )
            })
        })
        .collect();

    let mut offsets = Vec::with_capacity(est_heights.len() + 1);
    let mut acc = 12.0_f32;
    for &h in &est_heights {
        offsets.push(acc);
        acc += h;
    }
    offsets.push(acc);

    let mut scroll_area = ScrollArea::vertical()
        .id_salt("rd_continuous_scroll")
        .auto_shrink([false, false]);

    let mut did_explicit_jump = false;
    if let Some((target_ch, target_item)) = state.pending_scroll_to_item.take() {
        if let Some(pos) = flat_items
            .iter()
            .position(|it| it.key() == (target_ch, target_item))
        {
            scroll_area = scroll_area.vertical_scroll_offset((offsets[pos] - 12.0).max(0.0));
            did_explicit_jump = true;
        }
    } else if let Some(target_ch) = state.pending_scroll_to_chapter.take() {
        if let Some(pos) = flat_items
            .iter()
            .position(|it| it.chapter_idx() == target_ch)
        {
            scroll_area = scroll_area.vertical_scroll_offset((offsets[pos] - 8.0).max(0.0));
            did_explicit_jump = true;
        }
    }

    let mut top_visible_anchor: Option<(usize, usize)> = None;
    let mut visible_chapter: Option<usize> = None;

    scroll_area.show_viewport(ui, |ui, viewport| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.allocate_exact_size(Vec2::new(avail_w, 12.0), Sense::hover());

        let buffer_px = 360.0_f32;
        let vis_min = (viewport.min.y - buffer_px).max(0.0);
        let vis_max = viewport.max.y + buffer_px;

        let first_vis = est_heights
            .iter()
            .enumerate()
            .position(|(i, &h)| offsets[i] + h >= vis_min)
            .unwrap_or(flat_items.len());
        let last_vis_excl = est_heights
            .iter()
            .enumerate()
            .skip(first_vis)
            .find(|(i, _)| offsets[*i] > vis_max)
            .map(|(i, _)| i)
            .unwrap_or(flat_items.len());

        let top_skip = (offsets.get(first_vis).copied().unwrap_or(12.0) - 12.0).max(0.0);
        if top_skip > 0.0 {
            ui.allocate_exact_size(Vec2::new(avail_w, top_skip), Sense::hover());
        }

        if let Some(ch_at_top) = find_chapter_at_scroll_y(flat_items, &offsets, viewport.min.y + 44.0)
        {
            visible_chapter = Some(ch_at_top);
        }

        let mut above_delta = 0.0_f32;
        for idx in first_vis..last_vis_excl {
            let item = &flat_items[idx];
            let prev_h = est_heights[idx];
            let row_top = offsets[idx];
            if top_visible_anchor.is_none() && row_top + prev_h >= viewport.min.y + 12.0 {
                top_visible_anchor = Some(item.key());
            }

            let actual_h = render_flat_item(
                ui,
                item,
                avail_w,
                side_pad,
                col_w,
                None,
                state,
                doc_lock,
                retranslating_sent,
                pending_save,
            );

            if (actual_h - prev_h).abs() > 0.5 {
                state.row_heights.insert(item.key(), actual_h);
                if row_top + prev_h <= viewport.min.y {
                    above_delta += actual_h - prev_h;
                }
            }
        }

        let end_y = offsets.get(last_vis_excl).copied().unwrap_or(acc);
        let bottom_skip = (acc - end_y).max(0.0);
        if bottom_skip > 0.0 {
            ui.allocate_exact_size(Vec2::new(avail_w, bottom_skip), Sense::hover());
        }
        ui.allocate_exact_size(Vec2::new(avail_w, 32.0), Sense::hover());

        if above_delta.abs() > 0.5 {
            ui.scroll_with_delta(Vec2::new(0.0, -above_delta));
        }
    });

    if !did_explicit_jump {
        if let Some(ch) = visible_chapter {
            state.selected_chapter_idx = ch;
        }
    }
    if let Some(anchor) = top_visible_anchor {
        ui.ctx()
            .data_mut(|d| d.insert_temp(scroll_anchor_id, anchor));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_page_flip(
    ui: &mut Ui,
    state: &mut ReaderState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    chapter_names: &[String],
    flat_items: &[FlatItem],
    col_w: f32,
    page_anchor_id: Id,
    block_reader_keys: bool,
    retranslating_sent: Option<&(String, String)>,
    pending_save: &mut Option<(String, String, String)>,
) {
    let total_chapters = chapter_names.len();
    if total_chapters == 0 {
        return;
    }

    let ch_items: Vec<&FlatItem> = flat_items
        .iter()
        .filter(|it| {
            it.chapter_idx() == state.selected_chapter_idx
                && !matches!(it, FlatItem::ChapterDivider { .. })
        })
        .collect();

    let total_rect = ui.available_rect_before_wrap();
    let footer_h = 30.0_f32;
    let body_rect = Rect::from_min_max(
        total_rect.min,
        Pos2::new(
            total_rect.right(),
            (total_rect.bottom() - footer_h).max(total_rect.top() + 80.0),
        ),
    );
    let footer_rect = Rect::from_min_max(
        Pos2::new(total_rect.left(), body_rect.bottom()),
        total_rect.max,
    );

    let spread_active = state.is_fullscreen && body_rect.width() >= 960.0;

    let max_img_h = (body_rect.height() - 40.0).max(120.0);
    let item_heights: Vec<f32> = ch_items
        .iter()
        .map(|it| measure_page_item_height(ui, it, col_w, max_img_h, state))
        .collect();

    let usable_page_h = (body_rect.height() - 28.0).max(120.0);
    let pages = paginate_item_heights(&item_heights, usable_page_h);
    let total_pages = pages.len().max(1);

    let total_spreads_cnt = if spread_active {
        total_spreads(total_pages, state.spread_zero_one)
    } else {
        total_pages
    };

    if state.pending_page_tail {
        state.current_page_idx = total_pages.saturating_sub(1);
        state.pending_page_tail = false;
    } else if let Some(target_item_idx) = state.pending_page_item.take() {
        if let Some(p_idx) = pages.iter().position(|r| r.contains(&target_item_idx)) {
            state.current_page_idx = p_idx;
        }
    }
    if state.current_page_idx >= total_pages {
        state.current_page_idx = total_pages - 1;
    }

    let spread_idx = if spread_active {
        page_to_spread_idx(state.current_page_idx, state.spread_zero_one)
            .min(total_spreads_cnt - 1)
    } else {
        state.current_page_idx
    };

    let (left_page_opt, right_page_opt) = if spread_active {
        compute_spread_pair(
            spread_idx,
            total_pages,
            state.spread_zero_one,
            state.spread_rtl,
        )
    } else {
        (Some(state.current_page_idx), None)
    };

    if let Some(anchor_p) = left_page_opt.or(right_page_opt) {
        if let Some(first_pos) = pages.get(anchor_p).and_then(|r| r.clone().next()) {
            if let Some(it) = ch_items.get(first_pos) {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(page_anchor_id, it.key()));
            }
        }
    }

    // Keyboard & mouse-wheel navigation only when lightbox/popover/editor closed
    let mut go_prev = false;
    let mut go_next = false;
    if !block_reader_keys {
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowRight)
                || i.consume_key(Modifiers::NONE, Key::PageDown)
                || i.consume_key(Modifiers::NONE, Key::Space)
            {
                go_next = true;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowLeft)
                || i.consume_key(Modifiers::NONE, Key::PageUp)
            {
                go_prev = true;
            }
        });

        let pointer_in_body = ui.rect_contains_pointer(body_rect);
        if pointer_in_body {
            let dy = ui.input(|i| i.raw_scroll_delta.y);
            if dy.abs() > 0.5 {
                let now = std::time::Instant::now();
                let cooldown_ok = state
                    .last_wheel_flip
                    .map(|t| now.duration_since(t) >= std::time::Duration::from_millis(220))
                    .unwrap_or(true);
                if !cooldown_ok {
                    state.wheel_accum = 0.0;
                } else {
                    let expired = state
                        .last_wheel_input
                        .map(|t| now.duration_since(t) > std::time::Duration::from_millis(300))
                        .unwrap_or(true);
                    let reversed = state.wheel_accum != 0.0
                        && state.wheel_accum.signum() != dy.signum();
                    if expired || reversed {
                        state.wheel_accum = 0.0;
                    }
                    state.wheel_accum += dy;
                    state.last_wheel_input = Some(now);

                    if state.wheel_accum <= -20.0 {
                        go_next = true;
                        state.wheel_accum = 0.0;
                        state.last_wheel_flip = Some(now);
                    } else if state.wheel_accum >= 20.0 {
                        go_prev = true;
                        state.wheel_accum = 0.0;
                        state.last_wheel_flip = Some(now);
                    }
                }
            }
        }
    }

    let (margin_w, left_page_rect, right_page_rect_opt, gutter_x_opt) = if spread_active {
        let m_w = (body_rect.width() * 0.11).clamp(72.0, 160.0);
        let gutter_w = 56.0_f32;
        let spread_total = col_w * 2.0 + gutter_w;
        let spread_left = body_rect.center().x - spread_total * 0.5;
        let l_rect = Rect::from_min_max(
            Pos2::new(spread_left, body_rect.top() + 14.0),
            Pos2::new(spread_left + col_w, body_rect.bottom() - 8.0),
        );
        let g_x = spread_left + col_w + gutter_w * 0.5;
        let r_rect = Rect::from_min_max(
            Pos2::new(spread_left + col_w + gutter_w, body_rect.top() + 14.0),
            Pos2::new(spread_left + spread_total, body_rect.bottom() - 8.0),
        );
        (m_w, l_rect, Some(r_rect), Some(g_x))
    } else {
        let m_w = ((body_rect.width() - col_w) * 0.5).max(52.0);
        let c_rect = Rect::from_min_max(
            Pos2::new(body_rect.left() + m_w, body_rect.top() + 14.0),
            Pos2::new(body_rect.right() - m_w, body_rect.bottom() - 8.0),
        );
        (m_w, c_rect, None, None)
    };

    let left_margin_rect = Rect::from_min_max(
        body_rect.min,
        Pos2::new(body_rect.left() + margin_w, body_rect.bottom()),
    );
    let right_margin_rect = Rect::from_min_max(
        Pos2::new(body_rect.right() - margin_w, body_rect.top()),
        body_rect.max,
    );

    let can_prev = spread_idx > 0 || state.selected_chapter_idx > 0;
    let can_next =
        spread_idx + 1 < total_spreads_cnt || state.selected_chapter_idx + 1 < total_chapters;

    // Left clickable margin
    let left_resp = ui.interact(
        left_margin_rect,
        Id::new("rd_page_left_zone"),
        if can_prev && !block_reader_keys {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if can_prev && !block_reader_keys {
        if left_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let h_t = ui.ctx().animate_bool_with_time(
            Id::new("rd_margin_l_h"),
            left_resp.hovered(),
            0.12,
        );
        if h_t > 0.02 {
            let pill = Rect::from_center_size(left_margin_rect.center(), Vec2::new(36.0, 56.0));
            ui.painter().rect(
                pill,
                CornerRadius::same(RADIUS_CONTROL),
                Color32::from_rgba_unmultiplied(
                    BG_RAISED.r(),
                    BG_RAISED.g(),
                    BG_RAISED.b(),
                    (h_t * 215.0) as u8,
                ),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        BORDER_STRONG.r(),
                        BORDER_STRONG.g(),
                        BORDER_STRONG.b(),
                        (h_t * 200.0) as u8,
                    ),
                ),
                StrokeKind::Inside,
            );
            paint_svg_in_rect(
                ui,
                pill,
                IconKind::ChevronLeft,
                18.0,
                Color32::from_rgba_unmultiplied(
                    TEXT_PRIMARY.r(),
                    TEXT_PRIMARY.g(),
                    TEXT_PRIMARY.b(),
                    (h_t * 240.0) as u8,
                ),
            );
        }
        if left_resp.clicked() {
            go_prev = true;
        }
    }

    // Right clickable margin
    let right_resp = ui.interact(
        right_margin_rect,
        Id::new("rd_page_right_zone"),
        if can_next && !block_reader_keys {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if can_next && !block_reader_keys {
        if right_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let h_t = ui.ctx().animate_bool_with_time(
            Id::new("rd_margin_r_h"),
            right_resp.hovered(),
            0.12,
        );
        if h_t > 0.02 {
            let pill = Rect::from_center_size(right_margin_rect.center(), Vec2::new(36.0, 56.0));
            ui.painter().rect(
                pill,
                CornerRadius::same(RADIUS_CONTROL),
                Color32::from_rgba_unmultiplied(
                    BG_RAISED.r(),
                    BG_RAISED.g(),
                    BG_RAISED.b(),
                    (h_t * 215.0) as u8,
                ),
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        BORDER_STRONG.r(),
                        BORDER_STRONG.g(),
                        BORDER_STRONG.b(),
                        (h_t * 200.0) as u8,
                    ),
                ),
                StrokeKind::Inside,
            );
            paint_svg_in_rect(
                ui,
                pill,
                IconKind::ChevronRight,
                18.0,
                Color32::from_rgba_unmultiplied(
                    TEXT_PRIMARY.r(),
                    TEXT_PRIMARY.g(),
                    TEXT_PRIMARY.b(),
                    (h_t * 240.0) as u8,
                ),
            );
        }
        if right_resp.clicked() {
            go_next = true;
        }
    }

    // Left / single page reading column
    if let Some(left_p_idx) = left_page_opt {
        if let Some(page_range) = pages.get(left_p_idx).cloned() {
            ui.scope_builder(UiBuilder::new().max_rect(left_page_rect), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for item_pos in page_range {
                    if let Some(item) = ch_items.get(item_pos) {
                        render_flat_item_column(
                            ui,
                            item,
                            col_w,
                            Some(max_img_h),
                            state,
                            doc_lock,
                            retranslating_sent,
                            pending_save,
                        );
                    }
                }
            });
        }
    }

    // Optional right spread page + subtle vertical book spine divider in fullscreen
    if let (Some(right_page_rect), Some(gutter_x)) = (right_page_rect_opt, gutter_x_opt) {
        ui.painter().line_segment(
            [
                Pos2::new(gutter_x, body_rect.top() + 18.0),
                Pos2::new(gutter_x, body_rect.bottom() - 14.0),
            ],
            Stroke::new(1.0_f32, HAIRLINE_SOLID),
        );
        if let Some(right_p_idx) = right_page_opt {
            if let Some(page_range) = pages.get(right_p_idx).cloned() {
                ui.scope_builder(UiBuilder::new().max_rect(right_page_rect), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for item_pos in page_range {
                        if let Some(item) = ch_items.get(item_pos) {
                            render_flat_item_column(
                                ui,
                                item,
                                col_w,
                                Some(max_img_h),
                                state,
                                doc_lock,
                                retranslating_sent,
                                pending_save,
                            );
                        }
                    }
                });
            }
        }
    }

    // Bottom page indicator bar (all Pretendard font, clean alignment)
    ui.painter().line_segment(
        [
            Pos2::new(footer_rect.left(), footer_rect.top()),
            Pos2::new(footer_rect.right(), footer_rect.top()),
        ],
        Stroke::new(1.0_f32, HAIRLINE_SOLID),
    );
    let cur_short = chapter_names
        .get(state.selected_chapter_idx)
        .map(|f| f.rsplit('/').next().unwrap_or(f.as_str()))
        .unwrap_or("");
    ui.painter().text(
        Pos2::new(footer_rect.left() + 8.0, footer_rect.center().y),
        Align2::LEFT_CENTER,
        cur_short,
        FontId::proportional(11.5),
        TEXT_MUTED,
    );
    let page_label = match (left_page_opt, right_page_opt) {
        (Some(l), Some(r)) => {
            let min_p = l.min(r) + 1;
            let max_p = l.max(r) + 1;
            format!("페이지 {min_p}–{max_p} / {total_pages}")
        }
        (Some(p), None) | (None, Some(p)) => {
            format!("페이지 {} / {total_pages}", p + 1)
        }
        (None, None) => format!("페이지 1 / {total_pages}"),
    };
    ui.painter().text(
        footer_rect.center(),
        Align2::CENTER_CENTER,
        page_label,
        FontId::proportional(12.0),
        TEXT_SECONDARY,
    );
    let right_footer = if spread_active {
        let mode_tag = if state.spread_zero_one { "0-1" } else { "1-2" };
        let dir_tag = if state.spread_rtl { "우→좌" } else { "좌→우" };
        format!(
            "{mode_tag} · {dir_tag}  ·  챕터 {} / {}  ·  Esc 종료",
            state.selected_chapter_idx + 1,
            total_chapters
        )
    } else if state.is_fullscreen {
        format!(
            "챕터 {} / {}  ·  Esc 종료",
            state.selected_chapter_idx + 1,
            total_chapters
        )
    } else {
        format!("챕터 {} / {}", state.selected_chapter_idx + 1, total_chapters)
    };
    ui.painter().text(
        Pos2::new(footer_rect.right() - 8.0, footer_rect.center().y),
        Align2::RIGHT_CENTER,
        right_footer,
        FontId::proportional(11.5),
        TEXT_MUTED,
    );

    if go_prev && can_prev {
        if spread_idx > 0 {
            let target_s = spread_idx - 1;
            state.current_page_idx = if spread_active {
                spread_idx_to_anchor_page(target_s, state.spread_zero_one)
            } else {
                target_s
            };
        } else if state.selected_chapter_idx > 0 {
            state.selected_chapter_idx -= 1;
            state.pending_page_tail = true;
        }
        state.editing_sent_id = None;
        state.context_menu = None;
    } else if go_next && can_next {
        if spread_idx + 1 < total_spreads_cnt {
            let target_s = spread_idx + 1;
            state.current_page_idx = if spread_active {
                spread_idx_to_anchor_page(target_s, state.spread_zero_one)
            } else {
                target_s
            };
        } else if state.selected_chapter_idx + 1 < total_chapters {
            state.selected_chapter_idx += 1;
            state.current_page_idx = 0;
        }
        state.editing_sent_id = None;
        state.context_menu = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_flat_item(
    ui: &mut Ui,
    item: &FlatItem,
    avail_w: f32,
    side_pad: f32,
    col_w: f32,
    max_img_h: Option<f32>,
    state: &mut ReaderState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    retranslating_sent: Option<&(String, String)>,
    pending_save: &mut Option<(String, String, String)>,
) -> f32 {
    let resp = ui.horizontal(|ui| {
        ui.allocate_exact_size(Vec2::new(side_pad, 1.0), Sense::hover());
        ui.vertical(|ui| {
            ui.set_width(col_w);
            ui.spacing_mut().item_spacing.y = 0.0;
            render_flat_item_column(
                ui,
                item,
                col_w,
                max_img_h,
                state,
                doc_lock,
                retranslating_sent,
                pending_save,
            );
        });
        let rem = (avail_w - side_pad - col_w).max(0.0);
        if rem > 0.0 {
            ui.allocate_exact_size(Vec2::new(rem, 1.0), Sense::hover());
        }
    });
    resp.response.rect.height()
}

#[allow(clippy::too_many_arguments)]
fn render_flat_item_column(
    ui: &mut Ui,
    item: &FlatItem,
    col_w: f32,
    max_img_h: Option<f32>,
    state: &mut ReaderState,
    doc_lock: &Arc<RwLock<EpubDocument>>,
    retranslating_sent: Option<&(String, String)>,
    pending_save: &mut Option<(String, String, String)>,
) {
    match item {
        FlatItem::ChapterDivider {
            chapter_idx,
            short_title,
        } => {
            if *chapter_idx > 0 {
                ui.add_space(20.0);
                ui.separator();
                ui.add_space(12.0);
            } else {
                ui.add_space(4.0);
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("제{}장", chapter_idx + 1))
                        .font(font_medium(12.0))
                        .color(ACCENT),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(short_title)
                        .font(font_medium(12.5))
                        .color(TEXT_MUTED),
                );
            });
            ui.add_space(state.paragraph_spacing);
        }
        FlatItem::Image {
            chapter_idx,
            el_idx,
            cache_key,
            dims,
            ..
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
                let tex =
                    ui.ctx()
                        .load_texture(cache_key.clone(), color_img, TextureOptions::LINEAR);
                state.image_textures.insert(cache_key.clone(), tex);
            }
            let disp_size = scaled_reader_image_size(*dims, col_w, max_img_h);
            if let Some(tex) = state.image_textures.get(cache_key).cloned() {
                let mut open_lb = false;
                ui.vertical_centered(|ui| {
                    let img_resp = ui.add(
                        egui::Image::new((tex.id(), disp_size))
                            .corner_radius(CornerRadius::same(RADIUS_PILL))
                            .sense(Sense::click()),
                    );
                    let img_rect = img_resp.rect;
                    let hovered_img =
                        img_resp.hovered() || ui.rect_contains_pointer(img_rect);
                    let zoom_btn_rect = Rect::from_min_size(
                        Pos2::new(img_rect.right() - 36.0, img_rect.bottom() - 36.0),
                        Vec2::splat(28.0),
                    );
                    let zoom_resp = ui.interact(
                        zoom_btn_rect,
                        Id::new(("rd_img_zoom_btn", cache_key)),
                        Sense::click(),
                    );
                    let hovered_any = hovered_img || zoom_resp.hovered();
                    let fade_t = ui.ctx().animate_bool_with_time(
                        Id::new(("rd_img_hover_fade", cache_key)),
                        hovered_any,
                        0.12,
                    );
                    if fade_t > 0.02 {
                        let bg_a = (fade_t * 220.0) as u8;
                        let bd_a = (fade_t * 210.0) as u8;
                        let fg_a = (fade_t * 245.0) as u8;
                        let pill_bg = if zoom_resp.hovered() {
                            BG_RAISED
                        } else {
                            BG_CHROME
                        };
                        ui.painter().rect(
                            zoom_btn_rect,
                            CornerRadius::same(RADIUS_PILL),
                            Color32::from_rgba_unmultiplied(
                                pill_bg.r(),
                                pill_bg.g(),
                                pill_bg.b(),
                                bg_a,
                            ),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    BORDER_STRONG.r(),
                                    BORDER_STRONG.g(),
                                    BORDER_STRONG.b(),
                                    bd_a,
                                ),
                            ),
                            StrokeKind::Inside,
                        );
                        paint_svg_in_rect(
                            ui,
                            zoom_btn_rect,
                            IconKind::ZoomIn,
                            15.0,
                            Color32::from_rgba_unmultiplied(
                                TEXT_PRIMARY.r(),
                                TEXT_PRIMARY.g(),
                                TEXT_PRIMARY.b(),
                                fg_a,
                            ),
                        );
                    }
                    if zoom_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if img_resp.double_clicked()
                        || zoom_resp.on_hover_text("이미지 크게 보기").clicked()
                    {
                        open_lb = true;
                    }
                });
                if open_lb {
                    state.lightbox = Some(ImageLightboxState {
                        cache_key: cache_key.clone(),
                        chapter_idx: *chapter_idx,
                        el_idx: *el_idx,
                        zoom: 1.0,
                        pan: Vec2::ZERO,
                    });
                }
            }
            ui.add_space(state.paragraph_spacing);
        }
        FlatItem::Paragraph {
            chapter_filename,
            orig_display,
            sentences,
            ..
        } => {
            let editing_idx = sentences.iter().position(|s| {
                state.editing_sent_id.as_ref().map(|(ch, sid)| {
                    ch == chapter_filename && sid == &s.sent_id
                }) == Some(true)
            });

            if let Some(e_idx) = editing_idx {
                let mut switch_to_idx: Option<usize> = None;
                let sent_count = sentences.len();
                let target_s = &sentences[e_idx];
                Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, ACCENT))
                    .corner_radius(CornerRadius::same(RADIUS_CARD))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.set_width(ui.available_width());
                        if sent_count > 1 {
                            ui.horizontal(|ui| {
                                ui.set_height(CONTROL_HEIGHT);
                                ui.label(
                                    RichText::new(format!("문장 {} / {}", e_idx + 1, sent_count))
                                        .size(11.5)
                                        .color(ACCENT),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            "rd_inline_next_sent",
                                            e_idx + 1 < sent_count,
                                            IconKind::ChevronRight,
                                            Vec2::new(26.0, 24.0),
                                            "다음 문장 편집",
                                        )
                                        .clicked()
                                        {
                                            switch_to_idx = Some(e_idx + 1);
                                        }
                                        if icon_button(
                                            ui,
                                            "rd_inline_prev_sent",
                                            e_idx > 0,
                                            IconKind::ChevronLeft,
                                            Vec2::new(26.0, 24.0),
                                            "이전 문장 편집",
                                        )
                                        .clicked()
                                        {
                                            switch_to_idx = Some(e_idx - 1);
                                        }
                                    },
                                );
                            });
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(&target_s.orig_display)
                                    .font(font_jp(state.font_size * 0.85))
                                    .color(TEXT_MUTED),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        let edit_id =
                            Id::new(("rd_inline_edit", chapter_filename, &target_s.sent_id));
                        let has_focus = ui.ctx().memory(|m| m.has_focus(edit_id));
                        let mut enter_save = false;
                        let mut esc_cancel = false;
                        if has_focus {
                            enter_save =
                                ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                            esc_cancel =
                                ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
                        }
                        let resp = ui.add(
                            TextEdit::multiline(&mut state.editing_buffer)
                                .id(edit_id)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY),
                        );
                        if state.focus_edit_pending {
                            resp.request_focus();
                            state.focus_edit_pending = false;
                        }
                        ui.horizontal(|ui| {
                            if action_button(
                                ui,
                                "rd_save_inline",
                                true,
                                ButtonVariant::Primary,
                                "저장",
                            )
                            .clicked()
                                || enter_save
                            {
                                let trimmed = state.editing_buffer.trim().to_string();
                                if !trimmed.is_empty() {
                                    *pending_save = Some((
                                        chapter_filename.clone(),
                                        target_s.sent_id.clone(),
                                        trimmed,
                                    ));
                                }
                            }
                            if action_button(
                                ui,
                                "rd_cancel_inline",
                                true,
                                ButtonVariant::Ghost,
                                "취소",
                            )
                            .clicked()
                                || esc_cancel
                            {
                                state.editing_sent_id = None;
                                state.editing_buffer.clear();
                            }
                        });
                    });
                if let Some(next_i) = switch_to_idx {
                    if let Some(next_s) = sentences.get(next_i) {
                        let init_text = match next_s.status {
                            SentenceStatus::Completed if !next_s.trans.is_empty() => {
                                next_s.trans.clone()
                            }
                            _ => next_s.orig_display.clone(),
                        };
                        state.editing_sent_id =
                            Some((chapter_filename.clone(), next_s.sent_id.clone()));
                        state.editing_buffer = init_text;
                        state.focus_edit_pending = true;
                    }
                }
            } else {
                let (job, sent_ranges) =
                    build_paragraph_job_with_ranges(sentences, state.font_size, state.line_height, col_w);
                let galley = ui.fonts(|f| f.layout_job(job));
                let alloc_w = col_w.max(galley.size().x);
                let (rect, lbl_resp) =
                    ui.allocate_exact_size(Vec2::new(alloc_w, galley.size().y), Sense::click());
                ui.painter().galley(rect.min, galley.clone(), TEXT_PRIMARY);
                if lbl_resp.secondary_clicked() {
                    let click_pos = lbl_resp.interact_pointer_pos().unwrap_or(rect.center());
                    let target_idx = {
                        let cursor = galley.cursor_from_pos(click_pos - rect.min);
                        resolve_sentence_idx_at_char(&sent_ranges, cursor.ccursor.index)
                    };
                    if let Some(target_s) = sentences.get(target_idx).or_else(|| sentences.first()) {
                        let init_text = match target_s.status {
                            SentenceStatus::Completed if !target_s.trans.is_empty() => {
                                target_s.trans.clone()
                            }
                            _ => target_s.orig_display.clone(),
                        };
                        state.context_menu = Some(ReaderContextMenu {
                            pos: click_pos,
                            chapter_filename: chapter_filename.clone(),
                            sent_id: target_s.sent_id.clone(),
                            current_text: init_text,
                        });
                    }
                }

                let is_retranslating_here = retranslating_sent.is_some_and(|(ch, sid)| {
                    ch == chapter_filename && sentences.iter().any(|s| &s.sent_id == sid)
                });
                if is_retranslating_here {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("재번역 중...")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                }

                if state.show_bilingual && !orig_display.trim().is_empty() {
                    ui.add_space(4.0);
                    let mut orig_job = LayoutJob::default();
                    orig_job.wrap.max_width = col_w;
                    orig_job.append(
                        orig_display,
                        0.0,
                        TextFormat {
                            font_id: font_jp(state.font_size * 0.84),
                            color: TEXT_MUTED,
                            line_height: Some(
                                state.font_size * (state.line_height * 0.84).max(1.22),
                            ),
                            ..Default::default()
                        },
                    );
                    ui.add(egui::Label::new(orig_job).wrap());
                }
            }
            ui.add_space(state.paragraph_spacing);
        }
    }
}

fn measure_page_item_height(
    ui: &Ui,
    item: &FlatItem,
    col_w: f32,
    max_img_h: f32,
    state: &ReaderState,
) -> f32 {
    match item {
        FlatItem::ChapterDivider { .. } => 0.0,
        FlatItem::Image { dims, .. } => {
            scaled_reader_image_size(*dims, col_w, Some(max_img_h)).y + state.paragraph_spacing
        }
        FlatItem::Paragraph {
            chapter_filename,
            orig_display,
            sentences,
            ..
        } => {
            let is_editing = sentences.iter().any(|s| {
                state.editing_sent_id.as_ref().map(|(ch, sid)| {
                    ch == chapter_filename && sid == &s.sent_id
                }) == Some(true)
            });
            let job = build_paragraph_job(sentences, state.font_size, state.line_height, col_w);
            let main_h = ui.fonts(|f| f.layout_job(job).size().y);
            let mut total = main_h + state.paragraph_spacing;
            if state.show_bilingual && !orig_display.trim().is_empty() {
                let mut orig_job = LayoutJob::default();
                orig_job.wrap.max_width = col_w;
                orig_job.append(
                    orig_display,
                    0.0,
                    TextFormat {
                        font_id: font_jp(state.font_size * 0.84),
                        color: TEXT_MUTED,
                        line_height: Some(state.font_size * (state.line_height * 0.84).max(1.22)),
                        ..Default::default()
                    },
                );
                total += 4.0 + ui.fonts(|f| f.layout_job(orig_job).size().y);
            }
            if is_editing {
                total = total.max(150.0) + 40.0;
            }
            total
        }
    }
}

fn scaled_reader_image_size(dims: (u32, u32), col_w: f32, max_h_opt: Option<f32>) -> Vec2 {
    let w = dims.0.max(1) as f32;
    let h = dims.1.max(1) as f32;
    let max_w = col_w.min(480.0);
    let mut scale = if w > max_w { max_w / w } else { 1.0 };
    if let Some(max_h) = max_h_opt {
        if h * scale > max_h && max_h > 0.0 {
            scale = max_h / h;
        }
    }
    Vec2::new(w * scale, h * scale)
}

fn estimate_flat_item_height(
    item: &FlatItem,
    col_w: f32,
    font_size: f32,
    line_height: f32,
    paragraph_spacing: f32,
    show_bilingual: bool,
) -> f32 {
    match item {
        FlatItem::ChapterDivider { chapter_idx, .. } => {
            let base = if *chapter_idx > 0 { 52.0 } else { 22.0 };
            base + paragraph_spacing
        }
        FlatItem::Image { dims, .. } => {
            scaled_reader_image_size(*dims, col_w, None).y + paragraph_spacing
        }
        FlatItem::Paragraph {
            orig_display,
            sentences,
            ..
        } => {
            let main_chars: usize = sentences
                .iter()
                .map(|s| match s.status {
                    SentenceStatus::Completed if !s.trans.is_empty() => s.trans.chars().count(),
                    _ => s.orig_display.chars().count() + 10,
                })
                .sum();
            let chars_per_line = (col_w / (font_size * 0.78)).max(10.0);
            let lines = (main_chars.max(1) as f32 / chars_per_line).ceil().max(1.0);
            let mut h = lines * (font_size * line_height) + paragraph_spacing;
            if show_bilingual && !orig_display.trim().is_empty() {
                let o_chars = orig_display.chars().count().max(1) as f32;
                let o_cpl = (col_w / (font_size * 0.72)).max(10.0);
                let o_lines = (o_chars / o_cpl).ceil().max(1.0);
                h += 4.0 + o_lines * (font_size * (line_height * 0.84).max(1.22));
            }
            h
        }
    }
}

pub(crate) fn total_spreads(total_pages: usize, zero_one: bool) -> usize {
    if total_pages == 0 {
        return 1;
    }
    if zero_one {
        (total_pages + 1).div_ceil(2).max(1)
    } else {
        total_pages.div_ceil(2).max(1)
    }
}

pub(crate) fn page_to_spread_idx(page_idx: usize, zero_one: bool) -> usize {
    if zero_one {
        page_idx.div_ceil(2)
    } else {
        page_idx / 2
    }
}

pub(crate) fn spread_idx_to_anchor_page(spread_idx: usize, zero_one: bool) -> usize {
    if zero_one {
        if spread_idx == 0 {
            0
        } else {
            spread_idx * 2 - 1
        }
    } else {
        spread_idx * 2
    }
}

pub(crate) fn compute_spread_pair(
    spread_idx: usize,
    total_pages: usize,
    zero_one: bool,
    rtl: bool,
) -> (Option<usize>, Option<usize>) {
    let (first, second) = if zero_one {
        if spread_idx == 0 {
            (None, (total_pages > 0).then_some(0))
        } else {
            let a = spread_idx * 2 - 1;
            let b = spread_idx * 2;
            (
                (a < total_pages).then_some(a),
                (b < total_pages).then_some(b),
            )
        }
    } else {
        let a = spread_idx * 2;
        let b = a + 1;
        (
            (a < total_pages).then_some(a),
            (b < total_pages).then_some(b),
        )
    };
    if rtl {
        (second, first)
    } else {
        (first, second)
    }
}

pub(crate) fn paginate_item_heights(heights: &[f32], max_page_h: f32) -> Vec<Range<usize>> {
    if heights.is_empty() {
        return std::iter::once(0..0).collect();
    }
    let limit = max_page_h.max(60.0);
    let mut pages = Vec::new();
    let mut start = 0usize;
    let mut acc = 0.0_f32;
    for (idx, &h) in heights.iter().enumerate() {
        if idx > start && acc + h > limit {
            pages.push(start..idx);
            start = idx;
            acc = h;
        } else {
            acc += h;
        }
    }
    pages.push(start..heights.len());
    pages
}

fn find_chapter_at_scroll_y(
    flat_items: &[FlatItem],
    offsets: &[f32],
    target_y: f32,
) -> Option<usize> {
    if flat_items.is_empty() || offsets.is_empty() {
        return None;
    }
    let idx = offsets[..flat_items.len()].partition_point(|&y| y <= target_y);
    let chosen = idx.saturating_sub(1).min(flat_items.len() - 1);
    Some(flat_items[chosen].chapter_idx())
}

fn build_paragraph_job(
    sentences: &[ReaderSentence],
    font_size: f32,
    line_height_mult: f32,
    max_width: f32,
) -> LayoutJob {
    build_paragraph_job_with_ranges(sentences, font_size, line_height_mult, max_width).0
}

fn build_paragraph_job_with_ranges(
    sentences: &[ReaderSentence],
    font_size: f32,
    line_height_mult: f32,
    max_width: f32,
) -> (LayoutJob, Vec<Range<usize>>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width;
    let line_height = Some(font_size * line_height_mult);
    let completed_fmt = TextFormat {
        font_id: FontId::proportional(font_size),
        color: TEXT_PRIMARY,
        line_height,
        ..Default::default()
    };
    let pending_fmt = TextFormat {
        font_id: font_jp(font_size * 0.94),
        color: Color32::from_rgb(0x66, 0x66, 0x66),
        line_height,
        ..Default::default()
    };
    let pending_tag_fmt = TextFormat {
        font_id: FontId::proportional(font_size * 0.72),
        color: ACCENT,
        line_height,
        ..Default::default()
    };
    let failed_fmt = TextFormat {
        font_id: font_jp(font_size * 0.94),
        color: ERROR,
        line_height,
        ..Default::default()
    };

    let mut ranges = Vec::with_capacity(sentences.len());
    let mut char_pos = 0usize;
    for (idx, s) in sentences.iter().enumerate() {
        if idx > 0 {
            job.append(" ", 0.0, completed_fmt.clone());
            char_pos += 1;
        }
        let start = char_pos;
        match s.status {
            SentenceStatus::Completed => {
                let txt = if s.trans.is_empty() {
                    &s.orig_display
                } else {
                    &s.trans
                };
                char_pos += txt.chars().count();
                job.append(txt, 0.0, completed_fmt.clone());
            }
            SentenceStatus::Pending => {
                let tag = "  번역 중";
                char_pos += s.orig_display.chars().count() + tag.chars().count();
                job.append(&s.orig_display, 0.0, pending_fmt.clone());
                job.append(tag, 0.0, pending_tag_fmt.clone());
            }
            SentenceStatus::Failed => {
                let tag = "  [실패 · 클릭하여 입력]";
                char_pos += s.orig_display.chars().count() + tag.chars().count();
                job.append(&s.orig_display, 0.0, failed_fmt.clone());
                job.append(tag, 0.0, pending_tag_fmt.clone());
            }
        }
        ranges.push(start..char_pos);
    }
    (job, ranges)
}

pub(crate) fn resolve_sentence_idx_at_char(ranges: &[Range<usize>], char_idx: usize) -> usize {
    if ranges.is_empty() {
        return 0;
    }
    for (idx, r) in ranges.iter().enumerate() {
        let next_start = ranges.get(idx + 1).map(|n| n.start).unwrap_or(usize::MAX);
        if char_idx < next_start && char_idx <= r.end {
            return idx;
        }
    }
    ranges.len().saturating_sub(1)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paginate_item_heights_groups_without_splitting() {
        let heights = vec![120.0, 140.0, 160.0, 90.0, 300.0, 80.0];
        let pages = paginate_item_heights(&heights, 300.0);
        assert_eq!(pages, vec![0..2, 2..4, 4..5, 5..6]);
        let flat: Vec<usize> = pages.into_iter().flatten().collect();
        assert_eq!(flat, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn test_find_chapter_at_scroll_y() {
        let items = vec![
            FlatItem::ChapterDivider {
                chapter_idx: 0,
                short_title: "c0.xhtml".to_string(),
            },
            FlatItem::Paragraph {
                chapter_idx: 0,
                chapter_filename: "c0.xhtml".to_string(),
                item_idx: 0,
                orig_display: "a".to_string(),
                sentences: Vec::new(),
            },
            FlatItem::ChapterDivider {
                chapter_idx: 1,
                short_title: "c1.xhtml".to_string(),
            },
            FlatItem::Paragraph {
                chapter_idx: 1,
                chapter_filename: "c1.xhtml".to_string(),
                item_idx: 0,
                orig_display: "b".to_string(),
                sentences: Vec::new(),
            },
        ];
        let offsets = vec![12.0, 50.0, 180.0, 248.0, 400.0];
        assert_eq!(find_chapter_at_scroll_y(&items, &offsets, 0.0), Some(0));
        assert_eq!(find_chapter_at_scroll_y(&items, &offsets, 90.0), Some(0));
        assert_eq!(find_chapter_at_scroll_y(&items, &offsets, 180.0), Some(1));
        assert_eq!(find_chapter_at_scroll_y(&items, &offsets, 320.0), Some(1));
    }

    #[test]
    fn test_spread_pair_zero_one_and_rtl() {
        // 1-2 pairing, 5 pages: (0,1), (2,3), (4, None)
        assert_eq!(total_spreads(5, false), 3);
        assert_eq!(compute_spread_pair(0, 5, false, false), (Some(0), Some(1)));
        assert_eq!(compute_spread_pair(1, 5, false, false), (Some(2), Some(3)));
        assert_eq!(compute_spread_pair(2, 5, false, false), (Some(4), None));

        // 0-1 pairing (cover solo), 5 pages: (None, 0), (1, 2), (3, 4)
        assert_eq!(total_spreads(5, true), 3);
        assert_eq!(compute_spread_pair(0, 5, true, false), (None, Some(0)));
        assert_eq!(compute_spread_pair(1, 5, true, false), (Some(1), Some(2)));
        assert_eq!(compute_spread_pair(2, 5, true, false), (Some(3), Some(4)));

        // RTL swaps left/right slots
        assert_eq!(compute_spread_pair(0, 5, false, true), (Some(1), Some(0)));
        assert_eq!(compute_spread_pair(0, 5, true, true), (Some(0), None));
        assert_eq!(compute_spread_pair(1, 5, true, true), (Some(2), Some(1)));

        // Page <-> Spread index mapping
        assert_eq!(page_to_spread_idx(0, true), 0);
        assert_eq!(page_to_spread_idx(1, true), 1);
        assert_eq!(page_to_spread_idx(2, true), 1);
        assert_eq!(spread_idx_to_anchor_page(0, true), 0);
        assert_eq!(spread_idx_to_anchor_page(1, true), 1);
    }

    #[test]
    fn test_resolve_sentence_idx_at_char() {
        let sentences = vec![
            ReaderSentence {
                sent_id: "s0".to_string(),
                orig_display: "一".to_string(),
                trans: "첫번째".to_string(), // chars 0..3
                status: SentenceStatus::Completed,
            },
            ReaderSentence {
                sent_id: "s1".to_string(),
                orig_display: "二".to_string(),
                trans: "두번째문장".to_string(), // space at 3, chars 4..9
                status: SentenceStatus::Completed,
            },
            ReaderSentence {
                sent_id: "s2".to_string(),
                orig_display: "三".to_string(),
                trans: "셋".to_string(), // space at 9, chars 10..11
                status: SentenceStatus::Completed,
            },
        ];
        let (_job, ranges) = build_paragraph_job_with_ranges(&sentences, 16.0, 1.6, 500.0);
        assert_eq!(ranges, vec![0..3, 4..9, 10..11]);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 0), 0);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 2), 0);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 3), 0);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 4), 1);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 7), 1);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 10), 2);
        assert_eq!(resolve_sentence_idx_at_char(&ranges, 99), 2);
    }
}
