//! What a button can do, in words. The code calls these actions, and the app calls them functions.

use cancraft_core::catalogue::{CarAction, Confidence};

/// How sure anyone is that a button doing this works on this car.
pub fn meaning(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::Reported => "Published for a related car. Not yet tried on this one.",
        Confidence::Likely => "Found on this car. Not yet tried from a button.",
        Confidence::Confirmed => "Works on this car from a button.",
    }
}

/// Where it came from, each on a line of its own.
pub fn sources(action: &CarAction) -> impl Iterator<Item = String> {
    let evidence = action.evidence.iter();
    evidence.map(|it| it.trim_start_matches("https://").to_owned())
}
