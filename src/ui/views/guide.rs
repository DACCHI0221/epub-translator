use crate::ui::theme::{
    column_pair_widths, font_medium, hairline_divider, section_header, BG_RAISED, HAIRLINE_SOLID,
    RADIUS_KEYCAP, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, Vec2};

pub fn render_guide_view(ui: &mut Ui) {
    ui.label(
        RichText::new("안내")
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(16.0);

    section_header(ui, "API 키 발급");
    ui.horizontal(|ui| {
        ui.label(RichText::new("Gemini").color(TEXT_SECONDARY));
        ui.hyperlink_to(
            RichText::new("https://aistudio.google.com/api-keys").color(TEXT_PRIMARY),
            "https://aistudio.google.com/api-keys",
        );
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("OpenAI").color(TEXT_SECONDARY));
        ui.hyperlink_to(
            RichText::new("https://platform.openai.com/api-keys").color(TEXT_PRIMARY),
            "https://platform.openai.com/api-keys",
        );
    });

    ui.add_space(16.0);
    hairline_divider(ui);
    ui.add_space(16.0);

    let gap = 24.0_f32;
    let (left_w, right_w) = column_pair_widths(ui.available_width(), gap, 0.5);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(left_w);
                section_header(ui, "번역 방식");
                let items = [
                    ("서재", "EPUB·웹소설·TXT를 우측 하단 + 버튼으로 추가하고, 작품 내부에서 번역·용어집·문체를 관리합니다."),
                    ("API", "Gemini API 또는 ChatGPT(OpenAI 호환 API)를 사용합니다."),
                    (
                        "로컬",
                        "VRAM·RAM 기준 Gemma 4 모델을 자동 추천하며, llama-server와 GGUF·mmproj를 앱 안에서 다운로드·로드·언로드합니다.",
                    ),
                    (
                        "CLI",
                        "설치된 Claude Code, Codex, AGY를 비대화형 모드로 호출합니다.",
                    ),
                    (
                        "병기 출력",
                        "일반 설정 탭에서 Kobo·Kindle 호환 원문 병기 옵션을 조정합니다.",
                    ),
                ];
                for (idx, (title, desc)) in items.iter().enumerate() {
                    ui.label(
                        RichText::new(*title)
                            .font(font_medium(12.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(RichText::new(*desc).size(12.0).color(TEXT_SECONDARY));
                    if idx + 1 < items.len() {
                        ui.add_space(10.0);
                    }
                }
            },
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_w);
                section_header(ui, "단축키");
                shortcut_row(ui, "Enter", "수정 내용 저장");
                shortcut_row(ui, "Shift + Enter", "번역문 내 줄바꿈");
                shortcut_row(ui, "F11 / Esc", "읽기 전체화면 전환 · 종료");
                shortcut_row(ui, "← / →", "읽기 페이지 넘김");
                shortcut_row(ui, "휠 스크롤", "페이지 넘김 모드에서 이동");
                shortcut_row(ui, "더블 클릭", "이미지 크게 보기");
            },
        );
    });
}

fn shortcut_row(ui: &mut Ui, key: &str, desc: &str) {
    ui.horizontal(|ui| {
        Frame::new()
            .fill(BG_RAISED)
            .stroke(Stroke::new(1.0_f32, HAIRLINE_SOLID))
            .corner_radius(CornerRadius::same(RADIUS_KEYCAP))
            .inner_margin(Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(key)
                        .monospace()
                        .size(11.0)
                        .color(TEXT_PRIMARY),
                );
            });
        ui.label(RichText::new(desc).size(12.0).color(TEXT_SECONDARY));
    });
    ui.add_space(6.0);
}
