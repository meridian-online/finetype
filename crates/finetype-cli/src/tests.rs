//! Tests for the CLI binary.

use super::*;

// build_transform_projection + format_column_name unit tests live in
// crates/finetype-cli/tests/build_transform_projection.rs — they exercise
// the public surface via the lib.

// ── Shell-out ingestion (choice 0100) ──────────────────────────────────────
//    read_csv_input now invokes the external `duckdb` CLI. These tests prove
//    parity with the old csv-crate reader's contract (headers, per-column
//    Vec<String>, row_count; only NULL counts as missing). They skip
//    gracefully when duckdb is not on PATH (CI matrices without it).

/// True when the `duckdb` CLI is invokable. Tests below skip when it is not.
fn duckdb_available() -> bool {
    std::process::Command::new("duckdb")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn write_tmp_csv(contents: &str) -> tempfile::NamedTempFile {
    use std::io::Write as _;
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    f.write_all(contents.as_bytes()).unwrap();
    f.flush().unwrap();
    f
}

#[test]
fn test_ingest_basic_headers_columns_rowcount() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    let f = write_tmp_csv("a,b,c\n1,2,3\n4,5,6\n");
    let (headers, columns, row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(headers, vec!["a", "b", "c"]);
    assert_eq!(row_count, 2);
    assert_eq!(columns[0], vec!["1", "4"]);
    assert_eq!(columns[1], vec!["2", "5"]);
    assert_eq!(columns[2], vec!["3", "6"]);
}

#[test]
fn test_ingest_keeps_literal_null_like_tokens() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // A value is missing only when it is NULL (an empty cell here). Literal
    // tokens such as `NA` are data: `NA` is North America's continent code
    // and Namibia's country code.
    let f = write_tmp_csv("x\nreal\nNULL\nnull\nNA\nN/A\nnan\nNaN\nNone\n\nkept\n");
    let (_headers, columns, _row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(
        columns[0],
        vec!["real", "NULL", "null", "NA", "N/A", "nan", "NaN", "None", "kept"],
        "literal null-like tokens are kept as values"
    );
}

#[test]
fn test_ingest_parquet_keeps_literal_na_and_drops_null() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // The OurAirports shape: a VARCHAR continent column where 'NA' is North
    // America, alongside a genuine NULL. Only the NULL is missing.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("continents.parquet");
    let sql = format!(
        "COPY (SELECT * FROM (VALUES ('EGLL', 'EU'), ('KJFK', 'NA'), ('XXXX', NULL), \
         ('CYYZ', 'NA'), ('RJTT', 'AS')) t(ident, continent)) \
         TO '{}' (FORMAT parquet);",
        path.display()
    );
    let status = std::process::Command::new("duckdb")
        .arg("-c")
        .arg(&sql)
        .status()
        .unwrap();
    assert!(status.success(), "duckdb wrote the parquet fixture");
    let (headers, columns, row_count) = profile_io::read_csv_input(&path, None).unwrap();
    assert_eq!(headers, vec!["ident", "continent"]);
    assert_eq!(row_count, 5);
    assert_eq!(columns[1], vec!["EU", "NA", "NA", "AS"]);
}

#[test]
fn test_ingest_one_column_null_row_is_counted() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // With a single column, a NULL row would re-emit as an empty line, which
    // the csv crate skips. The row still exists, so it must count: the null
    // rate and the enum domain's row count are measured over it.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one_column.parquet");
    let sql = format!(
        "COPY (SELECT * FROM (VALUES ('EU'), ('NA'), (NULL)) t(continent)) \
         TO '{}' (FORMAT parquet);",
        path.display()
    );
    let status = std::process::Command::new("duckdb")
        .arg("-c")
        .arg(&sql)
        .status()
        .unwrap();
    assert!(status.success(), "duckdb wrote the parquet fixture");
    let (headers, columns, row_count) = profile_io::read_csv_input(&path, None).unwrap();
    assert_eq!(headers, vec!["continent"]);
    assert_eq!(row_count, 3, "the NULL row is counted");
    assert_eq!(columns[0], vec!["EU", "NA"]);
}

