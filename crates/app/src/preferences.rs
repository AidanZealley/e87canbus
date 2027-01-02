//! What the app remembers between runs on this computer. Nothing here is about the car.

use std::path::PathBuf;
use std::{fs, io};

use cancraft_core::hub::DEFAULT_PORT;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Window};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// The hub to connect to, as `host:port`.
    pub hub: String,
    pub appearance: Appearance,
    /// The project folder, when it was chosen by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            hub: format!("127.0.0.1:{DEFAULT_PORT}"),
            appearance: Appearance::default(),
            folder: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Match system",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn apply(self, window: &mut Window, cx: &mut App) {
        match self {
            Self::System => Theme::sync_system_appearance(Some(window), cx),
            Self::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Self::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
    }
}

impl Preferences {
    /// Starts afresh when there is no file or it cannot be read: nothing in it is precious.
    pub fn load() -> Self {
        path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let path =
            path().ok_or_else(|| io::Error::other("this computer has no settings folder"))?;
        let text = toml::to_string(self).map_err(io::Error::other)?;
        fs::create_dir_all(path.parent().expect("the path has a file name"))?;
        fs::write(path, text)
    }
}

fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("cancraft").join("app.toml"))
}
