use crate::models::{
    AppConfig, GlossaryCategory, GlossaryEntry, NarrationTone, StylePreset, TranslationProvider,
    WebSiteKind, WorkProfile,
};
use crate::session::SessionCheckpoint;
use crate::ui::theme::{
    action_button, font_jp, font_medium, hairline_divider, icon_button, paint_svg_in_rect,
    pill_segmented, progress_track, singleline_input, status_dot_label, toggle_switch,
    underline_tabs, ButtonVariant, IconKind, ACCENT, BG_CARD, BG_DISABLED, BG_HOVER, BG_INPUT,
    BG_RAISED, BORDER_STRONG, BTN_PRIMARY_BG, BTN_PRIMARY_FG, BTN_PRIMARY_HOVER, HAIRLINE_SOLID,
    RADIUS_CARD, RADIUS_CONTROL, SUCCESS, TEXT_DISABLED, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    WARNING,
};
use egui::scroll_area::ScrollBarVisibility;
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Layout, Margin,
    Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryFilter {
    #[default]
    All,
    Epub,
    Web,
    Txt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySort {
    #[default]
    Recent,
    Title,
    Progress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkDetailTab {
    #[default]
    Episodes,
    Glossary,
    Settings,
}

#[derive(Default)]
pub struct LibraryUiState {
    pub selected_work_id: Option<String>,
    pub detail_tab: WorkDetailTab,
    pub filter: LibraryFilter,
    pub sort: LibrarySort,
    pub view_mode: LibraryViewMode,
    pub search_query: String,
    pub fab_menu_open: bool,
    pub confirm_delete_work_id: Option<String>,
    pub new_gloss_jp: String,
    pub new_gloss_ko: String,
    pub new_gloss_cat: GlossaryCategory,
    pub new_gloss_note: String,
    pub new_gloss_always: bool,
}

pub struct LibraryViewContext<'a> {
    pub works: &'a [WorkProfile],
    pub config: &'a mut AppConfig,
    pub epub_selected_path: Option<&'a PathBuf>,
    pub epub_checkpoint: Option<&'a SessionCheckpoint>,
    pub epub_progress: f32,
    pub tok_per_sec: Option<f32>,
    pub is_translating_epub: bool,
    pub is_translating_epub_images: bool,
    pub is_extracting_nouns: bool,
    pub has_active_epub_doc: bool,
    pub batch_progress: Option<&'a (String, usize, usize, String)>,
    pub is_extracting_glossary: bool,
    pub is_refreshing_toc: bool,
    pub backend_ready: bool,
    pub backend_ready_hint: &'a str,
    pub backend_summary: &'a str,
}

pub enum LibraryAction {
    OpenAddWebLinkModal,
    OpenQuickPasteModal,
    PickLocalFile,
    OpenWork(String),
    BackToHome,
    ContinueReading(String),
    OpenEpisode { work_id: String, episode_id: String },
    ResetEpisode { work_id: String, episode_id: String },
    StartBatchTranslate(String),
    StopBatchTranslate,
    RefreshWorkToc(String),
    AddTxtEpisodeToWork(String),
    ExtractGlossary(String),
    SaveWork(WorkProfile),
    DeleteWork(String),
    ExportWorkTxt { work_id: String, bilingual: bool },
    OpenPromptPreviewForWork(String),
    // Unified EPUB controls inside Library Work Detail
    StartEpubTranslation(String),
    ResumeOrRetryEpub(String),
    StopEpubTranslation,
    TranslateEpubIllustrations(String),
    ClearEpubCheckpoint(String),
    ExtractEpubNouns(String),
    StopEpubNounExtraction,
    OpenEpubDirectEdit(String),
    OpenBackendSettings,
    ConfigChanged,
}

pub fn render_library_view(
    ui: &mut Ui,
    ui_state: &mut LibraryUiState,
    ctx: LibraryViewContext<'_>,
) -> Vec<LibraryAction> {
    let mut actions = Vec::new();
    if let Some(work_id) = ui_state.selected_work_id.clone() {
        if let Some(work) = ctx.works.iter().find(|w| w.id == work_id) {
            ui_state.fab_menu_open = false;
            render_work_detail(ui, ui_state, work, ctx, &mut actions);
            return actions;
        }
        ui_state.selected_work_id = None;
    }

    let panel_rect = ui.max_rect();
    render_bookshelf_home(ui, ui_state, ctx.works, &mut actions);
    render_fab(ui.ctx(), panel_rect, ui_state, &mut actions);
    actions
}

fn work_progress(work: &WorkProfile) -> (usize, usize) {
    if work.site_kind == WebSiteKind::Epub {
        (work.epub_done_sentences, work.epub_total_sentences)
    } else {
        let done: usize = work.episodes.iter().map(|e| e.translated_count).sum();
        let total: usize = work.episodes.iter().map(|e| e.total_count).sum();
        (done, total)
    }
}

fn work_progress_ratio(work: &WorkProfile) -> f32 {
    let (d, t) = work_progress(work);
    if t == 0 {
        0.0
    } else {
        (d as f32 / t as f32).clamp(0.0, 1.0)
    }
}

fn render_bookshelf_home(
    ui: &mut Ui,
    state: &mut LibraryUiState,
    works: &[WorkProfile],
    actions: &mut Vec<LibraryAction>,
) {
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.label(
            RichText::new("서재")
                .font(font_medium(17.5))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("{}", works.len()))
                .monospace()
                .size(12.0)
                .color(TEXT_MUTED),
        );
    });

    ui.add_space(8.0);

    // Compact filter tabs + search + sort + grid/list toggle
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        let f_idx = match state.filter {
            LibraryFilter::All => 0,
            LibraryFilter::Epub => 1,
            LibraryFilter::Web => 2,
            LibraryFilter::Txt => 3,
        };
        ui.allocate_ui(Vec2::new(224.0, 26.0), |ui| {
            if let Some(nf) = underline_tabs(
                ui,
                "lib_filter_tabs",
                true,
                f_idx,
                &["전체", "EPUB", "웹소설", "TXT"],
            ) {
                state.filter = match nf {
                    1 => LibraryFilter::Epub,
                    2 => LibraryFilter::Web,
                    3 => LibraryFilter::Txt,
                    _ => LibraryFilter::All,
                };
            }
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let list_active = state.view_mode == LibraryViewMode::List;
            let grid_active = state.view_mode == LibraryViewMode::Grid;
            if compact_view_icon_btn(ui, "lib_view_list", IconKind::ListView, list_active, "리스트 보기")
                .clicked()
            {
                state.view_mode = LibraryViewMode::List;
            }
            if compact_view_icon_btn(ui, "lib_view_grid", IconKind::GridView, grid_active, "그리드 보기")
                .clicked()
            {
                state.view_mode = LibraryViewMode::Grid;
            }

            let sort_label = match state.sort {
                LibrarySort::Recent => "최근순",
                LibrarySort::Title => "제목순",
                LibrarySort::Progress => "진행률순",
            };
            egui::ComboBox::from_id_salt("lib_sort_combo")
                .selected_text(sort_label)
                .width(76.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.sort, LibrarySort::Recent, "최근순");
                    ui.selectable_value(&mut state.sort, LibrarySort::Title, "제목순");
                    ui.selectable_value(&mut state.sort, LibrarySort::Progress, "진행률순");
                });

            singleline_input(ui, true, &mut state.search_query, "제목·작가 검색", 160.0);
        });
    });

    ui.add_space(10.0);
    hairline_divider(ui);
    ui.add_space(12.0);

    let q = state.search_query.trim().to_lowercase();
    let mut filtered: Vec<&WorkProfile> = works
        .iter()
        .filter(|w| match state.filter {
            LibraryFilter::All => true,
            LibraryFilter::Epub => w.site_kind == WebSiteKind::Epub,
            LibraryFilter::Web => matches!(
                w.site_kind,
                WebSiteKind::Kakuyomu | WebSiteKind::Narou | WebSiteKind::Hameln | WebSiteKind::Generic
            ),
            LibraryFilter::Txt => w.site_kind == WebSiteKind::Local,
        })
        .filter(|w| {
            if q.is_empty() {
                true
            } else {
                w.ko_title.to_lowercase().contains(&q)
                    || w.jp_title.to_lowercase().contains(&q)
                    || w.author.to_lowercase().contains(&q)
            }
        })
        .collect();

    match state.sort {
        LibrarySort::Recent => {
            filtered.sort_by(|a, b| {
                let ka = a.last_read_at.as_deref().unwrap_or(&a.updated_at);
                let kb = b.last_read_at.as_deref().unwrap_or(&b.updated_at);
                kb.cmp(ka)
            });
        }
        LibrarySort::Title => {
            filtered.sort_by(|a, b| a.display_title().cmp(b.display_title()));
        }
        LibrarySort::Progress => {
            filtered.sort_by(|a, b| {
                work_progress_ratio(b)
                    .partial_cmp(&work_progress_ratio(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
    }

    if filtered.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            ui.label(
                RichText::new(if works.is_empty() {
                    "서재가 비어 있습니다"
                } else {
                    "검색 결과가 없습니다"
                })
                .font(font_medium(15.0))
                .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("우측 하단 + 버튼으로 작품을 추가하세요.")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            if works.is_empty() {
                ui.add_space(12.0);
                if action_button(ui, "lib_empty_pick", true, ButtonVariant::Secondary, "파일 불러오기")
                    .clicked()
                {
                    actions.push(LibraryAction::PickLocalFile);
                }
            }
        });
        return;
    }

    ScrollArea::vertical()
        .id_salt("lib_home_scroll")
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.view_mode == LibraryViewMode::Grid {
                let avail_w = ui.available_width();
                let gap = 10.0_f32;
                let cols = ((avail_w + gap) / 235.0).floor().clamp(2.0, 5.0) as usize;
                let card_w = ((avail_w - gap * (cols.saturating_sub(1)) as f32) / cols as f32)
                    .max(175.0);
                let card_h = 104.0_f32;

                for chunk in filtered.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for w in chunk {
                            render_work_card(ui, w, card_w, card_h, actions);
                        }
                    });
                    ui.add_space(gap);
                }
            } else {
                for (idx, w) in filtered.iter().enumerate() {
                    if idx > 0 {
                        hairline_divider(ui);
                    }
                    render_work_row(ui, w, actions);
                }
            }
            ui.add_space(72.0);
        });
}

