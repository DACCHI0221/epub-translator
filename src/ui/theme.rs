use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Id, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
    Visuals,
};
use std::path::PathBuf;

// Pure OLED Dark Monochrome Ramp (refined subtle neutral borders)
pub const BG_CHROME: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
pub const BG_BASE: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
pub const BG_CARD: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x10);
pub const BG_RAISED: Color32 = Color32::from_rgb(0x16, 0x16, 0x1A);
pub const BG_HOVER: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x25);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0C);
pub const BG_DISABLED: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x10);

// Neutral hairlines
pub const HAIRLINE_SOLID: Color32 = Color32::from_rgb(0x20, 0x20, 0x26);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x30, 0x30, 0x3A);

// Three text roles + disabled
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xED, 0xED, 0xEF);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x9C, 0x9C, 0xA6);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x66, 0x66, 0x70);
pub const TEXT_DISABLED: Color32 = Color32::from_rgb(0x40, 0x40, 0x48);

// Crisp light Primary CTA & Accent on OLED Black
pub const BTN_PRIMARY_BG: Color32 = Color32::from_rgb(0xED, 0xED, 0xEF);
pub const BTN_PRIMARY_HOVER: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const BTN_PRIMARY_FG: Color32 = Color32::from_rgb(0x09, 0x09, 0x0B);

pub const ACCENT: Color32 = Color32::from_rgb(0xED, 0xED, 0xEF);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x24);

// Toned semantic colors
pub const SUCCESS: Color32 = Color32::from_rgb(0x4C, 0xC3, 0x8A);
pub const WARNING: Color32 = Color32::from_rgb(0xE5, 0xA9, 0x3B);
pub const ERROR: Color32 = Color32::from_rgb(0xE5, 0x48, 0x4D);
pub const ERROR_TINT: Color32 = Color32::from_rgb(0x1E, 0x0D, 0x0E);

// Refined Geometry
pub const RADIUS_CARD: u8 = 8;
pub const RADIUS_CONTROL: u8 = 6;
pub const RADIUS_PILL: u8 = 6;
pub const RADIUS_KEYCAP: u8 = 4;
pub const CONTROL_HEIGHT: f32 = 30.0;
pub const ICON_BTN_SIZE: f32 = 30.0;

const PRETENDARD_JP_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/PretendardJP-Regular.ttf");
const PRETENDARD_JP_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/PretendardJP-SemiBold.ttf");

pub fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn font_jp(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("jp".into()))
}

pub fn font_reader(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("reader".into()))
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    BookMark,
    Terminal,
    Minimize,
    Maximize,
    Close,
    ChevronLeft,
    ChevronRight,
    Search,
    ScrollMode,
    PageMode,
    Fullscreen,
    ExitFullscreen,
    Eye,
    EyeOff,
    ExternalLink,
    Refresh,
    Sliders,
    ZoomIn,
    ZoomOut,
    GripVertical,
    Plus,
    NavLibrary,
    NavTranslate,
    NavReader,
    NavEdit,
    NavSettings,
    NavChangelog,
    NavGuide,
    SidebarCollapse,
    SidebarExpand,
    GridView,
    ListView,
    Copy,
    Trash,
    Pencil,
    Download,
    ArrowLeft,
}

const SVG_BOOK_MARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 6v14" stroke="#9E9E9E"/><path d="M3 5a2 2 0 0 1 2-2h5a3 3 0 0 1 2 1v16a3 3 0 0 0-2-1H5a2 2 0 0 1-2-2V5Z" stroke="#FFFFFF"/><path d="M21 5a2 2 0 0 0-2-2h-5a3 3 0 0 0-2 1v16a3 3 0 0 1 2-1h5a2 2 0 0 0 2-2V5Z" stroke="#FFFFFF"/></svg>"##;

const SVG_TERMINAL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M15 3v18"/></svg>"##;

const SVG_MINIMIZE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></svg>"##;

const SVG_MAXIMIZE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="5" y="5" rx="2"/></svg>"##;

const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"##;

const SVG_CHEVRON_LEFT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"##;

const SVG_CHEVRON_RIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"##;

const SVG_SEARCH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>"##;

const SVG_SCROLL_MODE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3v4a1 1 0 0 0 1 1h4"/><path d="M19 11V7l-5-4H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h6"/><path d="M18 14v7"/><path d="m15 18 3 3 3-3"/><path d="M8 9h3"/><path d="M8 13h5"/><path d="M8 17h4"/></svg>"##;

const SVG_PAGE_MODE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 7v14"/><path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z"/></svg>"##;

const SVG_FULLSCREEN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/></svg>"##;

const SVG_EXIT_FULLSCREEN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3v3a2 2 0 0 1-2 2H3"/><path d="M21 8h-3a2 2 0 0 1-2-2V3"/><path d="M3 16h3a2 2 0 0 1 2 2v3"/><path d="M16 21v-3a2 2 0 0 1 2-2h3"/></svg>"##;

const SVG_EYE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/></svg>"##;

const SVG_EYE_OFF: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/></svg>"##;

const SVG_EXTERNAL_LINK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/></svg>"##;

const SVG_REFRESH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/></svg>"##;

const SVG_SLIDERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><line x1="4" x2="4" y1="21" y2="14"/><line x1="4" x2="4" y1="10" y2="3"/><line x1="12" x2="12" y1="21" y2="12"/><line x1="12" x2="12" y1="8" y2="3"/><line x1="20" x2="20" y1="21" y2="16"/><line x1="20" x2="20" y1="12" y2="3"/><line x1="2" x2="6" y1="14" y2="14"/><line x1="10" x2="14" y1="8" y2="8"/><line x1="18" x2="22" y1="16" y2="16"/></svg>"##;

const SVG_ZOOM_IN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/><path d="M11 8v6"/><path d="M8 11h6"/></svg>"##;

const SVG_ZOOM_OUT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/><path d="M8 11h6"/></svg>"##;

const SVG_GRIP_VERTICAL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="9" cy="5" r="1"/><circle cx="9" cy="12" r="1"/><circle cx="9" cy="19" r="1"/><circle cx="15" cy="5" r="1"/><circle cx="15" cy="12" r="1"/><circle cx="15" cy="19" r="1"/></svg>"##;

