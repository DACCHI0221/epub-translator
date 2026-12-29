use crate::ai::translator::save_doc_checkpoint;
use crate::epub::parser::strip_html_tags;
use crate::library;
use crate::models::{
    AppConfig, BilingualLayout, ChapterElement, DocumentSource, EpubDocument, NovelDocument,
    ReaderMaxWidth, ReaderTheme, SentenceStatus, TranslationProvider, WorkProfile,
};
use crate::ui::theme::{
    action_button, action_button_sized, apply_reader_font, font_jp, font_medium, font_reader,
    hairline_divider, icon_button, icon_segmented_control, modern_slider, paint_svg_in_rect,
    pill_segmented, toggle_switch, ButtonVariant, IconKind, ACCENT, BG_CARD, BG_CHROME, BG_RAISED,
    BORDER_STRONG, CONTROL_HEIGHT, ERROR, ICON_BTN_SIZE, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL,
    SUCCESS, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::scroll_area::ScrollBarVisibility;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Frame, Id, Key, Layout,
    Margin, Modifiers, Order, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2,
};
use std::collections::{HashMap, HashSet};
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

#[derive(Clone, Copy)]
struct ReaderPalette {
    bg: Color32,
    surface: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    dim: Color32,
}

fn reader_palette(theme: ReaderTheme) -> ReaderPalette {
    match theme {
        ReaderTheme::Paper => ReaderPalette {
            bg: Color32::from_rgb(0xF6, 0xF4, 0xEF),
            surface: Color32::from_rgb(0xED, 0xEA, 0xE2),
            border: Color32::from_rgb(0xD7, 0xD2, 0xC6),
            text: Color32::from_rgb(0x1F, 0x1D, 0x1A),
            muted: Color32::from_rgb(0x6E, 0x6A, 0x61),
            dim: Color32::from_rgb(0x94, 0x8F, 0x84),
        },
        ReaderTheme::Sepia => ReaderPalette {
            bg: Color32::from_rgb(0xF2, 0xE7, 0xD3),
            surface: Color32::from_rgb(0xE8, 0xDA, 0xC0),
            border: Color32::from_rgb(0xD2, 0xC2, 0xA4),
            text: Color32::from_rgb(0x3C, 0x2F, 0x22),
            muted: Color32::from_rgb(0x7B, 0x68, 0x53),
            dim: Color32::from_rgb(0x9B, 0x88, 0x71),
        },
        ReaderTheme::DimDark => ReaderPalette {
            bg: Color32::from_rgb(0x18, 0x18, 0x1B),
            surface: Color32::from_rgb(0x22, 0x22, 0x27),
            border: Color32::from_rgb(0x32, 0x32, 0x3A),
            text: Color32::from_rgb(0xE4, 0xE4, 0xE7),
            muted: Color32::from_rgb(0x8E, 0x8E, 0x98),
            dim: Color32::from_rgb(0x66, 0x66, 0x72),
        },
        ReaderTheme::OledDark => ReaderPalette {
            bg: Color32::from_rgb(0x00, 0x00, 0x00),
            surface: Color32::from_rgb(0x0E, 0x0E, 0x10),
            border: Color32::from_rgb(0x24, 0x24, 0x2C),
            text: Color32::from_rgb(0xED, 0xED, 0xEF),
            muted: Color32::from_rgb(0x9C, 0x9C, 0xA6),
            dim: Color32::from_rgb(0x66, 0x66, 0x70),
        },
    }
}

pub enum ActiveReaderDoc<'a> {
    Epub(&'a Arc<RwLock<EpubDocument>>),
    Novel {
        doc: &'a Arc<RwLock<NovelDocument>>,
        work: Option<&'a WorkProfile>,
    },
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
    pub opened_time: f64,
    pub chapter_filename: String,
    pub para_tag_id: String,
    pub para_id: usize,
    pub para_key: (usize, usize),
    pub sent_id: String,
    pub orig_text: String,
    pub current_text: String,
    pub copy_text: String,
    pub work_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ImageContextMenu {
    pub pos: Pos2,
    pub opened_time: f64,
    pub cache_key: String,
    pub chapter_idx: usize,
    pub chapter_filename: String,
    pub el_idx: usize,
    pub current_caption: Option<String>,
}

pub struct ReaderState {
    pub mode: ReaderMode,
    pub is_fullscreen: bool,
    pub show_bilingual: bool,
    pub bilingual_layout: BilingualLayout,
    pub theme: ReaderTheme,
    pub font_family: String,
    pub custom_font_input: String,
    pub max_width: ReaderMaxWidth,
    pub first_line_indent: bool,
    pub auto_hide_bar: bool,
    pub font_size: f32,
    pub line_height: f32,
    pub paragraph_spacing: f32,
    pub spread_zero_one: bool,
    pub spread_rtl: bool,
    pub settings_popover_open: bool,
    pub settings_tab: u8,
    pub fs_settings_open: bool,
    pub status_notice: Option<(String, bool, f64)>,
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
    pub editing_caption: Option<(String, usize)>,
    pub editing_caption_buf: String,
    pub context_menu: Option<ReaderContextMenu>,
    pub image_menu: Option<ImageContextMenu>,
    pub revealed_orig_paras: HashSet<(usize, usize)>,
    pub top_bar_hidden: bool,
    pub last_scroll_y: f32,
    pub pending_jump_pos: Option<(String, String)>,
    pub failed_jump_cursor: usize,
    pub row_heights: HashMap<(usize, usize), f32>,
    pub layout_sig: (u32, u32, u32, bool, u8, bool, u32),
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
            bilingual_layout: BilingualLayout::Interlinear,
            theme: ReaderTheme::OledDark,
            font_family: "pretendard".to_string(),
            custom_font_input: String::new(),
            max_width: ReaderMaxWidth::Normal,
            first_line_indent: false,
            auto_hide_bar: false,
            font_size: 16.0,
            line_height: 1.68,
            paragraph_spacing: 16.0,
            spread_zero_one: false,
            spread_rtl: false,
            settings_popover_open: false,
            settings_tab: 0,
            fs_settings_open: false,
            status_notice: None,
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
            editing_caption: None,
            editing_caption_buf: String::new(),
            context_menu: None,
            image_menu: None,
            revealed_orig_paras: HashSet::new(),
            top_bar_hidden: false,
            last_scroll_y: 0.0,
            pending_jump_pos: None,
            failed_jump_cursor: 0,
            row_heights: HashMap::new(),
            layout_sig: (160, 168, 160, true, 0, false, 720),
            image_dims: HashMap::new(),
            image_textures: HashMap::new(),
            content_version: 0,
        }
    }
}

impl ReaderState {
    pub fn apply_saved_config(&mut self, cfg: &AppConfig) {
        self.font_size = cfg.reader_font_size.clamp(13.0, 28.0);
        self.line_height = cfg.reader_line_height.clamp(1.30, 2.30);
        self.paragraph_spacing = cfg.reader_paragraph_spacing.clamp(6.0, 36.0);
        self.spread_zero_one = cfg.reader_spread_zero_one;
        self.spread_rtl = cfg.reader_spread_rtl;
        self.theme = cfg.reader_theme;
        self.font_family = if cfg.reader_font_family.trim().is_empty() {
            "pretendard".to_string()
        } else {
            cfg.reader_font_family.clone()
        };
        self.max_width = cfg.reader_max_width;
        self.first_line_indent = cfg.reader_first_line_indent;
        self.auto_hide_bar = cfg.reader_auto_hide_bar;
        self.bilingual_layout = cfg.reader_bilingual_layout;
        self.show_bilingual = cfg.reader_show_bilingual;
    }

    pub fn write_back_config(&self, cfg: &mut AppConfig) {
        cfg.reader_font_size = self.font_size.clamp(13.0, 28.0);
        cfg.reader_line_height = self.line_height.clamp(1.30, 2.30);
        cfg.reader_paragraph_spacing = self.paragraph_spacing.clamp(6.0, 36.0);
        cfg.reader_spread_zero_one = self.spread_zero_one;
        cfg.reader_spread_rtl = self.spread_rtl;
        cfg.reader_theme = self.theme;
        cfg.reader_font_family = self.font_family.clone();
        cfg.reader_max_width = self.max_width;
        cfg.reader_first_line_indent = self.first_line_indent;
        cfg.reader_auto_hide_bar = self.auto_hide_bar;
        cfg.reader_bilingual_layout = self.bilingual_layout;
        cfg.reader_show_bilingual = self.show_bilingual;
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
        self.editing_caption = None;
        self.editing_caption_buf.clear();
        self.context_menu = None;
        self.image_menu = None;
        self.revealed_orig_paras.clear();
        self.top_bar_hidden = false;
        self.last_scroll_y = 0.0;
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
    OpenWork(String),
    OpenEpisode { work_id: String, episode_id: String },
    BackToLibrary(Option<String>),
    ToggleFullscreen,
    PreferencesChanged,
    RetranslateSentence { filename: String, sent_id: String },
    RetranslateParagraph { filename: String, tag_id: String, para_id: usize },
    TranslateIllustration { filename: String, el_idx: usize },
    SaveIllustrationCaption { filename: String, el_idx: usize, caption: Option<String> },
    StartActiveTranslation,
    StopActiveTranslation,
    QuickProviderChanged(TranslationProvider),
    ToggleAutoTranslateIllustrations,
    OpenBackendSettings,
    OpenWebEpisodeUrl(String),
    ExportNovelTxt,
    AddToGlossary { work_id: String, source_jp: String },
}

pub struct ReaderViewContext<'a> {
    pub active_doc: Option<ActiveReaderDoc<'a>>,
    pub library_works: &'a [WorkProfile],
    pub checkpoint_source: Option<&'a PathBuf>,
    pub is_translating: bool,
    pub tok_per_sec: Option<f32>,
    pub retranslating_sent: Option<&'a (String, String)>,
    pub translating_image: Option<&'a (String, usize)>,
    pub backend_ready: bool,
    pub backend_ready_hint: &'a str,
    pub active_provider: TranslationProvider,
    pub backend_summary: &'a str,
    pub auto_translate_illustrations: bool,
    pub last_translated_pos: Option<&'a (String, String)>,
    pub pending_manual_pos: Option<&'a (String, String)>,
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
    BlankSeparator {
        chapter_idx: usize,
        item_idx: usize,
    },
    Paragraph {
        chapter_idx: usize,
        chapter_filename: String,
        para_tag_id: String,
        para_id: usize,
        item_idx: usize,
        is_heading: bool,
        orig_display: String,
        sentences: Vec<ReaderSentence>,
    },
    Image {
        chapter_idx: usize,
        chapter_filename: String,
        el_idx: usize,
        item_idx: usize,
        cache_key: String,
        dims: (u32, u32),
        ocr_translation: Option<String>,
    },
}

