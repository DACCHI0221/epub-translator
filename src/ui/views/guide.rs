use crate::ui::theme::{
    begin_equal_height_row, column_pair_widths, end_equal_height_row, equal_height_card,
    font_medium, section_surface, ACCENT_LIGHT, BG_RAISED, HAIRLINE_SOLID, RADIUS_KEYCAP,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, Vec2};

pub fn render_guide_view(ui: &mut Ui) {
    ui.label(
        RichText::new("안내")
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(12.0);

    section_surface(ui, "Google AI Studio API 키", |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("발급 페이지").color(TEXT_SECONDARY));
            ui.hyperlink_to(
                RichText::new("https://aistudio.google.com/api-keys").color(ACCENT_LIGHT),
                "https://aistudio.google.com/api-keys",
            );
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "여러 개의 API 키를 등록하면 키별 쿨다운을 독립적으로 추적해 대기 시간을 줄입니다.",
            )
            .size(11.5)
            .color(TEXT_MUTED),
        );
    });

    ui.add_space(12.0);

    let (eq_prev_h, mut eq_max_h) = begin_equal_height_row(ui, "guide_bottom_eq");
    let gap = 12.0_f32;
    let (left_w, right_w) = column_pair_widths(ui.available_width(), gap, 0.5);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(left_w);
                equal_height_card(ui, eq_prev_h, &mut eq_max_h, |ui| {
                    ui.label(
                        RichText::new("주요 기능")
                            .font(font_medium(13.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(8.0);
                    let items = [
                        (
                            "번역 및 체크포인트",
                            "EPUB 파일을 선택하거나 끌어다 놓은 뒤 번역 시작을 누르세요. 청크마다 자동 저장되어 앱을 껐다 켜도 이어할 수 있습니다.",
                        ),
                        (
                            "실시간 읽기 및 전체화면",
                            "번역 중에도 읽기 탭에서 책처럼 감상할 수 있습니다. F11로 전체화면 전환 시 페이지 넘김 모드에서 양면 펼침(2쪽) 보기를 지원합니다.",
                        ),
                        (
                            "Kobo · Kindle 병기 출력",
                            "설정 탭에서 병기 출력 방식을 지정하면 후리가나를 보존한 채 Kobo와 Kindle에서 모두 깨지지 않는 EPUB이 생성됩니다.",
                        ),
                        (
                            "자동 설치 및 업데이트",
                            "실행 파일.bat으로 실행하면 첫 설치와 새 버전 교체를 자동으로 처리하며, AI 모델 목록·권장 설정도 GitHub에서 동기화합니다.",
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
                            ui.add_space(8.0);
                        }
                    }
                });
            },
        );
        ui.add_space(gap);
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(right_w);
                equal_height_card(ui, eq_prev_h, &mut eq_max_h, |ui| {
                    ui.label(
                        RichText::new("편집 및 단축키")
                            .font(font_medium(13.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("병기 EPUB 재편집")
                            .font(font_medium(12.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(
                            "수정 탭에서 병기 EPUB을 불러오면 원문과 번역문이 자동 분리되며, 단어 치환은 번역문에만 적용됩니다. 저장 시 병기 유지·변경·원문 제거를 고를 수 있습니다.",
                        )
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                    );
                    ui.add_space(10.0);

                    ui.label(
                        RichText::new("단축키 안내")
                            .font(font_medium(12.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    shortcut_row(ui, "Enter", "수정 내용 저장");
                    shortcut_row(ui, "Shift + Enter", "번역문 내 줄바꿈");
                    shortcut_row(ui, "F11 / Esc", "읽기 전체화면 전환 · 종료");
                    shortcut_row(ui, "← / →", "읽기 페이지 넘김");
                    shortcut_row(ui, "휠 스크롤", "페이지 넘김 모드에서 앞·뒤 이동");
                    shortcut_row(ui, "더블 클릭", "읽기 이미지 크게 보기 (드래그 이동)");
                });
            },
        );
    });
    end_equal_height_row(ui, "guide_bottom_eq", eq_prev_h, eq_max_h);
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
    ui.add_space(4.0);
}