#[test]
fn test_ingest_one_column_blank_line_is_a_missing_row() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // In a one-column CSV a blank line is the only way to write an empty
    // cell, and duckdb reads it as a row whose value is NULL. The row counts;
    // its value is missing. (In a multi-column CSV duckdb skips a blank line
    // altogether, so it neither counts nor contributes a value.)
    let f = write_tmp_csv("x\nreal\n\nkept\n");
    let (_headers, columns, row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(row_count, 3, "the blank line is a row with a missing value");
    assert_eq!(columns[0], vec!["real", "kept"]);
}

#[test]
fn test_ingest_multi_column_blank_line_skipped() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    let f = write_tmp_csv("x,y\n1,2\n\n3,4\n");
    let (_headers, columns, row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(
        row_count, 2,
        "duckdb skips a blank line in a multi-column file"
    );
    assert_eq!(columns[0], vec!["1", "3"]);
}

#[test]
fn test_ingest_quoted_fields_with_commas() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    let f = write_tmp_csv("name,note\n\"Smith, John\",\"a, b, c\"\n\"plain\",\"x\"\n");
    let (headers, columns, _row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(headers, vec!["name", "note"]);
    assert_eq!(columns[0], vec!["Smith, John", "plain"]);
    assert_eq!(columns[1], vec!["a, b, c", "x"]);
}

#[test]
fn test_ingest_ragged_rows_padded() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // A short row: duckdb null_padding pads the missing trailing field, which
    // is then dropped as missing — matching the old reader (which simply had
    // no field at that index to push).
    let f = write_tmp_csv("a,b,c\n1,2,3\n4,5\n");
    let (headers, columns, row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(headers.len(), 3);
    assert_eq!(row_count, 2);
    assert_eq!(columns[0], vec!["1", "4"]);
    assert_eq!(columns[1], vec!["2", "5"]);
    assert_eq!(columns[2], vec!["3"], "missing trailing field dropped");
}

#[test]
fn test_ingest_explicit_delimiter() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    let f = write_tmp_csv("a;b;c\n1;2;3\n4;5;6\n");
    let (headers, columns, row_count) = profile_io::read_csv_input(f.path(), Some(';')).unwrap();
    assert_eq!(headers, vec!["a", "b", "c"]);
    assert_eq!(row_count, 2);
    assert_eq!(columns[1], vec!["2", "5"]);
}

#[test]
fn test_ingest_values_are_trimmed() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // Leading/trailing whitespace inside quoted fields is trimmed, matching the
    // old reader's `field.trim()`.
    let f = write_tmp_csv("v\n\"  spaced  \"\n\"   \"\n");
    let (_headers, columns, _row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    // First value trims to "spaced"; the all-whitespace value trims to empty
    // and is dropped as missing.
    assert_eq!(columns[0], vec!["spaced"]);
}

// ── Default model's validation snapshot ────────────────────────────────────

#[cfg(feature = "embed-models")]
#[test]
fn default_model_ships_a_matching_snapshot() {
    // The snapshot is a tracked file of the default model: build.rs embeds it, and
    // the binary must apply exactly the rules that sit beside config.json.
    let on_disk = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/default")
            .join(finetype_core::validator_snapshot::SNAPSHOT_FILE),
    )
    .expect("the default model ships a validation snapshot");
    assert_eq!(embedded::MB_VALIDATION_SNAPSHOT, on_disk.as_slice());

    let snapshot = finetype_core::validator_snapshot::ValidatorSnapshot::from_json(
        embedded::MB_VALIDATION_SNAPSHOT,
    )
    .unwrap();
    let config: serde_json::Value = serde_json::from_slice(embedded::MB_CONFIG).unwrap();
    let expected: Vec<String> = serde_json::from_value(config["type_index_keys"].clone()).unwrap();
    assert_eq!(snapshot.keys().cloned().collect::<Vec<_>>(), expected);
}

// ── resharpen taxonomy provenance ──────────────────────────────────────────
//    `resharpen` reads `labels/` from the working directory, so a run from a
//    checkout with older YAML labels columns differently. `taxonomy_differences`
//    is what its warning reports.