fn compact_view_icon_btn(
    ui: &mut Ui,
    _id_salt: &str,
    icon: IconKind,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if active {
        BG_RAISED
    } else if resp.hovered() {
        BG_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active || resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_MUTED
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(RADIUS_CONTROL),
        fill,
        Stroke::new(1.0_f32, if active { BORDER_STRONG } else { Color32::TRANSPARENT }),
        StrokeKind::Inside,
    );
    paint_svg_in_rect(ui, rect, icon, 13.0, fg);
    if !tooltip.is_empty() {
        resp = resp.on_hover_text(tooltip);
    }
    resp
}

fn render_work_card(
    ui: &mut Ui,
    work: &WorkProfile,
    card_w: f32,
    card_h: f32,
    actions: &mut Vec<LibraryAction>,
) {
    let ratio = work_progress_ratio(work);
    let (done, total) = work_progress(work);
    let mut open_reader = false;
    let mut open_card = false;

    ui.allocate_ui_with_layout(
        Vec2::new(card_w, card_h),
        Layout::top_down(Align::Min),
        |ui| {
            let inner_w = (card_w - 24.0).max(80.0);
            let card_rect = ui
                .allocate_rect(Rect::from_min_size(ui.cursor().min, Vec2::new(card_w, card_h)), Sense::hover())
                .rect;
            let frame_resp = ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
                    .corner_radius(CornerRadius::same(RADIUS_CARD))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_height(card_h - 24.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;

                            // Top meta row: source badge + progress / episode count
                            ui.horizontal(|ui| {
                                ui.set_height(15.0);
                                ui.label(
                                    RichText::new(work.site_kind.badge())
                                        .size(10.5)
                                        .color(TEXT_MUTED),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let count_str = if work.site_kind == WebSiteKind::Epub {
                                        if total > 0 {
                                            format!("{:.0}%", ratio * 100.0)
                                        } else {
                                            String::new()
                                        }
                                    } else {
                                        format!("{}화", work.episodes.len())
                                    };
                                    if !count_str.is_empty() {
                                        ui.label(
                                            RichText::new(count_str)
                                                .size(10.5)
                                                .color(if ratio >= 0.999 && total > 0 {
                                                    SUCCESS
                                                } else {
                                                    TEXT_MUTED
                                                }),
                                        );
                                    }
                                });
                            });

                            ui.add_space(6.0);

                            // Title (1 line truncated)
                            ui.add_sized(
                                [inner_w, 18.0],
                                egui::Label::new(
                                    RichText::new(work.display_title())
                                        .font(font_medium(13.0))
                                        .color(TEXT_PRIMARY),
                                )
                                .truncate(),
                            );

                            // Fixed subtitle row (author or JP title)
                            let sub_text = if !work.jp_title.trim().is_empty()
                                && work.jp_title.trim() != work.display_title()
                            {
                                work.jp_title.trim()
                            } else if !work.author.trim().is_empty() {
                                work.author.trim()
                            } else {
                                ""
                            };
                            ui.add_sized(
                                [inner_w, 15.0],
                                egui::Label::new(
                                    RichText::new(sub_text)
                                        .font(font_jp(11.0))
                                        .color(TEXT_MUTED),
                                )
                                .truncate(),
                            );

                            ui.add_space(10.0);

                            // Thin 2px progress track
                            let (tr, _) = ui.allocate_exact_size(Vec2::new(inner_w, 2.0), Sense::hover());
                            ui.painter().rect_filled(
                                tr,
                                CornerRadius::ZERO,
                                Color32::from_rgb(0x20, 0x20, 0x26),
                            );
                            if ratio > 0.002 {
                                let fw = (inner_w * ratio).max(2.0).min(inner_w);
                                ui.painter().rect_filled(
                                    Rect::from_min_size(tr.min, Vec2::new(fw, 2.0)),
                                    CornerRadius::ZERO,
                                    if ratio >= 0.999 { SUCCESS } else { TEXT_PRIMARY },
                                );
                            }

                            ui.add_space(6.0);

                            // Bottom row: count + compact 읽기 link
                            ui.horizontal(|ui| {
                                ui.set_height(18.0);
                                if total > 0 {
                                    ui.label(
                                        RichText::new(format!("{done}/{total}"))
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let (lr, lresp) = ui.allocate_exact_size(
                                        Vec2::new(34.0, 18.0),
                                        Sense::click(),
                                    );
                                    if lresp.hovered() {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    ui.painter().text(
                                        lr.right_center(),
                                        Align2::RIGHT_CENTER,
                                        "읽기",
                                        FontId::proportional(11.5),
                                        if lresp.hovered() {
                                            TEXT_PRIMARY
                                        } else {
                                            TEXT_SECONDARY
                                        },
                                    );
                                    if lresp.clicked() {
                                        open_reader = true;
                                    }
                                });
                            });
                        });
                    })
                    .response
            });

            let click_resp = ui.interact(
                frame_resp.inner.rect,
                Id::new(("lib_card_click", &work.id)),
                Sense::click(),
            );
            if click_resp.hovered() && !open_reader {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().rect_stroke(
                    frame_resp.inner.rect,
                    CornerRadius::same(RADIUS_CARD),
                    Stroke::new(1.0_f32, BORDER_STRONG),
                    StrokeKind::Inside,
                );
            }
            if click_resp.clicked() && !open_reader {
                open_card = true;
            }
        },
    );

    if open_reader {
        actions.push(LibraryAction::ContinueReading(work.id.clone()));
    } else if open_card {
        actions.push(LibraryAction::OpenWork(work.id.clone()));
    }
}

