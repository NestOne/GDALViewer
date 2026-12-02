use std::path::PathBuf;
use std::{env, fs};

use egui::Theme;

use crate::i18n::Language;

#[derive(Clone, Copy)]
pub struct Preferences {
    pub language: Language,
    pub theme: Theme,
}

impl Preferences {
    pub fn load() -> Self {
        Self {
            language: read("language")
                .and_then(|code| Language::from_code(code.trim()))
                .unwrap_or_default(),
            theme: match read("theme").as_deref().map(str::trim) {
                Some("light") => Theme::Light,
                _ => Theme::Dark,
            },
        }
    }

    pub fn save_language(language: Language) {
        save("language", language.code());
    }

    pub fn save_theme(theme: Theme) {
        save(
            "theme",
            match theme {
                Theme::Dark => "dark",
                Theme::Light => "light",
            },
        );
    }
}

#[cfg(windows)]
fn directory() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA").map(|path| PathBuf::from(path).join("NsRasterViewer"))
}

#[cfg(target_os = "linux")]
fn directory() -> Option<PathBuf> {
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            let home = PathBuf::from(env::var_os("HOME")?);
            home.is_absolute().then(|| home.join(".config"))
        })?;
    Some(config_home.join("ns-raster-viewer"))
}

fn read(name: &str) -> Option<String> {
    fs::read_to_string(directory()?.join(name)).ok()
}

fn save(name: &str, value: &str) {
    let Some(directory) = directory() else {
        return;
    };
    if fs::create_dir_all(&directory).is_err() {
        return;
    }
    let pending = directory.join(format!(".{name}.{}.tmp", std::process::id()));
    let result =
        fs::write(&pending, value).and_then(|()| fs::rename(&pending, directory.join(name)));
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
}
