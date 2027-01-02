//! A named layout of a pad's buttons, made with nothing plugged in.
//!
//! A profile is a document that is put on a pad, and not a copy of what one has. It names functions
//! instead of holding their frames, so correcting a function corrects every profile.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::action::{Action, Button, Style};

/// `car/profiles.toml`, in the order they are shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profiles {
    #[serde(default, rename = "profile", skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// What everything else knows it by.
    pub name: String,
    /// Those that do something, in order.
    #[serde(default, rename = "button", skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Placed>,
}

/// What one button of a profile does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placed {
    /// From 1, which is the top left.
    pub number: u16,
    /// The key of an [`Action`].
    pub action: String,
    pub colour: [u8; 3],
    #[serde(default)]
    pub style: Style,
}

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
    #[error("a profile needs a name")]
    NoName,
    #[error("there is already a profile called {0:?}")]
    Twice(String),
    #[error("there is no profile called {0:?}")]
    Missing(String),
    #[error("{0:?} has button {1} twice")]
    ButtonTwice(String, u16),
}

impl Profiles {
    pub fn parse(text: &str) -> Result<Self, ProfileError> {
        let read: Self = toml::from_str(text)?;
        let mut profiles = Self::default();
        for profile in read.profiles {
            profiles.add(profile)?;
        }
        Ok(profiles)
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn get(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|it| it.name == name)
    }

    pub fn add(&mut self, mut profile: Profile) -> Result<(), ProfileError> {
        profile.name = self.free(&profile.name)?;
        let mut numbers = BTreeSet::new();
        if let Some(twice) = (profile.buttons.iter()).find(|it| !numbers.insert(it.number)) {
            return Err(ProfileError::ButtonTwice(profile.name, twice.number));
        }
        profile.buttons.sort_by_key(|it| it.number);
        self.profiles.push(profile);
        Ok(())
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), ProfileError> {
        if from == to.trim() {
            return Ok(());
        }
        let to = self.free(to)?;
        self.find(from)?.name = to;
        Ok(())
    }

    /// Changes what one button does.
    pub fn place(&mut self, name: &str, placed: Placed) -> Result<(), ProfileError> {
        self.clear(name, placed.number)?;
        let buttons = &mut self.find(name)?.buttons;
        buttons.push(placed);
        buttons.sort_by_key(|it| it.number);
        Ok(())
    }

    /// Makes one button do nothing.
    pub fn clear(&mut self, name: &str, number: u16) -> Result<(), ProfileError> {
        let buttons = &mut self.find(name)?.buttons;
        buttons.retain(|it| it.number != number);
        Ok(())
    }

    pub fn remove(&mut self, name: &str) {
        self.profiles.retain(|it| it.name != name);
    }

    /// The names of those with a button that does this.
    pub fn using(&self, action: &str) -> Vec<&str> {
        let uses = |it: &&Profile| it.buttons.iter().any(|button| button.action == action);
        let profiles = self.profiles.iter().filter(uses);
        profiles.map(|it| it.name.as_str()).collect()
    }

    /// This name, or the next like it that nothing else has.
    pub fn free_name(&self, name: &str) -> String {
        let others = (2..).map(|number| format!("{name} {number}"));
        let mut names = std::iter::once(name.to_owned()).chain(others);
        names
            .find(|name| self.get(name).is_none())
            .expect("there is always another number")
    }

    fn free(&self, name: &str) -> Result<String, ProfileError> {
        match name.trim() {
            "" => Err(ProfileError::NoName),
            name if self.get(name).is_some() => Err(ProfileError::Twice(name.into())),
            name => Ok(name.into()),
        }
    }

    fn find(&mut self, name: &str) -> Result<&mut Profile, ProfileError> {
        let mut profiles = self.profiles.iter_mut();
        profiles
            .find(|it| it.name == name)
            .ok_or_else(|| ProfileError::Missing(name.into()))
    }
}

impl Profile {
    pub fn button(&self, number: u16) -> Option<&Placed> {
        self.buttons.iter().find(|it| it.number == number)
    }
}

impl Placed {
    /// What a pad would be given for it.
    pub fn with(&self, action: &Action) -> Button {
        Button {
            colour: self.colour,
            style: self.style,
            sequence: action.sequence.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(number: u16, action: &str) -> Placed {
        Placed {
            number,
            action: action.into(),
            colour: [255, 80, 0],
            style: Style::Blink,
        }
    }

    #[test]
    fn a_profile_is_changed_one_button_at_a_time() {
        let mut profiles = Profiles::default();
        let name = profiles.free_name("New profile");
        let buttons = vec![placed(5, "dsc-on"), placed(1, "dsc-off")];
        profiles.add(Profile { name, buttons }).unwrap();
        assert_eq!(profiles.free_name("New profile"), "New profile 2");
        profiles.rename("New profile", " Track day ").unwrap();
        profiles
            .place("Track day", placed(5, "fog-strobe"))
            .unwrap();
        profiles.clear("Track day", 1).unwrap();
        let text = "[[profile]]\nname = \"Track day\"\n\n[[profile.button]]\nnumber = 5\n\
                    action = \"fog-strobe\"\ncolour = [\n    255,\n    80,\n    0,\n]\n\
                    style = \"blink\"\n";
        assert_eq!(profiles.to_toml().unwrap(), text);
        assert_eq!(Profiles::parse(text).unwrap(), profiles);
        assert_eq!(profiles.using("fog-strobe"), ["Track day"]);
        assert!(profiles.using("dsc-off").is_empty());
    }

    #[test]
    fn two_profiles_never_share_a_name() {
        let mut profiles = Profiles::default();
        let named = |name: &str| Profile {
            name: name.into(),
            buttons: vec![],
        };
        profiles.add(named("Daily")).unwrap();
        profiles.add(named("Track day")).unwrap();
        assert!(profiles.add(named("Daily ")).is_err());
        assert!(profiles.rename("Daily", "Track day").is_err());
        assert!(profiles.rename("Daily", "  ").is_err());
        assert!(profiles.rename("Gone", "Wet").is_err());
        profiles.rename("Daily", "Daily").unwrap();
    }
}