fn render_work_row(ui: &mut Ui, work: &WorkProfile, actions: &mut Vec<LibraryAction>) {
    let ratio = work_progress_ratio(work);
    let mut open_reader = false;
    let resp = ui
        .horizontal(|ui| {
            ui.set_height(40.0);
            ui.add_sized(
                [66.0, 20.0],
                egui::Label::new(
                    RichText::new(work.site_kind.badge())
                        .size(10.5)
                        .color(TEXT_MUTED),
                )
                .truncate(),
            );
            ui.add_space(6.0);
            let title_w = (ui.available_width() - 180.0).max(80.0);
            ui.add_sized(
                [title_w, 20.0],
                egui::Label::new(
                    RichText::new(work.display_title())
                        .font(font_medium(12.5))
                        .color(TEXT_PRIMARY),
                )
                .truncate(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_button(
                    ui,
                    &format!("lib_row_cont_{}", work.id),
                    true,
                    ButtonVariant::Ghost,
                    "읽기",
                )
                .clicked()
                {
                    open_reader = true;
                }
                ui.add_space(8.0);
                let meta = if work.site_kind == WebSiteKind::Epub {
                    format!("{:.0}%", ratio * 100.0)
                } else {
                    format!("{}화 · {:.0}%", work.episodes.len(), ratio * 100.0)
                };
                ui.label(RichText::new(meta).size(11.0).color(TEXT_MUTED));
            });
        })
        .response
        .interact(Sense::click());
    if resp.hovered() && !open_reader {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().rect_filled(
            resp.rect,
            CornerRadius::same(RADIUS_CONTROL),
            Color32::from_rgba_unmultiplied(BG_HOVER.r(), BG_HOVER.g(), BG_HOVER.b(), 80),
        );
    }
    if open_reader {
        actions.push(LibraryAction::ContinueReading(work.id.clone()));
    } else if resp.clicked() {
        actions.push(LibraryAction::OpenWork(work.id.clone()));
    }
}