const ONE_LEAF: &str = r#"
geography.location.country_code:
  title: "Country code"
  designation: universal
  locales: [UNIVERSAL]
  broad_type: VARCHAR
  validation:
    type: string
    pattern: "^[A-Z]{2}$"
"#;

const ALPHA3_LEAF: &str = r#"
geography.location.country_code_alpha3:
  title: "Country code (alpha-3)"
  designation: universal
  locales: [UNIVERSAL]
  broad_type: VARCHAR
  validation:
    type: string
    pattern: "^[A-Z]{3}$"
"#;

#[test]
fn taxonomy_differences_names_a_leaf_only_one_side_has() {
    let old = finetype_core::Taxonomy::from_yamls(&[ONE_LEAF]).unwrap();
    let new = finetype_core::Taxonomy::from_yamls(&[ONE_LEAF, ALPHA3_LEAF]).unwrap();
    let alpha3 = vec!["geography.location.country_code_alpha3".to_string()];
    let d = taxonomy_differences(&old, &new);
    assert_eq!(d.only_in_second, alpha3);
    assert!(d.only_in_first.is_empty() && d.changed.is_empty());
    let d = taxonomy_differences(&new, &old);
    assert_eq!(d.only_in_first, alpha3);
    assert!(d.only_in_second.is_empty() && d.changed.is_empty());
}

#[test]
fn taxonomy_differences_names_a_leaf_whose_validator_changed() {
    let a = finetype_core::Taxonomy::from_yamls(&[ONE_LEAF]).unwrap();
    let edited = ONE_LEAF.replace("^[A-Z]{2}$", "^[A-Za-z]{2}$");
    let b = finetype_core::Taxonomy::from_yamls(&[edited.as_str()]).unwrap();
    let d = taxonomy_differences(&a, &b);
    assert_eq!(
        d.changed,
        vec!["geography.location.country_code".to_string()]
    );
    assert!(d.only_in_first.is_empty() && d.only_in_second.is_empty());
}

#[test]
fn taxonomy_differences_is_empty_for_the_same_taxonomy() {
    let a = finetype_core::Taxonomy::from_yamls(&[ONE_LEAF, ALPHA3_LEAF]).unwrap();
    let b = finetype_core::Taxonomy::from_yamls(&[ALPHA3_LEAF, ONE_LEAF]).unwrap();
    assert!(taxonomy_differences(&a, &b).is_empty());
}

/// The repository's `labels/` and the copy compiled into the binary come from
/// the same files, so a build run from its own checkout warns about nothing.
#[cfg(feature = "embed-models")]
#[test]
fn repo_labels_match_the_built_in_taxonomy() {
    let on_disk = finetype_core::Taxonomy::from_directory(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("labels"),
    )
    .unwrap();
    let built_in = finetype_core::Taxonomy::from_yamls(embedded::TAXONOMY_YAMLS).unwrap();
    assert!(taxonomy_differences(&on_disk, &built_in).is_empty());
}

