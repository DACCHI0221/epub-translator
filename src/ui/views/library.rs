use crate::models::{
    GlossaryCategory, GlossaryEntry, NarrationTone, StylePreset, WebSiteKind, WorkProfile,
};
use crate::ui::theme::{
    action_button, action_button_icon, font_jp, font_medium, hairline_divider, icon_button,
    pill_segmented, singleline_input, toggle_switch, underline_tabs, ButtonVariant, IconKind,
    BG_CARD, BG_HOVER, BG_INPUT, BORDER_STRONG, CONTROL_HEIGHT, HAIRLINE_SOLID, ICON_BTN_SIZE,
    RADIUS_CARD, RADIUS_CONTROL, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::scroll_area::ScrollBarVisibility;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Margin, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, Vec2,
};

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
    pub confirm_delete_work_id: Option<String>,
    pub new_gloss_jp: String,
    pub new_gloss_ko: String,
    pub new_gloss_cat: GlossaryCategory,
    pub new_gloss_note: String,
    pub new_gloss_always: bool,
}

pub enum LibraryAction {
    OpenAddWorkModal,
    OpenQuickTranslateModal,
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
}

#[allow(clippy::too_many_arguments)]
pub fn render_library_view(
    ui: &mut Ui,
    ui_state: &mut LibraryUiState,
    works: &[WorkProfile],
    batch_progress: Option<&(String, usize, usize, String)>,
    is_extracting_glossary: bool,
    is_refreshing_toc: bool,
    backend_ready: bool,
) -> Vec<LibraryAction> {
    let mut actions = Vec::new();
    if let Some(work_id) = ui_state.selected_work_id.clone() {
        if let Some(work) = works.iter().find(|w| w.id == work_id) {
            render_work_detail(
                ui,
                ui_state,
                work,
                batch_progress,
                is_extracting_glossary,
                is_refreshing_toc,
                backend_ready,
                &mut actions,
            );
            return actions;
        }
        ui_state.selected_work_id = None;
    }

    render_bookshelf_home(ui, ui_state, works, &mut actions);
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
        ui.label(
            RichText::new("서재")
                .font(font_medium(20.0))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!("{}", works.len()))
                .monospace()
                .size(12.5)
                .color(TEXT_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if action_button_icon(
                ui,
                "lib_add_work",
                true,
                ButtonVariant::Primary,
                IconKind::Plus,
                "작품 추가",
            )
            .clicked()
            {
                actions.push(LibraryAction::OpenAddWorkModal);
            }
            if action_button(
                ui,
                "lib_quick_tr",
                true,
                ButtonVariant::Secondary,
                "빠른 번역",
            )
            .clicked()
            {
                actions.push(LibraryAction::OpenQuickTranslateModal);
            }
        });
    });

    ui.add_space(14.0);

    // Filter tabs + Search + Sort + Grid/List toggle
    ui.horizontal(|ui| {
        let f_idx = match state.filter {
            LibraryFilter::All => 0,
            LibraryFilter::Epub => 1,
            LibraryFilter::Web => 2,
            LibraryFilter::Txt => 3,
        };
        ui.allocate_ui(Vec2::new(260.0, CONTROL_HEIGHT), |ui| {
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

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let is_grid = state.view_mode == LibraryViewMode::Grid;
            if icon_button(
                ui,
                "lib_view_list",
                true,
                IconKind::ListView,
                Vec2::splat(ICON_BTN_SIZE),
                "리스트 보기",
            )
            .clicked()
            {
                state.view_mode = LibraryViewMode::List;
            }
            if icon_button(
                ui,
                "lib_view_grid",
                true,
                IconKind::GridView,
                Vec2::splat(ICON_BTN_SIZE),
                "그리드 보기",
            )
            .clicked()
            {
                state.view_mode = LibraryViewMode::Grid;
            }
            let _ = is_grid;

            let sort_label = match state.sort {
                LibrarySort::Recent => "최근순",
                LibrarySort::Title => "제목순",
                LibrarySort::Progress => "진행률순",
            };
            egui::ComboBox::from_id_salt("lib_sort_combo")
                .selected_text(sort_label)
                .width(88.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.sort, LibrarySort::Recent, "최근순");
                    ui.selectable_value(&mut state.sort, LibrarySort::Title, "제목순");
                    ui.selectable_value(&mut state.sort, LibrarySort::Progress, "진행률순");
                });

            singleline_input(ui, true, &mut state.search_query, "제목·작가 검색", 180.0);
        });
    });

    ui.add_space(12.0);
    hairline_divider(ui);
    ui.add_space(16.0);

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
            ui.add_space(ui.available_height() * 0.24);
            ui.label(
                RichText::new(if works.is_empty() {
                    "서재가 비어 있습니다"
                } else {
                    "검색 결과가 없습니다"
                })
                .font(font_medium(17.0))
                .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("EPUB, 웹소설 URL(카쿠요무·나로우·하멜른), TXT 파일을 추가하세요.")
                    .size(13.0)
                    .color(TEXT_SECONDARY),
            );
            ui.add_space(18.0);
            if action_button_icon(
                ui,
                "lib_empty_add",
                true,
                ButtonVariant::Primary,
                IconKind::Plus,
                "작품 추가",
            )
            .clicked()
            {
                actions.push(LibraryAction::OpenAddWorkModal);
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
                let gap = 14.0_f32;
                let cols = ((avail_w + gap) / 280.0).floor().clamp(1.0, 4.0) as usize;
                let card_w = ((avail_w - gap * (cols.saturating_sub(1)) as f32) / cols as f32)
                    .max(200.0);

                for chunk in filtered.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for w in chunk {
                            render_work_card(ui, w, card_w, actions);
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
            ui.add_space(24.0);
        });
}