const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="M12 5v14"/></svg>"##;

const SVG_NAV_TRANSLATE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m5 8 6 6"/><path d="m4 14 6-6 2-3"/><path d="M2 5h12"/><path d="M7 2h1"/><path d="m22 22-5-10-5 10"/><path d="M14 18h6"/></svg>"##;

const SVG_NAV_READER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2 3h6a4 4 0 0 1 4 4v14a3 3 0 0 0-3-3H2z"/><path d="M22 3h-6a4 4 0 0 0-4 4v14a3 3 0 0 1 3-3h7z"/></svg>"##;

const SVG_NAV_EDIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z"/></svg>"##;

const SVG_NAV_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/></svg>"##;

const SVG_NAV_CHANGELOG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/></svg>"##;

const SVG_NAV_GUIDE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/></svg>"##;

const SVG_SIDEBAR_COLLAPSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="m16 15-3-3 3-3"/></svg>"##;

const SVG_SIDEBAR_EXPAND: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="m14 9 3 3-3 3"/></svg>"##;

const SVG_NAV_LIBRARY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m16 6 4 14"/><path d="M12 6v14"/><path d="M8 8v12"/><path d="M4 4v16"/></svg>"##;

const SVG_GRID_VIEW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/></svg>"##;

const SVG_LIST_VIEW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/></svg>"##;

const SVG_COPY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>"##;

const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/></svg>"##;

const SVG_PENCIL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/></svg>"##;

const SVG_DOWNLOAD: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/></svg>"##;

const SVG_ARROW_LEFT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m12 19-7-7 7-7"/><path d="M19 12H5"/></svg>"##;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) + ((y as f32) - (x as f32)) * t).round() as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn install_fonts_and_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "pretendard_jp".to_owned(),
        FontData::from_static(PRETENDARD_JP_REGULAR).into(),
    );
    fonts.font_data.insert(
        "pretendard_jp_semibold".to_owned(),
        FontData::from_static(PRETENDARD_JP_SEMIBOLD).into(),
    );

    let font_dirs = collect_windows_font_dirs();
    let mut fallbacks = Vec::new();
    for (name, filename) in [("meiryo", "meiryo.ttc"), ("yugothic", "YuGothR.ttc")] {
        if let Some(bytes) = find_font_bytes(&font_dirs, filename) {
            fonts
                .font_data
                .insert(name.to_owned(), FontData::from_owned(bytes).into());
            fallbacks.push(name.to_owned());
        }
    }

    // Proportional: single PretendardJP family covers KR + JP + Kanji on one unified baseline
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.insert(0, "pretendard_jp".to_owned());
        for (i, fb) in fallbacks.iter().enumerate() {
            family.insert(1 + i, fb.clone());
        }
    }

    // Medium/SemiBold family for headings
    let mut medium_list = vec![
        "pretendard_jp_semibold".to_owned(),
        "pretendard_jp".to_owned(),
    ];
    medium_list.extend(fallbacks.clone());
    fonts
        .families
        .insert(FontFamily::Name("medium".into()), medium_list);

    // Explicit Japanese original family (PretendardJP + fallback)
    let mut jp_list = vec!["pretendard_jp".to_owned()];
    jp_list.extend(fallbacks.clone());
    fonts.families.insert(FontFamily::Name("jp".into()), jp_list.clone());

    // Reader body family (overridable via apply_reader_font)
    fonts.families.insert(FontFamily::Name("reader".into()), jp_list);

    // Monospace: unified on PretendardJP so numbers, keys, badges, and logs match typography
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        family.insert(0, "pretendard_jp".to_owned());
        for (i, fb) in fallbacks.iter().enumerate() {
            family.insert(1 + i, fb.clone());
        }
    }

    ctx.set_fonts(fonts);
    apply_visuals(ctx);
    egui_extras::install_image_loaders(ctx);
}

pub fn apply_reader_font(ctx: &egui::Context, family_name: &str) {
    let key = family_name.trim().to_ascii_lowercase();
    let cache_id = Id::new("et_active_reader_font_key");
    let prev = ctx.data(|d| d.get_temp::<String>(cache_id));
    if prev.as_deref() == Some(key.as_str()) {
        return;
    }

    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "pretendard_jp".to_owned(),
        FontData::from_static(PRETENDARD_JP_REGULAR).into(),
    );
    fonts.font_data.insert(
        "pretendard_jp_semibold".to_owned(),
        FontData::from_static(PRETENDARD_JP_SEMIBOLD).into(),
    );

    let font_dirs = collect_windows_font_dirs();
    let mut fallbacks = Vec::new();
    for (name, filename) in [("meiryo", "meiryo.ttc"), ("yugothic", "YuGothR.ttc")] {
        if let Some(bytes) = find_font_bytes(&font_dirs, filename) {
            fonts
                .font_data
                .insert(name.to_owned(), FontData::from_owned(bytes).into());
            fallbacks.push(name.to_owned());
        }
    }

    let mut reader_list = Vec::new();
    if !key.is_empty() && key != "pretendard" && key != "pretendard jp" {
        let candidates: Vec<&str> = match key.as_str() {
            "noto_serif" | "serif" | "명조" => vec!["NotoSerifKR-Regular.ttf", "NotoSerifKR-Regular.otf", "NotoSerifCJKkr-Regular.otf", "batang.ttc", "malgun.ttf"],
            "batang" | "바탕" => vec!["batang.ttc"],
            "malgun" | "맑은 고딕" => vec!["malgun.ttf"],
            "nanum_gothic" | "나눔고딕" => vec!["NanumGothic.ttf", "NanumGothicRegular.ttf"],
            "nanum_myeongjo" | "나눔명조" => vec!["NanumMyeongjo.ttf", "NanumMyeongjoRegular.ttf"],
            "maruburi" | "마루부리" => vec!["MaruBuri-Regular.ttf", "MaruBuri-Regular.otf"],
            _ => vec![],
        };
        let found = candidates
            .iter()
            .find_map(|f| find_font_bytes(&font_dirs, f))
            .or_else(|| find_font_bytes_fuzzy(&font_dirs, &key));
        if let Some(bytes) = found {
            let slot = format!("reader_custom_{key}");
            fonts
                .font_data
                .insert(slot.clone(), FontData::from_owned(bytes).into());
            reader_list.push(slot);
        }
    }
    reader_list.push("pretendard_jp".to_owned());
    reader_list.extend(fallbacks.clone());

    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        family.insert(0, "pretendard_jp".to_owned());
        for (i, fb) in fallbacks.iter().enumerate() {
            family.insert(1 + i, fb.clone());
        }
    }
    let mut medium_list = vec![
        "pretendard_jp_semibold".to_owned(),
        "pretendard_jp".to_owned(),
    ];
    medium_list.extend(fallbacks.clone());
    fonts
        .families
        .insert(FontFamily::Name("medium".into()), medium_list);

    let mut jp_list = vec!["pretendard_jp".to_owned()];
    jp_list.extend(fallbacks.clone());
    fonts.families.insert(FontFamily::Name("jp".into()), jp_list);
    fonts
        .families
        .insert(FontFamily::Name("reader".into()), reader_list);

    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        family.insert(0, "pretendard_jp".to_owned());
        for (i, fb) in fallbacks.iter().enumerate() {
            family.insert(1 + i, fb.clone());
        }
    }
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(cache_id, key));
}