fn render_fab(
    ctx: &egui::Context,
    panel_rect: Rect,
    state: &mut LibraryUiState,
    actions: &mut Vec<LibraryAction>,
) {
    let fab_size = 42.0_f32;
    let fab_pos = Pos2::new(
        panel_rect.right() - fab_size - 6.0,
        panel_rect.bottom() - fab_size - 6.0,
    );

    let fab_area = egui::Area::new(Id::new("lib_add_fab"))
        .order(Order::Foreground)
        .fixed_pos(fab_pos)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(fab_size), Sense::click());
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            let bg = if resp.hovered() {
                BTN_PRIMARY_HOVER
            } else {
                BTN_PRIMARY_BG
            };
            ui.painter()
                .circle_filled(rect.center(), fab_size * 0.5, bg);
            paint_svg_in_rect(
                ui,
                rect,
                if state.fab_menu_open {
                    IconKind::Close
                } else {
                    IconKind::Plus
                },
                18.0,
                BTN_PRIMARY_FG,
            );
            if resp.on_hover_text("작품 추가").clicked() {
                state.fab_menu_open = !state.fab_menu_open;
            }
            rect
        });

    if !state.fab_menu_open {
        return;
    }

    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        state.fab_menu_open = false;
        return;
    }

    let menu_w = 188.0_f32;
    let menu_h = 114.0_f32;
    let menu_pos = Pos2::new(
        (fab_pos.x + fab_size - menu_w).max(panel_rect.left() + 8.0),
        (fab_pos.y - menu_h - 10.0).max(panel_rect.top() + 8.0),
    );

    let menu_area = egui::Area::new(Id::new("lib_add_fab_menu"))
        .order(Order::Foreground)
        .fixed_pos(menu_pos)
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
                    if fab_menu_row(ui, row_w, "빠른 번역", "텍스트 붙여넣기").clicked() {
                        state.fab_menu_open = false;
                        actions.push(LibraryAction::OpenQuickPasteModal);
                    }
                    if fab_menu_row(ui, row_w, "파일 불러오기", "EPUB · TXT").clicked() {
                        state.fab_menu_open = false;
                        actions.push(LibraryAction::PickLocalFile);
                    }
                    if fab_menu_row(ui, row_w, "웹소설 링크", "URL 추가").clicked() {
                        state.fab_menu_open = false;
                        actions.push(LibraryAction::OpenAddWebLinkModal);
                    }
                });
        });

    let clicked_outside = ctx.input(|i| {
        if i.pointer.primary_pressed() || i.pointer.secondary_pressed() {
            if let Some(pos) = i.pointer.interact_pos() {
                return !menu_area.response.rect.contains(pos)
                    && !fab_area.response.rect.contains(pos);
            }
        }
        false
    });
    if clicked_outside {
        state.fab_menu_open = false;
    }
}

fn fab_menu_row(ui: &mut Ui, row_w: f32, title: &str, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 34.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), BG_RAISED);
    }
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        font_medium(12.5),
        if resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
    );
    ui.painter().text(
        Pos2::new(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        hint,
        FontId::proportional(10.5),
        TEXT_MUTED,
    );
    resp
}

fn render_inline_provider_bar(
    ui: &mut Ui,
    config: &mut AppConfig,
    busy: bool,
    backend_summary: &str,
    actions: &mut Vec<LibraryAction>,
) {
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.label(RichText::new("번역 방식").size(12.0).color(TEXT_SECONDARY));
        ui.add_space(8.0);
        for (prov, lbl) in [
            (TranslationProvider::Local, "로컬"),
            (TranslationProvider::Cli, "CLI"),
            (TranslationProvider::Api, "API"),
        ] {
            let active = config.translation_provider == prov;
            let fid = if active {
                font_medium(12.0)
            } else {
                FontId::proportional(12.0)
            };
            let fg = if busy {
                TEXT_DISABLED
            } else if active {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            };
            let g = ui.painter().layout_no_wrap(lbl.to_string(), fid.clone(), fg);
            let (r, resp) = ui.allocate_exact_size(
                Vec2::new(g.size().x + 8.0, 22.0),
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
            ui.painter()
                .text(r.center(), Align2::CENTER_CENTER, lbl, fid, draw_fg);
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(r.left() + 3.0, r.bottom() - 1.0),
                        Pos2::new(r.right() - 3.0, r.bottom() - 1.0),
                    ],
                    Stroke::new(1.5_f32, if busy { TEXT_DISABLED } else { ACCENT }),
                );
            }
            if !busy && resp.clicked() && !active {
                config.translation_provider = prov;
                actions.push(LibraryAction::ConfigChanged);
            }
            ui.add_space(4.0);
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if action_button(
                ui,
                "lib_open_backend_settings",
                !busy,
                ButtonVariant::Secondary,
                "세부 설정",
            )
            .clicked()
            {
                actions.push(LibraryAction::OpenBackendSettings);
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(backend_summary)
                        .monospace()
                        .size(11.0)
                        .color(TEXT_MUTED),
                )
                .truncate(),
            );
        });
    });
}