fn render_work_card(ui: &mut Ui, work: &WorkProfile, card_w: f32, actions: &mut Vec<LibraryAction>) {
    let ratio = work_progress_ratio(work);
    let (done, total) = work_progress(work);
    let resp = Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_CARD))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(card_w - 32.0);
            ui.set_min_height(128.0);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(work.site_kind.badge())
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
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
                        ui.label(RichText::new(count_str).size(11.0).color(TEXT_MUTED));
                    }
                });
            });
            ui.add_space(10.0);

            ui.add(
                egui::Label::new(
                    RichText::new(work.display_title())
                        .font(font_medium(14.5))
                        .color(TEXT_PRIMARY),
                )
                .truncate(),
            );
            if !work.jp_title.trim().is_empty() && work.jp_title.trim() != work.display_title() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(work.jp_title.trim())
                            .font(font_jp(11.5))
                            .color(TEXT_MUTED),
                    )
                    .truncate(),
                );
            } else if !work.author.trim().is_empty() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(work.author.trim())
                            .size(11.5)
                            .color(TEXT_MUTED),
                    )
                    .truncate(),
                );
            }

            ui.add_space(18.0);

            // Thin 2px progress track
            let tw = ui.available_width().max(40.0);
            let (tr, _) = ui.allocate_exact_size(Vec2::new(tw, 2.0), Sense::hover());
            ui.painter()
                .rect_filled(tr, CornerRadius::ZERO, Color32::from_rgb(0x20, 0x20, 0x26));
            if ratio > 0.002 {
                let fw = (tw * ratio).max(2.0).min(tw);
                ui.painter().rect_filled(
                    Rect::from_min_size(tr.min, Vec2::new(fw, 2.0)),
                    CornerRadius::ZERO,
                    if ratio >= 0.999 { SUCCESS } else { TEXT_PRIMARY },
                );
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if total > 0 {
                    ui.label(
                        RichText::new(format!("{done}/{total}"))
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if action_button(
                        ui,
                        &format!("lib_cont_{}", work.id),
                        true,
                        ButtonVariant::Ghost,
                        "이어 읽기",
                    )
                    .clicked()
                    {
                        actions.push(LibraryAction::ContinueReading(work.id.clone()));
                    }
                });
            });
        })
        .response
        .interact(Sense::click());

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(RADIUS_CARD),
            Stroke::new(1.0_f32, BORDER_STRONG),
            StrokeKind::Inside,
        );
    }
    if resp.clicked() {
        actions.push(LibraryAction::OpenWork(work.id.clone()));
    }
}