pub fn apply_visuals(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.interact_size.y = CONTROL_HEIGHT;
    style.spacing.combo_height = 280.0;
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 0.0,
        handle_min_length: 0.0,
        bar_inner_margin: 0.0,
        bar_outer_margin: 0.0,
        floating_width: 0.0,
        floating_allocated_width: 0.0,
        foreground_color: false,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.0,
        dormant_handle_opacity: 0.0,
        active_handle_opacity: 0.0,
        interact_handle_opacity: 0.0,
    };

    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CHROME;
    visuals.code_bg_color = BG_RAISED;

    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.window_corner_radius = CornerRadius::same(RADIUS_CARD);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CHROME;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, HAIRLINE_SOLID);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(RADIUS_CONTROL);

    visuals.widgets.inactive.bg_fill = BG_RAISED;
    visuals.widgets.inactive.weak_bg_fill = BG_RAISED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, HAIRLINE_SOLID);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(RADIUS_CONTROL);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(RADIUS_CONTROL);

    let soft_focus_stroke = Color32::from_rgb(0x4A, 0x4A, 0x56);
    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, soft_focus_stroke);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(RADIUS_CONTROL);

    visuals.selection.bg_fill = Color32::from_rgb(0x28, 0x28, 0x32);
    visuals.selection.stroke = Stroke::new(1.0_f32, soft_focus_stroke);
    visuals.hyperlink_color = ACCENT_LIGHT;

    style.visuals = visuals;
    ctx.set_style(style);
}

fn collect_windows_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local_app).join("Microsoft").join("Windows").join("Fonts"));
    }
    if let Ok(win_dir) = std::env::var("WINDIR") {
        dirs.push(PathBuf::from(win_dir).join("Fonts"));
    } else {
        dirs.push(PathBuf::from("C:\\Windows\\Fonts"));
    }
    dirs
}

fn find_font_bytes(dirs: &[PathBuf], filename: &str) -> Option<Vec<u8>> {
    for dir in dirs {
        let p = dir.join(filename);
        if p.is_file() {
            if let Ok(bytes) = std::fs::read(&p) {
                if !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

fn find_font_bytes_fuzzy(dirs: &[PathBuf], query_lower: &str) -> Option<Vec<u8>> {
    let q_compact: String = query_lower
        .chars()
        .filter(|c| c.is_alphanumeric() || *c > '\u{7F}')
        .collect();
    if q_compact.len() < 2 {
        return None;
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                continue;
            }
            let stem_compact: String = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || *c > '\u{7F}')
                .collect();
            if stem_compact.contains(&q_compact) {
                if let Ok(bytes) = std::fs::read(&path) {
                    if !bytes.is_empty() {
                        return Some(bytes);
                    }
                }
            }
        }
    }
    None
}

fn svg_icon_spec(kind: IconKind) -> (&'static str, &'static [u8], bool) {
    match kind {
        IconKind::BookMark => ("bytes://icon/bookmark.svg", SVG_BOOK_MARK, false),
        IconKind::Terminal => ("bytes://icon/terminal.svg", SVG_TERMINAL, true),
        IconKind::Minimize => ("bytes://icon/minimize.svg", SVG_MINIMIZE, true),
        IconKind::Maximize => ("bytes://icon/maximize.svg", SVG_MAXIMIZE, true),
        IconKind::Close => ("bytes://icon/close.svg", SVG_CLOSE, true),
        IconKind::ChevronLeft => ("bytes://icon/chevron_left.svg", SVG_CHEVRON_LEFT, true),
        IconKind::ChevronRight => ("bytes://icon/chevron_right.svg", SVG_CHEVRON_RIGHT, true),
        IconKind::Search => ("bytes://icon/search.svg", SVG_SEARCH, true),
        IconKind::ScrollMode => ("bytes://icon/scroll_mode.svg", SVG_SCROLL_MODE, true),
        IconKind::PageMode => ("bytes://icon/page_mode.svg", SVG_PAGE_MODE, true),
        IconKind::Fullscreen => ("bytes://icon/fullscreen.svg", SVG_FULLSCREEN, true),
        IconKind::ExitFullscreen => ("bytes://icon/exit_fullscreen.svg", SVG_EXIT_FULLSCREEN, true),
        IconKind::Eye => ("bytes://icon/eye.svg", SVG_EYE, true),
        IconKind::EyeOff => ("bytes://icon/eye_off.svg", SVG_EYE_OFF, true),
        IconKind::ExternalLink => ("bytes://icon/external_link.svg", SVG_EXTERNAL_LINK, true),
        IconKind::Refresh => ("bytes://icon/refresh.svg", SVG_REFRESH, true),
        IconKind::Sliders => ("bytes://icon/sliders.svg", SVG_SLIDERS, true),
        IconKind::ZoomIn => ("bytes://icon/zoom_in.svg", SVG_ZOOM_IN, true),
        IconKind::ZoomOut => ("bytes://icon/zoom_out.svg", SVG_ZOOM_OUT, true),
        IconKind::GripVertical => ("bytes://icon/grip_vertical.svg", SVG_GRIP_VERTICAL, true),
        IconKind::Plus => ("bytes://icon/plus.svg", SVG_PLUS, true),
        IconKind::NavLibrary => ("bytes://icon/nav_library.svg", SVG_NAV_LIBRARY, true),
        IconKind::NavTranslate => ("bytes://icon/nav_translate.svg", SVG_NAV_TRANSLATE, true),
        IconKind::NavReader => ("bytes://icon/nav_reader.svg", SVG_NAV_READER, true),
        IconKind::NavEdit => ("bytes://icon/nav_edit.svg", SVG_NAV_EDIT, true),
        IconKind::NavSettings => ("bytes://icon/nav_settings.svg", SVG_NAV_SETTINGS, true),
        IconKind::NavChangelog => ("bytes://icon/nav_changelog.svg", SVG_NAV_CHANGELOG, true),
        IconKind::NavGuide => ("bytes://icon/nav_guide.svg", SVG_NAV_GUIDE, true),
        IconKind::SidebarCollapse => ("bytes://icon/sidebar_collapse.svg", SVG_SIDEBAR_COLLAPSE, true),
        IconKind::SidebarExpand => ("bytes://icon/sidebar_expand.svg", SVG_SIDEBAR_EXPAND, true),
        IconKind::GridView => ("bytes://icon/grid_view.svg", SVG_GRID_VIEW, true),
        IconKind::ListView => ("bytes://icon/list_view.svg", SVG_LIST_VIEW, true),
        IconKind::Copy => ("bytes://icon/copy.svg", SVG_COPY, true),
        IconKind::Trash => ("bytes://icon/trash.svg", SVG_TRASH, true),
        IconKind::Pencil => ("bytes://icon/pencil.svg", SVG_PENCIL, true),
        IconKind::Download => ("bytes://icon/download.svg", SVG_DOWNLOAD, true),
        IconKind::ArrowLeft => ("bytes://icon/arrow_left.svg", SVG_ARROW_LEFT, true),
    }
}

pub fn paint_svg_in_rect(ui: &mut Ui, rect: Rect, kind: IconKind, size: f32, color: Color32) {
    let (uri, bytes, apply_tint) = svg_icon_spec(kind);
    let mut img = egui::Image::from_bytes(uri, bytes).fit_to_exact_size(Vec2::splat(size));
    if apply_tint {
        img = img.tint(color);
    }
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size));
    img.paint_at(ui, icon_rect);
}

