use std::path::Path;

use anyhow::Context;
use cancraft_core::hub::HubRole;
use serde::Deserialize;

use crate::server::Identity;

/// The file that makes one hub different from another.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    /// Shown in the app.
    name: String,
    role: Role,
}

/// Leaves out [`HubRole::Simulated`], because a real hub must never claim its traffic is invented.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    Car,
    Bench,
}

pub fn read(path: &Path) -> anyhow::Result<Identity> {
    let problem = || format!("could not read {}", path.display());
    let text = std::fs::read_to_string(path).with_context(problem)?;
    parse(&text).with_context(problem)
}

fn parse(text: &str) -> Result<Identity, toml::de::Error> {
    let Config { name, role } = toml::from_str(text)?;
    let role = match role {
        Role::Car => HubRole::Car,
        Role::Bench => HubRole::Bench,
    };
    Ok(Identity { name, role })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hub_must_say_whether_it_is_in_the_car() {
        let hub = parse("name = \"Car hub\"\nrole = \"car\"").unwrap();
        assert_eq!((hub.name.as_str(), hub.role), ("Car hub", HubRole::Car));
        assert!(parse("name = \"Car hub\"").is_err());
        assert!(parse("name = \"Car hub\"\nrole = \"simulated\"").is_err());
    }
}