fn render_work_detail(
    ui: &mut Ui,
    state: &mut LibraryUiState,
    work: &WorkProfile,
    mut ctx: LibraryViewContext<'_>,
    actions: &mut Vec<LibraryAction>,
) {
    let is_epub = work.site_kind == WebSiteKind::Epub;
    let is_this_epub_selected = is_epub
        && work
            .epub_path
            .as_ref()
            .zip(ctx.epub_selected_path)
            .is_some_and(|(a, b)| a == b);
    let epub_busy_here = is_this_epub_selected
        && (ctx.is_translating_epub || ctx.is_translating_epub_images || ctx.is_extracting_nouns);
    let is_batch_here = ctx
        .batch_progress
        .is_some_and(|(wid, _, _, _)| wid == &work.id);

    ui.horizontal(|ui| {
        ui.set_height(28.0);
        if action_button(ui, "lib_wd_back", true, ButtonVariant::Ghost, "← 서재").clicked() {
            actions.push(LibraryAction::BackToHome);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if action_button(ui, "lib_wd_cont", true, ButtonVariant::Primary, "읽기").clicked() {
                actions.push(LibraryAction::ContinueReading(work.id.clone()));
            }
            if is_epub {
                if action_button(
                    ui,
                    "lib_wd_direct_edit",
                    is_this_epub_selected && ctx.has_active_epub_doc,
                    ButtonVariant::Secondary,
                    "직접 편집",
                )
                .clicked()
                {
                    actions.push(LibraryAction::OpenEpubDirectEdit(work.id.clone()));
                }
            } else {
                if is_batch_here {
                    if action_button(ui, "lib_wd_stop_batch", true, ButtonVariant::Danger, "중지")
                        .clicked()
                    {
                        actions.push(LibraryAction::StopBatchTranslate);
                    }
                } else {
                    let btn = action_button(
                        ui,
                        "lib_wd_batch",
                        ctx.backend_ready && !work.episodes.is_empty(),
                        ButtonVariant::Secondary,
                        "일괄 번역",
                    );
                    let btn = if !ctx.backend_ready && !ctx.backend_ready_hint.is_empty() {
                        btn.on_hover_text(ctx.backend_ready_hint)
                    } else {
                        btn
                    };
                    if btn.clicked() {
                        actions.push(LibraryAction::StartBatchTranslate(work.id.clone()));
                    }
                }

                if work.home_url.is_some() {
                    if action_button(
                        ui,
                        "lib_wd_toc",
                        !ctx.is_refreshing_toc,
                        ButtonVariant::Secondary,
                        if ctx.is_refreshing_toc {
                            "갱신 중"
                        } else {
                            "목차 갱신"
                        },
                    )
                    .clicked()
                    {
                        actions.push(LibraryAction::RefreshWorkToc(work.id.clone()));
                    }
                } else if work.site_kind == WebSiteKind::Local
                    && action_button(
                        ui,
                        "lib_wd_add_txt",
                        true,
                        ButtonVariant::Secondary,
                        "+ TXT 회차",
                    )
                    .clicked()
                {
                    actions.push(LibraryAction::AddTxtEpisodeToWork(work.id.clone()));
                }
            }
        });
    });

    ui.add_space(10.0);
    ui.label(
        RichText::new(work.display_title())
            .font(font_medium(17.5))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(2.0);
    let (done, total) = work_progress(work);
    let size_str = work
        .epub_path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| format_file_size(m.len()))
        .unwrap_or_default();
    let count_str = if is_epub && total > 0 {
        format!("{done}/{total} 문장")
    } else if !is_epub {
        format!("{}화", work.episodes.len())
    } else {
        String::new()
    };
    let sub_parts: Vec<&str> = [
        work.site_kind.badge(),
        size_str.as_str(),
        count_str.as_str(),
        work.author.trim(),
        if work.jp_title.trim() != work.display_title() {
            work.jp_title.trim()
        } else {
            ""
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect();
    ui.label(RichText::new(sub_parts.join(" · ")).size(11.5).color(TEXT_MUTED));

    if let Some((_, idx, ep_tot, ep_title)) = ctx
        .batch_progress
        .filter(|(wid, _, _, _)| wid == &work.id)
    {
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!("일괄 번역 중 ({idx}/{ep_tot}) · {ep_title}"))
                .size(11.5)
                .color(TEXT_SECONDARY),
        );
    }

    ui.add_space(12.0);
    let tab_idx = match state.detail_tab {
        WorkDetailTab::Episodes => 0,
        WorkDetailTab::Glossary => 1,
        WorkDetailTab::Settings => 2,
    };
    let tab_labels: &[&str] = if is_epub {
        &["번역", "번역 노트", "작품 설정"]
    } else {
        &["목차", "용어집", "작품 설정"]
    };
    if let Some(nt) = underline_tabs(ui, "lib_wd_tabs", true, tab_idx, tab_labels) {
        state.detail_tab = match nt {
            1 => WorkDetailTab::Glossary,
            2 => WorkDetailTab::Settings,
            _ => WorkDetailTab::Episodes,
        };
    }
    ui.add_space(12.0);

    ScrollArea::vertical()
        .id_salt(("lib_wd_scroll", &work.id, tab_idx))
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if is_epub {
                match state.detail_tab {
                    WorkDetailTab::Episodes => {
                        render_epub_translate_tab(
                            ui,
                            work,
                            is_this_epub_selected,
                            epub_busy_here,
                            &mut ctx,
                            actions,
                        );
                    }
                    WorkDetailTab::Glossary => {
                        render_epub_note_tab(
                            ui,
                            work,
                            is_this_epub_selected,
                            epub_busy_here,
                            &mut ctx,
                            actions,
                        );
                    }
                    WorkDetailTab::Settings => {
                        render_work_settings_tab(ui, state, work, actions);
                    }
                }
            } else {
                match state.detail_tab {
                    WorkDetailTab::Episodes => {
                        render_inline_provider_bar(
                            ui,
                            ctx.config,
                            is_batch_here,
                            ctx.backend_summary,
                            actions,
                        );
                        ui.add_space(8.0);
                        hairline_divider(ui);
                        ui.add_space(6.0);
                        render_episodes_tab(ui, work, actions);
                    }
                    WorkDetailTab::Glossary => {
                        render_glossary_tab(
                            ui,
                            state,
                            work,
                            ctx.is_extracting_glossary,
                            ctx.backend_ready,
                            actions,
                        );
                    }
                    WorkDetailTab::Settings => {
                        render_work_settings_tab(ui, state, work, actions);
                    }
                }
            }
        });
}

