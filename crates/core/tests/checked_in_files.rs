//! Every data file in the repository must load, so a bad edit fails here and not in the garage.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use cancraft_core::can::{Bus, CanId};
use cancraft_core::catalogue::{Actions, Messages, Units};
use cancraft_core::module::{Definition, is_module_id};
use cancraft_core::profile::Profiles;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    fs::read_to_string(repository().join(path)).unwrap()
}

fn definitions() -> Vec<Definition> {
    let mut files: Vec<_> = fs::read_dir(repository().join("modules"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    files
        .iter()
        .map(|file| Definition::parse(&fs::read_to_string(file).unwrap()).unwrap())
        .collect()
}

#[test]
fn modules_have_their_own_type_and_address() {
    let definitions = definitions();
    let types: BTreeSet<_> = definitions.iter().map(|it| it.module_type).collect();
    let nodes: BTreeSet<_> = definitions.iter().map(|it| it.node).collect();
    assert_eq!(types.len(), definitions.len());
    assert_eq!(nodes.len(), definitions.len());
}

#[test]
fn known_messages_load_and_leave_module_ids_free() {
    let messages = Messages::parse(&read("car/messages.toml")).unwrap();
    assert!(messages.messages.iter().all(|it| !is_module_id(it.id)));

    let reparsed = Messages::parse(&messages.to_toml().unwrap()).unwrap();
    assert_eq!(reparsed, messages);

    let speed = messages.get(Bus::Kcan, CanId::new(0x1A0)).unwrap();
    let decoded = speed.signals[0]
        .decode(&"9E90E48F00E97F00".parse().unwrap())
        .unwrap();
    assert!((decoded.value - 15.8).abs() < 1e-9);

    let dsc = messages.get(Bus::Kcan, CanId::new(0x19E)).unwrap();
    let mode = dsc.signals[1].decode(&"0004".parse().unwrap()).unwrap();
    assert_eq!(mode.name.as_deref(), Some("Off"));
}

#[test]
fn units_actions_and_profiles_load() {
    let units = Units::parse(&read("car/units.toml")).unwrap();
    assert!(units.units.iter().all(|unit| !unit.buses.is_empty()));

    let actions = Actions::parse(&read("car/actions.toml")).unwrap();
    let from_modules = definitions()
        .iter()
        .flat_map(|it| it.button_actions().collect::<Vec<_>>())
        .count();
    assert!(actions.actions.len() >= 4 && from_modules >= 4);
    // The engine rewrites it like this.
    assert_eq!(read("car/actions.toml"), actions.to_toml().unwrap());

    // Absent until someone makes a profile.
    if let Ok(text) = fs::read_to_string(repository().join("car/profiles.toml")) {
        Profiles::parse(&text).unwrap();
    }
}