impl FlatItem {
    fn key(&self) -> (usize, usize) {
        match self {
            FlatItem::ChapterDivider { chapter_idx, .. } => (*chapter_idx, usize::MAX),
            FlatItem::BlankSeparator {
                chapter_idx,
                item_idx,
            }
            | FlatItem::Paragraph {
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
            | FlatItem::BlankSeparator { chapter_idx, .. }
            | FlatItem::Paragraph { chapter_idx, .. }
            | FlatItem::Image { chapter_idx, .. } => *chapter_idx,
        }
    }
}

pub fn render_reader_view(
    ui: &mut Ui,
    state: &mut ReaderState,
    ctx_view: ReaderViewContext<'_>,
) -> Vec<ReaderAction> {
    let mut actions = Vec::new();
    let ReaderViewContext {
        active_doc,
        library_works,
        checkpoint_source,
        is_translating,
        tok_per_sec,
        retranslating_sent,
        translating_image,
        backend_ready,
        backend_ready_hint,
        active_provider,
        backend_summary,
        auto_translate_illustrations,
        last_translated_pos,
        pending_manual_pos,
    } = ctx_view;

    apply_reader_font(ui.ctx(), &state.font_family);
    let pal = reader_palette(state.theme);

    let Some(active) = active_doc else {
        Frame::new().fill(pal.bg).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.18).max(40.0));
                ui.label(
                    RichText::new(if library_works.is_empty() {
                        "서재에 등록된 작품이 없습니다"
                    } else {
                        "서재에서 작품 선택"
                    })
                    .font(font_medium(16.5))
                    .color(pal.text),
                );
                ui.add_space(6.0);
                if library_works.is_empty() {
                    ui.label(
                        RichText::new("서재의 + 버튼으로 EPUB·웹소설·TXT를 추가하세요.")
                            .size(12.5)
                            .color(pal.muted),
                    );
                    ui.add_space(14.0);
                    if action_button(
                        ui,
                        "rd_back_lib_empty",
                        true,
                        ButtonVariant::Primary,
                        "서재로 이동",
                    )
                    .clicked()
                    {
                        actions.push(ReaderAction::BackToLibrary(None));
                    }
                } else {
                    ui.add_space(12.0);
                    let list_w = ui.available_width().min(440.0);
                    Frame::new()
                        .fill(pal.surface)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(RADIUS_CARD))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(list_w);
                            ScrollArea::vertical()
                                .id_salt("rd_empty_lib_scroll")
                                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                                .max_height(320.0)
                                .show(ui, |ui| {
                                    for (idx, w) in library_works.iter().enumerate() {
                                        if idx > 0 {
                                            let (hr, _) = ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 1.0),
                                                Sense::hover(),
                                            );
                                            ui.painter().line_segment(
                                                [hr.left_center(), hr.right_center()],
                                                Stroke::new(1.0_f32, pal.border),
                                            );
                                        }
                                        let (done, total) = if w.site_kind == crate::models::WebSiteKind::Epub {
                                            (w.epub_done_sentences, w.epub_total_sentences)
                                        } else {
                                            (
                                                w.episodes.iter().map(|e| e.translated_count).sum(),
                                                w.episodes.iter().map(|e| e.total_count).sum(),
                                            )
                                        };
                                        let pct_str = if total > 0 {
                                            format!("{:.0}%", (done as f32 / total as f32 * 100.0).clamp(0.0, 100.0))
                                        } else if w.site_kind == crate::models::WebSiteKind::Epub {
                                            "-".to_string()
                                        } else {
                                            format!("{}화", w.episodes.len())
                                        };
                                        let row_resp = ui
                                            .horizontal(|ui| {
                                                ui.set_height(36.0);
                                                ui.label(
                                                    RichText::new(w.site_kind.badge())
                                                        .size(10.5)
                                                        .color(pal.dim),
                                                );
                                                ui.add_space(6.0);
                                                let tw = (ui.available_width() - 60.0).max(80.0);
                                                ui.add_sized(
                                                    [tw, 20.0],
                                                    egui::Label::new(
                                                        RichText::new(w.display_title())
                                                            .font(font_medium(12.5))
                                                            .color(pal.text),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.label(
                                                        RichText::new(pct_str)
                                                            .size(11.0)
                                                            .color(pal.muted),
                                                    );
                                                });
                                            })
                                            .response
                                            .interact(Sense::click());
                                        if row_resp.hovered() {
                                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                            ui.painter().rect_filled(
                                                row_resp.rect,
                                                CornerRadius::same(RADIUS_CONTROL),
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14),
                                            );
                                        }
                                        if row_resp.clicked() {
                                            actions.push(ReaderAction::OpenWork(w.id.clone()));
                                        }
                                    }
                                });
                        });
                    ui.add_space(12.0);
                    if action_button(
                        ui,
                        "rd_back_lib_empty",
                        true,
                        ButtonVariant::Ghost,
                        "서재로 이동",
                    )
                    .clicked()
                    {
                        actions.push(ReaderAction::BackToLibrary(None));
                    }
                }
            });
        });
        return actions;
    };

    let (
        is_novel,
        work_id_opt,
        prev_ep_url,
        next_ep_url,
        book_title,
        chapter_names,
        flat_items,
        done_cnt,
        total_cnt,
    ) = match &active {
        ActiveReaderDoc::Epub(doc_lock) => {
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
                        ChapterElement::Image {
                            src_path,
                            bytes,
                            ocr_translation,
                        } => {
                            let cache_key = format!("rd:{}:{}:{}", ch.filename, el_idx, src_path);
                            let dims = *state
                                .image_dims
                                .entry(cache_key.clone())
                                .or_insert_with(|| probe_image_dims(bytes));
                            flat.push(FlatItem::Image {
                                chapter_idx: ch_idx,
                                chapter_filename: ch.filename.clone(),
                                el_idx,
                                item_idx,
                                cache_key,
                                dims,
                                ocr_translation: ocr_translation.clone(),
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
                                    para_tag_id: p.tag_id.clone(),
                                    para_id: item_idx,
                                    item_idx,
                                    is_heading: p.tag_name.starts_with('h'),
                                    orig_display: p.orig_display.clone(),
                                    sentences,
                                });
                                item_idx += 1;
                            }
                        }
                    }
                }
            }
            (false, None, None, None, title, names, flat, done_cnt, total_cnt)
        }
        ActiveReaderDoc::Novel { doc: novel_lock, work } => {
            let doc = novel_lock.read().unwrap();
            let title = doc.title.clone();
            let mut prev_u = None;
            let mut next_u = None;
            if let DocumentSource::WebEpisode {
                prev_url, next_url, ..
            } = &doc.source
            {
                prev_u = prev_url.clone();
                next_u = next_url.clone();
            }
            if let (Some(w), Some(ep_id)) = (*work, doc.episode_id.as_deref()) {
                if let Some(pos) = w.episodes.iter().position(|e| e.episode_id == ep_id) {
                    if prev_u.is_none() && pos > 0 {
                        let u = w.episodes[pos - 1].url.clone();
                        if !u.is_empty() {
                            prev_u = Some(u);
                        }
                    }
                    if next_u.is_none() && pos + 1 < w.episodes.len() {
                        let u = w.episodes[pos + 1].url.clone();
                        if !u.is_empty() {
                            next_u = Some(u);
                        }
                    }
                }
            }
            let done_cnt = doc.completed_sentences();
            let total_cnt = doc.total_sentences();
            state.selected_chapter_idx = 0;

            let mut flat = Vec::new();
            flat.push(FlatItem::ChapterDivider {
                chapter_idx: 0,
                short_title: if doc.work_title_jp.is_empty() {
                    doc.title.clone()
                } else {
                    format!("{} · {}", doc.work_title_jp, doc.title)
                },
            });
            for (idx, p) in doc.paragraphs.iter().enumerate() {
                if p.is_blank_separator {
                    flat.push(FlatItem::BlankSeparator {
                        chapter_idx: 0,
                        item_idx: idx,
                    });
                    continue;
                }
                let orig_joined = p
                    .sentences
                    .iter()
                    .map(|s| s.orig_display.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let sentences: Vec<ReaderSentence> = p
                    .sentences
                    .iter()
                    .map(|s| ReaderSentence {
                        sent_id: s.sent_id.clone(),
                        orig_display: s.orig_display.clone(),
                        trans: s.trans.clone(),
                        status: s.status,
                    })
                    .collect();
                if !sentences.is_empty() {
                    flat.push(FlatItem::Paragraph {
                        chapter_idx: 0,
                        chapter_filename: doc.id.clone(),
                        para_tag_id: String::new(),
                        para_id: p.para_id,
                        item_idx: idx,
                        is_heading: p.is_heading,
                        orig_display: orig_joined,
                        sentences,
                    });
                }
            }
            (
                true,
                doc.work_id.clone(),
                prev_u,
                next_u,
                title,
                vec![doc.title.clone()],
                flat,
                done_cnt,
                total_cnt,
            )
        }
    };

    let avail_w = ui.available_width();
    let spread_active =
        state.mode == ReaderMode::PageFlip && state.is_fullscreen && avail_w >= 960.0;
    let pref_w = state.max_width.px();
    let col_w = match state.mode {
        ReaderMode::ContinuousScroll => pref_w.min((avail_w - 40.0).max(320.0)),
        ReaderMode::PageFlip => {
            if spread_active {
                let margin_w = (avail_w * 0.11).clamp(72.0, 160.0);
                let spread_w = (avail_w - margin_w * 2.0).max(640.0);
                let gutter_w = 56.0_f32;
                ((spread_w - gutter_w) * 0.5).clamp(280.0, 580.0)
            } else {
                pref_w.min((avail_w - 160.0).max(320.0))
            }
        }
    };

    let cur_sig = (
        (state.font_size * 10.0).round() as u32,
        (state.line_height * 100.0).round() as u32,
        (state.paragraph_spacing * 10.0).round() as u32,
        state.show_bilingual,
        match state.bilingual_layout {
            BilingualLayout::Interlinear => 0,
            BilingualLayout::Split => 1,
        },
        state.first_line_indent,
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

    let hover_top_zone = ui.input(|i| {
        i.pointer
            .hover_pos()
            .is_some_and(|p| p.y <= ui.min_rect().top() + 56.0)
    });
    let show_top_bar = !state.is_fullscreen
        && (!state.auto_hide_bar
            || !state.top_bar_hidden
            || state.settings_popover_open
            || state.mode == ReaderMode::PageFlip
            || hover_top_zone);

    let mut pending_save: Option<(String, String, String)> = None;
    let mut pending_caption_save: Option<(String, usize, Option<String>)> = None;

    Frame::new().fill(pal.bg).show(ui, |ui| {
        ui.set_min_size(ui.available_size());

        if show_top_bar {
            Frame::new()
                .fill(pal.bg)
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    let bar_w = ui.available_width();
                    ui.set_width(bar_w);
                    let compact_bar = bar_w < 820.0;
                    let progress_text = match (is_translating, compact_bar, tok_per_sec) {
                        (true, false, Some(tps)) => {
                            format!("번역 중 · {done_cnt}/{total_cnt} · {tps:.1} tok/s")
                        }
                        (true, false, None) => format!("번역 중 · {done_cnt}/{total_cnt}"),
                        (true, true, Some(tps)) => format!("{done_cnt}/{total_cnt} · {tps:.1} t/s"),
                        _ => format!("{done_cnt}/{total_cnt}"),
                    };

                    ui.horizontal(|ui| {
                        ui.set_height(CONTROL_HEIGHT);

                        if action_button(ui, "rd_back_lib", true, ButtonVariant::Ghost, "← 서재")
                            .clicked()
                        {
                            actions.push(ReaderAction::BackToLibrary(work_id_opt.clone()));
                        }

                        if is_novel {
                            if let Some(ref pu) = prev_ep_url {
                                if icon_button(
                                    ui,
                                    "rd_prev_ep",
                                    true,
                                    IconKind::ChevronLeft,
                                    Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                                    "이전 화",
                                )
                                .clicked()
                                {
                                    actions.push(ReaderAction::OpenWebEpisodeUrl(pu.clone()));
                                }
                            }
                            let work_for_combo = match &active {
                                ActiveReaderDoc::Novel { work: Some(w), .. }
                                    if !w.episodes.is_empty() =>
                                {
                                    Some(*w)
                                }
                                _ => None,
                            };
                            let cur_ep_id_opt = match &active {
                                ActiveReaderDoc::Novel { doc, .. } => {
                                    doc.read().unwrap().episode_id.clone()
                                }
                                _ => None,
                            };
                            let combo_w = (bar_w * 0.24).clamp(110.0, 220.0);
                            if let Some(w) = work_for_combo {
                                let mut chosen_eid: Option<String> = None;
                                ui.scope(|ui| {
                                    ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
                                    egui::ComboBox::from_id_salt("rd_novel_ep_select")
                                        .selected_text(&book_title)
                                        .width(combo_w)
                                        .show_ui(ui, |ui| {
                                            for ep in &w.episodes {
                                                let sel = cur_ep_id_opt.as_deref()
                                                    == Some(ep.episode_id.as_str());
                                                if ui.selectable_label(sel, &ep.title).clicked()
                                                    && !sel
                                                {
                                                    chosen_eid = Some(ep.episode_id.clone());
                                                }
                                            }
                                        });
                                });
                                if let Some(eid) = chosen_eid {
                                    actions.push(ReaderAction::OpenEpisode {
                                        work_id: w.id.clone(),
                                        episode_id: eid,
                                    });
                                }
                            } else {
                                ui.add_sized(
                                    [combo_w.min(200.0), CONTROL_HEIGHT],
                                    egui::Label::new(
                                        RichText::new(&book_title)
                                            .font(font_medium(13.0))
                                            .color(pal.text),
                                    )
                                    .truncate(),
                                );
                            }
                            if let Some(ref nu) = next_ep_url {
                                if icon_button(
                                    ui,
                                    "rd_next_ep",
                                    true,
                                    IconKind::ChevronRight,
                                    Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                                    "다음 화",
                                )
                                .clicked()
                                {
                                    actions.push(ReaderAction::OpenWebEpisodeUrl(nu.clone()));
                                }
                            }
                        } else {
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
                            let combo_w = (bar_w * 0.24).clamp(100.0, 220.0);
                            let combo_text = if combo_w < 165.0 {
                                cur_short.to_string()
                            } else {
                                format!("{book_title} · {cur_short}")
                            };
                            let prev_combo_idx = state.selected_chapter_idx;
                            ui.scope(|ui| {
                                ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
                                egui::ComboBox::from_id_salt("rd_chapter_select")
                                    .selected_text(combo_text)
                                    .width(combo_w)
                                    .show_ui(ui, |ui| {
                                        for (idx, fname) in chapter_names.iter().enumerate() {
                                            let short =
                                                fname.rsplit('/').next().unwrap_or(fname.as_str());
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
                        }

                        ui.add_space(4.0);
                        ui.label(RichText::new(progress_text).size(11.5).color(pal.muted));

                        if !is_novel && !compact_bar {
                            if action_button(
                                ui,
                                "rd_goto_translating",
                                translating_target.is_some(),
                                ButtonVariant::Ghost,
                                "위치",
                            )
                            .on_hover_text("실패 또는 현재 번역 위치로 이동")
                            .clicked()
                            {
                                if let Some((ch_idx, item_idx)) = translating_target {
                                    if has_failed_cycle {
                                        state.failed_jump_cursor =
                                            state.failed_jump_cursor.wrapping_add(1);
                                    }
                                    state.selected_chapter_idx = ch_idx;
                                    state.editing_sent_id = None;
                                    if state.mode == ReaderMode::ContinuousScroll {
                                        state.pending_scroll_to_item = Some((ch_idx, item_idx));
                                    } else {
                                        state.pending_page_item = Some(item_idx);
                                        state.current_page_idx = 0;
                                    }
                                }
                            }
                        }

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
                            let aa_btn = action_button_sized(
                                ui,
                                "rd_aa_btn",
                                true,
                                if state.settings_popover_open {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                },
                                "Aa",
                                40.0,
                            );
                            settings_btn_rect = Some(aa_btn.rect);
                            if aa_btn.on_hover_text("읽기 설정").clicked() {
                                state.settings_popover_open = !state.settings_popover_open;
                            }

                            if is_novel {
                                ui.add_space(4.0);
                                if icon_button(
                                    ui,
                                    "rd_export_txt",
                                    true,
                                    IconKind::Download,
                                    Vec2::new(ICON_BTN_SIZE, CONTROL_HEIGHT),
                                    "TXT 저장",
                                )
                                .clicked()
                                {
                                    actions.push(ReaderAction::ExportNovelTxt);
                                }
                            }
                            ui.add_space(4.0);
                            if is_translating {
                                if action_button(
                                    ui,
                                    "rd_active_stop",
                                    true,
                                    ButtonVariant::Danger,
                                    "중지",
                                )
                                .clicked()
                                {
                                    actions.push(ReaderAction::StopActiveTranslation);
                                }
                            } else if is_novel || done_cnt < total_cnt {
                                let btn = action_button(
                                    ui,
                                    "rd_active_start",
                                    backend_ready,
                                    ButtonVariant::Primary,
                                    if done_cnt > 0 && done_cnt < total_cnt {
                                        "이어서 번역"
                                    } else {
                                        "번역 시작"
                                    },
                                );
                                let btn = if !backend_ready && !backend_ready_hint.is_empty() {
                                    btn.on_hover_text(backend_ready_hint)
                                } else {
                                    btn
                                };
                                if btn.clicked() {
                                    actions.push(ReaderAction::StartActiveTranslation);
                                }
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
                                    (IconKind::ScrollMode, "연속 스크롤"),
                                    (IconKind::PageMode, "페이지 넘김"),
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

            let w = ui.available_width();
            let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
            ui.painter()
                .line_segment([hr.left_center(), hr.right_center()], Stroke::new(1.0_f32, pal.border));
        }

        if let Some(new_mode) = mode_switched {
            match new_mode {
                ReaderMode::PageFlip => {
                    if let Some((ch_idx, item_idx)) = ui
                        .ctx()
                        .data(|d| d.get_temp::<(usize, usize)>(scroll_anchor_id))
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
                    if let Some((ch_idx, item_idx)) = ui
                        .ctx()
                        .data(|d| d.get_temp::<(usize, usize)>(page_anchor_id))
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
            state.image_menu = None;
        }

        let block_reader_keys = state.lightbox.is_some()
            || state.settings_popover_open
            || state.fs_settings_open
            || state.editing_sent_id.is_some()
            || state.editing_caption.is_some()
            || state.context_menu.is_some()
            || state.image_menu.is_some();

        let epub_opt = match &active {
            ActiveReaderDoc::Epub(d) => Some(*d),
            ActiveReaderDoc::Novel { .. } => None,
        };
        let _ = is_novel;

        match state.mode {
            ReaderMode::ContinuousScroll => {
                render_continuous_scroll(
                    ui,
                    state,
                    pal,
                    epub_opt,
                    work_id_opt.as_deref(),
                    is_novel,
                    &flat_items,
                    col_w,
                    scroll_anchor_id,
                    retranslating_sent,
                    translating_image,
                    &mut pending_save,
                    &mut pending_caption_save,
                );
            }
            ReaderMode::PageFlip => {
                render_page_flip(
                    ui,
                    state,
                    pal,
                    epub_opt,
                    work_id_opt.as_deref(),
                    is_novel,
                    &chapter_names,
                    &flat_items,
                    col_w,
                    page_anchor_id,
                    block_reader_keys,
                    retranslating_sent,
                    translating_image,
                    &mut pending_save,
                    &mut pending_caption_save,
                );
            }
        }
    });

    if state.is_fullscreen {
        let hud_aa_rect = render_fullscreen_hud(
            ui.ctx(),
            state,
            is_novel,
            is_translating,
            done_cnt,
            total_cnt,
            tok_per_sec,
            active_provider,
            backend_summary,
            backend_ready,
            backend_ready_hint,
            auto_translate_illustrations,
            &mut actions,
        );
        if hud_aa_rect.is_some() {
            settings_btn_rect = hud_aa_rect;
        }
    } else {
        state.fs_settings_open = false;
    }

    if state.settings_popover_open {
        render_settings_popover(ui.ctx(), state, settings_btn_rect, &mut actions);
    }

    if let Some((msg, is_err, expires_at)) = state.status_notice.clone() {
        let now = ui.ctx().input(|i| i.time);
        if now >= expires_at {
            state.status_notice = None;
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            egui::Area::new(Id::new("rd_status_toast"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -24.0))
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_err { ERROR } else { BORDER_STRONG },
                        ))
                        .corner_radius(CornerRadius::same(RADIUS_CARD))
                        .inner_margin(Margin::symmetric(14, 7))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(msg)
                                    .size(12.0)
                                    .color(if is_err { ERROR } else { TEXT_PRIMARY }),
                            );
                        });
                });
        }
    }

    if state.context_menu.is_some() {
        render_context_menu(
            ui.ctx(),
            state,
            backend_ready,
            retranslating_sent.is_some(),
            &mut actions,
        );
    }

    if state.image_menu.is_some() {
        render_image_context_menu(
            ui.ctx(),
            state,
            backend_ready,
            translating_image.is_some(),
            &mut actions,
        );
    }

    if state.lightbox.is_some() {
        if let ActiveReaderDoc::Epub(doc_lock) = &active {
            render_image_lightbox(ui.ctx(), state, doc_lock);
        } else {
            state.lightbox = None;
        }
    }

    if let Some((ch_fname, sent_id, new_text)) = pending_save {
        if !ch_fname.is_empty() {
            match &active {
                ActiveReaderDoc::Epub(doc_lock) => {
                    {
                        let mut doc = doc_lock.write().unwrap();
                        doc.update_sentence(&ch_fname, &sent_id, new_text, true);
                    }
                    if let Some(src) = checkpoint_source {
                        save_doc_checkpoint(doc_lock, src);
                    }
                    state.invalidate_chapter_heights(state.selected_chapter_idx);
                }
                ActiveReaderDoc::Novel { doc: novel_lock, .. } => {
                    let snapshot = {
                        let mut doc = novel_lock.write().unwrap();
                        doc.update_sentence(&sent_id, new_text, false);
                        doc.clone()
                    };
                    let _ = library::save_cached_episode(&snapshot);
                    state.invalidate_chapter_heights(0);
                }
            }
        }
        state.editing_sent_id = None;
        state.editing_buffer.clear();
    }

    if let Some((ch_fname, el_idx, caption)) = pending_caption_save {
        actions.push(ReaderAction::SaveIllustrationCaption {
            filename: ch_fname,
            el_idx,
            caption,
        });
        state.editing_caption = None;
        state.editing_caption_buf.clear();
        state.invalidate_chapter_heights(state.selected_chapter_idx);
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
    let is_revealed = state.revealed_orig_paras.contains(&menu.para_key);
    let menu_w = 160.0_f32;
    let has_glossary = menu.work_id.is_some();
    let menu_h = if has_glossary { 196.0 } else { 164.0 };
    let screen = ctx.screen_rect();
    let anchor = Pos2::new(
        menu.pos
            .x
            .clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0)),
        menu.pos
            .y
            .clamp(8.0, (screen.bottom() - menu_h - 8.0).max(8.0)),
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

                    if ctx_menu_row(ui, row_w, "편집", true).clicked() {
                        state.editing_sent_id =
                            Some((menu.chapter_filename.clone(), menu.sent_id.clone()));
                        state.editing_buffer = menu.current_text.clone();
                        state.focus_edit_pending = true;
                        state.context_menu = None;
                    }

                    let can_rt = backend_ready && !is_retranslating_any;
                    if ctx_menu_row(ui, row_w, "재번역", can_rt).clicked() && can_rt {
                        actions.push(ReaderAction::RetranslateSentence {
                            filename: menu.chapter_filename.clone(),
                            sent_id: menu.sent_id.clone(),
                        });
                        state.context_menu = None;
                    }

                    if ctx_menu_row(ui, row_w, "문단 재번역", can_rt).clicked() && can_rt {
                        actions.push(ReaderAction::RetranslateParagraph {
                            filename: menu.chapter_filename.clone(),
                            tag_id: menu.para_tag_id.clone(),
                            para_id: menu.para_id,
                        });
                        state.context_menu = None;
                    }

                    let orig_lbl = if is_revealed {
                        "원문 숨기기"
                    } else {
                        "원문 보기"
                    };
                    if ctx_menu_row(ui, row_w, orig_lbl, !menu.orig_text.trim().is_empty()).clicked()
                    {
                        if is_revealed {
                            state.revealed_orig_paras.remove(&menu.para_key);
                        } else {
                            state.revealed_orig_paras.insert(menu.para_key);
                        }
                        state.row_heights.remove(&menu.para_key);
                        state.context_menu = None;
                    }

                    if ctx_menu_row(ui, row_w, "복사", !menu.copy_text.is_empty()).clicked() {
                        if let Ok(mut cb) = arboard::Clipboard::new() {
                            let _ = cb.set_text(menu.copy_text.clone());
                        }
                        state.context_menu = None;
                    }

                    if let Some(ref wid) = menu.work_id {
                        if ctx_menu_row(ui, row_w, "용어집에 추가", !menu.orig_text.trim().is_empty())
                            .clicked()
                        {
                            actions.push(ReaderAction::AddToGlossary {
                                work_id: wid.clone(),
                                source_jp: menu.orig_text.clone(),
                            });
                            state.context_menu = None;
                        }
                    }
                });
        });

    let cur_time = ctx.input(|i| i.time);
    if cur_time > menu.opened_time {
        let clicked_outside = ctx.input(|i| {
            if i.pointer.primary_pressed() || i.pointer.secondary_pressed() {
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
}

fn render_image_context_menu(
    ctx: &egui::Context,
    state: &mut ReaderState,
    backend_ready: bool,
    is_translating_img: bool,
    actions: &mut Vec<ReaderAction>,
) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        state.image_menu = None;
        return;
    }
    let Some(menu) = state.image_menu.clone() else {
        return;
    };
    let menu_w = 166.0_f32;
    let screen = ctx.screen_rect();
    let anchor = Pos2::new(
        menu.pos
            .x
            .clamp(8.0, (screen.right() - menu_w - 8.0).max(8.0)),
        menu.pos
            .y
            .clamp(8.0, (screen.bottom() - 140.0).max(8.0)),
    );

    let area_resp = egui::Area::new(Id::new("rd_image_ctx_menu"))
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

                    if ctx_menu_row(ui, row_w, "크게 보기", true).clicked() {
                        state.lightbox = Some(ImageLightboxState {
                            cache_key: menu.cache_key.clone(),
                            chapter_idx: menu.chapter_idx,
                            el_idx: menu.el_idx,
                            zoom: 1.0,
                            pan: Vec2::ZERO,
                        });
                        state.image_menu = None;
                    }

                    let can_tr = backend_ready && !is_translating_img;
                    if ctx_menu_row(ui, row_w, "삽화 텍스트 번역", can_tr).clicked() && can_tr {
                        actions.push(ReaderAction::TranslateIllustration {
                            filename: menu.chapter_filename.clone(),
                            el_idx: menu.el_idx,
                        });
                        state.image_menu = None;
                    }

                    let edit_lbl = if menu.current_caption.is_some() {
                        "삽화 번역 편집"
                    } else {
                        "삽화 번역 직접 입력"
                    };
                    if ctx_menu_row(ui, row_w, edit_lbl, true).clicked() {
                        state.editing_caption = Some((menu.chapter_filename.clone(), menu.el_idx));
                        state.editing_caption_buf = menu.current_caption.clone().unwrap_or_default();
                        state.image_menu = None;
                    }

                    if menu.current_caption.is_some()
                        && ctx_menu_row(ui, row_w, "삽화 번역 삭제", true).clicked()
                    {
                        actions.push(ReaderAction::SaveIllustrationCaption {
                            filename: menu.chapter_filename.clone(),
                            el_idx: menu.el_idx,
                            caption: None,
                        });
                        state.invalidate_chapter_heights(menu.chapter_idx);
                        state.image_menu = None;
                    }
                });
        });

    let cur_time = ctx.input(|i| i.time);
    if cur_time > menu.opened_time {
        let clicked_outside = ctx.input(|i| {
            if i.pointer.primary_pressed() || i.pointer.secondary_pressed() {
                if let Some(pos) = i.pointer.interact_pos() {
                    return !area_resp.response.rect.contains(pos);
                }
            }
            false
        });
        if clicked_outside {
            state.image_menu = None;
        }
    }
}

