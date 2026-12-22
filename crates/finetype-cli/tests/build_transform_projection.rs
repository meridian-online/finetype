//! Unit tests for `build_transform_projection` — the per-column SQL projection
//! used by `finetype validate --db --table` to materialise typed columns from
//! the staging table into the user's destination table.
//!
//! Lifted out of `crates/finetype-cli/src/main.rs`'s `tests` module in v0.6.19
//! (MADR 0071, ac-05) so the unit tests live next to the helper they exercise
//! without bloating `main.rs`. The function under test lives in
//! `crates/finetype-cli/src/transform_projection.rs`.
//!
//! Each branch of the 5-branch decision tree is pinned by its own test; the
//! `*_no_try_wrap_matches_legacy_load_shape` test additionally pins the
//! equivalence with the retired `cmd_load` per-column expression shape.

use finetype_cli::transform_projection::{
    build_transform_projection, format_column_name, SchemaExtensions,
};
use finetype_core::Taxonomy;

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Helper — builds a SchemaExtensions with a single label for `col`.
fn ext_with_label(col: &str, label: Option<&str>) -> SchemaExtensions {
    let mut ext = SchemaExtensions::default();
    ext.by_column
        .insert(col.to_string(), (label.map(|s| s.to_string()), None));
    ext
}

/// Helper — load taxonomy from `labels/` (or fall back to embedded).
fn test_taxonomy() -> Taxonomy {
    let path = std::path::PathBuf::from("../../labels");
    if path.is_dir() {
        return Taxonomy::from_directory(&path).expect("taxonomy load");
    }
    let path = std::path::PathBuf::from("labels");
    Taxonomy::from_directory(&path).expect("taxonomy load")
}

// ── format_column_name ───────────────────────────────────────────────────────

#[test]
fn test_format_column_name_with_embedded_quotes() {
    // Double-quotes in column names are escaped per SQL standard.
    let name = format_column_name("col\"name");
    assert_eq!(name, "\"col\"\"name\"");
}

// ── build_transform_projection (ac-01) ───────────────────────────────────────
//
// Lifted from cmd_load's per-column expression builder (deleted in v0.6.19)
// and called by the validate materialise CTAS. The 5-branch logic is
// documented on the function. Each test pins one branch.

#[test]
fn build_transform_projection_emits_try_wrap_when_requested() {
    // Branch 4 with try_wrap=true: typed column with a transform gets
    // wrapped in TRY(...). datetime.date.iso has a strptime transform.
    let tax = test_taxonomy();
    let ext = ext_with_label("order_date", Some("datetime.date.iso"));
    let headers = vec!["order_date".to_string()];
    let proj = build_transform_projection(&headers, &ext, &tax, true);
    assert!(
        proj.starts_with("TRY("),
        "expected TRY(...) wrap, got: {}",
        proj
    );
    assert!(
        proj.ends_with("AS \"order_date\""),
        "expected AS alias, got: {}",
        proj
    );
}

#[test]
fn build_transform_projection_passes_through_unlabelled_as_varchar() {
    // Branch 1: column with no x-finetype-label → bare quoted identifier.
    let tax = test_taxonomy();
    let ext = SchemaExtensions::default();
    let headers = vec!["raw_col".to_string()];
    let proj = build_transform_projection(&headers, &ext, &tax, true);
    assert_eq!(proj, "\"raw_col\"");
}

#[test]
fn build_transform_projection_passes_through_unknown_label_as_varchar() {
    // Branch 2: labelled but the label isn't in the taxonomy → bare
    // passthrough. Preserves graceful-degradation (MADR 0064 ac-11) for
    // CLI fixtures that author labels not yet (or no longer) in the
    // taxonomy — e.g. today's `identity.code.id` test fixtures.
    let tax = test_taxonomy();
    let ext = ext_with_label("user_id", Some("identity.code.id"));
    let headers = vec!["user_id".to_string()];
    let proj = build_transform_projection(&headers, &ext, &tax, true);
    assert_eq!(proj, "\"user_id\"");
}

#[test]
fn build_transform_projection_emits_bare_passthrough_for_varchar() {
    // Branch 3: labelled with a VARCHAR-typed taxonomy entry → bare
    // quoted identifier (no redundant CAST). identity.person.email is
    // VARCHAR.
    let tax = test_taxonomy();
    let ext = ext_with_label("contact_email", Some("identity.person.email"));
    let headers = vec!["contact_email".to_string()];
    let proj = build_transform_projection(&headers, &ext, &tax, true);
    assert_eq!(proj, "\"contact_email\"");
}

#[test]
fn build_transform_projection_no_try_wrap_matches_legacy_load_shape() {
    // Equivalence pin: with try_wrap=false the projection's per-column
    // shape exactly matches the legacy cmd_load expression shape that
    // was retired in v0.6.19 — bare quoted ident for VARCHAR, transform
    // substituted with `AS "col"` for typed-with-transform, bare ident
    // for unlabelled (graceful degradation per MADR 0064 ac-11).
    // Each branch is tested as a single-column projection so transform
    // expressions containing commas don't trip a naive split.
    let tax = test_taxonomy();

    // VARCHAR (identity.person.email) — bare quoted ident, no CAST.
    let ext_email = ext_with_label("email", Some("identity.person.email"));
    let proj_email = build_transform_projection(&["email".to_string()], &ext_email, &tax, false);
    assert_eq!(proj_email, "\"email\"");

    // DATE with strptime transform — `<transform> AS "col"`. The exact
    // transform string comes from the taxonomy so this stays in sync if
    // the strptime format ever shifts.
    let info = tax.ddl_info("datetime.date.iso").expect("known label");
    let ext_date = ext_with_label("order_date", Some("datetime.date.iso"));
    let proj_date = build_transform_projection(&["order_date".to_string()], &ext_date, &tax, false);
    let expected_transform = info
        .transform
        .as_ref()
        .expect("datetime.date.iso has a transform")
        .replace("{col}", "\"order_date\"");
    assert_eq!(
        proj_date,
        format!("{} AS \"order_date\"", expected_transform),
    );

    // Unlabelled — bare quoted ident.
    let ext_raw = SchemaExtensions::default();
    let proj_raw = build_transform_projection(&["raw_col".to_string()], &ext_raw, &tax, false);
    assert_eq!(proj_raw, "\"raw_col\"");
}

