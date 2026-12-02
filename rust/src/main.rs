#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use gdalviewer::{raster, render};

mod bidi;
mod diagnostics;
mod i18n;
mod metadata;
mod preferences;
mod ui;
#[cfg(windows)]
mod windows_cpu;

use i18n::Language;
use preferences::Preferences;

const APP_TITLE: &str = "N's Raster Viewer";
const APP_ICON: &[u8] = include_bytes!("../assets/ns-raster-viewer.png");
const INITIAL_SIZE: [f32; 2] = [1180.0, 760.0];
const MINIMUM_SIZE: [f32; 2] = [760.0, 500.0];

fn main() {
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);
    let preferences = Preferences::load();
    if let Err(error) = run_viewer(initial_path, preferences) {
        eprintln!("{error:#}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(APP_TITLE)
            .set_description(format!(
                "{}\n{error:#}",
                preferences.language.tr("无法初始化显示窗口。")
            ))
            .show();
    }
}

#[cfg(windows)]
use windows_cpu::run as run_viewer;

#[cfg(target_os = "linux")]
fn run_viewer(initial_path: Option<PathBuf>, preferences: Preferences) -> anyhow::Result<()> {
    let icon = eframe::icon_data::from_png_bytes(APP_ICON)?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(INITIAL_SIZE)
            .with_min_inner_size(MINIMUM_SIZE)
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(|cc| {
            install_fonts(&cc.egui_ctx, preferences.language);
            Ok(Box::new(ui::ViewerApp::new(
                &cc.egui_ctx,
                initial_path,
                preferences,
            )))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}

fn install_fonts(context: &egui::Context, language: Language) {
    let system_font = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .and_then(|path| std::fs::read(path.join("Fonts").join("msyh.ttc")).ok());
    let chinese = match system_font {
        Some(data) => egui::FontData::from_owned(data),
        None => egui::FontData::from_static(include_bytes!("../assets/viewer-cjk.ttf")),
    };

    let mut fonts = egui::FontDefinitions::default();
    for (name, font) in [
        ("viewer-cjk", chinese),
        (
            "viewer-japanese",
            egui::FontData::from_static(include_bytes!("../assets/viewer-japanese.ttf")),
        ),
        (
            "viewer-arabic",
            egui::FontData::from_static(include_bytes!("../assets/viewer-arabic.ttf")),
        ),
    ] {
        fonts.font_data.insert(name.to_owned(), font.into());
    }
    let fallbacks = if language == Language::Japanese {
        ["viewer-japanese", "viewer-cjk", "viewer-arabic"]
    } else {
        ["viewer-cjk", "viewer-japanese", "viewer-arabic"]
    };
    for families in fonts.families.values_mut() {
        families.extend(fallbacks.map(str::to_owned));
    }
    context.set_fonts(fonts);
}
