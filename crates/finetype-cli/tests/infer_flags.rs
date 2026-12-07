//! `finetype infer --help` describes what the binary does: column mode is the
//! default and row mode is unsupported, `--confidence` governs plain output only,
//! there is no `--value` flag, and `-o` accepts only plain, json and csv.
//!
//! The output checks use an email sample, which the deterministic fast path
//! resolves without loading the model.

use std::path::PathBuf;
use std::process::Command;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn finetype(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_finetype"))
        .args(args)
        .current_dir(workspace_root())
        .output()
        .unwrap()
}

fn infer_help() -> String {
    let out = finetype(&["infer", "--help"]);
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn help_names_column_as_the_only_default_mode() {
    let help = infer_help();
    assert!(help.contains("[default: column]"), "{help}");
    let row_line = help
        .lines()
        .find(|l| l.trim_start().starts_with("- row:"))
        .unwrap_or_else(|| panic!("no row line in:\n{help}"));
    assert!(!row_line.contains("default"), "{row_line}");
    assert!(row_line.contains("unsupported"), "{row_line}");
}

#[test]
fn row_mode_is_rejected() {
    let out = finetype(&["infer", "-i", "john@example.com", "--mode", "row"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("Row mode is unsupported"), "{stderr}");
}

#[test]
fn value_flag_is_gone() {
    assert!(!infer_help().contains("--value"));
    let out = finetype(&["infer", "-i", "john@example.com", "--value"]);
    assert!(!out.status.success());
}

#[test]
fn help_says_json_and_csv_always_carry_confidence() {
    let help = infer_help();
    assert!(
        help.contains("JSON and CSV output always include it"),
        "{help}"
    );
}

#[test]
fn csv_carries_confidence_without_the_flag() {
    let out = finetype(&["infer", "-i", "john@example.com", "-o", "csv"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let fields: Vec<&str> = stdout.trim().split(',').collect();
    assert_eq!(fields.len(), 3, "{stdout}");
    assert!(fields[1].parse::<f64>().is_ok(), "{stdout}");
}

#[test]
fn plain_shows_confidence_only_with_the_flag() {
    let without = finetype(&["infer", "-i", "john@example.com"]);
    assert!(without.status.success());
    assert!(!String::from_utf8(without.stdout)
        .unwrap()
        .contains("confidence:"));

    let with = finetype(&["infer", "-i", "john@example.com", "--confidence"]);
    assert!(with.status.success());
    assert!(String::from_utf8(with.stdout)
        .unwrap()
        .contains("confidence:"));
}

#[test]
fn help_says_batch_ignores_the_output_format() {
    let help = infer_help();
    assert!(help.contains("`--batch` ignores this option"), "{help}");
}

#[test]
fn table_formats_are_rejected_on_infer_and_point_at_profile() {
    for format in ["markdown", "arrow", "json-schema", "datapackage"] {
        let out = finetype(&["infer", "-i", "john@example.com", "-o", format]);
        assert!(!out.status.success(), "-o {format} succeeded");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.contains("plain, json or csv"),
            "-o {format}: {stderr}"
        );
        assert!(
            stderr.contains("`finetype profile`"),
            "-o {format}: {stderr}"
        );
    }
}

#[test]
fn ossie_is_rejected_on_infer_and_points_at_taxonomy() {
    let out = finetype(&["infer", "-i", "john@example.com", "-o", "ossie"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("plain, json or csv"), "{stderr}");
    assert!(stderr.contains("`finetype taxonomy -o ossie`"), "{stderr}");
}