fn render_epub_translate_tab(
    ui: &mut Ui,
    work: &WorkProfile,
    is_this_epub: bool,
    busy_here: bool,
    ctx: &mut LibraryViewContext<'_>,
    actions: &mut Vec<LibraryAction>,
) {
    let any_busy = ctx.is_translating_epub
        || ctx.is_translating_epub_images
        || ctx.is_extracting_nouns;
    let progress = if is_this_epub {
        ctx.epub_progress
    } else {
        work_progress_ratio(work)
    };
    let pct = (progress * 100.0).clamp(0.0, 100.0);
    let cp = if is_this_epub { ctx.epub_checkpoint } else { None };
    let status_label = if busy_here && ctx.is_translating_epub {
        "번역 중"
    } else if busy_here && ctx.is_translating_epub_images {
        "삽화 번역 중"
    } else if busy_here && ctx.is_extracting_nouns {
        "고유명사 추출 중"
    } else if pct >= 99.9 {
        "완료"
    } else if cp.is_some() {
        "이어서 시작 대기"
    } else {
        "대기 중"
    };
    let right_label = match (busy_here && ctx.is_translating_epub, ctx.tok_per_sec) {
        (true, Some(tps)) => format!("{tps:.1} tok/s · {pct:.0}%"),
        _ => format!("{pct:.0}%"),
    };
    progress_track(ui, "lib_epub_prog", progress, status_label, &right_label);

    if let Some(cp_ref) = cp {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let cp_pct = (cp_ref.progress_ratio() * 100.0).round();
            status_dot_label(
                ui,
                &format!(
                    "이전 기록 {cp_pct:.0}% ({}/{}) · {}",
                    cp_ref.completed.len(),
                    cp_ref.total_sentences,
                    cp_ref.updated_at
                ),
                WARNING,
                TEXT_SECONDARY,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if action_button(ui, "lib_epub_cp_clear", !any_busy, ButtonVariant::Ghost, "초기화")
                    .clicked()
                {
                    actions.push(LibraryAction::ClearEpubCheckpoint(work.id.clone()));
                }
            });
        });
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let can_start = !any_busy && work.epub_path.is_some() && ctx.backend_ready;
        let start_label = if cp.is_some() { "이어서 번역" } else { "번역 시작" };
        let start_btn = action_button(
            ui,
            "lib_epub_start",
            can_start,
            ButtonVariant::Primary,
            start_label,
        );
        let start_btn = if !ctx.backend_ready && !ctx.backend_ready_hint.is_empty() {
            start_btn.on_hover_text(ctx.backend_ready_hint)
        } else {
            start_btn
        };
        if start_btn.clicked() {
            actions.push(LibraryAction::StartEpubTranslation(work.id.clone()));
        }

        let can_retry = (busy_here || (is_this_epub && ctx.has_active_epub_doc))
            && work.epub_path.is_some()
            && ctx.backend_ready
            && !ctx.is_extracting_nouns
            && !ctx.is_translating_epub_images;
        if action_button(
            ui,
            "lib_epub_retry",
            can_retry,
            ButtonVariant::Secondary,
            "다시 시도",
        )
        .clicked()
        {
            actions.push(LibraryAction::ResumeOrRetryEpub(work.id.clone()));
        }

        if busy_here {
            if action_button(ui, "lib_epub_stop", true, ButtonVariant::Danger, "중지").clicked() {
                if ctx.is_extracting_nouns {
                    actions.push(LibraryAction::StopEpubNounExtraction);
                } else {
                    actions.push(LibraryAction::StopEpubTranslation);
                }
            }
        } else {
            let img_btn = action_button(
                ui,
                "lib_epub_img_pass",
                !any_busy && work.epub_path.is_some() && ctx.backend_ready,
                ButtonVariant::Secondary,
                "삽화 번역",
            );
            let img_btn = if !ctx.backend_ready && !ctx.backend_ready_hint.is_empty() {
                img_btn.on_hover_text(ctx.backend_ready_hint)
            } else {
                img_btn
            };
            if img_btn.clicked() {
                actions.push(LibraryAction::TranslateEpubIllustrations(work.id.clone()));
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !ctx.backend_ready && !ctx.backend_ready_hint.is_empty() {
                status_dot_label(ui, ctx.backend_ready_hint, WARNING, TEXT_SECONDARY);
            } else if busy_here && ctx.is_translating_epub {
                status_dot_label(ui, "읽기 탭에서 확인 가능", SUCCESS, TEXT_SECONDARY);
            }
        });
    });

    ui.add_space(14.0);
    hairline_divider(ui);
    ui.add_space(10.0);

    render_inline_provider_bar(ui, ctx.config, any_busy, ctx.backend_summary, actions);

    ui.add_space(12.0);
    hairline_divider(ui);
    ui.add_space(10.0);

    // Inline style & narration tone bar bound to this EPUB work
    let mut draft = work.clone();
    let mut style_changed = false;
    ui.horizontal(|ui| {
        ui.set_height(24.0);
        ui.label(RichText::new("문체").size(12.0).color(TEXT_SECONDARY));
        ui.add_space(4.0);
        for preset in [
            StylePreset::Standard,
            StylePreset::LightNovel,
            StylePreset::Literary,
            StylePreset::Literal,
            StylePreset::Custom,
        ] {
            let active = draft.style.preset == preset;
            let fid = if active {
                font_medium(12.0)
            } else {
                FontId::proportional(12.0)
            };
            let fg = if any_busy {
                TEXT_DISABLED
            } else if active {
                TEXT_PRIMARY
            } else {
                TEXT_MUTED
            };
            let lbl = preset.short_label();
            let g = ui.painter().layout_no_wrap(lbl.to_string(), fid.clone(), fg);
            let (r, resp) = ui.allocate_exact_size(
                Vec2::new(g.size().x + 6.0, 22.0),
                if any_busy { Sense::hover() } else { Sense::click() },
            );
            if !any_busy && resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                lbl,
                fid,
                if !any_busy && resp.hovered() && !active {
                    TEXT_SECONDARY
                } else {
                    fg
                },
            );
            if active {
                ui.painter().line_segment(
                    [
                        Pos2::new(r.left() + 2.0, r.bottom() - 1.0),
                        Pos2::new(r.right() - 2.0, r.bottom() - 1.0),
                    ],
                    Stroke::new(1.5_f32, if any_busy { TEXT_DISABLED } else { ACCENT }),
                );
            }
            if !any_busy
                && resp
                    .on_hover_text(format!("{}: {}", preset.label(), preset.description()))
                    .clicked()
                && !active
            {
                draft.style.preset = preset;
                style_changed = true;
            }
            ui.add_space(2.0);
        }

        let tone_disabled = any_busy || draft.style.preset == StylePreset::Custom;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for tone in [
                NarrationTone::Formal,
                NarrationTone::Polite,
                NarrationTone::Plain,
            ] {
                let active = draft.style.narration_tone == tone;
                let fid = if active && !tone_disabled {
                    font_medium(12.0)
                } else {
                    FontId::proportional(12.0)
                };
                let fg = if tone_disabled {
                    TEXT_DISABLED
                } else if active {
                    TEXT_PRIMARY
                } else {
                    TEXT_MUTED
                };
                let lbl = tone.label();
                let g = ui.painter().layout_no_wrap(lbl.to_string(), fid.clone(), fg);
                let (r, resp) = ui.allocate_exact_size(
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
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    lbl,
                    fid,
                    if !tone_disabled && resp.hovered() && !active {
                        TEXT_SECONDARY
                    } else {
                        fg
                    },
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
                if !tone_disabled && resp.on_hover_text(tone.sample()).clicked() && !active {
                    draft.style.narration_tone = tone;
                    style_changed = true;
                }
                ui.add_space(2.0);
            }
        });
    });

    ui.add_space(8.0);
    if toggle_switch(
        ui,
        "lib_epub_auto_img",
        !any_busy,
        &mut ctx.config.translate_illustrations,
        "번역 시 삽화 텍스트 자동 번역",
    ) {
        actions.push(LibraryAction::ConfigChanged);
    }

    if style_changed {
        ctx.config.style.preset = draft.style.preset;
        ctx.config.style.narration_tone = draft.style.narration_tone;
        actions.push(LibraryAction::SaveWork(draft));
        actions.push(LibraryAction::ConfigChanged);
    }

    if let Some(ref p) = work.epub_path {
        ui.add_space(12.0);
        ui.label(
            RichText::new(p.to_string_lossy().into_owned())
                .size(11.0)
                .color(TEXT_MUTED),
        );
    }
}