fn render_work_row(ui: &mut Ui, work: &WorkProfile, actions: &mut Vec<LibraryAction>) {
    let ratio = work_progress_ratio(work);
    let resp = ui
        .horizontal(|ui| {
            ui.set_height(50.0);
            ui.label(
                RichText::new(work.site_kind.badge())
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(work.display_title())
                        .font(font_medium(13.5))
                        .color(TEXT_PRIMARY),
                );
                if !work.author.trim().is_empty() {
                    ui.label(RichText::new(work.author.trim()).size(11.5).color(TEXT_MUTED));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if action_button(
                    ui,
                    &format!("lib_row_cont_{}", work.id),
                    true,
                    ButtonVariant::Secondary,
                    "이어 읽기",
                )
                .clicked()
                {
                    actions.push(LibraryAction::ContinueReading(work.id.clone()));
                }
                ui.add_space(12.0);
                let meta = if work.site_kind == WebSiteKind::Epub {
                    format!("{:.0}%", ratio * 100.0)
                } else {
                    format!("{}화 · {:.0}%", work.episodes.len(), ratio * 100.0)
                };
                ui.label(RichText::new(meta).size(12.0).color(TEXT_MUTED));
            });
        })
        .response
        .interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter().rect_filled(
            resp.rect,
            CornerRadius::same(RADIUS_CONTROL),
            Color32::from_rgba_unmultiplied(BG_HOVER.r(), BG_HOVER.g(), BG_HOVER.b(), 80),
        );
    }
    if resp.clicked() {
        actions.push(LibraryAction::OpenWork(work.id.clone()));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_work_detail(
    ui: &mut Ui,
    state: &mut LibraryUiState,
    work: &WorkProfile,
    batch_progress: Option<&(String, usize, usize, String)>,
    is_extracting_glossary: bool,
    is_refreshing_toc: bool,
    backend_ready: bool,
    actions: &mut Vec<LibraryAction>,
) {
    let is_batch_here = batch_progress.is_some_and(|(wid, _, _, _)| wid == &work.id);

    ui.horizontal(|ui| {
        if action_button(ui, "lib_wd_back", true, ButtonVariant::Ghost, "← 서재").clicked() {
            actions.push(LibraryAction::BackToHome);
        }
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if action_button(
                ui,
                "lib_wd_cont",
                true,
                ButtonVariant::Primary,
                "이어 읽기",
            )
            .clicked()
            {
                actions.push(LibraryAction::ContinueReading(work.id.clone()));
            }
            if work.site_kind != WebSiteKind::Epub {
                if is_batch_here {
                    if action_button(ui, "lib_wd_stop_batch", true, ButtonVariant::Danger, "중지")
                        .clicked()
                    {
                        actions.push(LibraryAction::StopBatchTranslate);
                    }
                } else if action_button(
                    ui,
                    "lib_wd_batch",
                    backend_ready && !work.episodes.is_empty(),
                    ButtonVariant::Secondary,
                    "일괄 번역",
                )
                .clicked()
                {
                    actions.push(LibraryAction::StartBatchTranslate(work.id.clone()));
                }

                if work.home_url.is_some() {
                    if action_button(
                        ui,
                        "lib_wd_toc",
                        !is_refreshing_toc,
                        ButtonVariant::Secondary,
                        if is_refreshing_toc {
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

    ui.add_space(12.0);
    ui.label(
        RichText::new(work.display_title())
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(4.0);
    let sub_parts: Vec<&str> = [
        work.site_kind.badge(),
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
    ui.label(RichText::new(sub_parts.join(" · ")).size(12.5).color(TEXT_MUTED));

    if let Some((_, idx, total, ep_title)) = batch_progress.filter(|(wid, _, _, _)| wid == &work.id)
    {
        ui.add_space(10.0);
        ui.label(
            RichText::new(format!("일괄 번역 중 ({idx}/{total}) · {ep_title}"))
                .size(12.0)
                .color(TEXT_SECONDARY),
        );
    }

    ui.add_space(16.0);
    let tab_idx = match state.detail_tab {
        WorkDetailTab::Episodes => 0,
        WorkDetailTab::Glossary => 1,
        WorkDetailTab::Settings => 2,
    };
    if let Some(nt) = underline_tabs(
        ui,
        "lib_wd_tabs",
        true,
        tab_idx,
        &["목차", "용어집", "작품 설정"],
    ) {
        state.detail_tab = match nt {
            1 => WorkDetailTab::Glossary,
            2 => WorkDetailTab::Settings,
            _ => WorkDetailTab::Episodes,
        };
    }
    ui.add_space(16.0);

    ScrollArea::vertical()
        .id_salt(("lib_wd_scroll", &work.id, tab_idx))
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .show(ui, |ui| match state.detail_tab {
            WorkDetailTab::Episodes => render_episodes_tab(ui, work, actions),
            WorkDetailTab::Glossary => {
                render_glossary_tab(ui, state, work, is_extracting_glossary, backend_ready, actions)
            }
            WorkDetailTab::Settings => render_work_settings_tab(ui, state, work, actions),
        });
}

fn render_episodes_tab(ui: &mut Ui, work: &WorkProfile, actions: &mut Vec<LibraryAction>) {
    if work.site_kind == WebSiteKind::Epub {
        let (done, total) = work_progress(work);
        ui.label(
            RichText::new(format!("EPUB 파일 · {done}/{total} 문장 번역됨"))
                .size(13.0)
                .color(TEXT_SECONDARY),
        );
        if let Some(ref p) = work.epub_path {
            ui.add_space(4.0);
            ui.label(
                RichText::new(p.to_string_lossy().into_owned())
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
        }
        return;
    }

    if work.episodes.is_empty() {
        ui.label(
            RichText::new("등록된 회차가 없습니다.")
                .size(13.0)
                .color(TEXT_MUTED),
        );
        return;
    }

    for (idx, ep) in work.episodes.iter().enumerate() {
        if idx > 0 {
            hairline_divider(ui);
        }
        ui.horizontal(|ui| {
            ui.set_height(40.0);
            ui.label(
                RichText::new(format!("{}.", ep.order))
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            let title_resp = ui.add(
                egui::Label::new(
                    RichText::new(&ep.title)
                        .font(if work.last_episode_id.as_deref() == Some(&ep.episode_id) {
                            font_medium(13.0)
                        } else {
                            egui::FontId::proportional(13.0)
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

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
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
                        .size(11.5)
                        .color(if ep.translated_count >= ep.total_count {
                            SUCCESS
                        } else {
                            TEXT_MUTED
                        }),
                    );
                } else if ep.cached {
                    ui.label(RichText::new("캐시됨").size(11.5).color(TEXT_MUTED));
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
                .font(font_medium(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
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
    ui.add_space(10.0);

    // Add entry row
    ui.horizontal(|ui| {
        singleline_input(ui, true, &mut state.new_gloss_jp, "원문 (JP)", 150.0);
        singleline_input(ui, true, &mut state.new_gloss_ko, "번역 (KO)", 150.0);
        egui::ComboBox::from_id_salt("lib_gl_cat")
            .selected_text(state.new_gloss_cat.label())
            .width(84.0)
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
        singleline_input(ui, true, &mut state.new_gloss_note, "메모", 140.0);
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
    ui.add_space(12.0);
    hairline_divider(ui);

    if work.glossary.is_empty() {
        ui.add_space(16.0);
        ui.label(
            RichText::new("등록된 용어가 없습니다.")
                .size(12.5)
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
            ui.set_height(36.0);
            ui.label(RichText::new(&entry.source_jp).font(font_jp(12.5)).color(TEXT_SECONDARY));
            ui.label(RichText::new("→").color(TEXT_MUTED));
            ui.label(
                RichText::new(&entry.target_ko)
                    .font(font_medium(12.5))
                    .color(TEXT_PRIMARY),
            );
            ui.label(RichText::new(entry.category.label()).size(11.0).color(TEXT_MUTED));
            if !entry.note.trim().is_empty() {
                ui.label(RichText::new(&entry.note).size(11.5).color(TEXT_MUTED));
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_button(
                    ui,
                    &format!("lib_gl_del_{idx}"),
                    true,
                    IconKind::Trash,
                    Vec2::splat(26.0),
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
        ui.label(RichText::new("한국어 제목").size(12.5).color(TEXT_SECONDARY));
        if singleline_input(ui, true, &mut draft.ko_title, "작품 제목", 320.0).changed() {
            changed = true;
        }
    });
    ui.add_space(12.0);
    hairline_divider(ui);
    ui.add_space(12.0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("작품별 문체 설정")
                .font(font_medium(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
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
    ui.add_space(8.0);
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

    ui.add_space(18.0);
    hairline_divider(ui);
    ui.add_space(14.0);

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
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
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
