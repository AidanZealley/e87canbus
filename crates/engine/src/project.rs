use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use cancraft_core::catalogue::{Actions, Messages, Units};
use cancraft_core::module::Definition;
use cancraft_core::profile::Profiles;
use thiserror::Error;

use crate::modules::Firmware;
use crate::socket::Claim;

/// The repository's data files, which are also the app's database.
/// Holding one claims them: no other engine can open the same folder until it is dropped.
#[derive(Debug)]
pub struct Project {
    root: PathBuf,
    pub(crate) claim: Claim,
    pub(crate) messages: Messages,
    pub(crate) units: Units,
    pub(crate) actions: Actions,
    pub(crate) profiles: Profiles,
    pub(crate) definitions: Vec<Definition>,
}

#[derive(Debug, Error)]
#[error("{}: {problem}", path.display())]
pub struct ProjectError {
    path: PathBuf,
    problem: String,
}

impl ProjectError {
    pub(crate) fn new(path: &Path, problem: impl ToString) -> Self {
        Self {
            path: path.into(),
            problem: problem.to_string(),
        }
    }
}

impl Project {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, ProjectError> {
        let root = root.into();
        let claim = claim(&root.join("investigations"))?;
        let messages = load(&root.join("car/messages.toml"), Messages::parse)?;
        let units = load(&root.join("car/units.toml"), Units::parse)?;
        let actions = load(&root.join("car/actions.toml"), Actions::parse)?;
        let profiles = load_profiles(&root.join("car/profiles.toml"))?;
        let definitions = load_definitions(&root.join("modules"))?;
        Ok(Self {
            root,
            claim,
            messages,
            units,
            actions,
            profiles,
            definitions,
        })
    }

    /// The nearest folder at or above `start` that holds the car files.
    pub fn find(start: &Path) -> Option<PathBuf> {
        start
            .ancestors()
            .find(|folder| folder.join("car/messages.toml").is_file())
            .map(Path::to_path_buf)
    }

    /// The known messages alone, without claiming the folder.
    pub fn known_messages(root: &Path) -> Result<Messages, ProjectError> {
        load(&root.join("car/messages.toml"), Messages::parse)
    }

    pub(crate) fn firmware(&self) -> Firmware {
        Firmware::in_project(&self.root)
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn investigations(&self) -> PathBuf {
        self.root.join("investigations")
    }

    pub(crate) fn save_messages(&mut self, messages: Messages) -> Result<(), ProjectError> {
        save(&self.root.join("car/messages.toml"), messages.to_toml())?;
        self.messages = messages;
        Ok(())
    }

    pub(crate) fn save_actions(&mut self, actions: Actions) -> Result<(), ProjectError> {
        save(&self.root.join("car/actions.toml"), actions.to_toml())?;
        self.actions = actions;
        Ok(())
    }

    pub(crate) fn save_profiles(&mut self, profiles: Profiles) -> Result<(), ProjectError> {
        save(&self.root.join("car/profiles.toml"), profiles.to_toml())?;
        self.profiles = profiles;
        Ok(())
    }
}

fn save(path: &Path, text: Result<String, impl ToString>) -> Result<(), ProjectError> {
    let text = text.map_err(|error| ProjectError::new(path, error))?;
    replace(path, &text).map_err(|error| ProjectError::new(path, error))
}

fn claim(investigations: &Path) -> Result<Claim, ProjectError> {
    Claim::take(investigations)
        .map_err(|error| ProjectError::new(investigations, error))?
        .ok_or_else(|| {
            ProjectError::new(
                investigations,
                "already open in the app or `cancraft serve`",
            )
        })
}

/// Swaps the whole file in one step, so a crash leaves either the old version or the new one.
pub(crate) fn replace(path: &Path, text: &str) -> io::Result<()> {
    let draft = path.with_extension("toml.new");
    fs::write(&draft, text)?;
    fs::rename(&draft, path)
}

pub(crate) fn load<T, E: ToString>(
    path: &Path,
    parse: impl Fn(&str) -> Result<T, E>,
) -> Result<T, ProjectError> {
    let text = fs::read_to_string(path).map_err(|error| ProjectError::new(path, error))?;
    parse(&text).map_err(|error| ProjectError::new(path, error))
}

/// There is no file until a person makes their first one.
fn load_profiles(path: &Path) -> Result<Profiles, ProjectError> {
    match path.exists() {
        true => load(path, Profiles::parse),
        false => Ok(Profiles::default()),
    }
}

fn load_definitions(folder: &Path) -> Result<Vec<Definition>, ProjectError> {
    let fail = |error: io::Error| ProjectError::new(folder, error);
    let mut files = fs::read_dir(folder)
        .map_err(fail)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(fail)?;
    files.retain(|file| file.extension().is_some_and(|it| it == "toml"));
    files.sort();
    files
        .iter()
        .map(|file| load(file, Definition::parse))
        .collect()
}