pub fn icon_button(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    kind: IconKind,
    btn_size: Vec2,
    tooltip: &str,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut resp) = ui.allocate_exact_size(btn_size, sense);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new(("ib_h", id_salt)),
        enabled && resp.hovered(),
        0.10,
    );
    let bg = if !enabled {
        Color32::TRANSPARENT
    } else {
        lerp_color(Color32::TRANSPARENT, BG_RAISED, hover_t)
    };
    let fg = if !enabled {
        TEXT_DISABLED
    } else if resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    let border = if enabled && resp.hovered() {
        HAIRLINE_SOLID
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(RADIUS_CONTROL),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    paint_svg_in_rect(ui, rect, kind, 14.0, fg);
    if !tooltip.is_empty() {
        resp = resp.on_hover_text(tooltip);
    }
    resp
}

pub fn singleline_input(
    ui: &mut Ui,
    enabled: bool,
    text: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    singleline_input_password(ui, enabled, text, hint, width, false)
}

pub fn singleline_input_password(
    ui: &mut Ui,
    enabled: bool,
    text: &mut String,
    hint: &str,
    width: f32,
    masked: bool,
) -> Response {
    let mut inner_resp: Option<Response> = None;
    Frame::new()
        .fill(if enabled { BG_INPUT } else { BG_DISABLED })
        .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
        .corner_radius(CornerRadius::same(RADIUS_CONTROL))
        .inner_margin(Margin::symmetric(10, 0))
        .show(ui, |ui| {
            ui.set_min_size(Vec2::new((width - 20.0).max(40.0), CONTROL_HEIGHT));
            ui.set_max_size(Vec2::new((width - 20.0).max(40.0), CONTROL_HEIGHT));
            ui.centered_and_justified(|ui| {
                let r = ui.add_enabled(
                    enabled,
                    egui::TextEdit::singleline(text)
                        .password(masked)
                        .frame(false)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY)
                        .vertical_align(egui::Align::Center),
                );
                inner_resp = Some(r);
            });
        });
    inner_resp.expect("singleline_input rendered")
}

