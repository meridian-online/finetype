//! The vectors the WebAssembly package is held to.
//!
//! `vectors.json` lists, for every taxonomy label that declares a checksum, the
//! label's own samples and every single-digit change to them, with the verdict
//! finetype's native code gives each. This test recomputes that file from the
//! taxonomy and the native code and fails when the committed copy differs, so a
//! change to a scheme's verdict shows in review. `node tests/parity.mjs <pkg>`
//! then runs the built WebAssembly package over the same file and fails on any
//! verdict that differs from native.
//!
//! Regenerate after an intended change with
//! `UPDATE_CHECKSUM_VECTORS=1 cargo test -p finetype-checksum-wasm --test vectors`.

use finetype_checksum::{checker_for_label, scheme_for_label, CHECKSUM_LABELS};
use finetype_core::taxonomy::Taxonomy;
use serde_json::{json, Value};
use std::path::PathBuf;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Each sample, then the sample with each digit replaced by the next digit. The
/// single-digit change is the error a check digit exists to catch, so most of
/// these fail, and the ones that pass are the cases a scheme cannot detect.
fn candidates(sample: &str) -> Vec<String> {
    let mut out = vec![sample.to_owned()];
    let chars: Vec<char> = sample.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if let Some(d) = c.to_digit(10) {
            let mut changed = chars.clone();
            changed[i] = char::from_digit((d + 1) % 10, 10).expect("a digit");
            out.push(changed.into_iter().collect());
        }
    }
    out
}

fn compute() -> Value {
    let root = manifest_dir().join("../..");
    let taxonomy = Taxonomy::from_directory(root.join("labels")).expect("load labels/");
    let mut vectors = Vec::new();
    for (label, scheme) in CHECKSUM_LABELS {
        let def = taxonomy
            .get(label)
            .unwrap_or_else(|| panic!("taxonomy has no {label}"));
        let check = checker_for_label(label).expect("label declares a checksum");
        assert_eq!(scheme_for_label(label), Some(*scheme));
        let samples: Vec<&str> = def.samples.iter().filter_map(|v| v.as_str()).collect();
        assert!(
            !samples.is_empty(),
            "{label} has no string samples to build vectors from"
        );
        for sample in samples {
            for value in candidates(sample) {
                let valid = check(&value);
                vectors.push(
                    json!({"label": label, "scheme": scheme, "value": value, "valid": valid}),
                );
            }
        }
    }
    json!({
        "about": "Check-digit verdicts from finetype's native code. Regenerate with UPDATE_CHECKSUM_VECTORS=1 cargo test -p finetype-checksum-wasm --test vectors.",
        "vectors": vectors,
    })
}

#[test]
fn vectors_file_matches_native_verdicts() {
    let path = manifest_dir().join("tests/vectors.json");
    let fresh = serde_json::to_string_pretty(&compute()).expect("serialise") + "\n";
    if std::env::var_os("UPDATE_CHECKSUM_VECTORS").is_some() {
        std::fs::write(&path, &fresh).expect("write vectors.json");
        return;
    }
    let committed = std::fs::read_to_string(&path).expect("read tests/vectors.json");
    assert!(
        committed == fresh,
        "tests/vectors.json is stale; regenerate it with UPDATE_CHECKSUM_VECTORS=1 cargo test -p finetype-checksum-wasm --test vectors"
    );
}

#[test]
fn vectors_cover_both_verdicts_for_every_label() {
    let all = compute();
    for (label, _) in CHECKSUM_LABELS {
        let verdicts: Vec<bool> = all["vectors"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["label"] == *label)
            .map(|v| v["valid"].as_bool().unwrap())
            .collect();
        assert!(
            verdicts.contains(&true),
            "{label}: no vector passes its check digit"
        );
        assert!(
            verdicts.contains(&false),
            "{label}: no vector fails its check digit"
        );
    }
}