fn ctx_menu_row(ui: &mut Ui, row_w: f32, label: &str, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(row_w, 30.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), BG_RAISED);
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
}

#[allow(clippy::too_many_arguments)]
fn render_fullscreen_hud(
    ctx: &egui::Context,
    state: &mut ReaderState,
    is_novel: bool,
    is_translating: bool,
    done_cnt: usize,
    total_cnt: usize,
    tok_per_sec: Option<f32>,
    active_provider: TranslationProvider,
    backend_summary: &str,
    backend_ready: bool,
    backend_ready_hint: &str,
    auto_translate_illustrations: bool,
    actions: &mut Vec<ReaderAction>,
) -> Option<Rect> {
    let screen = ctx.screen_rect();
    let hover_top = ctx.input(|i| {
        i.pointer
            .hover_pos()
            .is_some_and(|p| p.y <= screen.top() + 84.0)
    });
    let expanded =
        is_translating || hover_top || state.fs_settings_open || state.settings_popover_open;
    let ratio = if total_cnt > 0 {
        (done_cnt as f32 / total_cnt as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pct = ratio * 100.0;
    let mut aa_rect: Option<Rect> = None;

    if !expanded {
        let resp = egui::Area::new(Id::new("rd_fs_top_hud_pill"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 8.0))
            .interactable(true)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(12, 12, 14, 210))
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(RADIUS_PILL))
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let (tr, _) = ui.allocate_exact_size(Vec2::new(72.0, 2.5), Sense::hover());
                            ui.painter().rect_filled(
                                tr,
                                CornerRadius::same(1),
                                Color32::from_rgb(0x28, 0x28, 0x30),
                            );
                            if ratio > 0.002 {
                                ui.painter().rect_filled(
                                    Rect::from_min_size(tr.min, Vec2::new((72.0 * ratio).max(2.0), 2.5)),
                                    CornerRadius::same(1),
                                    if ratio >= 0.999 { SUCCESS } else { TEXT_PRIMARY },
                                );
                            }
                            ui.label(
                                RichText::new(format!("{pct:.0}%"))
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    })
            });
        if resp.response.interact(Sense::click()).clicked() {
            state.fs_settings_open = true;
        }
        return None;
    }

    let mut provider_btn_rect: Option<Rect> = None;
    let area_resp = egui::Area::new(Id::new("rd_fs_top_hud"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 10.0))
        .constrain(true)
        .interactable(true)
        .show(ctx, |ui| {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(15, 15, 18, 240))
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .corner_radius(CornerRadius::same(RADIUS_CARD))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_height(26.0);
                        ui.spacing_mut().item_spacing.x = 8.0;

                        let dot_color = if is_translating {
                            ACCENT
                        } else if total_cnt > 0 && done_cnt >= total_cnt {
                            SUCCESS
                        } else {
                            TEXT_MUTED
                        };
                        let (dr, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.2, dot_color);

                        let status_lbl = match (is_translating, tok_per_sec) {
                            (true, Some(tps)) => format!("번역 중 · {tps:.1} t/s"),
                            (true, None) => "번역 중".to_string(),
                            (false, _) => format!("{done_cnt}/{total_cnt}"),
                        };
                        ui.label(RichText::new(status_lbl).size(11.5).color(TEXT_SECONDARY));

                        // Inline progress bar
                        let (tr, _) = ui.allocate_exact_size(Vec2::new(108.0, 4.0), Sense::hover());
                        ui.painter().rect_filled(
                            tr,
                            CornerRadius::same(2),
                            Color32::from_rgb(0x28, 0x28, 0x32),
                        );
                        if ratio > 0.002 {
                            let fw = (108.0 * ratio).max(2.0).min(108.0);
                            ui.painter().rect_filled(
                                Rect::from_min_size(tr.min, Vec2::new(fw, 4.0)),
                                CornerRadius::same(2),
                                if ratio >= 0.999 { SUCCESS } else { TEXT_PRIMARY },
                            );
                        }
                        ui.label(RichText::new(format!("{pct:.0}%")).size(11.0).color(TEXT_MUTED));

                        let prov_lbl = match active_provider {
                            TranslationProvider::Local => "로컬",
                            TranslationProvider::Cli => "CLI",
                            TranslationProvider::Api => "API",
                        };
                        let pbtn = action_button_sized(
                            ui,
                            "rd_fs_prov_btn",
                            true,
                            if state.fs_settings_open {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            },
                            prov_lbl,
                            42.0,
                        );
                        provider_btn_rect = Some(pbtn.rect);
                        if pbtn.on_hover_text("번역 설정").clicked() {
                            state.fs_settings_open = !state.fs_settings_open;
                            if state.fs_settings_open {
                                state.settings_popover_open = false;
                            }
                        }

                        if is_translating {
                            if action_button_sized(
                                ui,
                                "rd_fs_stop",
                                true,
                                ButtonVariant::Danger,
                                "중지",
                                46.0,
                            )
                            .clicked()
                            {
                                actions.push(ReaderAction::StopActiveTranslation);
                            }
                        } else if is_novel || done_cnt < total_cnt {
                            let lbl = if done_cnt > 0 && done_cnt < total_cnt {
                                "이어서"
                            } else {
                                "번역"
                            };
                            let b = action_button_sized(
                                ui,
                                "rd_fs_start",
                                backend_ready,
                                ButtonVariant::Primary,
                                lbl,
                                48.0,
                            );
                            let b = if !backend_ready && !backend_ready_hint.is_empty() {
                                b.on_hover_text(backend_ready_hint)
                            } else {
                                b
                            };
                            if b.clicked() {
                                actions.push(ReaderAction::StartActiveTranslation);
                            }
                        }

                        let abtn = action_button_sized(
                            ui,
                            "rd_fs_aa_btn",
                            true,
                            if state.settings_popover_open {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            },
                            "Aa",
                            36.0,
                        );
                        aa_rect = Some(abtn.rect);
                        if abtn.clicked() {
                            state.settings_popover_open = !state.settings_popover_open;
                            if state.settings_popover_open {
                                state.fs_settings_open = false;
                            }
                        }

                        if icon_button(
                            ui,
                            "rd_fs_exit",
                            true,
                            IconKind::ExitFullscreen,
                            Vec2::splat(26.0),
                            "전체화면 종료 (Esc / F11)",
                        )
                        .clicked()
                        {
                            actions.push(ReaderAction::ToggleFullscreen);
                        }
                    });
                });
        });
    let hud_rect = Some(area_resp.response.rect);

    if state.fs_settings_open {
        let drop_w = 272.0_f32;
        let anchor_x = provider_btn_rect
            .map(|r| r.center().x - drop_w * 0.5)
            .or_else(|| hud_rect.map(|r| r.center().x - drop_w * 0.5))
            .unwrap_or(screen.center().x - drop_w * 0.5)
            .clamp(12.0, (screen.right() - drop_w - 12.0).max(12.0));
        let anchor_y = hud_rect.map(|r| r.bottom() + 6.0).unwrap_or(52.0);
        let pop_resp = egui::Area::new(Id::new("rd_fs_settings_drop"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(anchor_x, anchor_y))
            .constrain(true)
            .interactable(true)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(RADIUS_CARD))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        let iw = drop_w - 24.0;
                        ui.set_width(iw);
                        ui.spacing_mut().item_spacing.y = 8.0;

                        let p_idx = match active_provider {
                            TranslationProvider::Local => 0,
                            TranslationProvider::Cli => 1,
                            TranslationProvider::Api => 2,
                        };
                        if let Some(np) =
                            pill_segmented(ui, "rd_fs_prov_seg", !is_translating, p_idx, &["로컬", "CLI", "API"])
                        {
                            let next = match np {
                                0 => TranslationProvider::Local,
                                1 => TranslationProvider::Cli,
                                _ => TranslationProvider::Api,
                            };
                            actions.push(ReaderAction::QuickProviderChanged(next));
                        }

                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [(iw - 76.0).max(80.0), 22.0],
                                egui::Label::new(
                                    RichText::new(backend_summary)
                                        .monospace()
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                )
                                .truncate(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action_button_sized(
                                    ui,
                                    "rd_fs_open_cfg",
                                    !is_translating,
                                    ButtonVariant::Ghost,
                                    "세부 설정",
                                    66.0,
                                )
                                .clicked()
                                {
                                    state.fs_settings_open = false;
                                    actions.push(ReaderAction::OpenBackendSettings);
                                }
                            });
                        });

                        hairline_divider(ui);

                        if toggle_switch(
                            ui,
                            "rd_fs_bilingual",
                            true,
                            &mut state.show_bilingual,
                            "원문 병기 표시",
                        ) {
                            state.row_heights.clear();
                            actions.push(ReaderAction::PreferencesChanged);
                        }
                        if !is_novel {
                            let mut img_flag = auto_translate_illustrations;
                            if toggle_switch(
                                ui,
                                "rd_fs_auto_img",
                                !is_translating,
                                &mut img_flag,
                                "삽화 텍스트 자동 번역",
                            ) {
                                actions.push(ReaderAction::ToggleAutoTranslateIllustrations);
                            }
                        }
                    });
            });

        let clicked_outside = ctx.input(|i| {
            if i.pointer.primary_pressed() || i.pointer.secondary_pressed() {
                if let Some(pos) = i.pointer.interact_pos() {
                    let in_pop = pop_resp.response.rect.contains(pos);
                    let in_hud = hud_rect.is_some_and(|r| r.contains(pos));
                    return !in_pop && !in_hud;
                }
            }
            false
        });
        if clicked_outside {
            state.fs_settings_open = false;
        }
    }

    aa_rect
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

    let area_resp = egui::Area::new(Id::new(("rd_settings_popover_area", state.settings_tab)))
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

                    if let Some(nt) = pill_segmented(
                        ui,
                        "rd_aa_tabs",
                        true,
                        state.settings_tab as usize,
                        &["화면", "보기"],
                    ) {
                        state.settings_tab = nt as u8;
                    }
                    ui.add_space(12.0);

                    if state.settings_tab == 0 {
                        let sw_gap = 6.0_f32;
                        let sw_w = (inner_w - sw_gap * 3.0) / 4.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = sw_gap;
                            for (theme, lbl, bg, fg) in [
                                (
                                    ReaderTheme::Paper,
                                    "종이",
                                    Color32::from_rgb(0xE8, 0xE6, 0xE0),
                                    Color32::from_rgb(0x1F, 0x1D, 0x1A),
                                ),
                                (
                                    ReaderTheme::Sepia,
                                    "세피아",
                                    Color32::from_rgb(0xE6, 0xD8, 0xBD),
                                    Color32::from_rgb(0x3C, 0x2F, 0x22),
                                ),
                                (
                                    ReaderTheme::DimDark,
                                    "딤 다크",
                                    Color32::from_rgb(0x22, 0x22, 0x27),
                                    Color32::from_rgb(0xE4, 0xE4, 0xE7),
                                ),
                                (
                                    ReaderTheme::OledDark,
                                    "OLED",
                                    Color32::from_rgb(0x09, 0x09, 0x0B),
                                    Color32::from_rgb(0xED, 0xED, 0xEF),
                                ),
                            ] {
                                let active = state.theme == theme;
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::new(sw_w, 30.0), Sense::click());
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                }
                                ui.painter().rect(
                                    rect,
                                    CornerRadius::same(RADIUS_CONTROL),
                                    bg,
                                    Stroke::new(
                                        if active { 1.8_f32 } else { 1.0_f32 },
                                        if active {
                                            Color32::from_rgb(0xED, 0xED, 0xEF)
                                        } else {
                                            Color32::from_rgb(0x32, 0x32, 0x3A)
                                        },
                                    ),
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    lbl,
                                    font_medium(11.5),
                                    fg,
                                );
                                if resp.clicked() {
                                    state.theme = theme;
                                    prefs_changed = true;
                                }
                            }
                        });
                        ui.add_space(10.0);

                        let font_presets = [
                            ("pretendard", "프리텐다드 JP"),
                            ("noto_serif", "Noto Serif KR"),
                            ("batang", "바탕"),
                            ("malgun", "맑은 고딕"),
                            ("nanum_gothic", "나눔고딕"),
                            ("nanum_myeongjo", "나눔명조"),
                            ("maruburi", "마루부리"),
                        ];
                        let selected_lbl = font_presets
                            .iter()
                            .find(|(k, _)| *k == state.font_family.as_str())
                            .map(|(_, l)| *l)
                            .unwrap_or(state.font_family.as_str());
                        egui::ComboBox::from_id_salt("rd_font_combo")
                            .selected_text(selected_lbl)
                            .width(inner_w)
                            .show_ui(ui, |ui| {
                                for (key, lbl) in font_presets {
                                    if ui
                                        .selectable_label(state.font_family == key, lbl)
                                        .clicked()
                                    {
                                        state.font_family = key.to_string();
                                        prefs_changed = true;
                                    }
                                }
                            });
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let inp_w = (inner_w - 58.0).max(110.0);
                            ui.add_sized(
                                [inp_w, 28.0],
                                TextEdit::singleline(&mut state.custom_font_input)
                                    .hint_text("로컬 폰트명"),
                            );
                            if action_button_sized(
                                ui,
                                "rd_apply_font",
                                !state.custom_font_input.trim().is_empty(),
                                ButtonVariant::Secondary,
                                "적용",
                                52.0,
                            )
                            .clicked()
                            {
                                state.font_family = state.custom_font_input.trim().to_string();
                                prefs_changed = true;
                            }
                        });
                        ui.add_space(10.0);

                        let sz_txt = format!("{:.0}px", state.font_size);
                        if modern_slider(
                            ui,
                            "rd_sl_size",
                            &mut state.font_size,
                            13.0..=28.0,
                            "크기",
                            &sz_txt,
                        ) {
                            state.font_size = state.font_size.round();
                            prefs_changed = true;
                        }
                        ui.add_space(8.0);

                        let lh_txt = format!("{:.2}", state.line_height);
                        if modern_slider(
                            ui,
                            "rd_sl_lh",
                            &mut state.line_height,
                            1.30..=2.30,
                            "줄 간격",
                            &lh_txt,
                        ) {
                            state.line_height = (state.line_height * 20.0).round() / 20.0;
                            prefs_changed = true;
                        }
                        ui.add_space(8.0);

                        let ps_txt = format!("{:.0}px", state.paragraph_spacing);
                        if modern_slider(
                            ui,
                            "rd_sl_ps",
                            &mut state.paragraph_spacing,
                            6.0..=36.0,
                            "문단 간격",
                            &ps_txt,
                        ) {
                            state.paragraph_spacing = state.paragraph_spacing.round();
                            prefs_changed = true;
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("본문 가로 너비").size(12.0).color(TEXT_SECONDARY));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!("{:.0}px", state.max_width.px()))
                                        .size(11.5)
                                        .color(TEXT_MUTED),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        let w_idx = match state.max_width {
                            ReaderMaxWidth::Narrow => 0,
                            ReaderMaxWidth::Normal => 1,
                            ReaderMaxWidth::Wide => 2,
                        };
                        if let Some(nw) =
                            pill_segmented(ui, "rd_width_seg", true, w_idx, &["좁게", "보통", "넓게"])
                        {
                            state.max_width = match nw {
                                0 => ReaderMaxWidth::Narrow,
                                2 => ReaderMaxWidth::Wide,
                                _ => ReaderMaxWidth::Normal,
                            };
                            prefs_changed = true;
                        }

                        ui.add_space(10.0);
                        hairline_divider(ui);
                        ui.add_space(8.0);

                        if toggle_switch(
                            ui,
                            "rd_indent_tog",
                            true,
                            &mut state.first_line_indent,
                            "첫 줄 들여쓰기",
                        ) {
                            prefs_changed = true;
                        }
                        ui.add_space(6.0);
                        if toggle_switch(
                            ui,
                            "rd_autohide_tog",
                            true,
                            &mut state.auto_hide_bar,
                            "스크롤 시 상단 바 숨김",
                        ) {
                            state.top_bar_hidden = false;
                            prefs_changed = true;
                        }
                        ui.add_space(6.0);
                        if toggle_switch(
                            ui,
                            "rd_bilingual_tog",
                            true,
                            &mut state.show_bilingual,
                            "원문 병기 표시",
                        ) {
                            prefs_changed = true;
                        }
                        if state.show_bilingual {
                            ui.add_space(6.0);
                            let l_idx = if state.bilingual_layout == BilingualLayout::Split {
                                1
                            } else {
                                0
                            };
                            if let Some(nl) =
                                pill_segmented(ui, "rd_bi_layout", true, l_idx, &["줄 아래", "좌우 분할"])
                            {
                                state.bilingual_layout = if nl == 1 {
                                    BilingualLayout::Split
                                } else {
                                    BilingualLayout::Interlinear
                                };
                                prefs_changed = true;
                            }
                        }

                        ui.add_space(10.0);
                        hairline_divider(ui);
                        ui.add_space(8.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("전체화면 양면")
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if action_button_sized(
                                    ui,
                                    "rd_pop_reset",
                                    true,
                                    ButtonVariant::Ghost,
                                    "초기화",
                                    50.0,
                                )
                                .clicked()
                                {
                                    state.font_size = 16.0;
                                    state.line_height = 1.68;
                                    state.paragraph_spacing = 16.0;
                                    state.max_width = ReaderMaxWidth::Normal;
                                    state.first_line_indent = false;
                                    state.auto_hide_bar = false;
                                    state.bilingual_layout = BilingualLayout::Interlinear;
                                    state.spread_zero_one = false;
                                    state.spread_rtl = false;
                                    prefs_changed = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        if let Some(idx) = pill_segmented(
                            ui,
                            "rd_pop_spread_offset",
                            true,
                            if state.spread_zero_one { 1 } else { 0 },
                            &["1-2 기본", "0-1 표지"],
                        ) {
                            state.spread_zero_one = idx == 1;
                            prefs_changed = true;
                        }
                        ui.add_space(4.0);
                        if let Some(idx) = pill_segmented(
                            ui,
                            "rd_pop_spread_dir",
                            true,
                            if state.spread_rtl { 1 } else { 0 },
                            &["좌 → 우", "우 → 좌"],
                        ) {
                            state.spread_rtl = idx == 1;
                            prefs_changed = true;
                        }
                    }

                    if prefs_changed {
                        state.row_heights.clear();
                        actions.push(ReaderAction::PreferencesChanged);
                    }
                });
        });

    let clicked_outside = !ctx.memory(|m| m.any_popup_open())
        && ctx.input(|i| {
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
            let bg_resp = ui.interact(screen, Id::new("rd_lb_backdrop"), Sense::click());
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 242),
            );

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
    pal: ReaderPalette,
    epub_doc: Option<&Arc<RwLock<EpubDocument>>>,
    work_id: Option<&str>,
    is_novel: bool,
    flat_items: &[FlatItem],
    col_w: f32,
    scroll_anchor_id: Id,
    retranslating_sent: Option<&(String, String)>,
    translating_image: Option<&(String, usize)>,
    pending_save: &mut Option<(String, String, String)>,
    pending_caption_save: &mut Option<(String, usize, Option<String>)>,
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
                    state.show_bilingual || state.revealed_orig_paras.contains(&key),
                )
            })
        })
        .collect();

    let mut offsets = Vec::with_capacity(est_heights.len() + 1);
    let mut acc = 16.0_f32;
    for &h in &est_heights {
        offsets.push(acc);
        acc += h;
    }
    offsets.push(acc);

    let mut scroll_area = ScrollArea::vertical()
        .id_salt("rd_continuous_scroll")
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false]);

    let mut did_explicit_jump = false;
    if let Some((target_ch, target_item)) = state.pending_scroll_to_item.take() {
        if let Some(pos) = flat_items
            .iter()
            .position(|it| it.key() == (target_ch, target_item))
        {
            scroll_area = scroll_area.vertical_scroll_offset((offsets[pos] - 16.0).max(0.0));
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
    let mut cur_scroll_y = 0.0_f32;

    scroll_area.show_viewport(ui, |ui, viewport| {
        cur_scroll_y = viewport.min.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.allocate_exact_size(Vec2::new(avail_w, 16.0), Sense::hover());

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

        let top_skip = (offsets.get(first_vis).copied().unwrap_or(16.0) - 16.0).max(0.0);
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
                pal,
                epub_doc,
                work_id,
                is_novel,
                retranslating_sent,
                translating_image,
                pending_save,
                pending_caption_save,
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
        ui.allocate_exact_size(Vec2::new(avail_w, 40.0), Sense::hover());

        if above_delta.abs() > 0.5 {
            ui.scroll_with_delta(Vec2::new(0.0, -above_delta));
        }
    });

    if state.auto_hide_bar {
        let delta = cur_scroll_y - state.last_scroll_y;
        if cur_scroll_y < 60.0 {
            state.top_bar_hidden = false;
        } else if delta > 14.0 {
            state.top_bar_hidden = true;
        } else if delta < -10.0 {
            state.top_bar_hidden = false;
        }
        state.last_scroll_y = cur_scroll_y;
    }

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
    pal: ReaderPalette,
    epub_doc: Option<&Arc<RwLock<EpubDocument>>>,
    work_id: Option<&str>,
    is_novel: bool,
    chapter_names: &[String],
    flat_items: &[FlatItem],
    col_w: f32,
    page_anchor_id: Id,
    block_reader_keys: bool,
    retranslating_sent: Option<&(String, String)>,
    translating_image: Option<&(String, usize)>,
    pending_save: &mut Option<(String, String, String)>,
    pending_caption_save: &mut Option<(String, usize, Option<String>)>,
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
        .map(|it| measure_page_item_height(ui, it, col_w, max_img_h, state, pal))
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
                    let reversed =
                        state.wheel_accum != 0.0 && state.wheel_accum.signum() != dy.signum();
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

    let left_resp = ui.interact(
        left_margin_rect,
        Id::new("rd_page_left_zone"),
        if can_prev && !block_reader_keys {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if can_prev && !block_reader_keys && left_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_svg_in_rect(
            ui,
            Rect::from_center_size(left_margin_rect.center(), Vec2::splat(28.0)),
            IconKind::ChevronLeft,
            18.0,
            pal.muted,
        );
    }
    if can_prev && !block_reader_keys && left_resp.clicked() {
        go_prev = true;
    }

    let right_resp = ui.interact(
        right_margin_rect,
        Id::new("rd_page_right_zone"),
        if can_next && !block_reader_keys {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if can_next && !block_reader_keys && right_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        paint_svg_in_rect(
            ui,
            Rect::from_center_size(right_margin_rect.center(), Vec2::splat(28.0)),
            IconKind::ChevronRight,
            18.0,
            pal.muted,
        );
    }
    if can_next && !block_reader_keys && right_resp.clicked() {
        go_next = true;
    }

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
                            pal,
                            epub_doc,
                            work_id,
                            is_novel,
                            retranslating_sent,
                            translating_image,
                            pending_save,
                            pending_caption_save,
                        );
                    }
                }
            });
        }
    }

    if let (Some(right_page_rect), Some(gutter_x)) = (right_page_rect_opt, gutter_x_opt) {
        ui.painter().line_segment(
            [
                Pos2::new(gutter_x, body_rect.top() + 18.0),
                Pos2::new(gutter_x, body_rect.bottom() - 14.0),
            ],
            Stroke::new(1.0_f32, pal.border),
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
                                pal,
                                epub_doc,
                                work_id,
                                is_novel,
                                retranslating_sent,
                                translating_image,
                                pending_save,
                                pending_caption_save,
                            );
                        }
                    }
                });
            }
        }
    }

    ui.painter().line_segment(
        [
            Pos2::new(footer_rect.left(), footer_rect.top()),
            Pos2::new(footer_rect.right(), footer_rect.top()),
        ],
        Stroke::new(1.0_f32, pal.border),
    );
    let cur_short = chapter_names
        .get(state.selected_chapter_idx)
        .map(|f| f.rsplit('/').next().unwrap_or(f.as_str()))
        .unwrap_or("");
    ui.painter().text(
        Pos2::new(footer_rect.left() + 12.0, footer_rect.center().y),
        Align2::LEFT_CENTER,
        cur_short,
        FontId::proportional(11.5),
        pal.dim,
    );
    let page_label = match (left_page_opt, right_page_opt) {
        (Some(l), Some(r)) => format!("{}–{} / {total_pages}", l.min(r) + 1, l.max(r) + 1),
        (Some(p), None) | (None, Some(p)) => format!("{} / {total_pages}", p + 1),
        (None, None) => format!("1 / {total_pages}"),
    };
    ui.painter().text(
        footer_rect.center(),
        Align2::CENTER_CENTER,
        page_label,
        FontId::proportional(12.0),
        pal.muted,
    );
    let right_footer = if spread_active {
        format!(
            "{} · {} · {} / {}",
            if state.spread_zero_one { "0-1" } else { "1-2" },
            if state.spread_rtl { "우→좌" } else { "좌→우" },
            state.selected_chapter_idx + 1,
            total_chapters
        )
    } else {
        format!("{} / {}", state.selected_chapter_idx + 1, total_chapters)
    };
    ui.painter().text(
        Pos2::new(footer_rect.right() - 12.0, footer_rect.center().y),
        Align2::RIGHT_CENTER,
        right_footer,
        FontId::proportional(11.5),
        pal.dim,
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
        state.image_menu = None;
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
        state.image_menu = None;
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
    pal: ReaderPalette,
    epub_doc: Option<&Arc<RwLock<EpubDocument>>>,
    work_id: Option<&str>,
    is_novel: bool,
    retranslating_sent: Option<&(String, String)>,
    translating_image: Option<&(String, usize)>,
    pending_save: &mut Option<(String, String, String)>,
    pending_caption_save: &mut Option<(String, usize, Option<String>)>,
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
                pal,
                epub_doc,
                work_id,
                is_novel,
                retranslating_sent,
                translating_image,
                pending_save,
                pending_caption_save,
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
    pal: ReaderPalette,
    epub_doc: Option<&Arc<RwLock<EpubDocument>>>,
    work_id: Option<&str>,
    _is_novel: bool,
    retranslating_sent: Option<&(String, String)>,
    translating_image: Option<&(String, usize)>,
    pending_save: &mut Option<(String, String, String)>,
    pending_caption_save: &mut Option<(String, usize, Option<String>)>,
) {
    match item {
        FlatItem::BlankSeparator { .. } => {
            ui.add_space(state.paragraph_spacing * 0.9);
        }
        FlatItem::ChapterDivider {
            chapter_idx,
            short_title,
        } => {
            if *chapter_idx > 0 {
                ui.add_space(24.0);
                let (hr, _) = ui.allocate_exact_size(Vec2::new(col_w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [hr.left_center(), hr.right_center()],
                    Stroke::new(1.0_f32, pal.border),
                );
                ui.add_space(16.0);
            } else {
                ui.add_space(8.0);
            }
            ui.label(
                RichText::new(short_title)
                    .font(font_medium(13.0))
                    .color(pal.muted),
            );
            ui.add_space(state.paragraph_spacing);
        }
        FlatItem::Image {
            chapter_idx,
            chapter_filename,
            el_idx,
            cache_key,
            dims,
            ocr_translation,
            ..
        } => {
            if let Some(doc_lock) = epub_doc {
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
                    let hovered_img = img_resp.hovered() || ui.rect_contains_pointer(img_rect);
                    let zoom_btn_rect = Rect::from_min_size(
                        Pos2::new(img_rect.right() - 36.0, img_rect.bottom() - 36.0),
                        Vec2::splat(28.0),
                    );
                    let zoom_resp = ui.interact(
                        zoom_btn_rect,
                        Id::new(("rd_img_zoom_btn", cache_key)),
                        Sense::click(),
                    );
                    let fade_t = ui.ctx().animate_bool_with_time(
                        Id::new(("rd_img_hover_fade", cache_key)),
                        hovered_img || zoom_resp.hovered(),
                        0.12,
                    );
                    if fade_t > 0.02 {
                        ui.painter().rect(
                            zoom_btn_rect,
                            CornerRadius::same(RADIUS_PILL),
                            Color32::from_rgba_unmultiplied(
                                BG_CHROME.r(),
                                BG_CHROME.g(),
                                BG_CHROME.b(),
                                (fade_t * 210.0) as u8,
                            ),
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    BORDER_STRONG.r(),
                                    BORDER_STRONG.g(),
                                    BORDER_STRONG.b(),
                                    (fade_t * 200.0) as u8,
                                ),
                            ),
                            StrokeKind::Inside,
                        );
                        paint_svg_in_rect(
                            ui,
                            zoom_btn_rect,
                            IconKind::ZoomIn,
                            15.0,
                            Color32::from_rgba_unmultiplied(237, 237, 239, (fade_t * 245.0) as u8),
                        );
                    }
                    if zoom_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if img_resp.double_clicked() || zoom_resp.clicked() {
                        open_lb = true;
                    }
                    if img_resp.secondary_clicked() {
                        let click_pos = img_resp.interact_pointer_pos().unwrap_or(img_rect.center());
                        state.context_menu = None;
                        state.image_menu = Some(ImageContextMenu {
                            pos: click_pos,
                            opened_time: ui.ctx().input(|i| i.time),
                            cache_key: cache_key.clone(),
                            chapter_idx: *chapter_idx,
                            chapter_filename: chapter_filename.clone(),
                            el_idx: *el_idx,
                            current_caption: ocr_translation.clone(),
                        });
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

            let is_busy_img = translating_image
                .is_some_and(|(f, idx)| f == chapter_filename && idx == el_idx);
            let is_editing_cap = state
                .editing_caption
                .as_ref()
                .is_some_and(|(f, idx)| f == chapter_filename && idx == el_idx);

            if is_editing_cap {
                ui.add_space(6.0);
                Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(RADIUS_CARD))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("삽화 텍스트 번역")
                                .size(11.5)
                                .color(pal.muted),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            TextEdit::multiline(&mut state.editing_caption_buf)
                                .frame(false)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if action_button(ui, "rd_cap_save", true, ButtonVariant::Primary, "저장")
                                .clicked()
                            {
                                let trimmed = state.editing_caption_buf.trim().to_string();
                                *pending_caption_save = Some((
                                    chapter_filename.clone(),
                                    *el_idx,
                                    (!trimmed.is_empty()).then_some(trimmed),
                                ));
                            }
                            if action_button(ui, "rd_cap_cancel", true, ButtonVariant::Ghost, "취소")
                                .clicked()
                            {
                                state.editing_caption = None;
                                state.editing_caption_buf.clear();
                            }
                        });
                    });
            } else if is_busy_img {
                ui.add_space(6.0);
                ui.label(RichText::new("삽화 텍스트 분석 중...").size(11.5).color(pal.muted));
            } else if let Some(cap) = ocr_translation.as_deref().filter(|s| !s.trim().is_empty()) {
                ui.add_space(8.0);
                let resp = Frame::new()
                    .fill(pal.surface)
                    .corner_radius(CornerRadius::same(RADIUS_CONTROL))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let mut cap_job = LayoutJob::default();
                        cap_job.wrap.max_width = col_w - 28.0;
                        cap_job.append(
                            cap,
                            0.0,
                            TextFormat {
                                font_id: font_reader((state.font_size * 0.88).max(12.0)),
                                color: pal.text,
                                line_height: Some(state.font_size * 1.45),
                                ..Default::default()
                            },
                        );
                        ui.add(egui::Label::new(cap_job).wrap());
                    })
                    .response;
                ui.painter().line_segment(
                    [
                        Pos2::new(resp.rect.left() + 1.0, resp.rect.top() + 4.0),
                        Pos2::new(resp.rect.left() + 1.0, resp.rect.bottom() - 4.0),
                    ],
                    Stroke::new(2.0_f32, pal.dim),
                );
            }
            ui.add_space(state.paragraph_spacing);
        }
        FlatItem::Paragraph {
            chapter_idx,
            chapter_filename,
            para_tag_id,
            para_id,
            item_idx,
            is_heading,
            orig_display,
            sentences,
        } => {
            let para_key = (*chapter_idx, *item_idx);
            let editing_idx = sentences.iter().position(|s| {
                state
                    .editing_sent_id
                    .as_ref()
                    .is_some_and(|(ch, sid)| ch == chapter_filename && sid == &s.sent_id)
            });

            if let Some(e_idx) = editing_idx {
                let mut switch_to_idx: Option<usize> = None;
                let sent_count = sentences.len();
                let target_s = &sentences[e_idx];
                // Single refined border, NO inner TextEdit harsh white outline
                Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(RADIUS_CARD))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.set_width(ui.available_width());
                        if sent_count > 1 {
                            ui.horizontal(|ui| {
                                ui.set_height(24.0);
                                ui.label(
                                    RichText::new(format!("문장 {} / {}", e_idx + 1, sent_count))
                                        .size(11.5)
                                        .color(pal.muted),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if icon_button(
                                        ui,
                                        "rd_inline_next_sent",
                                        e_idx + 1 < sent_count,
                                        IconKind::ChevronRight,
                                        Vec2::new(24.0, 22.0),
                                        "다음 문장",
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
                                        Vec2::new(24.0, 22.0),
                                        "이전 문장",
                                    )
                                    .clicked()
                                    {
                                        switch_to_idx = Some(e_idx - 1);
                                    }
                                });
                            });
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(&target_s.orig_display)
                                    .font(font_jp(state.font_size * 0.84))
                                    .color(pal.muted),
                            )
                            .wrap()
                            .selectable(true),
                        );
                        let (hr, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 1.0),
                            Sense::hover(),
                        );
                        ui.painter().line_segment(
                            [hr.left_center(), hr.right_center()],
                            Stroke::new(1.0_f32, pal.border),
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
                                .frame(false)
                                .text_color(pal.text)
                                .font(font_reader(state.font_size * 0.96))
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
                let show_orig = (state.show_bilingual
                    || state.revealed_orig_paras.contains(&para_key))
                    && !orig_display.trim().is_empty();
                let split_here = show_orig
                    && state.bilingual_layout == BilingualLayout::Split
                    && col_w >= 540.0;
                let eff_font = if *is_heading {
                    state.font_size * 1.18
                } else {
                    state.font_size
                };
                let indent_px = if state.first_line_indent && !*is_heading {
                    state.font_size
                } else {
                    0.0
                };
                let main_w = if split_here {
                    (col_w - 20.0) * 0.52
                } else {
                    col_w
                };

                let (job, sent_ranges) = build_paragraph_job_with_opts(
                    sentences,
                    eff_font,
                    state.line_height,
                    main_w,
                    pal,
                    indent_px,
                    *is_heading,
                );
                let galley = ui.fonts(|f| f.layout_job(job));

                let now_time = ui.ctx().input(|i| i.time);
                let mut handle_right_click = |rect: Rect, resp: &egui::Response| {
                    if resp.secondary_clicked() {
                        let click_pos = resp.interact_pointer_pos().unwrap_or(rect.center());
                        let target_idx = {
                            let cursor = galley.cursor_from_pos(click_pos - rect.min);
                            resolve_sentence_idx_at_char(&sent_ranges, cursor.ccursor.index)
                        };
                        if let Some(target_s) =
                            sentences.get(target_idx).or_else(|| sentences.first())
                        {
                            let init_text = match target_s.status {
                                SentenceStatus::Completed if !target_s.trans.is_empty() => {
                                    target_s.trans.clone()
                                }
                                _ => target_s.orig_display.clone(),
                            };
                            let copy_text = sentences
                                .iter()
                                .map(|s| {
                                    if s.status == SentenceStatus::Completed && !s.trans.is_empty()
                                    {
                                        s.trans.as_str()
                                    } else {
                                        s.orig_display.as_str()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(" ");
                            state.image_menu = None;
                            state.context_menu = Some(ReaderContextMenu {
                                pos: click_pos,
                                opened_time: now_time,
                                chapter_filename: chapter_filename.clone(),
                                para_tag_id: para_tag_id.clone(),
                                para_id: *para_id,
                                para_key,
                                sent_id: target_s.sent_id.clone(),
                                orig_text: target_s.orig_display.clone(),
                                current_text: init_text,
                                copy_text,
                                work_id: work_id.map(|s| s.to_string()),
                            });
                        }
                    }
                };

                if split_here {
                    let orig_w = (col_w - 20.0) * 0.48;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        let (rect, lbl_resp) = ui.allocate_exact_size(
                            Vec2::new(main_w, galley.size().y),
                            Sense::click(),
                        );
                        ui.painter().galley(rect.min, galley.clone(), pal.text);
                        handle_right_click(rect, &lbl_resp);

                        let mut orig_job = LayoutJob::default();
                        orig_job.wrap.max_width = orig_w;
                        orig_job.append(
                            orig_display,
                            0.0,
                            TextFormat {
                                font_id: font_jp(state.font_size * 0.84),
                                color: pal.muted,
                                line_height: Some(
                                    state.font_size * (state.line_height * 0.86).max(1.24),
                                ),
                                ..Default::default()
                            },
                        );
                        ui.allocate_ui(Vec2::new(orig_w, 0.0), |ui| {
                            ui.add(egui::Label::new(orig_job).wrap());
                        });
                    });
                } else {
                    let alloc_w = col_w.max(galley.size().x);
                    let (rect, lbl_resp) =
                        ui.allocate_exact_size(Vec2::new(alloc_w, galley.size().y), Sense::click());
                    ui.painter().galley(rect.min, galley.clone(), pal.text);
                    handle_right_click(rect, &lbl_resp);

                    if show_orig {
                        ui.add_space(4.0);
                        let mut orig_job = LayoutJob::default();
                        orig_job.wrap.max_width = col_w;
                        orig_job.append(
                            orig_display,
                            0.0,
                            TextFormat {
                                font_id: font_jp(state.font_size * 0.84),
                                color: pal.muted,
                                line_height: Some(
                                    state.font_size * (state.line_height * 0.84).max(1.22),
                                ),
                                ..Default::default()
                            },
                        );
                        ui.add(egui::Label::new(orig_job).wrap());
                    }
                }

                let is_retranslating_here = retranslating_sent.is_some_and(|(ch, sid)| {
                    ch == chapter_filename && sentences.iter().any(|s| &s.sent_id == sid)
                });
                if is_retranslating_here {
                    ui.add_space(2.0);
                    ui.label(RichText::new("재번역 중...").size(11.0).color(pal.dim));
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
    pal: ReaderPalette,
) -> f32 {
    match item {
        FlatItem::ChapterDivider { .. } => 0.0,
        FlatItem::BlankSeparator { .. } => state.paragraph_spacing * 0.9,
        FlatItem::Image {
            dims,
            ocr_translation,
            ..
        } => {
            let cap_h = if ocr_translation.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                44.0
            } else {
                0.0
            };
            scaled_reader_image_size(*dims, col_w, Some(max_img_h)).y
                + cap_h
                + state.paragraph_spacing
        }
        FlatItem::Paragraph {
            chapter_idx,
            chapter_filename,
            item_idx,
            is_heading,
            orig_display,
            sentences,
            ..
        } => {
            let is_editing = sentences.iter().any(|s| {
                state
                    .editing_sent_id
                    .as_ref()
                    .is_some_and(|(ch, sid)| ch == chapter_filename && sid == &s.sent_id)
            });
            let eff_font = if *is_heading {
                state.font_size * 1.18
            } else {
                state.font_size
            };
            let indent = if state.first_line_indent && !*is_heading {
                state.font_size
            } else {
                0.0
            };
            let show_orig = (state.show_bilingual
                || state.revealed_orig_paras.contains(&(*chapter_idx, *item_idx)))
                && !orig_display.trim().is_empty();
            let split_here =
                show_orig && state.bilingual_layout == BilingualLayout::Split && col_w >= 540.0;
            let main_w = if split_here {
                (col_w - 20.0) * 0.52
            } else {
                col_w
            };
            let (job, _) = build_paragraph_job_with_opts(
                sentences,
                eff_font,
                state.line_height,
                main_w,
                pal,
                indent,
                *is_heading,
            );
            let main_h = ui.fonts(|f| f.layout_job(job).size().y);
            let mut total = main_h + state.paragraph_spacing;
            if show_orig && !split_here {
                let mut orig_job = LayoutJob::default();
                orig_job.wrap.max_width = col_w;
                orig_job.append(
                    orig_display,
                    0.0,
                    TextFormat {
                        font_id: font_jp(state.font_size * 0.84),
                        color: pal.muted,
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
    let max_w = col_w.min(520.0);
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
        FlatItem::BlankSeparator { .. } => paragraph_spacing * 0.9,
        FlatItem::ChapterDivider { chapter_idx, .. } => {
            (if *chapter_idx > 0 { 56.0 } else { 26.0 }) + paragraph_spacing
        }
        FlatItem::Image {
            dims,
            ocr_translation,
            ..
        } => {
            let cap_h = if ocr_translation.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                44.0
            } else {
                0.0
            };
            scaled_reader_image_size(*dims, col_w, None).y + cap_h + paragraph_spacing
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
            ((a < total_pages).then_some(a), (b < total_pages).then_some(b))
        }
    } else {
        let a = spread_idx * 2;
        let b = a + 1;
        ((a < total_pages).then_some(a), (b < total_pages).then_some(b))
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

fn build_paragraph_job_with_opts(
    sentences: &[ReaderSentence],
    font_size: f32,
    line_height_mult: f32,
    max_width: f32,
    pal: ReaderPalette,
    indent_px: f32,
    is_heading: bool,
) -> (LayoutJob, Vec<Range<usize>>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width;
    job.first_row_min_height = 0.0;
    let line_height = Some(font_size * line_height_mult);
    let main_font = if is_heading {
        font_medium(font_size)
    } else {
        font_reader(font_size)
    };
    let completed_fmt = TextFormat {
        font_id: main_font,
        color: pal.text,
        line_height,
        ..Default::default()
    };
    let pending_fmt = TextFormat {
        font_id: font_jp(font_size * 0.94),
        color: pal.dim,
        line_height,
        ..Default::default()
    };
    let pending_tag_fmt = TextFormat {
        font_id: FontId::proportional(font_size * 0.72),
        color: pal.muted,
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
    if indent_px > 0.0 {
        job.append("　", 0.0, completed_fmt.clone());
        char_pos += 1;
    }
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
                let tag = "  대기";
                char_pos += s.orig_display.chars().count() + tag.chars().count();
                job.append(&s.orig_display, 0.0, pending_fmt.clone());
                job.append(tag, 0.0, pending_tag_fmt.clone());
            }
            SentenceStatus::Failed => {
                let tag = "  [실패]";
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
                para_tag_id: String::new(),
                para_id: 0,
                item_idx: 0,
                is_heading: false,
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
                para_tag_id: String::new(),
                para_id: 0,
                item_idx: 0,
                is_heading: false,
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
        assert_eq!(total_spreads(5, false), 3);
        assert_eq!(compute_spread_pair(0, 5, false, false), (Some(0), Some(1)));
        assert_eq!(compute_spread_pair(1, 5, false, false), (Some(2), Some(3)));
        assert_eq!(compute_spread_pair(2, 5, false, false), (Some(4), None));

        assert_eq!(total_spreads(5, true), 3);
        assert_eq!(compute_spread_pair(0, 5, true, false), (None, Some(0)));
        assert_eq!(compute_spread_pair(1, 5, true, false), (Some(1), Some(2)));
        assert_eq!(compute_spread_pair(2, 5, true, false), (Some(3), Some(4)));

        assert_eq!(compute_spread_pair(0, 5, false, true), (Some(1), Some(0)));
        assert_eq!(compute_spread_pair(0, 5, true, true), (Some(0), None));
        assert_eq!(compute_spread_pair(1, 5, true, true), (Some(2), Some(1)));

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
                trans: "첫번째".to_string(),
                status: SentenceStatus::Completed,
            },
            ReaderSentence {
                sent_id: "s1".to_string(),
                orig_display: "二".to_string(),
                trans: "두번째문장".to_string(),
                status: SentenceStatus::Completed,
            },
            ReaderSentence {
                sent_id: "s2".to_string(),
                orig_display: "三".to_string(),
                trans: "셋".to_string(),
                status: SentenceStatus::Completed,
            },
        ];
        let pal = reader_palette(ReaderTheme::OledDark);
        let (_job, ranges) = build_paragraph_job_with_opts(&sentences, 16.0, 1.6, 500.0, pal, 0.0, false);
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