pub fn section_header(ui: &mut Ui, title: &str) {
    if !title.is_empty() {
        ui.label(
            RichText::new(title)
                .font(font_medium(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(8.0);
    }
}

pub fn hairline_divider(ui: &mut Ui) {
    let w = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter()
        .line_segment([rect.left_center(), rect.right_center()], Stroke::new(1.0_f32, HAIRLINE_SOLID));
}

pub fn column_pair_widths(total_w: f32, gap: f32, left_ratio: f32) -> (f32, f32) {
    let usable_w = (total_w - gap).max(240.0);
    let left_w = (usable_w * left_ratio).floor().max(120.0);
    let right_w = (usable_w - left_w).max(120.0);
    (left_w, right_w)
}

pub fn action_button_icon(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    variant: ButtonVariant,
    icon: IconKind,
    label: &str,
) -> Response {
    let font_id = match variant {
        ButtonVariant::Primary => font_medium(13.0),
        _ => FontId::proportional(13.0),
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id.clone(), TEXT_PRIMARY);
    let icon_sz = 13.0_f32;
    let gap = 6.0_f32;
    let desired_w = (galley.size().x + icon_sz + gap + 24.0).max(58.0);
    let desired_h = CONTROL_HEIGHT;

    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(desired_w, desired_h), sense);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new(("abi_h", id_salt, label)),
        enabled && response.hovered(),
        0.11,
    );
    let (base_fill, hover_fill, base_border, hover_border, base_fg, hover_fg) = if !enabled {
        (
            BG_DISABLED,
            BG_DISABLED,
            HAIRLINE_SOLID,
            HAIRLINE_SOLID,
            TEXT_DISABLED,
            TEXT_DISABLED,
        )
    } else {
        match variant {
            ButtonVariant::Primary => (
                BTN_PRIMARY_BG,
                BTN_PRIMARY_HOVER,
                BTN_PRIMARY_BG,
                BTN_PRIMARY_HOVER,
                BTN_PRIMARY_FG,
                BTN_PRIMARY_FG,
            ),
            ButtonVariant::Secondary => (
                BG_RAISED,
                BG_HOVER,
                HAIRLINE_SOLID,
                BORDER_STRONG,
                TEXT_PRIMARY,
                TEXT_PRIMARY,
            ),
            ButtonVariant::Danger => (
                Color32::from_rgb(0x2B, 0x1A, 0x1A),
                Color32::from_rgb(0xA8, 0x38, 0x38),
                Color32::from_rgb(0x5B, 0x2B, 0x2B),
                ERROR,
                Color32::from_rgb(0xF0, 0xB8, 0xB8),
                Color32::WHITE,
            ),
            ButtonVariant::Ghost => (
                Color32::TRANSPARENT,
                BG_RAISED,
                Color32::TRANSPARENT,
                HAIRLINE_SOLID,
                TEXT_SECONDARY,
                TEXT_PRIMARY,
            ),
        }
    };
    let fill = lerp_color(base_fill, hover_fill, hover_t);
    let border = lerp_color(base_border, hover_border, hover_t);
    let fg = lerp_color(base_fg, hover_fg, hover_t);

    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            CornerRadius::same(RADIUS_CONTROL),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        let icon_rect = Rect::from_center_size(
            Pos2::new(rect.left() + 12.0 + icon_sz * 0.5, rect.center().y),
            Vec2::splat(icon_sz),
        );
        paint_svg_in_rect(ui, icon_rect, icon, icon_sz, fg);
        ui.painter().text(
            Pos2::new(icon_rect.right() + gap, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font_id,
            fg,
        );
    }
    response
}

pub fn action_button(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    variant: ButtonVariant,
    label: &str,
) -> Response {
    action_button_sized(ui, id_salt, enabled, variant, label, 58.0)
}

pub fn action_button_sized(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    variant: ButtonVariant,
    label: &str,
    min_width: f32,
) -> Response {
    let font_id = match variant {
        ButtonVariant::Primary => font_medium(13.0),
        _ => FontId::proportional(13.0),
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id.clone(), TEXT_PRIMARY);
    let desired_w = (galley.size().x + 28.0).max(min_width);
    let desired_h = CONTROL_HEIGHT;

    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(desired_w, desired_h), sense);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new(("ab_h", id_salt, label)),
        enabled && response.hovered(),
        0.11,
    );
    let press_t = ui.ctx().animate_bool_with_time(
        Id::new(("ab_p", id_salt, label)),
        enabled && response.is_pointer_button_down_on(),
        0.06,
    );

    if ui.is_rect_visible(rect) {
        let (base_fill, hover_fill, base_border, hover_border, base_fg, hover_fg) = if !enabled {
            (
                BG_DISABLED,
                BG_DISABLED,
                HAIRLINE_SOLID,
                HAIRLINE_SOLID,
                TEXT_DISABLED,
                TEXT_DISABLED,
            )
        } else {
            match variant {
                ButtonVariant::Primary => (
                    BTN_PRIMARY_BG,
                    BTN_PRIMARY_HOVER,
                    BTN_PRIMARY_BG,
                    BTN_PRIMARY_HOVER,
                    BTN_PRIMARY_FG,
                    BTN_PRIMARY_FG,
                ),
                ButtonVariant::Secondary => (
                    BG_RAISED,
                    BG_HOVER,
                    HAIRLINE_SOLID,
                    BORDER_STRONG,
                    TEXT_PRIMARY,
                    TEXT_PRIMARY,
                ),
                ButtonVariant::Danger => (
                    Color32::from_rgb(0x2B, 0x1A, 0x1A),
                    Color32::from_rgb(0xA8, 0x38, 0x38),
                    Color32::from_rgb(0x5B, 0x2B, 0x2B),
                    ERROR,
                    Color32::from_rgb(0xF0, 0xB8, 0xB8),
                    Color32::WHITE,
                ),
                ButtonVariant::Ghost => (
                    Color32::TRANSPARENT,
                    BG_RAISED,
                    Color32::TRANSPARENT,
                    HAIRLINE_SOLID,
                    TEXT_SECONDARY,
                    TEXT_PRIMARY,
                ),
            }
        };

        let mut fill = lerp_color(base_fill, hover_fill, hover_t);
        if press_t > 0.01 && enabled {
            fill = lerp_color(fill, BG_BASE, press_t * 0.18);
        }
        let border = lerp_color(base_border, hover_border, hover_t);
        let fg = lerp_color(base_fg, hover_fg, hover_t);

        ui.painter().rect(
            rect,
            CornerRadius::same(RADIUS_CONTROL),
            fill,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );

        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, label, font_id, fg);
    }

    response
}

pub fn status_dot_label(ui: &mut Ui, text: &str, dot_color: Color32, text_color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (dot_rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 14.0), Sense::hover());
        ui.painter()
            .circle_filled(dot_rect.center(), 3.0, dot_color);
        ui.label(RichText::new(text).size(12.0).color(text_color));
    });
}