fn render_epub_note_tab(
    ui: &mut Ui,
    work: &WorkProfile,
    _is_this_epub: bool,
    busy_here: bool,
    ctx: &mut LibraryViewContext<'_>,
    actions: &mut Vec<LibraryAction>,
) {
    let any_busy = ctx.is_translating_epub
        || ctx.is_translating_epub_images
        || ctx.is_extracting_nouns;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("고유명사 · 말투 규칙")
                .font(font_medium(13.0))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if busy_here && ctx.is_extracting_nouns {
                if action_button(
                    ui,
                    "lib_epub_extract_stop",
                    true,
                    ButtonVariant::Danger,
                    "추출 중지",
                )
                .clicked()
                {
                    actions.push(LibraryAction::StopEpubNounExtraction);
                }
            } else if action_button(
                ui,
                "lib_epub_extract",
                !any_busy && work.epub_path.is_some() && ctx.backend_ready,
                ButtonVariant::Secondary,
                "고유명사 추출",
            )
            .clicked()
            {
                actions.push(LibraryAction::ExtractEpubNouns(work.id.clone()));
            }
        });
    });
    ui.add_space(8.0);

    let editor_h = (ui.available_height() - 16.0).clamp(140.0, 420.0);
    Frame::new()
        .fill(if !any_busy { BG_INPUT } else { BG_DISABLED })
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let inner_w = ui.available_width();
            let resp = ui.add_enabled(
                !any_busy,
                TextEdit::multiline(&mut ctx.config.user_note)
                    .frame(false)
                    .hint_text("예) かぐや -> 가구야")
                    .desired_width(f32::INFINITY)
                    .min_size(Vec2::new(inner_w, editor_h)),
            );
            if resp.changed() {
                let mut updated = work.clone();
                updated.epub_note = ctx.config.user_note.clone();
                actions.push(LibraryAction::SaveWork(updated));
                actions.push(LibraryAction::ConfigChanged);
            }
        });
}

fn render_episodes_tab(ui: &mut Ui, work: &WorkProfile, actions: &mut Vec<LibraryAction>) {
    if work.episodes.is_empty() {
        ui.label(
            RichText::new("등록된 회차가 없습니다.")
                .size(12.5)
                .color(TEXT_MUTED),
        );
        return;
    }

    for (idx, ep) in work.episodes.iter().enumerate() {
        if idx > 0 {
            hairline_divider(ui);
        }
        ui.horizontal(|ui| {
            ui.set_height(34.0);
            ui.label(
                RichText::new(format!("{}.", ep.order))
                    .size(11.5)
                    .color(TEXT_MUTED),
            );
            let title_resp = ui.add(
                egui::Label::new(
                    RichText::new(&ep.title)
                        .font(if work.last_episode_id.as_deref() == Some(&ep.episode_id) {
                            font_medium(12.5)
                        } else {
                            FontId::proportional(12.5)
                        })
                        .color(TEXT_PRIMARY),
                )
                .truncate()
                .sense(Sense::click()),
            );
            if title_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if title_resp.clicked() {
                actions.push(LibraryAction::OpenEpisode {
                    work_id: work.id.clone(),
                    episode_id: ep.episode_id.clone(),
                });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ep.cached
                    && action_button(
                        ui,
                        &format!("lib_ep_reset_{}", ep.episode_id),
                        true,
                        ButtonVariant::Ghost,
                        "초기화",
                    )
                    .clicked()
                {
                    actions.push(LibraryAction::ResetEpisode {
                        work_id: work.id.clone(),
                        episode_id: ep.episode_id.clone(),
                    });
                }
                if ep.total_count > 0 {
                    let pct = (ep.translated_count as f32 / ep.total_count as f32 * 100.0).round();
                    ui.label(
                        RichText::new(format!(
                            "{}/{} ({pct:.0}%)",
                            ep.translated_count, ep.total_count
                        ))
                        .size(11.0)
                        .color(if ep.translated_count >= ep.total_count {
                            SUCCESS
                        } else {
                            TEXT_MUTED
                        }),
                    );
                } else if ep.cached {
                    ui.label(RichText::new("캐시됨").size(11.0).color(TEXT_MUTED));
                }
            });
        });
    }
}

fn render_glossary_tab(
    ui: &mut Ui,
    state: &mut LibraryUiState,
    work: &WorkProfile,
    is_extracting: bool,
    backend_ready: bool,
    actions: &mut Vec<LibraryAction>,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("용어집 ({})", work.glossary.len()))
                .font(font_medium(13.0))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if action_button(
                ui,
                "lib_gl_extract",
                backend_ready && !is_extracting,
                ButtonVariant::Secondary,
                if is_extracting { "추출 중..." } else { "AI 자동 추출" },
            )
            .clicked()
            {
                actions.push(LibraryAction::ExtractGlossary(work.id.clone()));
            }
        });
    });
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        singleline_input(ui, true, &mut state.new_gloss_jp, "원문 (JP)", 140.0);
        singleline_input(ui, true, &mut state.new_gloss_ko, "번역 (KO)", 140.0);
        egui::ComboBox::from_id_salt("lib_gl_cat")
            .selected_text(state.new_gloss_cat.label())
            .width(80.0)
            .show_ui(ui, |ui| {
                for cat in [
                    GlossaryCategory::Character,
                    GlossaryCategory::Place,
                    GlossaryCategory::Term,
                    GlossaryCategory::Other,
                ] {
                    ui.selectable_value(&mut state.new_gloss_cat, cat, cat.label());
                }
            });
        let note_w = (ui.available_width() - 68.0).max(80.0);
        singleline_input(ui, true, &mut state.new_gloss_note, "메모", note_w);
        if action_button(
            ui,
            "lib_gl_add",
            !state.new_gloss_jp.trim().is_empty() && !state.new_gloss_ko.trim().is_empty(),
            ButtonVariant::Primary,
            "추가",
        )
        .clicked()
        {
            let mut updated = work.clone();
            updated.glossary.push(GlossaryEntry {
                source_jp: state.new_gloss_jp.trim().to_string(),
                target_ko: state.new_gloss_ko.trim().to_string(),
                category: state.new_gloss_cat,
                note: state.new_gloss_note.trim().to_string(),
                always_include: state.new_gloss_always,
            });
            state.new_gloss_jp.clear();
            state.new_gloss_ko.clear();
            state.new_gloss_note.clear();
            state.new_gloss_always = false;
            actions.push(LibraryAction::SaveWork(updated));
        }
    });
    ui.add_space(10.0);
    hairline_divider(ui);

    if work.glossary.is_empty() {
        ui.add_space(14.0);
        ui.label(
            RichText::new("등록된 용어가 없습니다.")
                .size(12.0)
                .color(TEXT_MUTED),
        );
        return;
    }

    let mut delete_idx = None;
    let mut toggle_always_idx = None;
    for (idx, entry) in work.glossary.iter().enumerate() {
        if idx > 0 {
            hairline_divider(ui);
        }
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            ui.label(RichText::new(&entry.source_jp).font(font_jp(12.0)).color(TEXT_SECONDARY));
            ui.label(RichText::new("→").color(TEXT_MUTED));
            ui.label(
                RichText::new(&entry.target_ko)
                    .font(font_medium(12.0))
                    .color(TEXT_PRIMARY),
            );
            ui.label(RichText::new(entry.category.label()).size(10.5).color(TEXT_MUTED));
            if !entry.note.trim().is_empty() {
                ui.label(RichText::new(&entry.note).size(11.0).color(TEXT_MUTED));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(
                    ui,
                    &format!("lib_gl_del_{idx}"),
                    true,
                    IconKind::Trash,
                    Vec2::splat(24.0),
                    "삭제",
                )
                .clicked()
                {
                    delete_idx = Some(idx);
                }
                let star_lbl = if entry.always_include { "항상 포함" } else { "자동 매칭" };
                if action_button(
                    ui,
                    &format!("lib_gl_pin_{idx}"),
                    true,
                    ButtonVariant::Ghost,
                    star_lbl,
                )
                .clicked()
                {
                    toggle_always_idx = Some(idx);
                }
            });
        });
    }
    if delete_idx.is_some() || toggle_always_idx.is_some() {
        let mut updated = work.clone();
        if let Some(di) = delete_idx {
            if di < updated.glossary.len() {
                updated.glossary.remove(di);
            }
        }
        if let Some(ti) = toggle_always_idx {
            if let Some(e) = updated.glossary.get_mut(ti) {
                e.always_include = !e.always_include;
            }
        }
        actions.push(LibraryAction::SaveWork(updated));
    }
}