// Needs the duckdb CLI: #[ignore]d in the default suite, run by name in CI's
// smoke job, which installs duckdb, so it fails there rather than skips.
#[test]
#[ignore = "needs the duckdb CLI; run in CI's smoke job"]
fn test_ingest_header_with_single_quote() {
    // duckdb writes the sniffed column names into its `read_csv(...)` call
    // without doubling quotes. An apostrophe in a header, or a name built to
    // look like the struct's own `': '` separator, must still read.
    let f = write_tmp_csv("\"it's\",b,\"c': 'X\"\n1,2,3\n4,5,6\n");
    let (headers, columns, row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(headers, vec!["it's", "b", "c': 'X"]);
    assert_eq!(row_count, 2);
    assert_eq!(columns[0], vec!["1", "4"]);
    assert_eq!(columns[2], vec!["3", "6"]);
}

// Needs the duckdb CLI: #[ignore]d in the default suite, run by name in CI's
// smoke job, which installs duckdb, so it fails there rather than skips.
#[test]
#[ignore = "needs the duckdb CLI; run in CI's smoke job"]
fn test_ingest_path_with_single_quote() {
    // duckdb also writes the file path into that call unescaped.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("o'brien.csv");
    std::fs::write(&path, "a,b\n1,2\n3,4\n").unwrap();
    let (headers, columns, row_count) = profile_io::read_csv_input(&path, None).unwrap();
    assert_eq!(headers, vec!["a", "b"]);
    assert_eq!(row_count, 2);
    assert_eq!(columns[1], vec!["2", "4"]);
}

#[test]
#[ignore = "needs the duckdb CLI; run in CI's smoke job"]
fn test_ingest_relaxed_sniff_prose_quoted_and_apostrophe_headers() {
    let dir = tempfile::tempdir().unwrap();
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let prose_raw = std::fs::read(repo_root.join("tests/fixtures/prose_semicolons.csv")).unwrap();
    let body = prose_raw
        .split(|&b| b == b'\n')
        .skip(1)
        .collect::<Vec<_>>()
        .join(&b'\n');

    let cases: [(&str, &[u8], &str); 3] = [
        ("crlf_quoted.csv", b"\"description\"\r\n", "description"),
        ("mixed_quoted.csv", b"\"description\"\n", "description"),
        (
            "mixed_apostrophe.csv",
            b"it's description\n",
            "it's description",
        ),
    ];

    for (filename, header_line, expected_header) in cases {
        let path = dir.path().join(filename);
        let mut bytes = header_line.to_vec();
        bytes.extend_from_slice(&body);
        std::fs::write(&path, &bytes).unwrap();

        let (headers, columns, row_count) = profile_io::read_csv_input(&path, None).unwrap();
        assert_eq!(headers, vec![expected_header], "{filename}: single column");
        assert_eq!(
            row_count, 72,
            "{filename}: exact row count (no phantom NULL rows)"
        );
        assert_eq!(columns[0].len(), 72, "{filename}: all 72 values present");
        assert_eq!(
            columns[0][0],
            "cutting timber; transporting timber; and producing wood chips in the field",
            "{filename}: semicolon-bearing prose read whole"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; run in CI's smoke job"]
fn test_ingest_relaxed_sniff_naics_window2_mixed_eol() {
    let dir = tempfile::tempdir().unwrap();
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let w2_raw =
        std::fs::read(repo_root.join("tests/fixtures/naics_description_window2.csv")).unwrap();
    let w2_lines: Vec<&[u8]> = w2_raw.split(|&b| b == b'\n').collect();
    let mut bytes = b"\"description\"\n".to_vec();
    for (i, line) in w2_lines[1..].iter().enumerate() {
        if i > 0 {
            bytes.extend_from_slice(b"\r\n");
        }
        bytes.extend_from_slice(line);
    }
    let path = dir.path().join("w2_mixed.csv");
    std::fs::write(&path, &bytes).unwrap();

    let (headers, columns, row_count) = profile_io::read_csv_input(&path, None).unwrap();
    assert_eq!(headers, vec!["description"]);
    assert_eq!(row_count, 100);
    assert_eq!(columns[0].len(), 100);
}

#[test]
#[ignore = "needs the duckdb CLI; run in CI's smoke job"]
fn test_ingest_relaxed_sniff_ragged_mixed_eol() {
    let dir = tempfile::tempdir().unwrap();
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ragged_raw = std::fs::read(repo_root.join("tests/fixtures/ragged_short_rows.csv")).unwrap();
    let lines: Vec<&[u8]> = ragged_raw.split(|&b| b == b'\n').collect();
    let mut bytes = lines[0].to_vec();
    bytes.push(b'\n');
    for (i, line) in lines[1..].iter().enumerate() {
        if i > 0 {
            bytes.extend_from_slice(b"\r\n");
        }
        bytes.extend_from_slice(line);
    }
    let path = dir.path().join("ragged_mixed.csv");
    std::fs::write(&path, &bytes).unwrap();

    let (headers, columns, row_count) = profile_io::read_csv_input(&path, None).unwrap();
    assert_eq!(headers, vec!["id", "name", "city"]);
    assert_eq!(row_count, 40);
    assert_eq!(columns[0].len(), 40);
    assert_eq!(columns[1].len(), 40);
    assert_eq!(columns[2].len(), 38, "two short rows padded with NULLs");
}

#[test]
fn test_format_cli_version_disk_model_preserves_first_line_and_reports_hash() {
    let dir = tempfile::tempdir().unwrap();
    let model_dir = dir.path().join("m2v8m-s43");
    std::fs::create_dir(&model_dir).unwrap();
    let weights = b"synthetic-weights-bytes";
    let labels = br#"["a.b.c", "d.e.f"]"#;
    std::fs::write(model_dir.join("config.json"), b"{}").unwrap();
    std::fs::write(model_dir.join("model.safetensors"), weights).unwrap();
    std::fs::write(model_dir.join("label_map.json"), labels).unwrap();

    let expected_hash = finetype_model::ModelIdentity::from_bytes(weights, labels).unwrap();
    let formatted = format_cli_version("0.6.69", &model_dir);
    let lines: Vec<&str> = formatted.lines().collect();

    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0], "0.6.69",
        "line 1 must remain the bare semver so callers reading the first line keep working"
    );
    assert_eq!(
        lines[1],
        format!(
            "model: sha256:{} (m2v8m-s43, 2 labels, disk)",
            expected_hash.short_hash()
        )
    );
}

#[cfg(unix)]
#[test]
fn test_format_cli_version_follows_model_symlink_name() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("m2v8m-s43");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("config.json"), b"{}").unwrap();
    std::fs::write(target.join("model.safetensors"), b"weights").unwrap();
    std::fs::write(target.join("label_map.json"), br#"["x.y.z"]"#).unwrap();
    let link = dir.path().join("default");
    std::os::unix::fs::symlink("m2v8m-s43", &link).unwrap();

    let formatted = format_cli_version("0.6.69", &link);
    let line2 = formatted.lines().nth(1).unwrap();
    assert!(
        line2.contains("(m2v8m-s43, 1 labels, disk)"),
        "expected symlink target name in: {line2}"
    );
}

#[test]
fn test_format_cli_version_unreadable_disk_model() {
    let dir = tempfile::tempdir().unwrap();
    let model_dir = dir.path().join("broken");
    std::fs::create_dir(&model_dir).unwrap();
    std::fs::write(model_dir.join("config.json"), b"{}").unwrap();

    let formatted = format_cli_version("0.6.69", &model_dir);
    let lines: Vec<&str> = formatted.lines().collect();
    assert_eq!(lines, vec!["0.6.69", "model: unreadable (disk)"]);
}

#[test]
fn test_format_cli_version_missing_disk_model_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does-not-exist");
    let formatted = format_cli_version("0.6.69", &missing);
    let lines: Vec<&str> = formatted.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "0.6.69");
    #[cfg(feature = "embed-models")]
    {
        assert!(
            lines[1].starts_with("model: sha256:") && lines[1].ends_with(", embedded)"),
            "expected embedded model identity, got: {}",
            lines[1]
        );
    }
    #[cfg(not(feature = "embed-models"))]
    {
        assert_eq!(lines[1], "model: none");
    }
}

#[test]
fn test_ingest_keeps_unicode_padding() {
    if !duckdb_available() {
        eprintln!("duckdb not on PATH — skipping ingestion test");
        return;
    }
    // Only space, tab, CR and LF are trimmed; NBSP and U+2028 reach the
    // classifier, so a strict type such as json can refuse the value.
    let f = write_tmp_csv("x\n\"  {} \"\n\"\u{a0}{}\u{a0}\"\n\"\u{2028}{}\"\n");
    let (_headers, columns, _row_count) = profile_io::read_csv_input(f.path(), None).unwrap();
    assert_eq!(
        columns[0],
        vec!["{}", "\u{a0}{}\u{a0}", "\u{2028}{}"],
        "Unicode padding is kept"
    );
}