pub fn underline_tabs(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    selected_idx: usize,
    options: &[&str],
) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let total_w = ui.available_width().max(1.0);
    let height = CONTROL_HEIGHT;
    let gap = 20.0_f32;
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::hover());

    // Bottom 1px hairline across entire tab bar
    ui.painter().line_segment(
        [
            Pos2::new(bar_rect.left(), bar_rect.bottom() - 0.5),
            Pos2::new(bar_rect.right(), bar_rect.bottom() - 0.5),
        ],
        Stroke::new(1.0_f32, HAIRLINE_SOLID),
    );

    let mut widths = Vec::with_capacity(options.len());
    let mut xs = Vec::with_capacity(options.len());
    let mut cur_x = bar_rect.left();
    for (idx, opt) in options.iter().enumerate() {
        let font_id = if idx == selected_idx {
            font_medium(13.0)
        } else {
            FontId::proportional(13.0)
        };
        let galley = ui
            .painter()
            .layout_no_wrap((*opt).to_string(), font_id, TEXT_PRIMARY);
        let w = galley.size().x.max(24.0);
        xs.push(cur_x);
        widths.push(w);
        cur_x += w + gap;
    }

    let sel_clamped = selected_idx.min(options.len() - 1);
    let anim_x = ui.ctx().animate_value_with_time(
        Id::new(("utab_x", id_salt)),
        xs[sel_clamped],
        0.14,
    );
    let anim_w = ui.ctx().animate_value_with_time(
        Id::new(("utab_w", id_salt)),
        widths[sel_clamped],
        0.14,
    );

    let mut clicked = None;
    for (idx, opt) in options.iter().enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(xs[idx], bar_rect.top()),
            Vec2::new(widths[idx], height),
        );
        let resp = ui.interact(
            rect,
            Id::new(("utab_opt", id_salt, idx)),
            if enabled { Sense::click() } else { Sense::hover() },
        );
        if enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && enabled {
            clicked = Some(idx);
        }
        let color = if !enabled {
            TEXT_DISABLED
        } else if idx == selected_idx {
            TEXT_PRIMARY
        } else if resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let font_id = if idx == selected_idx {
            font_medium(13.0)
        } else {
            FontId::proportional(13.0)
        };
        ui.painter().text(
            Pos2::new(rect.left(), rect.center().y - 1.0),
            Align2::LEFT_CENTER,
            *opt,
            font_id,
            color,
        );
    }

    let line_color = if enabled { ACCENT } else { BORDER_STRONG };
    ui.painter().rect_filled(
        Rect::from_min_size(
            Pos2::new(anim_x, bar_rect.bottom() - 2.0),
            Vec2::new(anim_w, 2.0),
        ),
        CornerRadius::ZERO,
        line_color,
    );
    clicked
}

pub fn segmented_control(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    selected_idx: usize,
    options: &[&str],
) -> Option<usize> {
    underline_tabs(ui, id_salt, enabled, selected_idx, options)
}

pub fn icon_segmented_control(
    ui: &mut Ui,
    id_salt: &str,
    selected_idx: usize,
    options: &[(IconKind, &str)],
) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let count = options.len();
    let seg_item_w = 32.0_f32;
    let total_w = seg_item_w * (count as f32);
    let height = CONTROL_HEIGHT;
    let (rail_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::hover());

    ui.painter().line_segment(
        [
            Pos2::new(rail_rect.left(), rail_rect.bottom() - 0.5),
            Pos2::new(rail_rect.right(), rail_rect.bottom() - 0.5),
        ],
        Stroke::new(1.0_f32, HAIRLINE_SOLID),
    );

    let anim_idx = ui.ctx().animate_value_with_time(
        Id::new(("w_iseg_slide", id_salt)),
        selected_idx as f32,
        0.14,
    );

    let mut clicked = None;
    for (idx, (kind, tooltip)) in options.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(rail_rect.left() + (idx as f32) * seg_item_w, rail_rect.top()),
            Vec2::new(seg_item_w, rail_rect.height()),
        );
        let resp = ui.interact(seg_rect, Id::new(("w_iseg_opt", id_salt, idx)), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let hovered = resp.hovered();
        if resp.on_hover_text(*tooltip).clicked() {
            clicked = Some(idx);
        }
        let fg = if idx == selected_idx || hovered {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        paint_svg_in_rect(ui, seg_rect, *kind, 15.0, fg);
    }

    let line_x = rail_rect.left() + anim_idx * seg_item_w + 4.0;
    ui.painter().rect_filled(
        Rect::from_min_size(
            Pos2::new(line_x, rail_rect.bottom() - 2.0),
            Vec2::new(seg_item_w - 8.0, 2.0),
        ),
        CornerRadius::ZERO,
        ACCENT,
    );
    clicked
}

pub fn toggle_switch(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    value: &mut bool,
    label: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.set_height(22.0);
        ui.spacing_mut().item_spacing.x = 8.0;
        let sw_size = Vec2::new(34.0, 18.0);
        let (rect, resp) = ui.allocate_exact_size(
            sw_size,
            if enabled { Sense::click() } else { Sense::hover() },
        );
        if enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && enabled {
            *value = !*value;
            changed = true;
        }

        let anim_t = ui.ctx().animate_bool_with_time(
            Id::new(("w_toggle", id_salt)),
            *value,
            0.14,
        );

        let track_off = if enabled {
            Color32::from_rgb(0x1F, 0x1F, 0x1F)
        } else {
            BG_DISABLED
        };
        let track_on = if enabled { ACCENT } else { BORDER_STRONG };
        let track_fill = lerp_color(track_off, track_on, anim_t);
        let track_stroke = if *value { track_on } else { BORDER_STRONG };

        ui.painter().rect(
            rect,
            CornerRadius::same(9),
            track_fill,
            Stroke::new(1.0_f32, track_stroke),
            StrokeKind::Inside,
        );

        let knob_x = rect.left() + 9.0 + anim_t * (rect.width() - 18.0);
        let knob_off = if enabled {
            Color32::from_rgb(0x88, 0x88, 0x88)
        } else {
            TEXT_DISABLED
        };
        let knob_on = if enabled { BG_BASE } else { TEXT_MUTED };
        let knob_color = lerp_color(knob_off, knob_on, anim_t);
        ui.painter()
            .circle_filled(Pos2::new(knob_x, rect.center().y), 6.0, knob_color);

        if !label.is_empty() {
            let lbl_resp = ui.add(
                egui::Label::new(
                    RichText::new(label)
                        .size(12.5)
                        .color(if enabled { TEXT_PRIMARY } else { TEXT_DISABLED }),
                )
                .sense(if enabled { Sense::click() } else { Sense::hover() }),
            );
            if lbl_resp.clicked() && enabled {
                *value = !*value;
                changed = true;
            }
        }
    });
    changed
}

