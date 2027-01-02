//! What the app remembers between runs on this computer. Nothing here is about the car.

use std::path::PathBuf;
use std::{fs, io};

use cancraft_core::hub::ON_THE_CABLE;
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
            hub: ON_THE_CABLE.into(),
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
            .map(|text| Self::read(&text))
            .unwrap_or_default()
    }

    fn read(text: &str) -> Self {
        let mut read: Self = toml::from_str(text).unwrap_or_default();
        // What every copy of the app saved before it could find a hub, whether or not one was chosen.
        if read.hub == "127.0.0.1:8735" {
            read.hub = ON_THE_CABLE.into();
        }
        read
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hub_that_was_never_chosen_is_the_one_plugged_in() {
        let hub = |text: &str| Preferences::read(text).hub;
        assert_eq!(hub(""), ON_THE_CABLE);
        assert_eq!(hub("hub = '127.0.0.1:8735'"), ON_THE_CABLE);
        assert_eq!(hub("hub = 'bench-hub.local:8735'"), "bench-hub.local:8735");
    }
}
