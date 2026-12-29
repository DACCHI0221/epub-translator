use crate::models::{ReleaseInfo, APP_VERSION};
use crate::ui::theme::{
    action_button, font_medium, hairline_divider, progress_track, render_markdown_changelog,
    section_header, status_dot_label, ButtonVariant, ACCENT, ERROR, SUCCESS, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::updater::EMBEDDED_CHANGELOG;
use egui::{OpenUrl, RichText, Ui};

pub struct ChangelogViewState<'a> {
    pub is_checking: bool,
    pub has_checked: bool,
    pub is_downloading: bool,
    pub download_progress: f32,
    pub update_ready_to_apply: bool,
    pub latest_is_newer: bool,
    pub releases: &'a [ReleaseInfo],
    pub error: &'a Option<String>,
}

pub enum ChangelogAction {
    CheckUpdates,
    DownloadLatestUpdate,
    ApplyUpdateNow,
}

pub fn render_changelog_view(
    ui: &mut Ui,
    state: ChangelogViewState<'_>,
) -> Vec<ChangelogAction> {
    let mut actions = Vec::new();

    ui.label(
        RichText::new("업데이트")
            .font(font_medium(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(16.0);

    section_header(ui, "버전");
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("v{APP_VERSION}"))
                .monospace()
                .size(16.0)
                .color(TEXT_PRIMARY),
        );
        ui.add_space(10.0);
        if state.is_checking {
            status_dot_label(ui, "확인 중", ACCENT, TEXT_SECONDARY);
        } else if state.update_ready_to_apply {
            status_dot_label(ui, "적용 준비 완료", SUCCESS, TEXT_PRIMARY);
        } else if state.latest_is_newer {
            let tag = state
                .releases
                .first()
                .map(|r| r.tag_name.as_str())
                .unwrap_or("새 버전");
            status_dot_label(ui, &format!("{tag} 업데이트 가능"), ACCENT, TEXT_PRIMARY);
        } else if state.error.is_some() {
            status_dot_label(ui, "확인 실패", ERROR, ERROR);
        } else if state.has_checked {
            status_dot_label(ui, "최신 버전", SUCCESS, TEXT_SECONDARY);
        } else {
            status_dot_label(ui, "대기", TEXT_MUTED, TEXT_MUTED);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.update_ready_to_apply {
                if action_button(
                    ui,
                    "cl_apply",
                    true,
                    ButtonVariant::Primary,
                    "재실행하여 적용",
                )
                .clicked()
                {
                    actions.push(ChangelogAction::ApplyUpdateNow);
                }
            } else if state.latest_is_newer {
                if state
                    .releases
                    .first()
                    .and_then(|r| r.exe_download_url.as_ref())
                    .is_some()
                {
                    let dl_label = if state.is_downloading {
                        "다운로드 중"
                    } else {
                        "지금 업데이트"
                    };
                    if action_button(
                        ui,
                        "cl_dl",
                        !state.is_downloading,
                        ButtonVariant::Primary,
                        dl_label,
                    )
                    .clicked()
                    {
                        actions.push(ChangelogAction::DownloadLatestUpdate);
                    }
                } else if let Some(url) = state
                    .releases
                    .first()
                    .map(|r| r.html_url.as_str())
                    .filter(|u| !u.is_empty())
                {
                    if action_button(
                        ui,
                        "cl_open_release",
                        true,
                        ButtonVariant::Primary,
                        "릴리즈 페이지 열기",
                    )
                    .clicked()
                    {
                        ui.ctx().open_url(OpenUrl::new_tab(url));
                    }
                }
            }

            if action_button(
                ui,
                "cl_check",
                !state.is_checking && !state.is_downloading,
                ButtonVariant::Secondary,
                "업데이트 확인",
            )
            .clicked()
            {
                actions.push(ChangelogAction::CheckUpdates);
            }
        });
    });

    if state.is_downloading {
        ui.add_space(12.0);
        progress_track(
            ui,
            "cl_dl_prog",
            state.download_progress,
            "다운로드 및 검증",
            &format!("{:.0}%", state.download_progress * 100.0),
        );
    }

    if let Some(err) = state.error {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("원격 조회 실패: {err}"))
                .size(11.5)
                .color(ERROR),
        );
    }

    ui.add_space(16.0);
    hairline_divider(ui);
    ui.add_space(16.0);

    if !state.releases.is_empty() {
        for (idx, rel) in state.releases.iter().enumerate() {
            if idx > 0 {
                ui.add_space(12.0);
                hairline_divider(ui);
                ui.add_space(12.0);
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&rel.tag_name)
                        .monospace()
                        .size(13.0)
                        .color(TEXT_PRIMARY),
                );
                let title = if rel.name.is_empty() {
                    ""
                } else {
                    rel.name.as_str()
                };
                if !title.is_empty() && title != rel.tag_name {
                    ui.label(
                        RichText::new(title)
                            .font(font_medium(13.0))
                            .color(TEXT_SECONDARY),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !rel.published_at.is_empty() {
                        ui.label(
                            RichText::new(&rel.published_at)
                                .monospace()
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    }
                });
            });
            ui.add_space(6.0);
            let body = if rel.body.trim().is_empty() {
                "릴리즈 노트 없음"
            } else {
                rel.body.trim()
            };
            render_markdown_changelog(ui, body);
            if !rel.html_url.is_empty() {
                ui.add_space(6.0);
                ui.hyperlink_to("GitHub에서 보기", &rel.html_url);
            }
        }
    } else {
        section_header(ui, "변경 이력");
        render_markdown_changelog(ui, EMBEDDED_CHANGELOG);
    }

    actions
}