pub fn progress_track(
    ui: &mut Ui,
    id_salt: &str,
    progress: f32,
    left_label: &str,
    right_label: &str,
) {
    let clamped = progress.clamp(0.0, 1.0);
    let anim_p = ui.ctx().animate_value_with_time(
        Id::new(("w_prog", id_salt)),
        clamped,
        0.20,
    );

    ui.horizontal(|ui| {
        ui.label(RichText::new(left_label).size(12.0).color(TEXT_SECONDARY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(right_label)
                    .monospace()
                    .size(12.0)
                    .color(if clamped > 0.0 { TEXT_PRIMARY } else { TEXT_MUTED }),
            );
        });
    });
    ui.add_space(4.0);

    let track_w = ui.available_width();
    let (track_rect, _) = ui.allocate_exact_size(Vec2::new(track_w, 3.0), Sense::hover());

    ui.painter()
        .rect_filled(track_rect, CornerRadius::ZERO, ACCENT_SOFT);

    if anim_p > 0.002 {
        let fill_w = (track_rect.width() * anim_p).max(2.0).min(track_rect.width());
        let fill_rect = Rect::from_min_size(track_rect.min, Vec2::new(fill_w, track_rect.height()));
        let fill_color = if clamped >= 0.999 { SUCCESS } else { ACCENT };
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::ZERO, fill_color);
    }
}

pub fn nav_item(
    ui: &mut Ui,
    id_salt: &str,
    icon: IconKind,
    label: &str,
    selected: bool,
    enabled: bool,
    show_dot: bool,
    collapsed: bool,
) -> (Response, Rect) {
    let desired = Vec2::new(ui.available_width(), 34.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut response) = ui.allocate_exact_size(desired, sense);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let hover_t = ui.ctx().animate_bool_with_time(
        Id::new(("w_nav_h", id_salt)),
        enabled && response.hovered() && !selected,
        0.10,
    );
    let sel_t = ui
        .ctx()
        .animate_bool_with_time(Id::new(("w_nav_s", id_salt)), selected, 0.14);

    if ui.is_rect_visible(rect) {
        let bg = if selected {
            Color32::TRANSPARENT
        } else {
            lerp_color(Color32::TRANSPARENT, Color32::from_rgb(0x11, 0x11, 0x11), hover_t)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS_CONTROL), bg);

        let fg = if !enabled {
            TEXT_DISABLED
        } else {
            lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, sel_t.max(hover_t * 0.7))
        };

        if collapsed {
            paint_svg_in_rect(ui, rect, icon, 17.0, fg);
            if show_dot {
                ui.painter()
                    .circle_filled(Pos2::new(rect.right() - 6.0, rect.top() + 8.0), 2.5, ACCENT);
            }
        } else {
            let icon_rect = Rect::from_center_size(
                Pos2::new(rect.left() + 18.0, rect.center().y),
                Vec2::splat(16.0),
            );
            paint_svg_in_rect(ui, icon_rect, icon, 16.0, fg);
            let font = if selected {
                font_medium(13.5)
            } else {
                FontId::proportional(13.5)
            };
            ui.painter().text(
                Pos2::new(rect.left() + 34.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                font,
                fg,
            );
            if show_dot {
                ui.painter()
                    .circle_filled(Pos2::new(rect.right() - 10.0, rect.center().y), 2.5, ACCENT);
            }
        }
    }

    if collapsed {
        response = response.on_hover_text(label);
    }

    (response, rect)
}

pub fn render_markdown_changelog(ui: &mut Ui, markdown: &str) {
    let mut first_section = true;
    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim_end().trim();
        if trimmed.is_empty() || trimmed.starts_with("# ") {
            if trimmed.is_empty() {
                ui.add_space(4.0);
            }
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("## ") {
            if !first_section {
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);
            }
            first_section = false;
            ui.horizontal(|ui| {
                if let Some((ver, rest)) = heading.split_once(' ') {
                    ui.label(
                        RichText::new(ver)
                            .monospace()
                            .size(13.0)
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(rest.trim_matches(|c| c == '(' || c == ')'))
                            .font(font_medium(13.0))
                            .color(TEXT_SECONDARY),
                    );
                } else {
                    ui.label(
                        RichText::new(heading)
                            .font(font_medium(13.5))
                            .color(TEXT_PRIMARY),
                    );
                }
            });
            ui.add_space(6.0);
            continue;
        }
        if let Some(sub) = trimmed.strip_prefix("### ") {
            ui.add_space(4.0);
            ui.label(RichText::new(sub).font(font_medium(12.5)).color(TEXT_PRIMARY));
            continue;
        }

        let is_nested = raw_line.starts_with("  -") || raw_line.starts_with("    -");
        if let Some(bullet_body) = trimmed.strip_prefix("- ") {
            let indent = if is_nested { 18.0 } else { 4.0 };
            ui.horizontal_top(|ui| {
                ui.add_space(indent);
                ui.label(
                    RichText::new(if is_nested { "–" } else { "•" })
                        .size(12.5)
                        .color(if is_nested { TEXT_MUTED } else { ACCENT }),
                );
                let job = build_inline_markdown_job(bullet_body);
                ui.add(egui::Label::new(job).wrap());
            });
        } else {
            let job = build_inline_markdown_job(trimmed);
            ui.add(egui::Label::new(job).wrap());
        }
    }
}

