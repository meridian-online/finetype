//! `FINETYPE_INJECT_LABEL` replaces the model's label only in a build with the
//! `inject-label` feature. A default build, which is what ships, ignores it.
//!
//! The test is `#[ignore]` because it needs the model and the `duckdb` CLI.
//! Run both builds:
//!
//! ```text
//! cargo test -p finetype-cli --test inject_label -- --ignored
//! cargo test -p finetype-cli --features inject-label --test inject_label -- --ignored
//! ```

use std::path::PathBuf;
use std::process::Command;

const INJECTED: &str = "representation.text.plain_text";

fn profile_label(csv: &std::path::Path, injected: Option<&str>) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_finetype"));
    cmd.args(["profile", "-o", "json-schema", "-f"])
        .arg(csv)
        .current_dir(root)
        .env_remove("FINETYPE_INJECT_LABEL");
    if let Some(label) = injected {
        cmd.env("FINETYPE_INJECT_LABEL", label);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let schema: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    schema["properties"]["contact"]["x-finetype-label"]
        .as_str()
        .unwrap_or_else(|| panic!("no label in {schema}"))
        .to_string()
}

#[test]
#[ignore]
fn environment_supplies_a_label_only_with_the_inject_label_feature() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("words.csv");
    // Plain words: no Sharpen rule rewrites the injected label on this column,
    // so an override reaches the output.
    std::fs::write(
        &csv,
        "contact\nriver\nmountain\nforest\nmeadow\nharbour\nvalley\nisland\ndesert\n",
    )
    .unwrap();

    let model_label = profile_label(&csv, None);
    assert_ne!(model_label, INJECTED);

    let with_variable = profile_label(&csv, Some(INJECTED));
    if cfg!(feature = "inject-label") {
        assert_eq!(with_variable, INJECTED);
    } else {
        assert_eq!(with_variable, model_label);
    }
}