#[test]
fn epoch_nanoseconds_transform_does_not_bind_error_on_varchar() {
    // Regression: epoch_nanoseconds columns arrive as VARCHAR. The old
    // transform `epoch_ns({col})` has no DuckDB binder overload for VARCHAR
    // (epoch_ns expects TIMESTAMP/TIME/DATE), so the whole validate run
    // aborted with a Binder Error — TRY(...) cannot catch a *bind*-time
    // failure. The fix converts the 19-digit text via a BIGINT cast first
    // (make_timestamp_ns({col}::BIGINT)), so the only argument fed to a
    // typed function is the cast, and the projection binds cleanly.
    let tax = test_taxonomy();
    let label = "datetime.timestamp.epoch_nanoseconds";
    let info = tax
        .ddl_info(label)
        .expect("epoch_nanoseconds is a known label");
    let transform = info
        .transform
        .as_ref()
        .expect("epoch_nanoseconds has a transform");

    // Must NOT call epoch_ns(...) directly on the (VARCHAR) column.
    assert!(
        !transform.contains("epoch_ns({col})"),
        "epoch_nanoseconds must not feed a bare VARCHAR column to epoch_ns \
         (no binder overload → aborts validate); got: {}",
        transform
    );
    // Must cast the textual column to BIGINT before any timestamp function,
    // matching the sibling unix_seconds/milliseconds/microseconds shape.
    assert!(
        transform.contains("{col}::BIGINT"),
        "expected a `{{col}}::BIGINT` cast so the VARCHAR storage binds, got: {}",
        transform
    );

    // The rendered projection is TRY-wrapped and aliased like every other
    // typed transform — no special-casing in the codegen.
    let ext = ext_with_label("epoch_nanoseconds", Some(label));
    let headers = vec!["epoch_nanoseconds".to_string()];
    let proj = build_transform_projection(&headers, &ext, &tax, true);
    assert!(
        proj.starts_with("TRY(") && proj.ends_with("AS \"epoch_nanoseconds\""),
        "expected TRY(...) AS alias, got: {}",
        proj
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn percentage_transform_gives_a_fraction_for_every_accepted_form() {
    // Runs the published transform through the external `duckdb` CLI.
    // A percentage stores as a fraction (50% → 0.5), as finance.rate.yield
    // does. The comparison is exact: 99.99% must cast to the double nearest
    // 0.9999, not the 0.9998999999999999 a division by 100 leaves.
    use std::process::Command;
    let tax = test_taxonomy();
    let label = "representation.numeric.percentage";
    let transform = tax
        .ddl_info(label)
        .expect("percentage is a known label")
        .transform
        .clone()
        .expect("percentage has a transform");
    let cases: &[(&str, f64)] = &[
        ("50%", 0.5),
        ("50 %", 0.5),
        ("50\u{00A0}%", 0.5),
        ("50\u{202F}%", 0.5),
        ("%50", 0.5),
        ("-12.5%", -0.125),
        ("12.5", 0.125),
        ("%-12.5", -0.125),
        ("-12.5 %", -0.125),
        ("99.99%", 0.9999),
        ("33.3%", 0.333),
    ];
    for (value, expected) in cases {
        let sql = format!(
            "SELECT {}",
            transform.replace("{col}", &format!("'{}'", value))
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let got: f64 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("non-numeric result for {value:?}"));
        assert_eq!(got, *expected, "{value:?}");
    }

    // A value the rule rejects extracts nothing (TRY-wrapped, as validate does).
    let sql = format!(
        "SELECT TRY({}) IS NULL",
        transform.replace("{col}", "'abc 12'")
    );
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn file_size_transform_gives_bytes_for_every_unit_family() {
    // Runs the published transform through the external `duckdb` CLI.
    use std::process::Command;
    let tax = test_taxonomy();
    let transform = tax
        .ddl_info("representation.file.file_size")
        .expect("file_size is a known label")
        .transform
        .clone()
        .expect("file_size has a transform");
    let cases: &[(&str, i64)] = &[
        ("512", 512),
        ("100 B", 100),
        ("2 TB", 2_000_000_000_000),
        ("1.5 kB", 1_500),
        ("1 MB", 1_000_000),
        ("3 GB", 3_000_000_000),
        ("1 PB", 1_000_000_000_000_000),
        ("4KiB", 4_096),
        ("1.3 KiB", 1_331),
        ("3 GiB", 3 * 1_073_741_824),
        ("2 TiB", 2 * 1_099_511_627_776),
        ("10M", 10 * 1_048_576),
        ("2T", 2 * 1_099_511_627_776),
        ("1P", 1_125_899_906_842_624),
    ];
    for (value, expected) in cases {
        let sql = format!(
            "SELECT {}",
            transform.replace("{col}", &format!("'{}'", value))
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let got: i64 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("non-integer result for {value:?}"));
        assert_eq!(got, *expected, "{value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn locale_code_decompose_extracts_language_and_region() {
    // Runs the published decompose expressions through the external `duckdb` CLI.
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("technology.code.locale_code")
        .expect("locale_code is a known label")
        .decompose
        .clone()
        .expect("locale_code has decompose");
    let expr = |part: &str| -> String {
        decompose[part]
            .as_str()
            .unwrap_or_else(|| panic!("decompose part {part}"))
            .to_string()
    };
    let run = |part: &str, value: &str| -> String {
        let sql = format!(
            "SELECT {}",
            expr(part).replace("{col}", &format!("'{}'", value))
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let cases: &[(&str, &str, &str)] = &[
        ("en-US", "en", "us"),
        ("pt_BR", "pt", "br"),
        ("es-419", "es", "419"),
        ("zh-Hant-TW", "zh", "tw"),
        ("zh-cmn-Hans-CN", "zh", "cn"),
        ("zh-Hant", "zh", ""),
        ("en", "en", ""),
    ];
    for (value, language, country) in cases {
        assert_eq!(run("language", value), *language, "language of {value:?}");
        assert_eq!(run("country", value), *country, "country of {value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn abbreviated_month_transform_casts_every_accepted_form() {
    // Runs the published transform through the external `duckdb` CLI.
    use std::process::Command;
    let tax = test_taxonomy();
    let label = "datetime.date.abbreviated_month";
    let transform = tax
        .ddl_info(label)
        .expect("abbreviated_month is a known label")
        .transform
        .clone()
        .expect("abbreviated_month has a transform");
    let cases: &[(&str, &str)] = &[
        ("Feb 4, 2023", "2023-02-04"),
        ("Feb. 4, 2023", "2023-02-04"),
        ("4 Feb 2023", "2023-02-04"),
        ("4 Feb. 2023", "2023-02-04"),
        ("4 Feb 23", "2023-02-04"),
        ("4 Feb. 23", "2023-02-04"),
        ("Sept 4, 2023", "2023-09-04"),
        ("Sept. 4, 2023", "2023-09-04"),
        ("4 Sept 2023", "2023-09-04"),
        ("4 Sept 23", "2023-09-04"),
        ("Sep 4, 2023", "2023-09-04"),
    ];
    for (value, expected) in cases {
        let sql = format!(
            "SELECT {}",
            transform.replace("{col}", &format!("'{}'", value))
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            *expected,
            "{value:?}"
        );
    }

    // A French value stays un-castable by the English-only strptime.
    let sql = format!(
        "SELECT TRY({}) IS NULL",
        transform.replace("{col}", "'4 janv. 2023'")
    );
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn offset_timestamp_transforms_parse_every_accepted_form() {
    // Runs the published transforms through the external `duckdb` CLI, in UTC.
    use std::process::Command;
    let tax = test_taxonomy();
    let rfc_3339: &[(&str, &str)] = &[
        ("2024-01-01 10:00:00Z", "2024-01-01 10:00:00+00"),
        ("2024-01-01 10:00:00z", "2024-01-01 10:00:00+00"),
        (
            "2024-01-01 10:00:00.123+05:30",
            "2024-01-01 04:30:00.123+00",
        ),
        ("2024-01-01 10:00:00+05:30", "2024-01-01 04:30:00+00"),
        ("2024-01-01 10:00:00+0530", "2024-01-01 04:30:00+00"),
        ("2024-01-01 10:00:00 +0000", "2024-01-01 10:00:00+00"),
        ("2024-01-01 10:00:00 -05:00", "2024-01-01 15:00:00+00"),
        ("2024-01-01 10:00:00 Z", "2024-01-01 10:00:00+00"),
        ("2024-01-01 10:00:00 z", "2024-01-01 10:00:00+00"),
    ];
    let iso_8601_offset: &[(&str, &str)] = &[
        ("2024-01-01T10:00:00+05:30", "2024-01-01 04:30:00+00"),
        ("2024-01-01T10:00:00+0530", "2024-01-01 04:30:00+00"),
        ("2024-01-01T10:00:00+05", "2024-01-01 05:00:00+00"),
        ("2024-01-01t10:00:00+05:30", "2024-01-01 04:30:00+00"),
        ("2024-01-01T10:00:00+5:30", "2024-01-01 04:30:00+00"),
        ("2024-01-01T10:00:00+0:53", "2024-01-01 09:07:00+00"),
        ("2024-01-01T10:00:00-08:00", "2024-01-01 18:00:00+00"),
    ];
    for (label, cases) in [
        ("datetime.timestamp.rfc_3339", rfc_3339),
        ("datetime.timestamp.iso_8601_offset", iso_8601_offset),
    ] {
        let transform = tax
            .ddl_info(label)
            .unwrap_or_else(|| panic!("{label} is a known label"))
            .transform
            .clone()
            .unwrap_or_else(|| panic!("{label} has a transform"));
        for (value, expected) in cases {
            let sql = format!(
                "SET TimeZone='UTC'; SELECT {}",
                transform.replace("{col}", &format!("'{}'", value))
            );
            let out = Command::new("duckdb")
                .args(["-no-init", "-noheader", "-list", "-c", &sql])
                .output()
                .expect("run the duckdb CLI");
            assert!(
                out.status.success(),
                "duckdb failed on {label} {value:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                *expected,
                "{label} {value:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn blood_type_decompose_normalises_the_minus_sign() {
    // Runs the published decompose expressions through the external `duckdb` CLI.
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("identity.person.blood_type")
        .expect("blood_type is a known label")
        .decompose
        .clone()
        .expect("blood_type has decompose");
    let run = |part: &str, value: &str| -> String {
        let expr = decompose[part].as_str().expect("decompose part");
        let sql = format!("SELECT {}", expr.replace("{col}", &format!("'{}'", value)));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    for (value, group, rh) in [
        ("AB\u{2212}", "AB", "-"),
        ("O-", "O", "-"),
        ("a+", "A", "+"),
        ("AB", "AB", ""),
    ] {
        assert_eq!(run("blood_group", value), group, "group of {value:?}");
        assert_eq!(run("rh_factor", value), rh, "rh of {value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn protein_sequence_decompose_on_ambiguity_and_gap_forms() {
    // Runs the published decompose expressions through the external `duckdb` CLI.
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("representation.scientific.protein_sequence")
        .expect("protein_sequence is a known label")
        .decompose
        .clone()
        .expect("protein_sequence has decompose");
    let run = |part: &str, value: &str| -> String {
        let expr = decompose[part].as_str().expect("decompose part");
        let sql = format!("SELECT {}", expr.replace("{col}", &format!("'{}'", value)));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // Gaps and ambiguity codes count as characters (the notes say so).
    for (value, length, weight) in [("MKVBZULLIO", "10", "1100"), ("MKV-LLIVGS", "10", "1100")] {
        assert_eq!(run("length", value), length, "length of {value:?}");
        assert_eq!(
            run("molecular_weight_estimate", value),
            weight,
            "weight of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn coordinates_transform_and_parts_read_every_accepted_form() {
    // Runs the published transform and decompose parts through the external `duckdb` CLI.
    use std::process::Command;
    let tax = test_taxonomy();
    let label = "geography.coordinate.coordinates";
    let info = tax.ddl_info(label).expect("coordinates is a known label");
    let transform = info.transform.clone().expect("coordinates has a transform");
    let decompose = info
        .decompose
        .clone()
        .expect("coordinates has decompose parts");
    let cases: &[(&str, f64, f64)] = &[
        ("48.8761, 2.3681", 48.8761, 2.3681),
        (
            "48.8761373390584, 2.3680844979417",
            48.8761373390584,
            2.3680844979417,
        ),
        ("40.7128,-74.0060", 40.7128, -74.006),
        ("35.6762 139.6917", 35.6762, 139.6917),
        ("35.6762  139.6917", 35.6762, 139.6917),
        ("35.6762\t139.6917", 35.6762, 139.6917),
        ("-33.8688 , 151.2093", -33.8688, 151.2093),
        ("5,10", 5.0, 10.0),
    ];
    let run = |sql: &str, what: &str| -> String {
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {what}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    for (value, lat, lon) in cases {
        let quoted = format!("'{}'", value);
        // The transform returns a struct; read each field as a number.
        for (field, expected) in [("lat", lat), ("lon", lon)] {
            let sql = format!("SELECT ({}).{field}", transform.replace("{col}", &quoted));
            let got: f64 = run(&sql, &format!("transform {value:?}"))
                .parse()
                .unwrap_or_else(|_| panic!("non-numeric {field} for {value:?}"));
            assert_eq!(got, *expected, "transform {field} of {value:?}");
        }
        for (part, expected) in [("latitude", lat), ("longitude", lon)] {
            let expr = decompose[part].as_str().expect("decompose part");
            let sql = format!("SELECT {}", expr.replace("{col}", &quoted));
            let got: f64 = run(&sql, &format!("{part} of {value:?}"))
                .parse()
                .unwrap_or_else(|_| panic!("non-numeric {part} for {value:?}"));
            assert_eq!(got, *expected, "{part} of {value:?}");
        }
    }
}

#[test]
#[ignore = "needs the duckdb CLI and the spatial extension; CI runs it with --include-ignored"]
fn coordinates_transform_ext_puts_longitude_first() {
    // ST_Point takes x (longitude) first: "48.8761, 2.3681" is x = 2.3681, y = 48.8761.
    use std::process::Command;
    let tax = test_taxonomy();
    let ext = tax
        .get("geography.coordinate.coordinates")
        .expect("coordinates is a known label")
        .transform_ext
        .clone()
        .expect("coordinates has a transform_ext");
    let point = ext.replace("{col}", "'48.8761, 2.3681'");
    let sql = format!("INSTALL spatial; LOAD spatial; SELECT ST_X({point}), ST_Y({point})");
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-csv", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.trim().lines().last(), Some("2.3681,48.8761"));
}

/// Runs a published decompose part through the external `duckdb` CLI.
fn run_color_part(tax: &Taxonomy, label: &str, part: &str, value: &str) -> String {
    use std::process::Command;
    let decompose = tax
        .ddl_info(label)
        .expect("known label")
        .decompose
        .clone()
        .expect("label has decompose");
    let expr = decompose[part].as_str().expect("decompose part");
    let sql = format!("SELECT {}", expr.replace("{col}", &format!("'{}'", value)));
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed on {value:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn full_name_parts_skip_trailing_groups() {
    let tax = test_taxonomy();
    let label = "identity.person.full_name";
    // A trailing maiden name in parentheses or nickname in quotes is not the
    // last name, and a comma inside one does not make the value comma-form.
    for (value, first, last) in [
        ("Mary Smith (Hannah Jones)", "Mary", "Smith"),
        ("Anna McGowan \"Annie\"", "Anna", "McGowan"),
        ("Mary Smith (Hannah \"Nan\" Jones)", "Mary", "Smith"),
        ("Anna McGowan \"Annie\" (Mary Jones)", "Anna", "McGowan"),
        ("Mary Smith (Jones, Hannah)", "Mary", "Smith"),
        ("Anna \"Annie\" McGowan", "Anna", "McGowan"),
        ("John Smith", "John", "Smith"),
        ("Dr. Jane Wilson", "Jane", "Wilson"),
        ("BROWN, ALICE", "ALICE", "BROWN"),
        ("Abelson, Mrs. Samuel (Hannah Wizosky)", "Samuel", "Abelson"),
    ] {
        assert_eq!(
            run_color_part(&tax, label, "first_name", value),
            first,
            "first_name of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "last_name", value),
            last,
            "last_name of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn color_rgb_parts_read_the_modern_forms() {
    let tax = test_taxonomy();
    let rgb = "representation.format.color_rgb";
    // Space-separated, slash alpha, percentages (scaled to 0-255), bare triples.
    for (value, expect) in [
        ("rgb(255 0 0)", ["255", "0", "0"]),
        ("rgb(255 128 0 / 0.5)", ["255", "128", "0"]),
        ("rgb(100% 0% 0% / 50%)", ["255", "0", "0"]),
        ("rgb(50% 25.5% 0%)", ["128", "65", "0"]),
        ("rgba(0,0,255,.5)", ["0", "0", "255"]),
        ("rgb(100% 0 0)", ["255", "0", "0"]),
        ("rgb(127.5 0 0)", ["128", "0", "0"]),
        ("rgb(none 0 0)", ["NULL", "0", "0"]),
        ("rgb(0 none 128 / none)", ["0", "NULL", "128"]),
        ("rgb(1 2 none)", ["1", "2", "NULL"]),
        ("rgb(255 , 0 , 0)", ["255", "0", "0"]),
        ("rgb(1.5, 0, 0)", ["2", "0", "0"]),
        ("255,0,0", ["255", "0", "0"]),
        ("(128, 128, 128)", ["128", "128", "128"]),
    ] {
        for (part, want) in ["red", "green", "blue"].iter().zip(expect) {
            assert_eq!(
                run_color_part(&tax, rgb, part, value),
                want,
                "{part} of {value:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn color_hsl_parts_read_the_modern_forms() {
    let tax = test_taxonomy();
    let hsl = "representation.format.color_hsl";
    // A `none` component, which has no number, reads as NULL (the CLI prints it
    // as the text NULL with -noheader -list).
    for (value, expect) in [
        ("hsl(120deg 75% 25% / 60%)", ["120", "75", "25"]),
        ("hsl(540 0 0)", ["540", "0", "0"]),
        ("hsl(120.5, 100%, 50%)", ["121", "100", "50"]),
        ("hsl(none 100% 50%)", ["NULL", "100", "50"]),
        ("hsl(120 none none / none)", ["120", "NULL", "NULL"]),
        ("hsla(240, 100%, 50%, 0.5)", ["240", "100", "50"]),
        ("hsl(.5 .5% .5%)", ["1", "1", "1"]),
    ] {
        for (part, want) in ["hue", "saturation", "lightness"].iter().zip(expect) {
            assert_eq!(
                run_color_part(&tax, hsl, part, value),
                want,
                "{part} of {value:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn data_uri_parts_read_empty_data_and_any_case_base64() {
    let tax = test_taxonomy();
    let label = "technology.internet.data_uri";
    // `data:,` has no media type: the string part is '' (not NULL), and it is
    // not base64. `base64` is read in any case, and only before the first comma.
    for (value, media_type, is_base64) in [
        ("data:,", "", "false"),
        ("data:text/plain;BASE64,SGk=", "text/plain", "true"),
        ("data:;base64,SGk=", "", "true"),
        ("data:text/plain,hello base64,x", "text/plain", "false"),
        ("data:text/plain;base64,", "text/plain", "true"),
    ] {
        assert_eq!(
            run_color_part(&tax, label, "media_type", value),
            media_type,
            "media_type of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "is_base64", value),
            is_base64,
            "is_base64 of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn s3_uri_parts_read_bucket_names_and_access_point_arns() {
    let tax = test_taxonomy();
    let label = "technology.cloud.s3_uri";
    // An access-point ARN stands in for the bucket: `bucket` is the ARN up to
    // and including the access-point name, `key` what follows ('' when nothing).
    let ap = "arn:aws:s3:us-west-2:123456789012:accesspoint/myaccesspoint";
    for (value, bucket, key) in [
        ("s3://my-bucket/data/file.csv", "my-bucket", "data/file.csv"),
        ("s3://my-bucket", "my-bucket", ""),
        (&format!("s3://{ap}/mykey") as &str, ap, "mykey"),
        (&format!("s3://{ap}/a/b.csv") as &str, ap, "a/b.csv"),
        (&format!("s3://{ap}") as &str, ap, ""),
        (&format!("s3://{ap}/") as &str, ap, ""),
    ] {
        assert_eq!(
            run_color_part(&tax, label, "bucket", value),
            bucket,
            "bucket of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "key", value),
            key,
            "key of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn data_uri_is_base64_is_false_on_null_input() {
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("technology.internet.data_uri")
        .expect("known label")
        .decompose
        .clone()
        .expect("data_uri has decompose");
    let expr = decompose["is_base64"].as_str().expect("is_base64");
    let sql = format!("SELECT {}", expr.replace("{col}", "CAST(NULL AS VARCHAR)"));
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "false");
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn version_parts_keep_hyphens_in_prerelease_and_build() {
    let tax = test_taxonomy();
    let label = "technology.development.version";
    for (value, prerelease, metadata) in [
        ("1.2.3", "", ""),
        ("1.2.3-alpha", "alpha", ""),
        ("1.2.3-alpha-1", "alpha-1", ""),
        ("1.0.0+build-7", "", "build-7"),
        ("1.2.3-beta.1+exp-5", "beta.1", "exp-5"),
        ("v1.2.3-rc-2", "rc-2", ""),
    ] {
        assert_eq!(
            run_color_part(&tax, label, "prerelease", value),
            prerelease,
            "prerelease of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "metadata", value),
            metadata,
            "metadata of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn calver_decompose_day_is_null_without_a_day() {
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("technology.development.calver")
        .expect("calver is a known label")
        .decompose
        .clone()
        .expect("calver has decompose");
    // The part's value, or "NULL" for a SQL NULL, so a NULL is not read as ''.
    let run = |part: &str, value: &str| -> String {
        let expr = decompose[part].as_str().expect("decompose part");
        let sql = format!(
            "SELECT COALESCE(CAST(({}) AS VARCHAR), 'NULL')",
            expr.replace("{col}", &format!("'{}'", value))
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let cases: &[(&str, &str, &str, &str)] = &[
        ("2024.1", "2024", "1", "NULL"),
        ("2024.12", "2024", "12", "NULL"),
        ("2024.2.9", "2024", "2", "9"),
        ("2024.12.31", "2024", "12", "31"),
        ("2024.02.09", "2024", "2", "9"),
        ("2024.01.15.1", "2024", "1", "15"),
        ("2024.3.2024", "2024", "3", "NULL"),
    ];
    for (value, year, month, day) in cases {
        assert_eq!(run("year", value), *year, "year of {value:?}");
        assert_eq!(run("month", value), *month, "month of {value:?}");
        assert_eq!(run("day", value), *day, "day of {value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn docker_ref_parts_read_every_digest_algorithm() {
    let tax = test_taxonomy();
    let label = "technology.development.docker_ref";
    let sha256 = format!("sha256:{}", "a".repeat(64));
    let sha512 = format!("sha512:{}", "b".repeat(128));
    let blake3 = format!("blake3:{}", "c".repeat(64));
    for (value, tag, digest) in [
        ("app:_dev".to_string(), "_dev".to_string(), String::new()),
        (format!("app@{sha256}"), String::new(), sha256.clone()),
        (format!("app@{sha512}"), String::new(), sha512.clone()),
        (format!("app:v1@{blake3}"), "v1".to_string(), blake3.clone()),
        (
            format!("ghcr.io/org/app:1.2@{sha512}"),
            "1.2".to_string(),
            sha512.clone(),
        ),
    ] {
        assert_eq!(
            run_color_part(&tax, label, "tag", &value),
            tag,
            "tag of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "digest", &value),
            digest,
            "digest of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn jwt_parts_keep_three_jws_parts_and_leave_a_jwe_unsplit() {
    let tax = test_taxonomy();
    let label = "technology.cryptographic.jwt";
    let header = "eyJhbGciOiJub25lIn0";
    let payload = "eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ";
    // RFC 7519 section 6.1: the unsecured JWT has an empty signature.
    let unsecured = format!("{header}.{payload}.");
    let signed = format!("{header}.{payload}.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c");
    let jwe = "eyJhbGciOiJSU0EtT0FFUCIsImVuYyI6IkEyNTZHQ00ifQ.OKOawDo13gRp2ojaHV7LFpZcgV7T6DV.48V1_ALb6US04U3b.5eym8TW_c8SuK0ltJ3rpYIzOeDQz7TALvtu6UG9oMo4.XFBoMYUZodetZdvTiFvSkQ";
    for (value, h, p, s) in [
        (unsecured.as_str(), header, payload, ""),
        (
            signed.as_str(),
            header,
            payload,
            "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
        ),
        (
            jwe,
            "eyJhbGciOiJSU0EtT0FFUCIsImVuYyI6IkEyNTZHQ00ifQ",
            "",
            "",
        ),
    ] {
        assert_eq!(
            run_color_part(&tax, label, "header", value),
            h,
            "header of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "payload", value),
            p,
            "payload of {value:?}"
        );
        assert_eq!(
            run_color_part(&tax, label, "signature", value),
            s,
            "signature of {value:?}"
        );
    }
}

/// Runs the published transform of `label` on `value` through the duckdb CLI,
/// after `setup`, wrapped in `TRY` as `validate` does, and returns the result as text.
fn run_transform(tax: &Taxonomy, label: &str, value: &str, setup: &str) -> String {
    use std::process::Command;
    let transform = tax
        .ddl_info(label)
        .expect("known label")
        .transform
        .clone()
        .expect("label has a transform");
    let sql = format!(
        "{setup}SELECT TRY({})",
        transform.replace("{col}", &format!("'{}'", value))
    );
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed on {value:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn pg_short_offset_transform_parses_with_and_without_a_fraction() {
    let tax = test_taxonomy();
    let label = "datetime.timestamp.pg_short_offset";
    // Rendered in UTC so the check does not depend on the session time zone.
    for (value, expect) in [
        ("2022-01-06 18:00:00+03", "2022-01-06 15:00:00+00"),
        ("1997-12-17 07:37:16-08", "1997-12-17 15:37:16+00"),
        ("2022-01-06 18:00:00.5+03", "2022-01-06 15:00:00.5+00"),
        (
            "2024-01-15 14:30:00.123456-05",
            "2024-01-15 19:30:00.123456+00",
        ),
    ] {
        let got = run_transform(&tax, label, value, "SET TimeZone='UTC'; ");
        assert_eq!(got, expect, "{value:?}");
    }
    // A value the rule rejects casts to NULL.
    assert_eq!(
        run_transform(&tax, label, "2022-01-06 18:00:00+3", ""),
        "NULL"
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn iso_duration_transform_casts_fractions_and_the_alternative_format() {
    let tax = test_taxonomy();
    let label = "datetime.duration.iso_8601";
    for (value, expect) in [
        ("PT30M", "00:30:00"),
        ("P2W", "14 days"),
        ("P0,5Y", "6 months"),
        ("P0.5Y", "6 months"),
        ("PT0.5S", "00:00:00.5"),
        ("PT1H30,5M", "01:30:30"),
        ("P1DT1.5H", "1 day 01:30:00"),
        ("P1Y2,5M", "1 year 2 months 15 days"),
        ("P0003-06-04T12:30:05", "3 years 6 months 4 days 12:30:05"),
    ] {
        assert_eq!(run_transform(&tax, label, value, ""), expect, "{value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn month_year_abbrev_transform_reads_case_and_long_forms() {
    let tax = test_taxonomy();
    let label = "datetime.date.month_year_abbrev";
    for (value, expect) in [
        ("Jan 2024", "2024-01-01"),
        ("JAN 2024", "2024-01-01"),
        ("Sept 2026", "2026-09-01"),
        ("SEPT 2026", "2026-09-01"),
        ("June 2026", "2026-06-01"),
        ("JULY 2025", "2025-07-01"),
        ("MAY 1999", "1999-05-01"),
    ] {
        assert_eq!(run_transform(&tax, label, value, ""), expect, "{value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn iso_week_transform_casts_padded_and_unpadded_weeks() {
    let tax = test_taxonomy();
    for (value, expect) in [
        ("2024-W03", "2024-01-15"),
        ("2024-W3", "2024-01-15"),
        ("2020-W53", "2020-12-28"),
    ] {
        assert_eq!(
            run_transform(&tax, "datetime.date.iso_week", value, ""),
            expect,
            "{value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn chinese_ymd_transform_casts_padded_and_unpadded_values() {
    let tax = test_taxonomy();
    for (value, expect) in [
        ("2024\u{5E74}01\u{6708}11\u{65E5}", "2024-01-11"),
        ("2024\u{5E74}1\u{6708}15\u{65E5}", "2024-01-15"),
        ("2024\u{5E74}09\u{6708}05\u{65E5}", "2024-09-05"),
    ] {
        assert_eq!(
            run_transform(&tax, "datetime.date.chinese_ymd", value, ""),
            expect,
            "{value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn julian_transform_reads_a_two_digit_year_in_both_centuries() {
    let tax = test_taxonomy();
    let label = "datetime.date.julian";
    // The ordinal-date source writes 11 December 1999 as 99345, so a 99 year
    // is 1999, not 2099. DuckDB's %y reads 00 to 68 as 20xx, 69 to 99 as 19xx.
    for (value, expected) in [
        ("99-345", "1999-12-11"),
        ("69-001", "1969-01-01"),
        ("68-001", "2068-01-01"),
        ("24-015", "2024-01-15"),
    ] {
        assert_eq!(run_transform(&tax, label, value, ""), expected, "{value:?}");
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_space_transform_strips_every_grouping_space() {
    let tax = test_taxonomy();
    let label = "finance.currency.amount_space";
    // French has grouped with the narrow no-break space (U+202F) since CLDR 34;
    // older data uses the no-break space (U+00A0) or a plain space.
    for value in [
        "1 234,56 \u{20ac}",
        "1\u{a0}234,56\u{a0}\u{20ac}",
        "1\u{202f}234,56\u{a0}\u{20ac}",
        "1\u{202f}234,56\u{202f}\u{20ac}",
    ] {
        assert_eq!(
            run_transform(&tax, label, value, ""),
            "1234.56",
            "{value:?}"
        );
    }
    assert_eq!(
        run_transform(&tax, label, "-1\u{202f}234,56 \u{20ac}", ""),
        "-1234.56"
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_multisym_transform_strips_a_trailing_symbol() {
    let tax = test_taxonomy();
    let label = "finance.currency.amount_multisym";
    // Every ACCEPT value, with plain, no-break (U+00A0) and narrow no-break
    // (U+202F) spaces, casts to 1234.56.
    for value in [
        "1 234,56 K\u{10d}",
        "1 234,56 z\u{142}",
        "kr. 1.234,56",
        "K\u{10d} 1 234,56",
        "1\u{a0}234,56\u{a0}K\u{10d}",
        "1\u{202f}234,56\u{202f}z\u{142}",
        "1.234,56\u{a0}kr.",
        "1 234,56 kr",
        "R$ 1.234,56",
        "HK$ 1,234.56",
    ] {
        assert_eq!(
            run_transform(&tax, label, value, ""),
            "1234.56",
            "{value:?}"
        );
    }
    assert_eq!(
        run_transform(&tax, label, "-1 234,56 K\u{10d}", ""),
        "-1234.56"
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_multisym_symbol_part_reads_a_leading_or_trailing_symbol() {
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("finance.currency.amount_multisym")
        .expect("known label")
        .decompose
        .clone()
        .expect("amount_multisym has decompose");
    let expr = decompose["symbol"].as_str().expect("symbol part");
    for (value, symbol) in [
        ("R$ 1.234,56", "R$"),
        ("kr. 1.234,56", "kr."),
        ("1 234,56 K\u{10d}", "K\u{10d}"),
        ("1 234,56 z\u{142}", "z\u{142}"),
        ("1\u{a0}234,56\u{a0}K\u{10d}", "K\u{10d}"),
        ("1.234,56\u{202f}kr.", "kr."),
        ("-1 234,56 K\u{10d}", "K\u{10d}"),
    ] {
        let sql = format!("SELECT {}", expr.replace("{col}", &format!("'{}'", value)));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(out.status.success(), "{value:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            symbol,
            "{value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_lakh_transform_and_parts_read_a_space_after_the_sign() {
    use std::process::Command;
    let tax = test_taxonomy();
    let label = "finance.currency.amount_lakh";
    assert_eq!(
        run_transform(&tax, label, "\u{20b9} 5,00,000", ""),
        "500000.00"
    );
    assert_eq!(
        run_transform(&tax, label, "\u{20b9}4,99,000", ""),
        "499000.00"
    );
    let decompose = tax
        .ddl_info(label)
        .expect("known label")
        .decompose
        .clone()
        .expect("amount_lakh has decompose");
    let run = |part: &str, value: &str| -> String {
        let expr = decompose[part].as_str().expect("decompose part");
        let sql = format!("SELECT {}", expr.replace("{col}", &format!("'{}'", value)));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(out.status.success(), "{value:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    assert_eq!(run("symbol", "\u{20b9} 5,00,000"), "\u{20b9}");
    assert_eq!(run("numeric_value", "\u{20b9} 5,00,000"), "500000.00");
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn every_transform_matches_its_declared_type() {
    // Runs each label's published transform on its first sample through the
    // external `duckdb` CLI and checks that the returned DuckDB base type
    // matches `ddl_info.duckdb_type` (the mapped `broad_type`). A mismatch
    // means either `broad_type` misstates what the cast produces or a VARCHAR
    // declaration hides a typed cast from `validate`'s projection.
    use std::process::Command;
    let tax = test_taxonomy();
    let mut selects = Vec::new();
    for label in tax.labels() {
        let def = tax.get(label).expect("listed label has a definition");
        let (Some(transform), Some(sample)) = (def.transform.as_ref(), def.samples.first()) else {
            continue;
        };
        let Some(sample) = sample
            .as_str()
            .map(str::to_string)
            .or_else(|| sample.as_i64().map(|n| n.to_string()))
            .or_else(|| sample.as_f64().map(|n| n.to_string()))
        else {
            continue;
        };
        let expr = transform.replace("{col}", &format!("'{}'", sample.replace('\'', "''")));
        selects.push(format!("SELECT '{label}', typeof({expr})"));
    }
    assert_eq!(
        selects.len(),
        tax.len(),
        "every taxonomy label should have a transform and a scalar first sample"
    );
    let sql = selects.join(" UNION ALL ");
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Deliberate exceptions: (label, declared duckdb_type, actual base typeof).
    // `syslog_bsd` omits the year in its source values and guesses CURRENT_DATE's
    // year in its transform, so its broad_type stays VARCHAR on purpose.
    // The six DuckDB-native leaves (`container.array.list`, `container.key_value.map`,
    // `container.object.{struct,union,variant}`, `geography.format.geometry`) are
    // recognised from DuckDB's logical type rather than parsed from text, so their
    // transform is `{col}` (pass-through); feeding a quoted VARCHAR sample into
    // `typeof({col})` therefore evaluates to `VARCHAR`.
    const EXCEPTIONS: &[(&str, &str, &str)] = &[
        ("datetime.timestamp.syslog_bsd", "VARCHAR", "TIMESTAMP"),
        ("container.array.list", "LIST", "VARCHAR"),
        ("container.key_value.map", "MAP", "VARCHAR"),
        ("container.object.struct", "STRUCT", "VARCHAR"),
        ("container.object.union", "UNION", "VARCHAR"),
        ("container.object.variant", "VARIANT", "VARCHAR"),
        ("geography.format.geometry", "GEOMETRY", "VARCHAR"),
    ];

    fn base_type(t: &str) -> &str {
        t.split('(').next().unwrap_or(t).trim()
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut checked = 0usize;
    let mut seen_exceptions = Vec::new();
    let mut wrong = Vec::new();
    for line in stdout.lines() {
        let Some((label, result_type)) = line.split_once('|') else {
            continue;
        };
        checked += 1;
        let actual = base_type(result_type);
        let declared = tax
            .ddl_info(label)
            .map(|i| i.duckdb_type)
            .unwrap_or_default();
        if let Some(&(_, ex_declared, ex_actual)) = EXCEPTIONS.iter().find(|(l, ..)| *l == label) {
            if declared == ex_declared && actual == ex_actual {
                seen_exceptions.push(label.to_string());
                continue;
            }
            wrong.push(format!(
                "{label}: documented exception ({ex_declared} vs {ex_actual}) no longer matches ({declared} vs {result_type})"
            ));
            continue;
        }
        if declared != actual {
            wrong.push(format!(
                "{label}: transform gives {result_type}, declares {declared}"
            ));
        }
    }
    assert_eq!(checked, tax.len(), "every label returned a row");
    assert_eq!(
        seen_exceptions.len(),
        EXCEPTIONS.len(),
        "every documented exception was exercised"
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // Typed transforms guarded here must not pass through uncast.
    for label in [
        "finance.currency.amount_accounting",
        "finance.currency.amount_nodecimal",
        "finance.rate.basis_points",
        "finance.rate.yield",
        "representation.file.file_size",
        "technology.identifier.snowflake_id",
        "datetime.epoch.unix_seconds",
        "datetime.epoch.unix_milliseconds",
        "datetime.epoch.unix_microseconds",
        "datetime.timestamp.epoch_nanoseconds",
        "geography.coordinate.coordinates",
    ] {
        let ext = ext_with_label("v", Some(label));
        let proj = build_transform_projection(&["v".to_string()], &ext, &tax, true);
        assert_ne!(proj, "\"v\"", "{label} passes through uncast");
    }
}

/// Runs `label`'s transform on each value through the external `duckdb` CLI and
/// checks the printed result.
fn assert_transform_gives(label: &str, cases: &[(&str, &str)]) {
    use std::process::Command;
    let tax = test_taxonomy();
    let transform = tax
        .ddl_info(label)
        .unwrap_or_else(|| panic!("{label} is a known label"))
        .transform
        .clone()
        .unwrap_or_else(|| panic!("{label} has a transform"));
    for (value, expected) in cases {
        let sql = format!(
            "SELECT TRY({})",
            transform.replace("{col}", &format!("'{}'", value))
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            *expected,
            "{label} {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_nodecimal_holds_amounts_past_two_billion() {
    // Yen and won amounts pass 2^31 routinely; the cast must not overflow.
    assert_transform_gives(
        "finance.currency.amount_nodecimal",
        &[("¥1,234", "1234"), ("₩12,500,000,000", "12500000000")],
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_code_prefix_reads_either_separator_as_the_decimal_point() {
    // With both a comma and a period, the last is the decimal point. With one
    // kind, a separator before one or two trailing digits is the decimal
    // point and every other groups thousands. A three-decimal currency also
    // takes a lone period before one to three digits as the decimal point.
    assert_transform_gives(
        "finance.currency.amount_code_prefix",
        &[
            ("USD 1,234.56", "1234.560"),
            ("EUR 1.234,56", "1234.560"),
            ("EUR 12.500", "12500.000"),
            ("EUR 1.234.567", "1234567.000"),
            ("JPY 10,000", "10000.000"),
            ("GBP -999.9", "-999.900"),
            ("KWD 1,234.567", "1234.567"),
            ("BHD 12.500,250", "12500.250"),
            ("KWD 125.750", "125.750"),
            ("KWD 0.500", "0.500"),
            ("OMR 1234.567", "1234.567"),
            ("KWD 1,234", "1234.000"),
            ("KWD 1,234,567.890", "1234567.890"),
            ("KWD 1.234.567", "1234567.000"),
            ("IQD 1.500.000", "1500000.000"),
        ],
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn amount_crypto_holds_large_token_counts_and_eighteen_places() {
    assert_transform_gives(
        "finance.currency.amount_crypto",
        &[
            ("50000000000 SHIB", "50000000000.000000000000000000"),
            ("0.000000000000000001 ETH", "0.000000000000000001"),
            ("0.00123456 BTC", "0.001234560000000000"),
        ],
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn ip_v4_with_port_decompose_holds_every_16_bit_port() {
    use std::process::Command;
    let tax = test_taxonomy();
    let decompose = tax
        .ddl_info("technology.internet.ip_v4_with_port")
        .expect("known label")
        .decompose
        .clone()
        .expect("ip_v4_with_port has decompose");
    let ip_expr = decompose["ip"].as_str().expect("ip part");
    let port_expr = decompose["port"].as_str().expect("port part");

    // Ports are unsigned 16-bit integers (0 to 65535); signed SMALLINT overflows above 32767.
    for (value, expected_ip, expected_port) in [
        ("192.168.1.1:0", "192.168.1.1", "0"),
        ("192.168.1.1:8080", "192.168.1.1", "8080"),
        ("10.0.0.1:32767", "10.0.0.1", "32767"),
        ("10.0.0.1:32768", "10.0.0.1", "32768"),
        ("10.0.0.1:49152", "10.0.0.1", "49152"),
        ("127.0.0.1:65535", "127.0.0.1", "65535"),
    ] {
        let lit = format!("'{value}'");
        let sql = format!(
            "SELECT {}, {}, typeof({})",
            ip_expr.replace("{col}", &lit),
            port_expr.replace("{col}", &lit),
            port_expr.replace("{col}", &lit),
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("{expected_ip}|{expected_port}|USMALLINT"),
            "decompose of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn mime_type_transform_preserves_parameter_case_and_decompose_strips_ows() {
    use std::process::Command;
    let tax = test_taxonomy();
    let info = tax
        .ddl_info("representation.file.mime_type")
        .expect("known label");
    let transform = info.transform.as_deref().expect("mime_type has transform");
    let decompose = info.decompose.as_ref().expect("mime_type has decompose");
    let type_expr = decompose["type"].as_str().expect("type part");
    let subtype_expr = decompose["subtype"].as_str().expect("subtype part");
    let charset_expr = decompose["charset"].as_str().expect("charset part");

    // RFC 2045 §5.1: type and subtype are case-insensitive, while parameter
    // values (such as multipart boundaries) are normally case sensitive.
    // RFC 9110 §5.6.6 / §8.3.1: optional horizontal whitespace may precede ';'.
    for (value, expected_transform, expected_type, expected_subtype, expected_charset) in [
        ("TEXT/PLAIN", "text/plain", "TEXT", "PLAIN", ""),
        (
            "Application/Clue_Info+XML",
            "application/clue_info+xml",
            "Application",
            "Clue_Info+XML",
            "",
        ),
        (
            "Multipart/Form-Data; boundary=----WebKitFormBoundary7MA4YWxkTrZu0gW",
            "multipart/form-data; boundary=----WebKitFormBoundary7MA4YWxkTrZu0gW",
            "Multipart",
            "Form-Data",
            "",
        ),
        (
            "TEXT/HTML ; Charset=UTF-8",
            "text/html ; Charset=UTF-8",
            "TEXT",
            "HTML",
            "UTF-8",
        ),
        (
            "text/html; charset=\"utf-8\"",
            "text/html; charset=\"utf-8\"",
            "text",
            "html",
            "utf-8",
        ),
        (
            "text/html; charset=UTF-8 ; format=flowed",
            "text/html; charset=UTF-8 ; format=flowed",
            "text",
            "html",
            "UTF-8",
        ),
        (
            "Multipart/Mixed; Boundary=\"AbC;Def=GhI\"; CHARSET=iso-8859-1",
            "multipart/mixed; Boundary=\"AbC;Def=GhI\"; CHARSET=iso-8859-1",
            "Multipart",
            "Mixed",
            "iso-8859-1",
        ),
    ] {
        let lit = format!("'{}'", value.replace('\'', "''"));
        let sql = format!(
            "SELECT {}, typeof({}), {}, {}, {}",
            transform.replace("{col}", &lit),
            transform.replace("{col}", &lit),
            type_expr.replace("{col}", &lit),
            subtype_expr.replace("{col}", &lit),
            charset_expr.replace("{col}", &lit),
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!(
                "{expected_transform}|VARCHAR|{expected_type}|{expected_subtype}|{expected_charset}"
            ),
            "transform/decompose of {value:?}"
        );
    }

    // NULL input stays NULL under the CASE transform.
    let null_sql = format!("SELECT {} IS NULL", transform.replace("{col}", "NULL"));
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &null_sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn si_number_transform_preserves_sign_and_scales_every_suffix() {
    use std::process::Command;
    assert_transform_gives(
        "representation.numeric.si_number",
        &[
            ("12.2K", "12200.0"),
            ("1.5M", "1500000.0"),
            ("2.3B", "2300000000.0"),
            ("$500K", "500000.0"),
            ("-1.2M", "-1200000.0"),
            ("+1.2M", "1200000.0"),
            ("€500K", "500000.0"),
            ("£500K", "500000.0"),
            ("-$500K", "-500000.0"),
            ("$-500K", "-500000.0"),
            ("+$500K", "500000.0"),
            ("12.2k", "12200.0"),
            ("1.5m", "1500000.0"),
            ("2.3b", "2300000000.0"),
            ("1.5t", "1500000000000.0"),
            ("1.07T", "1070000000000.0"),
            ("-1.07T", "-1070000000000.0"),
            ("12.K", "12000.0"),
            ("0K", "0.0"),
            ("-0.5k", "-500.0"),
        ],
    );

    let tax = test_taxonomy();
    let info = tax
        .ddl_info("representation.numeric.si_number")
        .expect("known label");
    let transform = info.transform.as_deref().expect("si_number has transform");

    // NULL and malformed inputs produce NULL under TRY(...).
    let null_sql = format!("SELECT {} IS NULL", transform.replace("{col}", "NULL"));
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &null_sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");

    for bad in [
        "", "123", "1.2X", "K", "-K", "$K", "\\500K", "--1.2M", "$$500K", "infK", "NaNK", "1e2K",
    ] {
        let lit = format!("'{}'", bad.replace('\'', "''"));
        let sql = format!("SELECT TRY({}) IS NULL", transform.replace("{col}", &lit));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {bad:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "true",
            "expected NULL for malformed si_number {bad:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn full_address_decompose_extracts_city_past_leading_postcode() {
    use std::process::Command;
    let tax = test_taxonomy();
    let def = tax
        .get("geography.address.full_address")
        .expect("known label");
    let samples: Vec<&str> = def.samples.iter().filter_map(|v| v.as_str()).collect();
    assert!(
        samples.contains(&"789 Rue de Rivoli, 75004 Paris, France"),
        "French full_address sample should place the postcode before the city: {samples:?}"
    );

    let decompose = tax
        .ddl_info("geography.address.full_address")
        .expect("known label")
        .decompose
        .clone()
        .expect("full_address has decompose");
    let number_expr = decompose["street_number"]
        .as_str()
        .expect("street_number part");
    let street_expr = decompose["street_name"].as_str().expect("street_name part");
    let city_expr = decompose["city"].as_str().expect("city part");

    for (value, expected_number, expected_street, expected_city) in [
        (
            "123 Main Street, New York, NY 10001, USA",
            "123",
            "Main Street",
            "New York",
        ),
        (
            "456 Oxford Street, London, W1C 1AX, UK",
            "456",
            "Oxford Street",
            "London",
        ),
        (
            "789 Rue de Rivoli, 75004 Paris, France",
            "789",
            "Rue de Rivoli",
            "Paris",
        ),
        (
            "789 Rue de Rivoli, 75004 LE MANS, France",
            "789",
            "Rue de Rivoli",
            "LE MANS",
        ),
        (
            "42 Main Street, 29 Palms, CA 92277, USA",
            "42",
            "Main Street",
            "29 Palms",
        ),
    ] {
        let lit = format!("'{}'", value.replace('\'', "''"));
        let sql = format!(
            "SELECT {}, {}, {}",
            number_expr.replace("{col}", &lit),
            street_expr.replace("{col}", &lit),
            city_expr.replace("{col}", &lit),
        );
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("{expected_number}|{expected_street}|{expected_city}"),
            "decompose of {value:?}"
        );
    }

    // Street-name-first European addresses also put a 4- or 5-digit postcode before the city.
    for (value, expected_city) in [
        ("Kärntner Straße 1, 1010 Wien, Austria", "Wien"),
        ("Rue de la Loi 16, 1000 Bruxelles, Belgium", "Bruxelles"),
        ("Musterstraße 42, 10117 Berlin, Germany", "Berlin"),
    ] {
        let lit = format!("'{}'", value.replace('\'', "''"));
        let sql = format!("SELECT {}", city_expr.replace("{col}", &lit));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            expected_city,
            "decompose.city of {value:?}"
        );
    }
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn whitespace_separated_decompose_splits_on_whitespace_regex() {
    use std::process::Command;
    let tax = test_taxonomy();
    let def = tax
        .get("container.array.whitespace_separated")
        .expect("known label");
    let expr = tax
        .ddl_info("container.array.whitespace_separated")
        .expect("known label")
        .decompose
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("whitespace_separated has string decompose")
        .to_string();

    // Every published sample splits into its whitespace-delimited items.
    let samples: Vec<&str> = def.samples.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        samples,
        vec!["apple banana cherry", "1 2 3 4 5", "red\tgreen\tblue"],
    );

    for (value, expected_json) in [
        ("apple banana cherry", r#"["apple","banana","cherry"]"#),
        ("1 2 3 4 5", r#"["1","2","3","4","5"]"#),
        ("red\tgreen\tblue", r#"["red","green","blue"]"#),
        ("a  b c", r#"["a","b","c"]"#),
        ("  one   two\t\tthree  ", r#"["one","two","three"]"#),
        ("single", r#"["single"]"#),
    ] {
        let lit = format!("'{}'", value.replace('\'', "''"));
        let sql = format!("SELECT to_json({})", expr.replace("{col}", &lit));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            expected_json,
            "decompose of {value:?}"
        );
    }

    let null_sql = format!(
        "SELECT ({}) IS NULL",
        expr.replace("{col}", "CAST(NULL AS VARCHAR)")
    );
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &null_sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed on NULL: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "true",
        "decompose of NULL should be NULL"
    );
}

#[test]
#[ignore = "needs the duckdb CLI; CI runs it with --include-ignored"]
fn bitcoin_address_decompose_distinguishes_witness_types() {
    use std::process::Command;
    let tax = test_taxonomy();
    let def = tax
        .get("finance.crypto.bitcoin_address")
        .expect("known label");
    let decompose = tax
        .ddl_info("finance.crypto.bitcoin_address")
        .expect("known label")
        .decompose
        .clone()
        .expect("bitcoin_address has decompose");
    let expr = decompose["address_type"]
        .as_str()
        .expect("address_type part");

    // Verify all published samples are still covered by the cases below.
    let samples: Vec<&str> = def.samples.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        samples,
        vec![
            "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa",
            "3J98t1WpEZ73CNmYviecrnyiWrnqRhWNLy",
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
        ],
    );

    for (value, expected) in [
        // Legacy Base58Check
        ("1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa", "P2PKH"),
        ("3J98t1WpEZ73CNmYviecrnyiWrnqRhWNLy", "P2SH"),
        // BIP 173 v0 Bech32: 42-char P2WPKH and 62-char P2WSH
        ("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4", "P2WPKH"),
        (
            "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3",
            "P2WSH",
        ),
        // BIP 341 / BIP 350 v1 Bech32m: 62-char Taproot (P2TR)
        (
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0",
            "P2TR",
        ),
        // Invalid v0 length (neither 42 nor 62 per BIP 173)
        (
            "bc1q0000000000000000000000000000000000000000000000",
            "Unknown",
        ),
        // Non-Taproot v1 lengths (20-byte 42-char and BIP 350 40-byte 74-char)
        ("bc1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysntwgkaa", "Unknown"),
        (
            "bc1pw508d6qejxtdg4y5r3zarvary0c5xw7kw508d6qejxtdg4y5r3zarvary0c5xw7kt5nd6y",
            "Unknown",
        ),
        // Later witness version (v2 Bech32m, 62-char)
        (
            "bc1zqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0sqfj5af",
            "Unknown",
        ),
        // Uppercase bc1 (validation pattern accepts only lowercase)
        ("BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4", "Unknown"),
        // Unrecognised strings
        ("not-an-address", "Unknown"),
        ("", "Unknown"),
    ] {
        let lit = format!("'{}'", value.replace('\'', "''"));
        let sql = format!("SELECT {}", expr.replace("{col}", &lit));
        let out = Command::new("duckdb")
            .args(["-no-init", "-noheader", "-list", "-c", &sql])
            .output()
            .expect("run the duckdb CLI");
        assert!(
            out.status.success(),
            "duckdb failed on {value:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            expected,
            "decompose.address_type of {value:?}"
        );
    }

    let null_sql = format!(
        "SELECT ({}) IS NULL",
        expr.replace("{col}", "CAST(NULL AS VARCHAR)")
    );
    let out = Command::new("duckdb")
        .args(["-no-init", "-noheader", "-list", "-c", &null_sql])
        .output()
        .expect("run the duckdb CLI");
    assert!(
        out.status.success(),
        "duckdb failed on NULL: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "true",
        "decompose.address_type of NULL should be NULL"
    );
}
