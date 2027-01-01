use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use e87_core::action::Action;
use e87_core::catalogue::{Actions, Messages, Units};
use e87_core::module::Definition;
use thiserror::Error;

use crate::modules::Firmware;

/// The repository's data files, which are also the app's database.
/// Holding one claims them: no other engine can open the same folder until it is dropped.
#[derive(Debug)]
pub struct Project {
    root: PathBuf,
    /// Released by the system even if this process crashes.
    _claim: File,
    pub(crate) messages: Messages,
    pub(crate) units: Units,
    pub(crate) actions: Vec<Action>,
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
        let claim = claim(&root.join("sessions"))?;
        let messages = load(&root.join("car/messages.toml"), Messages::parse)?;
        let units = load(&root.join("car/units.toml"), Units::parse)?;
        let mut actions = load(&root.join("car/actions.toml"), Actions::parse)?.actions;
        let definitions = load_definitions(&root.join("modules"))?;
        actions.extend(definitions.iter().flat_map(Definition::button_actions));
        Ok(Self {
            root,
            _claim: claim,
            messages,
            units,
            actions,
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

    pub(crate) fn firmware(&self) -> Firmware {
        Firmware::in_project(&self.root)
    }

    pub(crate) fn sessions(&self) -> PathBuf {
        self.root.join("sessions")
    }

    pub(crate) fn save_messages(&self, messages: &Messages) -> Result<(), ProjectError> {
        let path = self.root.join("car/messages.toml");
        let text = messages
            .to_toml()
            .map_err(|error| ProjectError::new(&path, error))?;
        replace(&path, &text).map_err(|error| ProjectError::new(&path, error))
    }
}

fn claim(sessions: &Path) -> Result<File, ProjectError> {
    let fail = |error: io::Error| ProjectError::new(sessions, error);
    fs::create_dir_all(sessions).map_err(fail)?;
    let file = File::create(sessions.join("engine.lock")).map_err(fail)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(ProjectError::new(
            sessions,
            "already open in the app or another e87",
        )),
        Err(fs::TryLockError::Error(error)) => Err(fail(error)),
    }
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