fn render_work_settings_tab(
    ui: &mut Ui,
    state: &mut LibraryUiState,
    work: &WorkProfile,
    actions: &mut Vec<LibraryAction>,
) {
    let mut draft = work.clone();
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.label(RichText::new("한국어 제목").size(12.0).color(TEXT_SECONDARY));
        let iw = (ui.available_width() - 8.0).clamp(160.0, 360.0);
        if singleline_input(ui, true, &mut draft.ko_title, "작품 제목", iw).changed() {
            changed = true;
        }
    });
    ui.add_space(10.0);
    hairline_divider(ui);
    ui.add_space(10.0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("작품별 문체 설정")
                .font(font_medium(13.0))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if action_button(
                ui,
                "lib_ws_prompt",
                true,
                ButtonVariant::Secondary,
                "프롬프트 미리보기",
            )
            .clicked()
            {
                actions.push(LibraryAction::OpenPromptPreviewForWork(work.id.clone()));
            }
        });
    });
    ui.add_space(8.0);

    let p_idx = match draft.style.preset {
        StylePreset::Standard => 0,
        StylePreset::LightNovel => 1,
        StylePreset::Literary => 2,
        StylePreset::Literal => 3,
        StylePreset::Custom => 4,
    };
    if let Some(np) = pill_segmented(
        ui,
        "lib_ws_preset",
        true,
        p_idx,
        &["표준", "웹소설", "문학", "직역", "직접"],
    ) {
        draft.style.preset = match np {
            1 => StylePreset::LightNovel,
            2 => StylePreset::Literary,
            3 => StylePreset::Literal,
            4 => StylePreset::Custom,
            _ => StylePreset::Standard,
        };
        changed = true;
    }
    ui.add_space(6.0);
    let t_idx = match draft.style.narration_tone {
        NarrationTone::Plain => 0,
        NarrationTone::Polite => 1,
        NarrationTone::Formal => 2,
    };
    if let Some(nt) = pill_segmented(
        ui,
        "lib_ws_tone",
        draft.style.preset != StylePreset::Custom,
        t_idx,
        &["해라체", "해요체", "하십시오체"],
    ) {
        draft.style.narration_tone = match nt {
            1 => NarrationTone::Polite,
            2 => NarrationTone::Formal,
            _ => NarrationTone::Plain,
        };
        changed = true;
    }
    ui.add_space(8.0);
    if toggle_switch(
        ui,
        "lib_ws_quotes",
        true,
        &mut draft.style.convert_quotes,
        "인용부호 자동 치환 (「」→\"\" · 『』→'')",
    ) {
        changed = true;
    }
    ui.add_space(8.0);
    Frame::new()
        .fill(BG_INPUT)
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if ui
                .add(
                    TextEdit::multiline(&mut draft.style.custom_style_note)
                        .frame(false)
                        .hint_text("이 작품 전용 추가 문체 지침")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                changed = true;
            }
        });

    if changed {
        actions.push(LibraryAction::SaveWork(draft));
    }

    ui.add_space(14.0);
    hairline_divider(ui);
    ui.add_space(10.0);

    ui.horizontal(|ui| {
        if work.site_kind != WebSiteKind::Epub {
            if action_button(
                ui,
                "lib_ws_txt_ko",
                true,
                ButtonVariant::Secondary,
                "TXT 내보내기",
            )
            .clicked()
            {
                actions.push(LibraryAction::ExportWorkTxt {
                    work_id: work.id.clone(),
                    bilingual: false,
                });
            }
            if action_button(
                ui,
                "lib_ws_txt_bi",
                true,
                ButtonVariant::Secondary,
                "병기 TXT 내보내기",
            )
            .clicked()
            {
                actions.push(LibraryAction::ExportWorkTxt {
                    work_id: work.id.clone(),
                    bilingual: true,
                });
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let confirming = state.confirm_delete_work_id.as_deref() == Some(&work.id);
            if confirming {
                if action_button(ui, "lib_ws_del_yes", true, ButtonVariant::Danger, "삭제 확인")
                    .clicked()
                {
                    state.confirm_delete_work_id = None;
                    actions.push(LibraryAction::DeleteWork(work.id.clone()));
                }
                if action_button(ui, "lib_ws_del_no", true, ButtonVariant::Ghost, "취소")
                    .clicked()
                {
                    state.confirm_delete_work_id = None;
                }
            } else if action_button(ui, "lib_ws_del", true, ButtonVariant::Danger, "작품 삭제")
                .clicked()
            {
                state.confirm_delete_work_id = Some(work.id.clone());
            }
        });
    });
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