fn build_inline_markdown_job(text: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal_fmt = TextFormat {
        font_id: FontId::proportional(12.5),
        color: TEXT_SECONDARY,
        ..Default::default()
    };
    let bold_fmt = TextFormat {
        font_id: font_medium(12.5),
        color: TEXT_PRIMARY,
        ..Default::default()
    };
    let code_fmt = TextFormat {
        font_id: FontId::proportional(12.0),
        color: TEXT_PRIMARY,
        background: BG_RAISED,
        ..Default::default()
    };

    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut buf = String::new();
    let mut in_bold = false;
    let mut in_code = false;

    while i < chars.len() {
        if !in_code && i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if !buf.is_empty() {
                job.append(
                    &buf,
                    0.0,
                    if in_bold {
                        bold_fmt.clone()
                    } else {
                        normal_fmt.clone()
                    },
                );
                buf.clear();
            }
            in_bold = !in_bold;
            i += 2;
            continue;
        }
        if chars[i] == '`' {
            if !buf.is_empty() {
                job.append(
                    &buf,
                    0.0,
                    if in_code {
                        code_fmt.clone()
                    } else if in_bold {
                        bold_fmt.clone()
                    } else {
                        normal_fmt.clone()
                    },
                );
                buf.clear();
            }
            in_code = !in_code;
            i += 1;
            continue;
        }
        buf.push(chars[i]);
        i += 1;
    }
    if !buf.is_empty() {
        job.append(
            &buf,
            0.0,
            if in_code {
                code_fmt
            } else if in_bold {
                bold_fmt
            } else {
                normal_fmt
            },
        );
    }
    job
}

pub fn show_oled_modal<R>(
    ctx: &egui::Context,
    id_salt: &str,
    title: &str,
    width: f32,
    open: &mut bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    if !*open {
        return None;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
        return None;
    }

    let screen = ctx.screen_rect();
    egui::Area::new(Id::new(("oled_modal_scrim", id_salt)))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, _resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 185));
        });

    let mut result = None;
    let clamped_w = width.min((screen.width() - 48.0).max(260.0));
    egui::Area::new(Id::new(("oled_modal_card", id_salt)))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .constrain(true)
        .show(ctx, |ui| {
            Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .corner_radius(CornerRadius::same(RADIUS_CARD))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(clamped_w);
                        ui.set_max_width(clamped_w);
                        ui.horizontal(|ui| {
                            ui.set_height(26.0);
                            ui.label(
                                RichText::new(title)
                                    .font(font_medium(14.5))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    &format!("modal_close_{id_salt}"),
                                    true,
                                    IconKind::Close,
                                    Vec2::splat(24.0),
                                    "닫기",
                                )
                                .clicked()
                                {
                                    *open = false;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        hairline_divider(ui);
                        ui.add_space(12.0);
                        result = Some(add_contents(ui));
                    });
                });
        });
    result
}

pub fn modern_slider(
    ui: &mut Ui,
    id_salt: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    label: &str,
    value_text: &str,
) -> bool {
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(f32::EPSILON);
    let mut changed = false;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).size(12.5).color(TEXT_SECONDARY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(value_text)
                        .font(font_medium(12.5))
                        .color(TEXT_PRIMARY),
                );
            });
        });

        let avail_w = ui.available_width().max(80.0);
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(avail_w, 20.0),
            Sense::click_and_drag(),
        );
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let pad_x = 7.0_f32;
        let track_left = rect.left() + pad_x;
        let track_right = (rect.right() - pad_x).max(track_left + 1.0);
        if (resp.clicked() || resp.dragged()) && ui.is_enabled() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((pos.x - track_left) / (track_right - track_left)).clamp(0.0, 1.0);
                let next = min + t * span;
                if (next - *value).abs() > 0.0001 {
                    *value = next;
                    changed = true;
                }
            }
        }
        let t = ((*value - min) / span).clamp(0.0, 1.0);
        let track_y = rect.center().y;
        let knob_x = track_left + t * (track_right - track_left);

        ui.painter().rect_filled(
            Rect::from_min_max(Pos2::new(track_left, track_y - 2.0), Pos2::new(track_right, track_y + 2.0)),
            CornerRadius::same(2),
            Color32::from_rgb(0x28, 0x28, 0x30),
        );
        ui.painter().rect_filled(
            Rect::from_min_max(Pos2::new(track_left, track_y - 2.0), Pos2::new(knob_x, track_y + 2.0)),
            CornerRadius::same(2),
            TEXT_PRIMARY,
        );
        let radius = if resp.dragged() || resp.hovered() { 7.5 } else { 6.5 };
        ui.painter().circle_filled(Pos2::new(knob_x, track_y), radius, TEXT_PRIMARY);
    });
    let _ = id_salt;
    changed
}

pub fn pill_segmented(
    ui: &mut Ui,
    id_salt: &str,
    enabled: bool,
    selected_idx: usize,
    options: &[&str],
) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let mut clicked = None;
    let total_w = ui.available_width().max(120.0);
    let inner_pad = 3.0_f32;
    let h = 32.0_f32;
    let (rail_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, h), Sense::hover());

    ui.painter().rect(
        rail_rect,
        CornerRadius::same(RADIUS_CONTROL),
        BG_INPUT,
        Stroke::new(1.0_f32, HAIRLINE_SOLID),
        StrokeKind::Inside,
    );

    let seg_w = ((total_w - inner_pad * 2.0) / options.len() as f32).max(24.0);
    let sel = selected_idx.min(options.len() - 1);
    let anim_x = ui.ctx().animate_value_with_time(
        Id::new(("pseg_x", id_salt)),
        rail_rect.left() + inner_pad + seg_w * sel as f32,
        0.13,
    );

    let pill_rect = Rect::from_min_size(
        Pos2::new(anim_x, rail_rect.top() + inner_pad),
        Vec2::new(seg_w, h - inner_pad * 2.0),
    );
    ui.painter().rect(
        pill_rect,
        CornerRadius::same(RADIUS_CONTROL.saturating_sub(1)),
        BG_RAISED,
        Stroke::new(1.0_f32, BORDER_STRONG),
        StrokeKind::Inside,
    );

    for (idx, opt) in options.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            Pos2::new(rail_rect.left() + inner_pad + seg_w * idx as f32, rail_rect.top()),
            Vec2::new(seg_w, h),
        );
        let resp = ui.interact(
            seg_rect,
            Id::new(("pseg_opt", id_salt, idx)),
            if enabled { Sense::click() } else { Sense::hover() },
        );
        if enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() && enabled {
            clicked = Some(idx);
        }
        let color = if !enabled {
            TEXT_DISABLED
        } else if idx == sel || resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let font = if idx == sel {
            font_medium(12.5)
        } else {
            FontId::proportional(12.5)
        };
        ui.painter()
            .text(seg_rect.center(), Align2::CENTER_CENTER, *opt, font, color);
    }
    clicked
}
