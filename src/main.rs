#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod config;
mod epub;
mod library;
mod models;
mod session;
mod text_loader;
mod ui;
mod updater;
mod web;

use std::sync::Arc;
use ui::app::EpubTranslatorApp;

pub fn build_app_icon() -> Arc<egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/app_icon.png"))
        .expect("bundled assets/app_icon.png must decode")
        .into_rgba8();
    let (width, height) = img.dimensions();
    Arc::new(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        ai::win_process::run_panic_cleanups();
        let logs_dir = config::resolve_portable_root().join("logs");
        let _ = std::fs::create_dir_all(&logs_dir);
        let crash_path = logs_dir.join("crash.log");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&crash_path)
        {
            use std::io::Write;
            let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(file, "[{ts}] PANIC: {info}");
        }
        default_hook(info);
    }));
}

fn main() -> eframe::Result<()> {
    install_panic_hook();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-check") {
        let cfg = config::load_config();
        println!(
            "EPUB Translator v{} self-check ok (models: {})",
            models::APP_VERSION,
            cfg.models.len()
        );
        return Ok(());
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("EPUB 번역기")
            .with_inner_size([1180.0, 740.0])
            .with_min_inner_size([1180.0, 740.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_decorations(false)
            .with_icon(build_app_icon())
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "EPUB 번역기",
        native_options,
        Box::new(|cc| Ok(Box::new(EpubTranslatorApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bundled_app_icon_decodes() {
        let icon = build_app_icon();
        assert_eq!(icon.width, 128);
        assert_eq!(icon.height, 128);
        assert_eq!(icon.rgba.len(), 128 * 128 * 4);
    }
}
