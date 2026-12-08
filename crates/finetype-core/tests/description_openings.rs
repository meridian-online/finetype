//! Every type's description opens with a plain sentence or two for a reader:
//! what the type is and where they would meet it. That opening is the
//! description's first line (its first paragraph, as YAML folds it), and it is
//! what the type's page on meridian.online shows first and uses for its search
//! description.
//!
//! The opening claims nothing the type's rule does not check. A rule that checks
//! a value's shape cannot back a sentence calling the value valid, registered or
//! real, so those words are kept out of every opening, including types whose
//! rule does check a check digit or a list: the opening says what the type is,
//! and how it is checked belongs to the text after it.

use finetype_core::Taxonomy;
use std::path::Path;

/// The longest opening, in characters: the length a search description holds
/// before the site clips it.
const MAX_OPENING_CHARS: usize = 160;

/// Words that would assert more than a shape rule shows.
const OVERCLAIMS: [&str; 6] = [
    "valid",
    "validated",
    "verified",
    "registered",
    "real",
    "genuine",
];

fn taxonomy() -> Taxonomy {
    Taxonomy::from_directory(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../labels"))
        .expect("load labels/")
}

fn opening(description: &str) -> &str {
    description.trim().lines().next().unwrap_or_default().trim()
}

#[test]
fn every_type_opens_with_a_short_plain_sentence() {
    let mut problems = Vec::new();
    for (key, def) in taxonomy().definitions() {
        let text = opening(def.description.as_deref().unwrap_or_default());
        let chars = text.chars().count();
        if text.is_empty() {
            problems.push(format!("{key}: no opening"));
        } else if chars > MAX_OPENING_CHARS {
            problems.push(format!(
                "{key}: opening is {chars} characters, over {MAX_OPENING_CHARS}"
            ));
        } else if !text.ends_with('.') {
            problems.push(format!("{key}: opening does not end a sentence: {text:?}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn no_opening_claims_more_than_a_rule_checks() {
    let mut problems = Vec::new();
    for (key, def) in taxonomy().definitions() {
        let text = opening(def.description.as_deref().unwrap_or_default());
        for word in text
            .split(|c: char| !c.is_alphanumeric())
            .map(str::to_lowercase)
        {
            if OVERCLAIMS.contains(&word.as_str()) {
                problems.push(format!("{key}: opening says {word:?}: {text:?}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
