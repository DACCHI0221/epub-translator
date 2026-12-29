#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod config;
mod epub;
mod models;
mod session;
mod ui;
mod updater;

use std::sync::Arc;
use ui::app::EpubTranslatorApp;

pub fn build_app_icon() -> Arc<egui::IconData> {
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];

    let set_px = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8, a: u8| {
        if x < size && y < size {
            let idx = (y * size + x) * 4;
            buf[idx] = r;
            buf[idx + 1] = g;
            buf[idx + 2] = b;
            buf[idx + 3] = a;
        }
    };

    // Rounded square OLED black background with subtle neutral hairline
    let r_outer = 6.0_f32;
    let half = (size as f32 - 1.0) * 0.5;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - half).abs() - (half - r_outer);
            let dy = (y as f32 - half).abs() - (half - r_outer);
            let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r_outer;
            if dist <= 0.5 {
                let alpha = ((-dist + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                if dist > -1.3 {
                    set_px(&mut rgba, x, y, 0x2E, 0x2E, 0x2E, alpha);
                } else {
                    set_px(&mut rgba, x, y, 0x00, 0x00, 0x00, alpha);
                }
            }
        }
    }

    // Crisp monochrome open book glyph (#FFFFFF pages & spine, #888888 lines)
    for y in 9..=22 {
        set_px(&mut rgba, 8, y, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, 9, y, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, 15, y, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, 16, y, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, 22, y, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, 23, y, 0xFF, 0xFF, 0xFF, 255);
    }
    for x in 8..=15 {
        set_px(&mut rgba, x, 9, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, x, 10, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, x, 21, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, x, 22, 0xFF, 0xFF, 0xFF, 255);
    }
    for x in 16..=23 {
        set_px(&mut rgba, x, 9, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, x, 10, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, x, 21, 0xFF, 0xFF, 0xFF, 255);
        set_px(&mut rgba, x, 22, 0xFF, 0xFF, 0xFF, 255);
    }
    for x in 11..=13 {
        set_px(&mut rgba, x, 13, 0x88, 0x88, 0x88, 255);
        set_px(&mut rgba, x, 16, 0x88, 0x88, 0x88, 255);
    }
    for x in 18..=20 {
        set_px(&mut rgba, x, 13, 0x88, 0x88, 0x88, 255);
        set_px(&mut rgba, x, 16, 0x88, 0x88, 0x88, 255);
    }

    Arc::new(egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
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
