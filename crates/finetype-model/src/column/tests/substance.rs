use super::super::*;
use super::{jwt_guard_taxonomy, shipped_taxonomy, vals};

#[test]
fn checksum_substance_guard_is_default_on() {
    assert!(!rhh::is_disabled("checksum_substance_guard"));
}

// ═══════════════════════════════════════════════════════════════════════════
// WHERE A CHECKSUM DEMOTION LANDS
//
// `finetype validate` verifies check digits as of the change that added these
// tests. The model path deliberately does not go through the same validator:
// `value_sharpen`'s generic schema-demotion rules consult `CompiledValidator`
// and run BEFORE `checksum_substance_guard`, so a `CompiledValidator` that knew
// the check digit would demote these columns to the `numeric_code`/categorical
// fallback instead of the gold-correct target this guard produces.
//
// That is an invariant about two files separated by a crate boundary, and
// nothing in the type system holds it. These tests do: they run the real
// composition over the shipped taxonomy and assert the LANDING SITE, so
// teaching `CompiledValidator` the check digit reddens here rather than showing
// up as a quiet accuracy drop in the next eval.
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn checksum_failing_bare_numbers_land_on_integer_number() {
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    // Ten-digit financial figures: ISBN-10 SHAPE, ISBN-10 check digit fails.
    // The gold columns this was measured on are marketCap / otherLiab and their
    // neighbours, emitted as `isbn` by the model.
    let values = vals(&[
        "5150000128",
        "6965100000",
        "7586000000",
        "1041000000",
        "2280000000",
    ]);
    let r = cc
        .compose_from_sense("marketcap", &values, "identity.commerce.isbn", 0.9)
        .expect("composition produces a result");

    assert_eq!(
        r.label, "representation.numeric.integer_number",
        "a checksum-failing bare-number column is a number, and the guard's \
         target is the gold-correct one"
    );
    assert_ne!(
        r.label, "representation.identifier.numeric_code",
        "numeric_code is value_sharpen's fallback — reaching it means the shared \
         compiled validator learned the check digit and demoted first"
    );
    assert_eq!(
        r.disambiguation_rule.as_deref(),
        Some("checksum_substance_guard:identity.commerce.isbn"),
        "and it must be THIS guard that moved it, not a rule that happens to \
         agree on the label"
    );
}

#[test]
fn checksum_failing_alphanumerics_land_on_alphanumeric_id() {
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    // CUSIP shape (`^[A-Z0-9]{8}[0-9]$`), CUSIP check digit fails.
    let values = vals(&[
        "AAAAAAAA1",
        "BBBBBBBB1",
        "CCCCCCCC1",
        "DDDDDDDD1",
        "EEEEEEEE1",
    ]);
    let r = cc
        .compose_from_sense("citation_id", &values, "finance.securities.cusip", 0.9)
        .expect("composition produces a result");

    assert_eq!(
        r.label, "representation.identifier.alphanumeric_id",
        "gold confirms citation_id/case_number as alphanumeric_id, not categorical"
    );
    assert_eq!(
        r.disambiguation_rule.as_deref(),
        Some("checksum_substance_guard:finance.securities.cusip")
    );
}

#[test]
fn genuine_identifiers_are_not_demoted_at_all() {
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    // Real LEIs — the leaf the demo's edge discovery depends on.
    let values = vals(&[
        "529900T8BM49AURSDO55",
        "213800WSGIIZCXF1P572",
        "549300MLUDYVRQOOXS22",
        "HWUPKR0MPOU8FGXBT394",
        "001GPB6A9XPE8XJICC14",
    ]);
    let r = cc
        .compose_from_sense("lei", &values, "finance.securities.lei", 0.9)
        .expect("composition produces a result");
    assert_eq!(
        r.label, "finance.securities.lei",
        "values that carry their check digit are that type and stay it"
    );
}

#[test]
fn isbn_checksum_distinguishes_genuine_from_lookalikes() {
    // The check-digit math lives in the canonical crate::checksum module; this
    // guard and `finetype validate` both delegate to it. Genuine ISBNs pass;
    // same-length financial figures the model mislabels as ISBN fail.
    use finetype_core::checksum::isbn;
    for v in [
        "0306406152",
        "043942089X",
        "9780306406157",
        "978-3-16-148410-0",
    ] {
        assert!(isbn(v), "should be valid ISBN: {v}");
    }
    for v in ["5150000128", "6965100000", "7586000000", "1041000000"] {
        assert!(!isbn(v), "should NOT be valid ISBN: {v}");
    }
    assert!(!isbn("-1617000000"));
}

#[test]
fn v15_upc_maps_to_upc_not_ean() {
    // "upc" should map to identity.commerce.upc, not ean
    assert_eq!(header_hint("upc"), Some("identity.commerce.upc"));
    // "ean" still maps to ean
    assert_eq!(header_hint("ean"), Some("identity.commerce.ean"));
    // "barcode" still maps to ean
    assert_eq!(header_hint("barcode"), Some("identity.commerce.ean"));
}

#[test]
fn test_hs_code_float_parseability() {
    // HS codes with 3 segments don't parse as float
    let codes = [
        "6204.62.40", // 3 segments → NOT float-parseable
        "8471.30.10",
        "8471.30", // 2 segments → float-parseable (8471.30)
        "6204.62",
    ];
    let per_value: Vec<[f32; FEATURE_DIM]> = codes.iter().map(|s| extract_features(s)).collect();
    let cf = aggregate_features(&per_value);

    // is_float should be < 1.0 (2 of 4 don't parse as float)
    assert!(
        cf.mean[feature_idx::IS_FLOAT] < 1.0,
        "HS codes with 3-segment entries should have is_float < 1.0, got {}",
        cf.mean[feature_idx::IS_FLOAT]
    );
    // digit_ratio should be high
    assert!(
        cf.mean[feature_idx::DIGIT_RATIO] > 0.7,
        "HS codes should have high digit ratio, got {}",
        cf.mean[feature_idx::DIGIT_RATIO]
    );
}

// R20: HS code validation gate — demotes hs_code when values are plain decimals
#[test]
fn test_r20_hs_code_gate_demotes_plain_decimals() {
    // Model predicts hs_code but values are plain decimals (pe_ratio, sepal_length, etc.)
    let values: Vec<String> = vec![
        "3.14", "0.887", "-12.5", "100.0", "0.003", "45.67", "1.23", "99.9",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "geography.transportation.hs_code", 0.95, None);
    assert!(result.is_some(), "R20 should fire on plain decimals");
    let (label, rule) = result.unwrap();
    assert_eq!(label, "representation.numeric.decimal_number");
    assert!(rule.starts_with("hs_code_validation_gate"));
}

#[test]
fn test_r20_hs_code_gate_keeps_real_hs_codes() {
    // Real HS codes should NOT be demoted
    let values: Vec<String> = vec![
        "8471.30",
        "8471.30.00",
        "6204.62",
        "8517.12",
        "0901.21",
        "2204.10",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "geography.transportation.hs_code", 0.95, None);
    assert!(result.is_none(), "R20 should NOT fire on real HS codes");
}

#[test]
fn test_is_hs_code_format() {
    // Valid HS codes
    assert!(is_hs_code_format("8471.30"));
    assert!(is_hs_code_format("8471.30.00"));
    assert!(is_hs_code_format("0901.21.00.10"));
    assert!(is_hs_code_format("847130")); // undotted 6-digit
    assert!(is_hs_code_format("84713000")); // undotted 8-digit

    // Invalid — plain decimals
    assert!(!is_hs_code_format("3.14"));
    assert!(!is_hs_code_format("0.887"));
    assert!(!is_hs_code_format("-12.5"));
    assert!(!is_hs_code_format("100.0"));
    assert!(!is_hs_code_format("45.67"));

    // Invalid — too short
    assert!(!is_hs_code_format("123"));
    assert!(!is_hs_code_format("12.34"));

    // Invalid — negative
    assert!(!is_hs_code_format("-8471.30"));
}

// ── R22: UPC digit-count gate tests ───────────────────────────────
#[test]
fn test_r22_upc_gate_corrects_to_ean() {
    // EAN-13 values (13 digits) misclassified as UPC (12 digits)
    let values: Vec<String> = vec![
        "1794213764625",
        "4293423898067",
        "6324920385397",
        "3683935437077",
        "5078019484874",
        "8706648142321",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "identity.commerce.upc", 0.999, None);
    assert!(result.is_some(), "R22 should fire for 13-digit values");
    let (label, rule) = result.unwrap();
    assert_eq!(label, "identity.commerce.ean");
    assert!(rule.contains("upc_digit_count_gate"));
}

#[test]
fn test_r22_upc_gate_demotes_wrong_length() {
    // 10-digit values (e.g., NPI) misclassified as UPC
    let values: Vec<String> = vec![
        "1966662179",
        "6579926978",
        "2527909147",
        "9953906342",
        "2157414996",
        "6989529491",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "identity.commerce.upc", 0.94, None);
    assert!(result.is_some(), "R22 should fire for non-12-digit values");
    let (label, rule) = result.unwrap();
    assert_eq!(label, "representation.identifier.numeric_code");
    assert!(rule.contains("upc_digit_count_gate"));
}

#[test]
fn test_r22_upc_gate_keeps_real_upc() {
    // Real UPC values (12 digits)
    let values: Vec<String> = vec![
        "012345678905",
        "036000291452",
        "070330507227",
        "042100005264",
        "040000000068",
        "041570056103",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "identity.commerce.upc", 0.99, None);
    // Should NOT fire — these are valid UPC values
    assert!(
        result.is_none() || !result.as_ref().unwrap().1.contains("upc_digit_count_gate"),
        "R22 should not fire for valid 12-digit UPC"
    );
}

// ── R23: ISIN format gate tests ───────────────────────────────────
#[test]
fn test_r23_isin_gate_corrects_isrc() {
    // ISIN values misclassified as ISRC
    let values: Vec<String> = vec![
        "US0378331005",
        "GB0002634946",
        "DE0007164600",
        "JP3435000009",
        "FR0000120271",
        "CA0585861085",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "identity.commerce.isrc", 0.97, None);
    assert!(result.is_some(), "R23 should fire for ISIN-format values");
    let (label, rule) = result.unwrap();
    assert_eq!(label, "finance.securities.isin");
    assert!(rule.contains("isin_format_gate"));
}

// ── R24: ISSN/EIN dash-position gate tests ────────────────────────
#[test]
fn test_r24_issn_gate_corrects_ein() {
    // ISSN values misclassified as EIN
    let values: Vec<String> = vec![
        "1781-2253",
        "8371-5342",
        "6910-7471",
        "2908-3721",
        "8987-7548",
        "4149-8688",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "identity.government.ein", 0.91, None);
    assert!(result.is_some(), "R24 should fire for ISSN-format values");
    let (label, rule) = result.unwrap();
    assert_eq!(label, "identity.commerce.issn");
    assert!(rule.contains("issn_format_gate"));
}

#[test]
fn test_is_isin_format() {
    assert!(is_isin_format("US0378331005"));
    assert!(is_isin_format("GB0002634946"));
    assert!(is_isin_format("AU000000BHP4"));
    assert!(is_isin_format("NL0011540547"));

    // Invalid — ISRC values (letters in positions 2-4 = registrant code)
    assert!(!is_isin_format("SE3YX3859059")); // ISRC: positions 2-4 = "3YX"
    assert!(!is_isin_format("NLEK47515013")); // ISRC: positions 2-4 = "EK4"
    assert!(!is_isin_format("CAHRM7311593")); // ISRC: positions 2-4 = "HRM"
                                              // Invalid — other formats
    assert!(!is_isin_format("US-Z03-98-12345")); // ISRC with dashes
    assert!(!is_isin_format("1234567890AB")); // starts with digits
    assert!(!is_isin_format("USABC")); // too short
    assert!(!is_isin_format("us0378331005")); // lowercase
}

#[test]
fn test_is_issn_format() {
    assert!(is_issn_format("1781-2253"));
    assert!(is_issn_format("0317-839X")); // X check digit
    assert!(is_issn_format("0000-0000"));

    // Invalid — EIN format (dash at position 2)
    assert!(!is_issn_format("12-3456789"));
    // Invalid — too short/long
    assert!(!is_issn_format("1234-567"));
    assert!(!is_issn_format("12345-6789"));
    // Invalid — no dash
    assert!(!is_issn_format("12345678"));
}

// ── AC-07(b): F3 removal ─────────────────────────────────────────────

#[test]
fn ac07b_r20_still_validates_hs_codes() {
    // R20 (HS code validation gate) must still work as the sole backstop
    // after F3 removal. Model-predicted hs_code with valid values should pass.
    let values: Vec<String> = vec![
        "8471.30",
        "8471.30.00",
        "6204.62",
        "8517.12",
        "0901.21",
        "2204.10",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "geography.transportation.hs_code", 0.95, None);
    assert!(
        result.is_none(),
        "R20 should keep valid hs_code predictions after F3 removal"
    );
}

#[test]
fn ac07b_r20_still_demotes_false_hs_codes() {
    // R20 must still demote hs_code when values are plain decimals.
    let values: Vec<String> = vec![
        "3.14", "0.887", "-12.5", "100.0", "0.003", "45.67", "1.23", "99.9",
    ]
    .into_iter()
    .map(String::from)
    .collect();

    let result = value_sharpen(&values, "geography.transportation.hs_code", 0.95, None);
    assert!(result.is_some(), "R20 should still demote false hs_code");
    let (label, _) = result.unwrap();
    assert_eq!(label, "representation.numeric.decimal_number");
}

// ── isbn_header_recovery (BACKLOG #6b) ──

#[test]
fn isbn_header_recovery_promotes_checked_isbn() {
    let yaml = r#"
identity.commerce.isbn:
  title: ISBN
  designation: universal
  tier: [VARCHAR, commerce]
  samples: ["0306406152"]
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);

    // ISBN header + check-digit-valid ISBN-10s funnelled into numeric_code → recovered.
    let isbns: Vec<String> = vec!["0306406152", "0140449132", "043942089X", "0201633612"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "Primary ISBN10",
            &isbns,
            "representation.identifier.numeric_code",
            1.0,
        )
        .unwrap();
    assert_eq!(r.label, "identity.commerce.isbn", "isbn recovery must fire");
}

#[test]
fn isbn_header_recovery_declines_failed_checksum_and_no_header() {
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy({
        let mut t = Taxonomy::from_yaml(
            "identity.commerce.isbn:\n  title: ISBN\n  designation: universal\n  tier: [VARCHAR, commerce]\n  samples: [\"0306406152\"]\n",
        )
        .unwrap();
        t.compile_validators();
        t
    });

    // ISBN header but financial integers that FAIL the check digit → untouched.
    let bad: Vec<String> = vec!["5150000128", "5150000129", "5150000130"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "Primary ISBN10",
            &bad,
            "representation.numeric.integer_number",
            1.0,
        )
        .unwrap();
    assert_ne!(
        r.label, "identity.commerce.isbn",
        "must decline failed checksum"
    );

    // Valid ISBNs but NO isbn header → untouched (header gate is load-bearing).
    let isbns: Vec<String> = vec!["0306406152", "0140449132", "043942089X"]
        .into_iter()
        .map(String::from)
        .collect();
    let r2 = cc
        .compose_from_sense(
            "book_code",
            &isbns,
            "representation.identifier.numeric_code",
            1.0,
        )
        .unwrap();
    assert_ne!(
        r2.label, "identity.commerce.isbn",
        "must decline without header"
    );
}

// ── ceded_leaf_recovery (model label-space reshape ac-3) ──

#[test]
fn ceded_leaf_recovery_reasserts_uuid_over_relocated_label() {
    // The reshaped model can't emit uuid, so it relocates a uuid column onto a
    // digit/hex neighbour (alphanumeric_id here, ac-2 drift). The value-based recovery
    // re-asserts uuid from the conclusive validator, regardless of the wrong label.
    let yaml = r#"
representation.identifier.uuid:
  title: UUID
  designation: universal
  tier: [VARCHAR, identifier]
  validation:
    type: string
    pattern: "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$"
  samples: ["550e8400-e29b-41d4-a716-446655440000"]
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);

    let uuids: Vec<String> = vec![
        "550e8400-e29b-41d4-a716-446655440000",
        "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
        "6ba7b811-9dad-11d1-80b4-00c04fd430c8",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "token",
            &uuids,
            "representation.identifier.alphanumeric_id",
            1.0,
        )
        .unwrap();
    assert_eq!(
        r.label, "representation.identifier.uuid",
        "ceded_leaf_recovery must re-assert uuid from values"
    );
}

#[test]
fn ceded_leaf_recovery_promotes_a_list_one_currency_column() {
    // currency_code is a ceded leaf: a column of ISO 4217 list-one codes
    // (including XCG, new in the published rule) is promoted from a relocated label.
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    let codes: Vec<String> = ["USD", "EUR", "XCG", "GBP", "JPY", "USD", "EUR", "XCG"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("ccy", &codes, "representation.text.word", 1.0)
        .unwrap();
    assert_eq!(r.label, "finance.currency.currency_code");
    assert_eq!(
        r.disambiguation_rule.as_deref(),
        Some("ceded_leaf_recovery")
    );
}

/// Continent codes pass the continent rule, but only the model may choose the type
/// for them: `NA` is often a missing value, `SA` a company suffix, and `AS`/`AF`/`SA`
/// are countries too. Spelled-out names still recover the leaf.
#[test]
fn ceded_leaf_recovery_does_not_choose_continent_from_codes() {
    const CONTINENT: &str = "geography.location.continent";
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    let settle = |header: &str, values: &[&str], sense: &str| {
        let values: Vec<String> = values
            .iter()
            .cycle()
            .take(40)
            .map(|v| v.to_string())
            .collect();
        cc.compose_from_sense(header, &values, sense, 0.95)
            .unwrap()
            .label
    };
    let word = "representation.text.word";
    for (header, values, sense) in [
        ("notes", &["NA"][..], word),
        ("legal_form", &["SA"][..], word),
        ("status", &["NA", "AS", "OC"][..], word),
        (
            "country",
            &["SA", "AF", "AS"][..],
            "geography.location.country_code",
        ),
    ] {
        assert_ne!(
            settle(header, values, sense),
            CONTINENT,
            "{header}: {values:?}"
        );
    }
    let codes = ["NA", "EU", "AS", "AF", "SA", "OC", "AN"];
    assert_eq!(settle("continent", &codes, CONTINENT), CONTINENT);
    assert_eq!(
        settle("area", &["Europe", "Asia", "North America"], word),
        CONTINENT
    );
}

#[test]
fn ceded_leaf_recovery_declines_non_validating_values() {
    // Same eligible leaf (uuid), but the values are NOT uuids — recovery must NOT fire
    // (no over-emission onto non-matching columns).
    let yaml = r#"
representation.identifier.uuid:
  title: UUID
  designation: universal
  tier: [VARCHAR, identifier]
  validation:
    type: string
    pattern: "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$"
  samples: ["550e8400-e29b-41d4-a716-446655440000"]
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);

    let words: Vec<String> = vec!["apple", "banana", "cherry", "date"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("fruit", &words, "representation.text.word", 1.0)
        .unwrap();
    assert_ne!(
        r.label, "representation.identifier.uuid",
        "ceded_leaf_recovery must not fire on non-validating values"
    );
}

// ── isin_checksum_recovery ──

const ISIN_ISRC_YAML: &str = r#"
finance.securities.isin:
  title: ISIN
  designation: universal
  tier: [VARCHAR, payment]
  checksum: isin
  validation:
    type: string
    pattern: "^[A-Z]{2}[A-Z0-9]{9}[0-9]$"
  samples: ["US0378331005"]
identity.commerce.isrc:
  title: ISRC
  designation: universal
  tier: [VARCHAR, code]
  validation:
    type: string
    pattern: "^[A-Z]{2}[A-Z0-9]{3}\\d{7}$"
  samples: ["USRC17607839"]
"#;

#[test]
fn isin_checksum_recovery_reasserts_isin_over_isrc() {
    // A digit-tailed ISIN matches ISRC's 12-char pattern, so the regex-only
    // ceded_leaf_recovery lands a real ISIN column on isrc. The ISIN check digit
    // (invisible to the regex validator) is the discriminator that corrects it.
    let mut tax = Taxonomy::from_yaml(ISIN_ISRC_YAML).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);

    let isins: Vec<String> = vec![
        "US0378331005",
        "GB0002634946",
        "JP3633400001",
        "DE0007164600",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "token",
            &isins,
            "representation.identifier.alphanumeric_id",
            1.0,
        )
        .unwrap();
    assert_eq!(
        r.label, "finance.securities.isin",
        "isin_checksum_recovery must correct a valid-ISIN column off isrc"
    );
}

#[test]
fn isin_checksum_recovery_declines_bad_checksum() {
    // ISIN-shaped values with broken check digits are not ISINs — must not
    // promote. Real ISRCs fail the ISIN checksum identically, so their isrc
    // recovery is preserved.
    let mut tax = Taxonomy::from_yaml(ISIN_ISRC_YAML).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);

    let bad: Vec<String> = vec![
        "US0378331000",
        "GB0002634940",
        "JP3633400000",
        "DE0007164601",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "token",
            &bad,
            "representation.identifier.alphanumeric_id",
            1.0,
        )
        .unwrap();
    assert_ne!(
        r.label, "finance.securities.isin",
        "isin_checksum_recovery must not promote checksum-invalid values"
    );
}

// ── model-blind certainty-recovery guards (cusip/sedol/dea/imei/unlocode/cpt/
//    hs_code/color_rgb) — each recovers a leaf the 244-dim model cannot predict ──

// Minimal taxonomy carrying the eight recovered leaves (patterns match the live
// definitions so `label_validates_sample` behaves as it does in production).
const CERTAINTY_LEAVES_YAML: &str = r#"
finance.securities.cusip:
  title: CUSIP
  designation: universal
  tier: [VARCHAR, payment]
  checksum: cusip
  validation:
    type: string
    pattern: "^[A-Z0-9]{8}[0-9]$"
  samples: ["037833100"]
finance.securities.sedol:
  title: SEDOL
  designation: universal
  tier: [VARCHAR, payment]
  checksum: sedol
  validation:
    type: string
    pattern: "^[B-DF-HJ-NP-TV-Z0-9]{6}[0-9]$"
  samples: ["0263494"]
identity.medical.dea_number:
  title: DEA
  designation: universal
  tier: [VARCHAR, medical]
  checksum: dea
  validation:
    type: string
    pattern: "^[ABFMPRabfmpr][A-Za-z9]\\d{7}$"
  samples: ["AB1234563"]
identity.medical.cpt:
  title: CPT
  designation: universal
  tier: [VARCHAR, medical]
  validation:
    type: string
    pattern: "^\\d{5}$|^\\d{4}[FTU]$"
  samples: ["99213"]
technology.code.imei:
  title: IMEI
  designation: universal
  tier: [VARCHAR, code]
  checksum: luhn
  validation:
    type: string
    pattern: "^[0-9]{15}$"
  samples: ["490154203237518"]
geography.transportation.hs_code:
  title: HS code
  designation: universal
  tier: [VARCHAR, transportation]
  validation:
    type: string
    pattern: "^(?:0[1-9]|[1-9]\\d)(?:\\d{2}(?:\\.?\\d{2}){0,3})?$"
  samples: ["8471.30"]
geography.transportation.unlocode:
  title: UN/LOCODE
  designation: universal
  tier: [VARCHAR, transportation]
  membership: unlocode
  validation:
    type: string
    pattern: "^[A-Z]{2}[A-Z0-9]{3}$"
  samples: ["USLAX"]
"#;

fn certainty_cc() -> ColumnClassifier {
    let mut tax = Taxonomy::from_yaml(CERTAINTY_LEAVES_YAML).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    cc
}

/// A classifier on the shipped taxonomy, for guards that read the published
/// rule of a leaf (color_rgb) rather than a fixture copy of it.
fn shipped_cc() -> ColumnClassifier {
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(super::shipped_taxonomy());
    cc
}

fn recovered_label_shipped(header: &str, values: &[&str], sense: &str) -> String {
    shipped_cc()
        .compose_from_sense(header, &v(values), sense, 1.0)
        .unwrap()
        .label
}

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn recovered_label(header: &str, values: &[&str], sense: &str) -> String {
    certainty_cc()
        .compose_from_sense(header, &v(values), sense, 1.0)
        .unwrap()
        .label
}

#[test]
fn cusip_checksum_recovery_promotes_valid_cusips() {
    // Real CUSIPs land on the word/alnum attractor; the mod-10 check digit recovers.
    let l = recovered_label(
        "id",
        &["037833100", "17275R102", "594918104"],
        "representation.text.word",
    );
    assert_eq!(l, "finance.securities.cusip");
}

#[test]
fn cusip_checksum_recovery_declines_bad_checksum() {
    // 9-char alnum IDs that fit the shape but fail the check digit are not CUSIPs.
    let l = recovered_label(
        "id",
        &["037833101", "17275R103", "594918105"],
        "representation.text.word",
    );
    assert_ne!(l, "finance.securities.cusip");
}

#[test]
fn cusip_checksum_recovery_declines_constant_column() {
    // Regression: gold col `phkey` is a CONSTANT column of one repeated 9-digit key
    // (484158167) that coincidentally passes the weak mod-10 CUSIP check, so a 100%
    // pass rate fired the guard. The distinct-value cardinality gate rejects it — a
    // rare checksum type needs distributional evidence, not one repeated coincidence.
    let l = recovered_label(
        "phkey",
        &["484158167", "484158167", "484158167", "484158167"],
        "datetime.epoch.unix_seconds",
    );
    assert_ne!(l, "finance.securities.cusip");
}

#[test]
fn sedol_checksum_recovery_promotes_valid_sedols() {
    let l = recovered_label(
        "code",
        &["0263494", "B0WNLY7", "3134865"],
        "representation.identifier.numeric_code",
    );
    assert_eq!(l, "finance.securities.sedol");
}

#[test]
fn sedol_checksum_recovery_declines_plain_numeric_codes() {
    // Bare 7-digit numeric codes clear the shape but not the weighted check digit.
    let l = recovered_label(
        "code",
        &["1234567", "7654321", "1112223"],
        "representation.identifier.numeric_code",
    );
    assert_ne!(l, "finance.securities.sedol");
}

#[test]
fn dea_checksum_recovery_promotes_valid_dea_numbers() {
    let l = recovered_label(
        "id",
        &["AB1234563", "BS4567890", "FH1357905"],
        "representation.identifier.alphanumeric_id",
    );
    assert_eq!(l, "identity.medical.dea_number");
}

#[test]
fn dea_checksum_recovery_promotes_numbers_with_9_second() {
    // DEA issues `9` as the second character when the name does not start with a letter.
    let l = recovered_label(
        "id",
        &["F91234563", "A91388568", "M91357905"],
        "representation.identifier.alphanumeric_id",
    );
    assert_eq!(l, "identity.medical.dea_number");
}

#[test]
fn dea_checksum_recovery_declines_bad_checksum() {
    // Same DEA shape, wrong check digit (last digit bumped) — not real DEA numbers.
    let l = recovered_label(
        "id",
        &["AB1234564", "BS4567891", "FH1357906"],
        "representation.identifier.alphanumeric_id",
    );
    assert_ne!(l, "identity.medical.dea_number");
}

#[test]
fn imei_checksum_recovery_promotes_with_header() {
    let l = recovered_label(
        "imei",
        &["490154203237518", "352043068649148", "011245002151205"],
        "representation.numeric.integer_number",
    );
    assert_eq!(l, "technology.code.imei");
}

#[test]
fn imei_checksum_recovery_requires_header() {
    // Same valid IMEIs, but a non-imei header — must NOT promote (headerless Luhn
    // is not self-precise).
    let l = recovered_label(
        "device_serial",
        &["490154203237518", "352043068649148", "011245002151205"],
        "representation.numeric.integer_number",
    );
    assert_ne!(l, "technology.code.imei");
}

#[test]
fn imei_checksum_recovery_declines_amex_card_column() {
    // 15-digit American Express card numbers are Luhn-valid BY CONSTRUCTION; only
    // the header gate keeps this off live payment data.
    let l = recovered_label(
        "card_number",
        &["378282246310005", "371449635398431", "378734493671000"],
        "representation.numeric.integer_number",
    );
    assert_ne!(l, "technology.code.imei");
}

#[test]
fn cpt_procedure_recovery_promotes_with_header() {
    let l = recovered_label(
        "cpt",
        &["99213", "29580", "2029F", "0307T", "99214"],
        "representation.text.word",
    );
    assert_eq!(l, "identity.medical.cpt");
}

#[test]
fn cpt_procedure_recovery_declines_generic_code_header() {
    // A 5-digit ZIP column headed with a GENERIC `code` token must not be promoted
    // — CPT admits only the distinctive `cpt`/`procedure` token, unlike naics.
    let l = recovered_label(
        "code",
        &["99213", "10001", "94103", "60601", "30301"],
        "representation.identifier.numeric_code",
    );
    assert_ne!(l, "identity.medical.cpt");
}

#[test]
fn hs_code_header_recovery_promotes_with_header() {
    let l = recovered_label(
        "hs_code",
        &[
            "8471.30",
            "6110.20.20",
            "0901.11.00.10",
            "8517.12",
            "3004.90.92",
        ],
        "representation.text.word",
    );
    assert_eq!(l, "geography.transportation.hs_code");
}

#[test]
fn hs_code_header_recovery_declines_year_column() {
    // Bare 4-digit years pass is_hs_code_format's loose branch; the median-length
    // floor (>=6) rejects them even under a coincidental customs header.
    let l = recovered_label(
        "hs",
        &["2019", "2020", "2021", "2022", "2023"],
        "representation.numeric.integer_number",
    );
    assert_ne!(l, "geography.transportation.hs_code");
}

#[test]
fn unlocode_membership_recovery_promotes_members() {
    let l = recovered_label(
        "port",
        &["USLAX", "GBLON", "DEHAM", "SGSIN", "NLRTM", "DE9B0"],
        "representation.text.word",
    );
    assert_eq!(l, "geography.transportation.unlocode");
}

#[test]
fn unlocode_membership_recovery_promotes_zero_digit_codes() {
    let l = recovered_label(
        "port",
        &["DE9B0", "DEB90", "IT940"],
        "representation.text.word",
    );
    assert_eq!(l, "geography.transportation.unlocode");
}

#[test]
fn unlocode_membership_recovery_declines_non_members() {
    // 5-char uppercase tokens that are not published UN/LOCODEs (the ticker/SKU
    // attractor) must not be promoted — membership, not shape, is the gate.
    let l = recovered_label(
        "code",
        &["ZZZZZ", "QQQQQ", "XKXKX", "VWVWV", "JKJKJ"],
        "representation.text.word",
    );
    assert_ne!(l, "geography.transportation.unlocode");
}

#[test]
fn unlocode_membership_recovery_declines_constant_column() {
    // Regression (corpus-honest spot-check, cert-guard batch): a fund `symbol` column of
    // one repeated ticker (`FRMUF`) — like a `city` column of `Essen` or a `Namespace`
    // column of `Debug` — coincidentally matches a single UN/LOCODE entry, since the
    // 110k-entry set makes 5-char collisions common, and fired the guard at 100%
    // membership. 57 of 58 corpus promotions were such constant columns. The distinct
    // gate rejects them: this rare location-code type needs distributional evidence, not
    // one repeated coincidence (mirrors cusip_checksum_recovery_declines_constant_column).
    let l = recovered_label(
        "symbol",
        &["FRMUF", "FRMUF", "FRMUF", "FRMUF"],
        "representation.text.entity_name",
    );
    assert_ne!(l, "geography.transportation.unlocode");
}

// ── ticker_membership_recovery (company-reference external band) ──

#[test]
fn ticker_membership_recovery_promotes_symbols() {
    // EDGAR `ticker` was over-emitted as state_code; a ticker-headed column of
    // US-listed symbols promotes to the membership-backed ticker leaf.
    let l = recovered_label(
        "ticker",
        &["AAPL", "MSFT", "NVDA", "TSLA", "AMZN"],
        "geography.location.state_code",
    );
    assert_eq!(l, "finance.securities.ticker");
}

#[test]
fn ticker_membership_recovery_requires_ticker_header() {
    // Header gate is load-bearing: these ARE real tickers (>=90% membership),
    // but under a `state` header they must NOT promote — 15 of 50 state codes
    // are also tickers, so only the header separates a ticker from a state list.
    let l = recovered_label(
        "state",
        &["AAPL", "MSFT", "NVDA", "TSLA", "AMZN"],
        "geography.location.state_code",
    );
    assert_ne!(l, "finance.securities.ticker");
}

#[test]
fn ticker_membership_recovery_declines_non_members() {
    // Ticker-headed, but the values are not US-listed symbols (arbitrary tokens):
    // membership, not the header alone, is the gate.
    let l = recovered_label(
        "ticker",
        &["ZZZZZ", "QQQQXY", "NOTATCKR", "WResReW", "FooBarBz"],
        "representation.text.word",
    );
    assert_ne!(l, "finance.securities.ticker");
}

#[test]
fn ticker_membership_recovery_declines_constant_column() {
    // Constant column (one repeated real ticker) matches at 100% but carries no
    // distributional evidence — the >=3-distinct gate rejects it (unlocode lesson).
    let l = recovered_label(
        "symbol",
        &["AAPL", "AAPL", "AAPL", "AAPL"],
        "representation.text.word",
    );
    assert_ne!(l, "finance.securities.ticker");
}

// ── protein_sequence_length_veto (short-uppercase-code overcall) ──

#[test]
fn protein_sequence_length_veto_demotes_short_uppercase_codes() {
    // A ticker-like column of short uppercase codes (all ≤7 chars, mostly
    // amino-acid letters) mislabelled protein_sequence demotes to unknown —
    // real proteins are ≥10 chars, so length separates with margin. Neutral
    // header: no ticker recovery can re-promote, the column stays honestly
    // unknown.
    let l = recovered_label(
        "code",
        &["MSFT", "AMD", "TSLA", "CAT", "MMM", "GE"],
        "representation.scientific.protein_sequence",
    );
    assert_eq!(
        l, "unknown",
        "short uppercase codes must not stay protein_sequence"
    );
}

#[test]
fn protein_sequence_length_veto_keeps_real_protein_sequences() {
    // Genuine amino-acid sequences (≥10 chars) — the ≤8-length bar never
    // clears, the column keeps its label.
    let l = recovered_label(
        "sequence",
        &[
            "ACDEFGHIKLMNPQRSTVWYFL",
            "MPKTAYIAKQRQISFVKSHFSRQLEERLGLIEVQAPILSRVG",
            "MKVLLIVGSA",
            "MSTNPKPQRKTKRNTNRRPQDV",
        ],
        "representation.scientific.protein_sequence",
    );
    assert_eq!(
        l, "representation.scientific.protein_sequence",
        "real protein sequences must keep their label"
    );
}

#[test]
fn protein_veto_then_ticker_recovery_promotes_edgar_tickers() {
    // Ordering is load-bearing: the protein veto runs IMMEDIATELY BEFORE
    // ticker_membership_recovery, so a ticker-headed column mislabelled
    // protein_sequence demotes to unknown and is then promoted by the
    // membership guard. IWM / AAXJ are Nasdaq-Trader-only symbols the SEC
    // company map omits — under the pre-widened set this column sat at 80%
    // membership (<90%, recovery declined); the widened set clears 100%.
    let l = recovered_label(
        "ticker",
        &[
            "AAPL", "MSFT", "NVDA", "TSLA", "AMZN", "SPY", "QQQ", "GLD", "IWM", "AAXJ",
        ],
        "representation.scientific.protein_sequence",
    );
    assert_eq!(
        l, "finance.securities.ticker",
        "a ticker-headed member column must recover to ticker, never protein_sequence"
    );
}

// ── org_name_geography_demotion (external band seam 1c) ──

#[test]
fn org_name_geography_demotion_demotes_org_column() {
    // gleif `name` was over-emitted as region; org/fund suffixes are the self-precise
    // tell (a place is never named "… PLC" / "… Fund" / "… LP").
    let l = recovered_label(
        "name",
        &[
            "ICON STOCKBROKERS LIMITED",
            "NIGERIAN BREWERIES PLC",
            "Oakmark International Fund",
            "Hutchin Hill Capital, LP",
            "Vanguard Fiduciary Trust Company",
        ],
        "geography.location.region",
    );
    assert_eq!(l, "representation.text.entity_name");
}

#[test]
fn org_name_geography_demotion_keeps_place_names() {
    // Real region NAMES under a region header carry ZERO org suffixes — must stay
    // geography (the precision boundary: no header/membership signal protects these,
    // only the value-suffix ratio does).
    let l = recovered_label(
        "region",
        &[
            "California",
            "Texas",
            "Florida",
            "Illinois",
            "Ohio",
            "Virginia",
        ],
        "geography.location.region",
    );
    assert_eq!(l, "geography.location.region");
}

#[test]
fn org_name_geography_demotion_keeps_bare_geo_codes() {
    // Corpus spot-check regression: `AB` (Alberta) / `NV` (Nevada) / `SE` (Sweden)
    // are 2-letter COMPANY forms (Aktiebolag / Naamloze Vennootschap / Societas
    // Europaea) AND geo codes. A bare-code state/country column must NOT be demoted —
    // the ≥2-token rule (a suffix must be part of a multi-word NAME) is what excludes it.
    // The regression is specifically "not demoted to entity_name" — the column must
    // stay geographic (a sibling geo guard may normalise state_code<->region, which
    // is not this guard's concern).
    let state = recovered_label(
        "state",
        &["AB", "AB", "NV", "NV", "AB", "NV"],
        "geography.location.state_code",
    );
    assert!(
        state.starts_with("geography."),
        "bare state codes must stay geographic, got {state}"
    );
    let country = recovered_label(
        "country_code",
        &["SE", "SE", "AG", "SE", "AG", "SE"],
        "geography.location.country_code",
    );
    assert!(
        country.starts_with("geography."),
        "bare country codes must stay geographic, got {country}"
    );
}

#[test]
fn org_name_geography_demotion_keeps_address_columns() {
    // 33k-gate spot-check regression: a real street-address column is legitimately
    // multi-word free text whose tokens collide with org suffixes — `4th Street SE`
    // (SE = South-East), `Royal Trust Tower` (a building), `Bairro Asa` (a Brasília
    // district, not the Norwegian ASA form). These are 100% of the observed FPs and
    // all live in `geography.address.*`. Gating the guard on place-NAME leaves means
    // an address leaf is never demoted, regardless of the false-friend token count.
    for base in [
        "geography.address.full_address",
        "geography.address.street_name",
    ] {
        let l = recovered_label(
            "address1",
            &[
                "6143 - 4th Street SE",
                "1331 Macleod Trail SE",
                "Royal Trust Tower Suite 4500",
                "725 11th Avenue Boulevard SE",
            ],
            base,
        );
        // Must stay an address leaf — not demoted to entity_name. (A sibling
        // address-composition rule may normalise street_name<->full_address; that is
        // not this guard's concern — the regression is specifically "not demoted".)
        assert!(
            l.starts_with("geography.address."),
            "address column carrying directional/building tokens must NOT be demoted (base {base}, got {l})"
        );
    }
}

// ── region_nonmembership_veto (external band tier-3: word → region garbage-magnet) ──

#[test]
fn region_nonmembership_veto_demotes_catalog_codes() {
    // usgs `net` — seismic network codes the model calls region. A few networks are
    // named after states (ak/tx), but most are not (us/ci/nn/hv/uu/uw), so the column
    // sits ~25% place membership — below the 50% bar — and is demoted.
    let l = recovered_label(
        "net",
        &["us", "ci", "nn", "hv", "uu", "uw", "ak", "tx"],
        "geography.location.region",
    );
    assert_eq!(
        l, "representation.text.word",
        "seismic net codes must not be region"
    );
}

#[test]
fn region_nonmembership_veto_keeps_cities_and_composites() {
    // The 33k spot-check regression: an admin1-only gazetteer wrongly demoted real
    // city / `City, State` / `City (County)` columns. Cities≥15k + composite matching
    // protect them.
    for (hdr, vals) in [
        (
            "addrcity",
            &["Austin", "Georgetown", "Dallas", "Houston"][..],
        ),
        (
            "placeLocation",
            &[
                "Myrtle Beach, South Carolina",
                "Boston, Massachusetts",
                "Reno, Nevada",
            ][..],
        ),
        (
            "location",
            &[
                "Linn County (Iowa)",
                "Cedar Falls (Iowa)",
                "Scott County (Iowa)",
            ][..],
        ),
    ] {
        let l = recovered_label(hdr, vals, "geography.location.region");
        assert!(
            l.starts_with("geography."),
            "real place column ({hdr}) must stay geographic, got {l}"
        );
    }
}

#[test]
fn region_nonmembership_veto_keeps_bare_state_codes() {
    // A small state-code column (geoState CA/NV) is geographic — bare state codes
    // count as places at the value level so it is not demoted.
    let l = recovered_label(
        "geoState",
        &["CA", "NV", "CA", "TX"],
        "geography.location.region",
    );
    assert!(
        l.starts_with("geography."),
        "a state-code column must stay geographic, got {l}"
    );
}

#[test]
fn region_nonmembership_veto_does_not_count_military_mail_codes() {
    // Switchboard `act_tag` dialogue-act tags: `aa` (accept) spells the military
    // mail code AA, and `sd` spells South Dakota. AA, AE and AP route military
    // mail; they are not places, so only `sd` counts (1 of 4 distinct) and the
    // column is demoted.
    let l = recovered_label(
        "act_tag",
        &["o", "sd", "sd", "sd^r", "sd", "aa", "sd", "sd"],
        "geography.location.region",
    );
    assert_eq!(
        l, "representation.text.word",
        "dialogue-act tags must not be region"
    );
}

#[test]
fn region_nonmembership_veto_military_codes_do_not_make_a_state_code_column() {
    // At 80% or more state codes the veto keeps a column as a bare-code state
    // column before the place test. `aa` must not count towards that bar either:
    // here 5 of 8 values are `sd`, under 80% without the two `aa`.
    let l = recovered_label(
        "act_tag",
        &["sd", "aa", "sd", "sd", "aa", "sd", "sd", "b"],
        "geography.location.region",
    );
    assert_eq!(
        l, "representation.text.word",
        "dialogue-act tags must not be region"
    );
}

#[test]
fn region_nonmembership_veto_demotes_enum_words() {
    // gleif `category` / usgs `type` / seattle `checkouttype`: short enum words the
    // model reaches region for. None are places.
    for (hdr, vals) in [
        ("category", &["GENERAL", "FUND", "GENERAL", "BRANCH"][..]),
        (
            "checkouttype",
            &["Horizon", "OverDrive", "Freegal", "Hoopla"][..],
        ),
    ] {
        let l = recovered_label(hdr, vals, "geography.location.region");
        assert_eq!(
            l, "representation.text.word",
            "{hdr} enum must not be region"
        );
    }
}

#[test]
fn region_nonmembership_veto_keeps_real_region_names() {
    // A genuine region column under a generic (non-region) header — the values are
    // real admin1 names, so place-name membership protects it from the veto.
    let l = recovered_label(
        "area",
        &[
            "California",
            "Texas",
            "Florida",
            "Ontario",
            "Bavaria",
            "Scotland",
        ],
        "geography.location.region",
    );
    assert_eq!(
        l, "geography.location.region",
        "real region names must stay region"
    );
}

#[test]
fn region_nonmembership_veto_keeps_iso_region_codes() {
    // ISO-3166-2 code column (ourairports `iso_region`) — the values are hyphenated
    // subdivision codes, protected by iso_3166_2 membership even under a plain header.
    let l = recovered_label(
        "code",
        &["US-TX", "US-CA", "CA-ON", "BR-SP", "US-FL", "US-TX"],
        "geography.location.region",
    );
    assert!(
        l.starts_with("geography."),
        "ISO-3166-2 region codes must stay geographic, got {l}"
    );
}

#[test]
fn region_nonmembership_veto_respects_region_header() {
    // A strong region header protects a genuine region column even if the gazetteer
    // misses its names — the veto must not fire under `region`/`province`/etc.
    let l = recovered_label(
        "province",
        &["Zzland", "Qqvia", "Xxmark", "Yytania"],
        "geography.location.region",
    );
    assert_eq!(
        l, "geography.location.region",
        "a strong region header must veto the veto"
    );
}

// ── legal_form_postal_demote (external band: gleif legal_form → false postal) ──

#[test]
fn legal_form_postal_demote_kills_false_postal() {
    // GLEIF `legal_form`: 91% ISO-20275 sentinels (9999 "other" / 8888 "no legal
    // form"), 4-digit → the numeric-postal detector claims postal_code at conf 1.0.
    // No ELF certainty is worth building on a 91%-"N.A." column, so the false postal
    // claim is demoted to `numeric_code` — the dominant 4-digit code shape.
    let l = recovered_label(
        "legal_form",
        &[
            "9999", "9999", "9999", "8888", "T91T", "XTIQ", "HZEH", "7WQO", "9999", "8888",
        ],
        "geography.address.postal_code",
    );
    assert_eq!(
        l, "representation.identifier.numeric_code",
        "a legal_form code column must not be a postal_code"
    );
}

#[test]
fn legal_form_postal_demote_spares_real_postal() {
    // Demote-only + header-gated: a genuine postal column carries no legal-form
    // header, so even 4-digit postcodes that share the sentinel shape stay postal.
    let l = recovered_label(
        "postal_code",
        &["1000", "1100", "4000", "6000", "8000", "9999"],
        "geography.address.postal_code",
    );
    assert!(
        l.starts_with("geography.address.postal"),
        "a real postal column must stay postal, got {l}"
    );
}

// ── tld_geography_recovery (external band: majestic TLD → continent) ──

#[test]
fn tld_geography_recovery_promotes_tlds() {
    let l = recovered_label(
        "TLD",
        &["com", "org", "net", "edu", "gov", "uk", "io"],
        "geography.location.continent",
    );
    assert_eq!(l, "technology.internet.top_level_domain");
}

#[test]
fn tld_geography_recovery_requires_tld_header() {
    // ccTLDs are >=90% TLD-set members but under a `country` header this is a
    // country column, not a domain column — the header gate must block it.
    let l = recovered_label(
        "country",
        &["uk", "de", "fr", "jp", "cn", "it"],
        "geography.location.continent",
    );
    assert_ne!(l, "technology.internet.top_level_domain");
}

#[test]
fn color_rgb_recovery_promotes_anchored_rgb() {
    let l = recovered_label_shipped(
        "colour",
        &[
            "rgb(255, 0, 0)",
            "rgb(0, 255, 0)",
            "rgba(0, 0, 255, 0.5)",
            "rgb(128, 128, 128)",
        ],
        "representation.text.word",
    );
    assert_eq!(l, "representation.format.color_rgb");
}

#[test]
fn color_rgb_recovery_promotes_a_space_syntax_column() {
    let rows = ["rgb(255 0 0)", "rgb(0 128 0 / 50%)", "rgb(10% 20% 30%)"];
    let values: Vec<&str> = rows.iter().cycle().take(40).copied().collect();
    let l = recovered_label_shipped("colour", &values, "representation.text.plain_text");
    assert_eq!(l, "representation.format.color_rgb");
}

#[test]
fn color_rgb_recovery_declines_rgb_prefixed_non_colours() {
    let rows = ["rgb(a b c)", "rgb(x y z)", "rgb(red green blue)"];
    let values: Vec<&str> = rows.iter().cycle().take(40).copied().collect();
    let l = recovered_label_shipped("colour", &values, "representation.text.plain_text");
    assert_ne!(l, "representation.format.color_rgb");
}

#[test]
fn color_rgb_recovery_declines_bare_triples() {
    // Bare comma triples are genuinely ambiguous (coordinate / comma_separated /
    // word); without the literal rgb( prefix they must not be promoted.
    let l = recovered_label_shipped(
        "colour",
        &["255, 0, 0", "0, 255, 0", "128, 128, 128", "12, 45, 90"],
        "representation.text.word",
    );
    assert_ne!(l, "representation.format.color_rgb");
}

// ── unlocode_format_veto (BACKLOG #11) ──

#[test]
fn unlocode_format_veto_demotes_contradicting_values() {
    // unlocode over UK-postcode values (space + digits — forbidden by the unlocode
    // shape) → demoted. With no postal locale defined, the safe fallback is unknown.
    let yaml = r#"
geography.transportation.unlocode:
  title: UN/LOCODE
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["USNYC"]
  validation:
    type: string
    pattern: '^[A-Z]{2}[A-Z0-9]{3}$'
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let postcodes: Vec<String> = vec!["CM13 3GF", "SW1A 1AA", "EC1A 1BB"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("loc", &postcodes, "geography.transportation.unlocode", 0.97)
        .unwrap();
    assert_ne!(
        r.label, "geography.transportation.unlocode",
        "contradicting values must demote the unlocode overcall"
    );
}

#[test]
fn unlocode_format_veto_keeps_valid_unlocodes() {
    // Genuine UN/LOCODEs pass the shape → untouched.
    let yaml = r#"
geography.transportation.unlocode:
  title: UN/LOCODE
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["USNYC"]
  validation:
    type: string
    pattern: '^[A-Z]{2}[A-Z0-9]{3}$'
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let codes: Vec<String> = vec![
        "USNYC", "DEHAM", "NLRTM", "GBLON", "DE9B0", "DEB90", "IT940",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("loc", &codes, "geography.transportation.unlocode", 0.97)
        .unwrap();
    assert_eq!(r.label, "geography.transportation.unlocode");
}

// ── membership_substance_guard (company-reference audit W2) ──

#[test]
fn membership_substance_guard_is_default_on() {
    assert!(!rhh::is_disabled("membership_substance_guard"));
}

#[test]
fn membership_guard_demotes_tickers_off_icao() {
    // The reproduced ticker→icao failure: 4-letter stock tickers pass the
    // shape pattern ^[A-Z]{4}$ 100% (validation CONFIRMS the wrong label and
    // disarms the attractor demotion), but they are not in the published ICAO
    // airport list — membership is the substance the shape cannot supply. The
    // header here is `ident` (a real airport-column name), NOT `ticker`/`symbol`:
    // this isolates membership_substance_guard's icao demotion, since a
    // ticker/symbol-headed column of real tickers now routes to the dedicated
    // ticker_membership_recovery promote instead (its own tests).
    let yaml = r#"
geography.transportation.icao_code:
  title: ICAO Airport Code
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["KJFK"]
  validation:
    type: string
    pattern: '^[A-Z]{4}$'
  membership: icao_airports
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let tickers: Vec<String> = vec![
        "AAPL", "MSFT", "TSLA", "NVDA", "AMZN", "META", "NFLX", "ORCL", "ADBE", "INTC",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "ident",
            &tickers,
            "geography.transportation.icao_code",
            0.93,
        )
        .unwrap();
    assert_ne!(
        r.label, "geography.transportation.icao_code",
        "non-member tickers must demote the icao overcall"
    );
    assert_eq!(
        r.disambiguation_rule.as_deref(),
        Some("membership_substance_guard:geography.transportation.icao_code")
    );
}

#[test]
fn jwt_substance_guard_is_default_on() {
    assert!(!rhh::is_disabled("jwt_substance_guard"));
}

#[test]
fn jwt_guard_demotes_nonjwt_dotted_strings() {
    // Three-base64url-segment strings that pass the SHAPE pattern but whose
    // header is not JSON-with-alg — the corpus over-emission (paths/prose/tokens).
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(jwt_guard_taxonomy());
    // Underscore tokens: pass the base64url 3-segment shape, fail is_jwt (header
    // is not JSON-with-alg), and are NOT valid hostnames (so no downstream
    // hostname recovery re-labels the demoted `unknown`).
    let vals: Vec<String> = vec![
        "tok_aaaa1.pay_bbbb2.sig_cccc3",
        "tok_dddd4.pay_eeee5.sig_ffff6",
        "tok_gggg7.pay_hhhh8.sig_iiii9",
        "tok_jjjj0.pay_kkkk1.sig_llll2",
        "tok_mmmm3.pay_nnnn4.sig_oooo5",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("token", &vals, "technology.cryptographic.jwt", 0.9)
        .unwrap();
    assert_ne!(
        r.label, "technology.cryptographic.jwt",
        "non-JWT dotted strings must demote off jwt"
    );
    assert_eq!(
        r.disambiguation_rule.as_deref(),
        Some("jwt_substance_guard")
    );
}

#[test]
fn jwt_guard_keeps_real_tokens() {
    // Genuine JWTs (header decodes to JSON with `alg`) → untouched.
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(jwt_guard_taxonomy());
    let vals: Vec<String> = vec![
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
        "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJhdXRoLmV4YW1wbGUuY29tIn0.dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIyIn0.aaaa",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIzIn0.bbbb",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("token", &vals, "technology.cryptographic.jwt", 0.9)
        .unwrap();
    assert_eq!(
        r.label, "technology.cryptographic.jwt",
        "genuine JWTs must be kept"
    );
}

#[test]
fn membership_guard_keeps_real_airport_codes() {
    // Genuine ICAO columns are list members → untouched.
    let yaml = r#"
geography.transportation.icao_code:
  title: ICAO Airport Code
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["KJFK"]
  validation:
    type: string
    pattern: '^[A-Z]{4}$'
  membership: icao_airports
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let codes: Vec<String> = vec!["KJFK", "KLAX", "LFPG", "EGLL", "RJTT", "YSSY"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "airport",
            &codes,
            "geography.transportation.icao_code",
            0.93,
        )
        .unwrap();
    assert_eq!(r.label, "geography.transportation.icao_code");
}

#[test]
fn membership_guard_demotes_tickers_off_unlocode() {
    // dataset-descriptor audit (EDGAR `ticker`): stock tickers clear the
    // UN/LOCODE shape `^[A-Z]{2}[A-Z0-9]{3}$` (and the model calls the column
    // unlocode at 0.90), but they are not in the published UNECE list. The
    // 5-char shape is why the shape-only validator fix never touched it;
    // membership is the substance that demotes the overcall.
    let yaml = r#"
geography.transportation.unlocode:
  title: UN/LOCODE
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["USLAX"]
  validation:
    type: string
    pattern: '^[A-Z]{2}[A-Z0-9]{3}$'
  membership: unlocode
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    // Real 5-char tickers / fund symbols, all verified non-members of the set.
    let tickers: Vec<String> = vec![
        "GOOGL", "BRKAX", "AMZNX", "ZVZZT", "VTSAX", "FXAIX", "SWPPX", "VFIAX", "VBIAX", "QQQQY",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "ticker",
            &tickers,
            "geography.transportation.unlocode",
            0.90,
        )
        .unwrap();
    assert_ne!(
        r.label, "geography.transportation.unlocode",
        "non-member tickers must demote the unlocode overcall"
    );
    assert_eq!(
        r.disambiguation_rule.as_deref(),
        Some("membership_substance_guard:geography.transportation.unlocode")
    );
}

#[test]
fn membership_guard_keeps_real_unlocodes() {
    // Genuine UN/LOCODE columns are list members → untouched.
    let yaml = r#"
geography.transportation.unlocode:
  title: UN/LOCODE
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["USLAX"]
  validation:
    type: string
    pattern: '^[A-Z]{2}[A-Z0-9]{3}$'
  membership: unlocode
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let codes: Vec<String> = vec![
        "USLAX", "GBLON", "DEHAM", "SGSIN", "NLRTM", "USNYC", "DE9B0", "DEB90", "IT940",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("port", &codes, "geography.transportation.unlocode", 0.93)
        .unwrap();
    assert_eq!(r.label, "geography.transportation.unlocode");
}

#[test]
fn membership_guard_demotes_nonmember_codes_off_iata() {
    // iata's set covers ~52% of the 3-letter space, so unlike icao the guard
    // only decides columns that skew non-member (a major-currency column is
    // ~65% real airports — GBP/JPY/CHF/AUD — and is deliberately KEPT by the
    // ≥50% bar; demote-only means that is no worse than the shape-only status
    // quo). These are verified non-members: the guard must act.
    let yaml = r#"
geography.transportation.iata_code:
  title: IATA Airport Code
  designation: universal
  tier: [VARCHAR, transportation]
  samples: ["JFK"]
  validation:
    type: string
    pattern: '^[A-Z]{3}$'
  membership: iata_airports
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let codes: Vec<String> = vec![
        "USD", "EUR", "NZD", "INR", "RUB", "NKE", "PFE", "CVX", "XOM",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("code", &codes, "geography.transportation.iata_code", 0.9)
        .unwrap();
    assert_ne!(
        r.label, "geography.transportation.iata_code",
        "non-member codes must demote the iata overcall"
    );
}

// ── R33 entity_prose_override + numeric_code_header_recovery + swift_bic R32
//    (company-reference audit, gold-priced batch) ──

#[test]
fn entity_prose_override_demotes_prose_to_plain_text() {
    // Sentence-like description prose asserted as entity_name → plain_text.
    let values: Vec<String> = vec![
        "Type 2 diabetes mellitus without complications",
        "Provides consulting and advisory services to businesses",
        "Chronic obstructive pulmonary disease unspecified",
        "Offers cloud software for enterprise resource planning",
        "Alcohol dependence uncomplicated with related disorders",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let result = value_sharpen(&values, "representation.text.entity_name", 0.93, None);
    let (label, rule) = result.expect("prose should demote off entity_name");
    assert_eq!(label, "representation.text.plain_text");
    assert!(rule.starts_with("entity_prose_override:"));
}

#[test]
fn entity_prose_override_keeps_org_names_with_connectors() {
    // Genuine org names — including connector-word and long Title-Case names —
    // must NOT demote (the measured zero-false-fire bar).
    let values: Vec<String> = vec![
        "Bank of America Corporation",
        "McKinsey & Company",
        "Fidelity Advisor Leveraged Company Stock Fund",
        "University of California Press",
        "Museum of Modern Art",
        "Procter & Gamble Co",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let result = value_sharpen(&values, "representation.text.entity_name", 0.93, None);
    assert!(
        result.is_none(),
        "org names with lowercase connectors must not demote off entity_name"
    );
}

#[test]
fn entity_prose_override_keeps_species_binomials() {
    // Two-token species names carry one lowercase content word — below both
    // the median-token and prose-value bars.
    let values: Vec<String> = vec![
        "Homo sapiens",
        "Mus musculus",
        "Rattus norvegicus",
        "Danio rerio",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let result = value_sharpen(&values, "representation.text.entity_name", 0.93, None);
    assert!(result.is_none(), "species binomials must stay entity_name");
}

// ── R34 excel_format_prose_demotion (legal_name → excel_format overcall) ──

#[test]
fn excel_format_prose_demotion_demotes_company_names() {
    // Dotted/suffixed registry legal names read as Excel-format-shaped to the
    // model, and excel_format's `\w`-tailed pattern PASSES them, so no
    // schema-fail rule ever trips. The bare-token-alphabet discriminator
    // flags them non-format and the >=2-token median confirms multi-word
    // names → entity_name.
    let values: Vec<String> = vec![
        "A.E.R.C.O. S.A.",
        "BANCO SANTANDER SA",
        "GESTORA DE ACTIVOS SLU",
        "INVERSIONES Y PATRIMONIOS SICAV",
        "TALLERES MECANICOS DEL SUR SL",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let result = value_sharpen(&values, "representation.file.excel_format", 0.516, None);
    let (label, rule) = result.expect("legal names must demote off excel_format");
    assert_eq!(label, "representation.text.entity_name");
    assert!(rule.starts_with("excel_format_prose_demotion:"));
}

#[test]
fn excel_format_prose_demotion_keeps_legit_format_strings() {
    // The 10 canonical Excel number-format strings: every alphabetic char
    // lives in quoted/bracketed sections or the bare-token alphabet
    // {a,d,e,g,h,m,p,s,y} — zero flagged non-format, no demotion.
    let values: Vec<String> = vec![
        "0.00",
        "#,##0",
        "$#,##0.00",
        "0.00%",
        "mm/dd/yyyy",
        "h:mm:ss AM/PM",
        "0.00E+00",
        "0\"kg\"",
        "[$-409]0.00",
        "#,##0\" USD\"",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let result = value_sharpen(&values, "representation.file.excel_format", 0.9, None);
    assert!(
        result.is_none(),
        "legit Excel format strings must stay excel_format, got {result:?}"
    );
}

#[test]
fn excel_format_prose_demotion_spares_single_token_ids() {
    // The >=2-token median gate is load-bearing: a single-token id/code
    // column whose letters fall outside the format alphabet must NOT demote
    // to entity_name.
    let values: Vec<String> = vec!["XK-403", "QZ-118", "RW-207", "XK-991", "QZ-546"]
        .into_iter()
        .map(String::from)
        .collect();
    let result = value_sharpen(&values, "representation.file.excel_format", 0.6, None);
    assert!(
        result.is_none(),
        "single-token id columns must not demote to entity_name, got {result:?}"
    );
}

#[test]
fn numeric_code_recovery_restores_naics_and_cik() {
    // F5 demotes no-leading-zero numeric_code to integer_number; a code-ish
    // header restores it (0094 corroboration). NAICS + CIK shapes.
    let yaml = r#"
representation.identifier.numeric_code:
  title: "Numeric Code"
  validation:
    type: string
    pattern: '^[0-9]+$'
  tier: [VARCHAR, identifier]
  samples: ["00120"]
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    // Realistic CIK column (SEC registrant ids): repeated values keep the
    // numeric_sequential_detection promotion from grabbing the column as
    // `increment` before this guard can see it. (A naics-headed column
    // continues past numeric_code to the identity.industry.naics leaf via
    // naics_industry_recovery — covered by its own tests.)
    let ciks: Vec<String> = vec![
        "320193", "1652044", "789019", "1018724", "1318605", "320193", "789019", "1067983",
        "1652044", "1318605", "320193", "104169",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("cik", &ciks, "representation.numeric.integer_number", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "representation.identifier.numeric_code",
        "rule was {:?}",
        r.disambiguation_rule
    );
    assert!(r
        .disambiguation_rule
        .as_deref()
        .unwrap_or("")
        .starts_with("numeric_code_header_recovery:"));
}

#[test]
fn numeric_code_recovery_splits_id_columns() {
    // `*_id` integer columns are the #1 random-column mistake (representative band).
    // An id is never a quantity: opaque ids -> numeric_code, running surrogate keys
    // -> increment (author-ratified numeric-id split 2026-07-13). Single-digit id
    // sequences stay integer (median length gate); non-id headers are untouched.
    let yaml = r#"
representation.identifier.numeric_code:
  title: "Numeric Code"
  validation:
    type: string
    pattern: '^[0-9]+$'
  tier: [VARCHAR, identifier]
  samples: ["00120"]
representation.identifier.increment:
  title: "Increment"
  validation:
    type: string
    pattern: '^[0-9]+$'
  tier: [VARCHAR, identifier]
  samples: ["1"]
"#;
    let mut tax = Taxonomy::from_yaml(yaml).unwrap();
    tax.compile_validators();
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    // Opaque player ids (sparse, non-sequential) -> numeric_code.
    let opaque: Vec<String> = vec![
        "2544", "201567", "202684", "2747", "202681", "2210", "20412", "1495",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "PLAYER_ID",
            &opaque,
            "representation.numeric.integer_number",
            0.8,
        )
        .unwrap();
    assert_eq!(
        r.label, "representation.identifier.numeric_code",
        "opaque id -> numeric_code, rule {:?}",
        r.disambiguation_rule
    );
    // Running surrogate key (dense, contiguous, near-unique) -> increment.
    let seq: Vec<String> = (1000..1010).map(|i| i.to_string()).collect();
    let r = cc
        .compose_from_sense("id", &seq, "representation.numeric.integer_number", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "representation.identifier.increment",
        "sequential id -> increment, rule {:?}",
        r.disambiguation_rule
    );
    // Single-digit id sequence: median length < 2 -> stays integer.
    let small: Vec<String> = vec!["1", "2", "3", "4", "5", "1"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("id", &small, "representation.numeric.integer_number", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "representation.numeric.integer_number",
        "single-digit id sequence stays integer (median length gate)"
    );
    // False-friend header (`grid` tokenises to `grid`, no `id` token) -> untouched.
    let quantities: Vec<String> = vec!["1200", "845", "23000", "410", "77", "9001"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "grid",
            &quantities,
            "representation.numeric.integer_number",
            0.8,
        )
        .unwrap();
    assert_eq!(
        r.label, "representation.numeric.integer_number",
        "non-id header must not trigger the id recovery"
    );
}

#[test]
fn numeric_code_recovery_leaves_quantities_and_postal_alone() {
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    // Quantity header: no code token → untouched.
    let counts: Vec<String> = vec!["1200", "845", "23000", "410"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "employees",
            &counts,
            "representation.numeric.integer_number",
            0.8,
        )
        .unwrap();
    assert_eq!(r.label, "representation.numeric.integer_number");
    // Postal header: `zip_code` tokenises to a bare `code` but the postal
    // token vetoes the match — this guard must NOT claim the column (other
    // postal machinery may legitimately relabel it).
    let zips: Vec<String> = vec!["90210", "10001", "60601", "94102"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "zip_code",
            &zips,
            "representation.numeric.integer_number",
            0.8,
        )
        .unwrap();
    assert_ne!(r.label, "representation.identifier.numeric_code");
    assert!(!r
        .disambiguation_rule
        .as_deref()
        .unwrap_or("")
        .starts_with("numeric_code_header_recovery:"));
}

#[test]
fn test_schema_fail_demotion_names_off_swift_bic() {
    // Normalized-name columns the model wears swift_bic on (measured on real
    // GLEIF data at pass_rate 0.007) → demote via R32.
    let values: Vec<String> = (0..30)
        .map(|i| format!("ACME HOLDINGS INTERNATIONAL {}", i))
        .collect();
    let yaml = r#"
finance.banking.swift_bic:
  title: "SWIFT/BIC"
  validation:
    type: string
    pattern: "^[A-Z]{4}[A-Z]{2}[A-Z0-9]{2}([A-Z0-9]{3})?$"
  tier: [VARCHAR, banking]
  samples: ["DEUTDEFF"]
"#;
    let taxonomy = Taxonomy::from_yaml(yaml).unwrap();
    let result = value_sharpen(&values, "finance.banking.swift_bic", 0.9, Some(&taxonomy));
    let (label, rule) = result.expect("name strings should demote off swift_bic");
    assert_eq!(label, "representation.identifier.alphanumeric_id");
    assert!(rule.starts_with("schema_fail_demotion:"));
}

#[test]
fn test_schema_fail_demotion_keeps_real_swift_bic() {
    let values: Vec<String> = vec![
        "DEUTDEFF",
        "CHASUS33",
        "BARCGB22",
        "BNPAFRPP",
        "CITIUS33XXX",
        "HSBCHKHH",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let yaml = r#"
finance.banking.swift_bic:
  title: "SWIFT/BIC"
  validation:
    type: string
    pattern: "^[A-Z]{4}[A-Z]{2}[A-Z0-9]{2}([A-Z0-9]{3})?$"
  tier: [VARCHAR, banking]
  samples: ["DEUTDEFF"]
"#;
    let taxonomy = Taxonomy::from_yaml(yaml).unwrap();
    let result = value_sharpen(&values, "finance.banking.swift_bic", 0.9, Some(&taxonomy));
    assert!(
        result.is_none(),
        "real BIC values must not be demoted off swift_bic"
    );
}

// ── naics_industry_recovery (company-reference audit W3) ──

#[test]
fn naics_recovery_is_default_on() {
    assert!(!rhh::is_disabled("naics_industry_recovery"));
}

#[test]
fn naics_recovery_promotes_naics_headed_member_columns() {
    // A NAICS column arrives here as integer_number (F5) or numeric_code
    // (header recovery); the leaf guard promotes on naics header + >=90%
    // membership in the published Census list.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let naics: Vec<String> = vec![
        "541511", "236220", "722511", "621111", "445110", "541511", "722511", "236220", "541512",
        "928120",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense(
            "NAICS Code",
            &naics,
            "representation.numeric.integer_number",
            0.7,
        )
        .unwrap();
    assert_eq!(
        r.label, "identity.industry.naics",
        "rule was {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn naics_recovery_requires_the_header_gate() {
    // Same member values under a quantity header must NOT promote — sector
    // codes are value-identical with small integers; the header is load-bearing.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["11", "21", "23", "31", "42", "44", "11", "21"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "team_size",
            &vals,
            "representation.numeric.integer_number",
            0.7,
        )
        .unwrap();
    assert_ne!(r.label, "identity.industry.naics");
}

#[test]
fn naics_recovery_requires_membership() {
    // naics-headed column whose values are NOT in the published list (bad
    // sector prefixes) must not promote.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["100000", "999999", "050000", "130000", "990000"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "naics_code",
            &vals,
            "representation.numeric.integer_number",
            0.7,
        )
        .unwrap();
    assert_ne!(r.label, "identity.industry.naics");
}

// ── soc_occupation_recovery ──

fn soc_recover(header: &str, vals: &[&str], sense: &str) -> ColumnResult {
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vals.iter().map(|s| s.to_string()).collect();
    cc.compose_from_sense(header, &vals, sense, 0.7).unwrap()
}

#[test]
fn soc_recovery_is_default_on() {
    assert!(!rhh::is_disabled("soc_occupation_recovery"));
}

#[test]
fn soc_recovery_promotes_a_column_of_hyphenated_soc_codes() {
    // Wage-estimate shape: detailed codes plus group totals and the
    // all-occupations row (00-0000, not a 2018 SOC code), headerless.
    let vals = [
        "00-0000", "11-0000", "11-1011", "11-2021", "13-2011", "15-1252", "15-1211", "29-1141",
        "41-2031", "43-4051", "53-3032", "15-1250", "47-2061",
    ];
    for sense in [
        "representation.identifier.alphanumeric_id",
        "representation.identifier.numeric_code",
        "unknown",
    ] {
        let r = soc_recover("col3", &vals, sense);
        assert_eq!(
            r.label, "identity.occupation.soc",
            "from {sense}: rule was {:?}",
            r.disambiguation_rule
        );
    }
}

#[test]
fn soc_recovery_requires_membership() {
    // Right shape, not in the 2018 list: a case-number column.
    let vals = [
        "15-9999", "11-2019", "13-5555", "21-0101", "53-8888", "17-4321",
    ];
    let r = soc_recover(
        "occ_code",
        &vals,
        "representation.identifier.alphanumeric_id",
    );
    assert_ne!(r.label, "identity.occupation.soc");
}

#[test]
fn soc_recovery_leaves_month_year_dates_alone() {
    let vals = [
        "01-2021", "02-2021", "03-2021", "11-2021", "12-2021", "11-2022", "05-2022", "06-2022",
    ];
    let r = soc_recover("period", &vals, "representation.identifier.alphanumeric_id");
    assert_ne!(r.label, "identity.occupation.soc");
}

#[test]
fn soc_recovery_needs_three_distinct_codes() {
    let vals = ["15-1252", "15-1252", "15-1252", "11-1011", "11-1011"];
    let r = soc_recover("soc", &vals, "representation.identifier.alphanumeric_id");
    assert_ne!(r.label, "identity.occupation.soc");
}

#[test]
fn soc_recovery_leaves_unhyphenated_and_onet_forms_alone() {
    // 151252 collides with six-digit NAICS; 15-1252.00 is the O*NET-SOC form.
    let bare = ["151252", "111011", "291141", "412031", "533032"];
    let onet = ["15-1252.00", "11-1011.00", "29-1141.00", "41-2031.00"];
    for vals in [&bare[..], &onet[..]] {
        let r = soc_recover("soc_code", vals, "representation.identifier.numeric_code");
        assert_ne!(r.label, "identity.occupation.soc", "{vals:?}");
    }
}

#[test]
fn s_expression_recovery_is_default_on() {
    assert!(!rhh::is_disabled("s_expression_recovery"));
}

#[test]
fn s_expression_recovery_promotes_parse_trees() {
    // Parse trees reach the guard as container.array.comma_separated (the Penn
    // comma-tokens `(, ,)` fool the delimiter detector). No header gate — the
    // balanced-nested-paren structure is self-precise.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let trees: Vec<String> = vec![
        "(ROOT (S (NP (NN dog)) (VP (VBZ runs))))",
        "(ROOT (FRAG (INTJ (UH uh)) (, ,) (NP (NN yeah))))",
        "(S (NP (PRP I)) (VP (VBP think) (SBAR (S (NP (PRP it))))))",
        "(ROOT (SINV (ADVP (RB so)) (, ,) (SBARQ (WHNP (WP what)))))",
        "(program (call (id print) (string hi)))",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("parse_tree", &trees, "container.array.comma_separated", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "container.object.s_expression",
        "rule was {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn s_expression_recovery_declines_genuine_comma_lists() {
    // A real comma-separated list must NOT be pulled into s_expression.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let lists: Vec<String> = vec!["apple,banana,cherry", "red,green,blue", "1,2,3,4"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("tags", &lists, "container.array.comma_separated", 0.8)
        .unwrap();
    assert_ne!(r.label, "container.object.s_expression");
}

#[test]
fn s_expression_recovery_tolerates_truncated_trees() {
    // Long parse trees may reach the guard clipped mid-tree (open, unbalanced);
    // the truncation-tolerant structural check still promotes them.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let trees: Vec<String> = vec![
        "(ROOT (SINV (ADVP (RB so)) (, ,) (SBARQ (INTJ (UH uh",
        "(ROOT (S (NP (NP (DT the) (NN cat)) (PP (IN on) (NP (DT the",
        "(S (INTJ (UH Uh)) (, ,) (NP-SBJ (PRP I)) (VP (VBP think) (SBAR",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("trees", &trees, "container.array.comma_separated", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "container.object.s_expression",
        "rule was {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn qualified_name_recovery_is_default_on() {
    assert!(!rhh::is_disabled("qualified_name_recovery"));
}

#[test]
fn qualified_name_recovery_promotes_2seg_namespaces() {
    // 2-segment code namespaces the taxonomy validator (3+ segments) rejects,
    // stranded in plain_text. The purpose-built detector recovers them.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let ns: Vec<String> = vec![
        "ICSharpCode.NRefactory6",
        "SisoDb.Sql2008",
        "HtmlTags.Testing",
        "calendar.attendee_portal",
        "mail.model_mail_message",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("Namespace", &ns, "representation.text.plain_text", 0.6)
        .unwrap();
    assert_eq!(
        r.label, "technology.code.qualified_name",
        "rule was {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn qualified_name_recovery_declines_hostnames() {
    // Bare 2-segment lowercase dotted values are hostnames, not code symbols —
    // no code signal, so the detector must decline and leave them residual.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let hosts: Vec<String> = vec!["example.com", "google.net", "foo.org", "bar.io"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("domain", &hosts, "representation.text.plain_text", 0.6)
        .unwrap();
    assert_ne!(r.label, "technology.code.qualified_name");
}

#[test]
fn qualified_name_recovery_declines_code_filenames() {
    // `deform_conv_v2.py` has an underscore stem (a code signal) but is a
    // filename — the file-extension check must exclude it.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let files: Vec<String> = vec![
        "deform_conv_v2.py",
        "scaled_mnist_train.py",
        "data_generator.py",
        "main_model.py",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("file_path", &files, "representation.text.plain_text", 0.6)
        .unwrap();
    assert_ne!(r.label, "technology.code.qualified_name");
}

#[test]
fn qualified_name_recovery_overrides_mislabeled_namespaces() {
    // Tier 2: a confident name/host label the model reached for on dotted PascalCase
    // namespaces IS overridden — the values carry a code signal, not a real host.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let ns: Vec<String> = vec![
        "AgileWizard.Domain",
        "AnimeRecs.RecService.DTO",
        "Abot2.Tests.Integration",
        "SevenZip.CommandLineParser",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for sense in [
        "technology.internet.hostname",
        "representation.text.entity_name",
    ] {
        let r = cc.compose_from_sense("Namespace", &ns, sense, 0.9).unwrap();
        assert_eq!(
            r.label, "technology.code.qualified_name",
            "sense {sense} rule {:?}",
            r.disambiguation_rule
        );
    }
}

#[test]
fn qualified_name_recovery_spares_genuine_hosts() {
    // Tier 2 must NOT reclassify a genuine hostname column — the override detector
    // spares a canonical lowercase+TLD host.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let hosts: Vec<String> = vec![
        "www.breitbart.com",
        "www.foxnews.com",
        "www.politico.com",
        "amp.washingtontimes.com",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("publication", &hosts, "technology.internet.hostname", 0.9)
        .unwrap();
    assert_eq!(r.label, "technology.internet.hostname");
}

#[test]
fn url_recovery_overrides_confident_mislabels() {
    // Reservoir-mining sweep 2026-07-14: the model confidently mislabels real URL columns
    // (bitcoin_address/entity_name/ip_v6/…); the override-tier fire-on + url validator recover them.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let urls: Vec<String> = vec![
        "https://www.example.com/path?q=1",
        "http://api.github.com/repos/x/y",
        "https://cdn.site.org/a/b/c.png",
        "ftp://files.example.net/pub/file",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for sense in [
        "finance.crypto.bitcoin_address",
        "representation.text.entity_name",
        "container.object.xml",
    ] {
        let r = cc.compose_from_sense("link", &urls, sense, 0.9).unwrap();
        assert_eq!(
            r.label, "technology.internet.url",
            "sense {sense} rule {:?}",
            r.disambiguation_rule
        );
    }
}

#[test]
fn url_recovery_spares_genuine_override_members() {
    // A genuine member of an override label has no scheme://dotted-host, so the url validator
    // rejects it and the label stands — the widened fire-on cannot misfire.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let addrs: Vec<String> = vec![
        "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa",
        "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy",
        "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("wallet", &addrs, "finance.crypto.bitcoin_address", 0.9)
        .unwrap();
    assert_eq!(r.label, "finance.crypto.bitcoin_address");
}

#[test]
fn qualified_name_recovery_declines_multipart_filenames() {
    // A residual column of multi-extension filenames must NOT be promoted — the
    // lowercase file-extension guard rejects them at any depth (`.tar.gz`, `.h5`).
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let files: Vec<String> = vec![
        "L253078_SAP000_B009_P000_bf.tar.gz",
        "L253078_SAP000_B008_P000_bf.tar.gz",
        "L118410_SAP000_B000_S0_P000_bf.h5",
        "run_output_final.tar.gz",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("filename", &files, "representation.text.plain_text", 0.6)
        .unwrap();
    assert_ne!(r.label, "technology.code.qualified_name");
}

#[test]
fn filename_recovery_is_default_on() {
    assert!(!rhh::is_disabled("filename_recovery"));
}

#[test]
fn filename_recovery_promotes_files() {
    // Residual + confident-mislabel override columns of bare filenames recover to
    // technology.filesystem.filename.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let files: Vec<String> = vec![
        "L2M-SAS-PHX-2-21-16.pdf",
        "L2M-OKC-DAL-3-16-15.pdf",
        "L2M-ATL-DAL-12-9-15.pdf",
        "L2M-HOU-CLE-3-29-16.pdf",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    for sense in [
        "representation.text.plain_text",
        "representation.identifier.alphanumeric_id",
        "technology.cryptographic.token_urlsafe",
    ] {
        let r = cc
            .compose_from_sense("original_pdf", &files, sense, 0.8)
            .unwrap();
        assert_eq!(
            r.label, "technology.filesystem.filename",
            "sense {sense} rule {:?}",
            r.disambiguation_rule
        );
    }
}

#[test]
fn filename_recovery_declines_namespaces() {
    // A dotted code namespace ending in an ext-word is NOT a filename.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let ns: Vec<String> = vec!["system.data.sql", "app.config.log", "com.example.xml"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("ns", &ns, "representation.text.entity_name", 0.8)
        .unwrap();
    assert_ne!(r.label, "technology.filesystem.filename");
}

#[test]
fn filename_recovery_spares_hostname_cctld() {
    // hostname is deliberately excluded from the fire-on set — a bare ccTLD domain
    // (gov.md) is shape-identical to a markdown file, so a confident host is not overridden.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let doms: Vec<String> = vec!["gov.md", "example.md", "paraguay.md"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("domain", &doms, "technology.internet.hostname", 0.9)
        .unwrap();
    assert_eq!(r.label, "technology.internet.hostname");
}

#[test]
fn filename_recovery_needs_three_distinct() {
    // A near-constant filename column carries too little signal to override.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let files: Vec<String> = vec!["report.pdf", "report.pdf", "report.pdf", "report.pdf"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("f", &files, "representation.text.entity_name", 0.8)
        .unwrap();
    assert_ne!(r.label, "technology.filesystem.filename");
}

#[test]
fn delimited_array_recovery_is_default_on() {
    assert!(!rhh::is_disabled("delimited_array_recovery"));
}

#[test]
fn delimited_array_recovery_promotes_by_winning_delimiter() {
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    // bracket-comma list -> comma_separated
    let bracket: Vec<String> = vec![
        "[20000, 10000, 15000]",
        "[20000, 10000]",
        "[10000, 15000, 90]",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("Bandwidths", &bracket, "unknown", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "container.array.comma_separated",
        "rule {:?}",
        r.disambiguation_rule
    );

    // pipe list -> pipe_separated (fires over the entity_name override)
    let pipe: Vec<String> = vec![
        "Biography|Comedy|Drama",
        "Horror|Sci-Fi|Thriller",
        "Action|Drama|War",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("Genre", &pipe, "representation.text.entity_name", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "container.array.pipe_separated",
        "rule {:?}",
        r.disambiguation_rule
    );

    // semicolon list -> semicolon_separated
    let semi: Vec<String> = vec![
        "nanoparticles;polymers;raman-spectroscopy",
        "imaging-techniques;nanobiotechnology",
        "optics-and-photonics;metamaterials",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("subjects", &semi, "representation.text.plain_text", 0.8)
        .unwrap();
    assert_eq!(
        r.label, "container.array.semicolon_separated",
        "rule {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn delimited_array_recovery_declines_bare_comma_false_friends() {
    // The bare comma is never recovered: a place, an address, money, a date, a
    // decimal are structurally identical to a two-word list.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    for (header, vals, sense) in [
        (
            "placeLocation",
            vec!["Winter Park, Florida", "Florence, Italy", "Athens, Greece"],
            "geography.location.city",
        ),
        (
            "addr",
            vec![
                "Carier Site, East Street, Braintree",
                "The Rose, Masefield Road, Braintree",
                "Hunnable Estate, Great Yeldham",
            ],
            "geography.address.full_address",
        ),
        (
            "name",
            vec![
                "Kristin, Georges Grinstein, Mark",
                "Catherine Plaisant, Silvia Miksch",
                "Geoffrey Ellis, David Peebles",
            ],
            "identity.person.full_name",
        ),
    ] {
        let v: Vec<String> = vals.into_iter().map(String::from).collect();
        let r = cc.compose_from_sense(header, &v, sense, 0.8).unwrap();
        assert!(
            !r.label.starts_with("container.array"),
            "{header} ({sense}) must NOT be recovered as an array, got {} rule {:?}",
            r.label,
            r.disambiguation_rule
        );
    }
}

#[test]
fn delimited_array_recovery_spares_numeric_sense_labels() {
    // coordinate is deliberately NOT in the fire-on set — a bracketed numeric pair
    // carries a genuine coordinate ambiguity, held back for a future carve-out.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let coords: Vec<String> = vec!["[0.026, 0.973]", "[0.096, 0.903]", "[0.999, 0.001]"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense(
            "graph_label_prob",
            &coords,
            "geography.coordinate.coordinates",
            0.9,
        )
        .unwrap();
    assert!(
        !r.label.starts_with("container.array"),
        "coordinate sense held back, got {}",
        r.label
    );
}

#[test]
fn delimited_array_recovery_needs_three_distinct() {
    // A near-constant list column carries too little signal to override.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["LTE|NR", "LTE|NR", "LTE|NR", "LTE|NR"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("Available", &vals, "representation.text.entity_name", 0.8)
        .unwrap();
    assert!(
        !r.label.starts_with("container.array"),
        "near-constant held back, got {}",
        r.label
    );
}

#[test]
fn version_string_recovery_is_default_on() {
    assert!(!rhh::is_disabled("version_string_recovery"));
}

#[test]
fn version_string_recovery_promotes_version_headed() {
    // A residual column of SemVer values under a version header -> version.
    // Constant is fine (a table's rows share one software version) — no distinct floor.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    for header in ["ver", "version", "Fix Version/s", "Build", "firmware_rev"] {
        let vals: Vec<String> = vec!["1.6.1", "1.6.1", "1.6.1", "1.6.1"]
            .into_iter()
            .map(String::from)
            .collect();
        let r = cc
            .compose_from_sense(header, &vals, "unknown", 0.5)
            .unwrap();
        assert_eq!(
            r.label, "technology.development.version",
            "header {header} rule {:?}",
            r.disambiguation_rule
        );
    }
}

#[test]
fn version_string_recovery_needs_version_header() {
    // The header gate is load-bearing: the SAME SemVer values under a non-version
    // header must NOT be promoted (value shape alone is a date/calver magnet).
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["1.6.1", "1.11.23", "2.0.0"]
        .into_iter()
        .map(String::from)
        .collect();
    for header in ["measurement", "score", "ratio"] {
        let r = cc
            .compose_from_sense(header, &vals, "unknown", 0.5)
            .unwrap();
        assert_ne!(
            r.label, "technology.development.version",
            "header {header} must not promote"
        );
    }
    // a date token vetoes even a version-ish header token
    let r = cc
        .compose_from_sense("release_date", &vals, "unknown", 0.5)
        .unwrap();
    assert_ne!(
        r.label, "technology.development.version",
        "date-token header must veto"
    );
}

#[test]
fn version_string_recovery_year_veto_spares_dates() {
    // A YYYY.MM.DD date under a version header must NOT be promoted — the
    // four-digit-year veto rejects the values, so <90% pass.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let dates: Vec<String> = vec!["2021.03.15", "2016.10.05", "2019.01.29"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("version", &dates, "unknown", 0.5)
        .unwrap();
    assert_ne!(
        r.label, "technology.development.version",
        "year-veto must reject date values"
    );
}

#[test]
fn version_string_recovery_residual_only() {
    // A confident date leaf is NOT overridden (residual-only; that value-ambiguous
    // boundary is value_sharpen Rule 31's job, not a header override).
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["1.11.23", "1.11.23", "1.11.23"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("Build", &vals, "datetime.date.dmy_short_dot", 0.9)
        .unwrap();
    assert_ne!(
        r.label, "technology.development.version",
        "confident date leaf must not be overridden"
    );
}

#[test]
fn version_string_recovery_camelcase_header() {
    // Glued camelCase version headers (psychopyVersion, AffectsVersions) tokenise
    // camelCase-aware -> a `version` token, so they promote...
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["0.11.1", "0.9.5", "0.3.0", "0.2.0"]
        .into_iter()
        .map(String::from)
        .collect();
    for header in [
        "psychopyVersion",
        "AffectsVersions",
        "platformBuildVersionName",
    ] {
        let r = cc
            .compose_from_sense(header, &vals, "unknown", 0.5)
            .unwrap();
        assert_eq!(
            r.label, "technology.development.version",
            "camelCase header {header} rule {:?}",
            r.disambiguation_rule
        );
    }
    // ...but an all-lowercase false friend (conversion) has no camelCase boundary,
    // so it stays one token and must NOT promote.
    let r = cc
        .compose_from_sense("conversion", &vals, "unknown", 0.5)
        .unwrap();
    assert_ne!(
        r.label, "technology.development.version",
        "conversion must not be read as a version header"
    );
}

#[test]
fn naics_recovery_admits_bare_code_header_for_long_codes() {
    // The real product surface: a 6-digit NAICS column under a bare `code`
    // header. Membership at 6 digits is decisive; the generic-code tier admits it.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec![
        "541511", "236220", "722511", "621111", "445110", "541512", "722511", "236220",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let r = cc
        .compose_from_sense("code", &vals, "representation.numeric.integer_number", 0.7)
        .unwrap();
    assert_eq!(
        r.label, "identity.industry.naics",
        "rule was {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn naics_recovery_rejects_bare_code_header_for_sector_length_values() {
    // 2-digit values 11-92 are ALL valid sectors — a rating-like column headed
    // `code` must not promote; only the distinctive `naics` token admits
    // sector-level codes.
    let cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    let vals: Vec<String> = vec!["11", "22", "31", "44", "55", "62", "72", "81", "11", "44"]
        .into_iter()
        .map(String::from)
        .collect();
    let r = cc
        .compose_from_sense("code", &vals, "representation.numeric.integer_number", 0.7)
        .unwrap();
    assert_ne!(r.label, "identity.industry.naics");
}

#[test]
fn locale_guard_keeps_extlang_tags() {
    // RFC 5646 extended language subtags pass the published rule, so the
    // substance guard must not demote them at profile time.
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    let values = vals(&["zh-yue", "zh-cmn-Hans-CN", "zh-yue-HK", "zh-cmn", "en-US"]);
    let r = cc
        .compose_from_sense("locale", &values, "technology.code.locale_code", 0.9)
        .expect("composition produces a result");
    assert_eq!(r.label, "technology.code.locale_code");
}

#[test]
fn locale_guard_demotes_shape_only_lookalikes() {
    // `foo-bar` and `en-USA` pass the published rule's shape-only extended
    // language slot (the old rule accepted them too); the guard rejects them
    // because `foo` is no ISO 639 language and `USA` is neither a region nor an
    // extlang.
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    let values = vals(&["foo-bar", "en-USA", "baz-qux", "abc-def"]);
    let r = cc
        .compose_from_sense("locale", &values, "technology.code.locale_code", 0.9)
        .expect("composition produces a result");
    assert_ne!(r.label, "technology.code.locale_code");
}

/// Intended change: the npi detector puts the check digit and the issued range
/// (first digit 1 or 2) into the validation veto, which before checked only the
/// pattern; Luhn was enforced only by `checksum_substance_guard`, which demotes
/// at a majority-failure band. A column that is 40% check-digit-valid 1/2-start,
/// 20% check-digit-valid 3-start and 40% 1/2-start with a bad check digit
/// clears that guard (60% of its values pass Luhn) but the veto now rejects it
/// (40% pass the detector, below the veto threshold).
#[test]
fn npi_mixed_column_is_kept_by_the_guard_and_vetoed() {
    use finetype_core::validation_veto::{audited_safe_labels, evaluate_validation_veto};
    const NPI: &str = "identity.medical.npi";
    let with_check = |first: char, i: usize, valid: bool| -> String {
        let base = format!("{first}{:08}", 1000 + i);
        let digit = (0..10u8)
            .map(|d| format!("{base}{d}"))
            .find(|v| finetype_core::checksum::npi(v) == valid)
            .expect("a check digit with the wanted outcome exists");
        digit
    };
    let mut values = Vec::new();
    for i in 0..16 {
        values.push(with_check('1', i, true));
    }
    for i in 0..8 {
        values.push(with_check('3', i, true));
    }
    for i in 0..16 {
        values.push(with_check('2', i, false));
    }

    let tax = shipped_taxonomy();
    let refs: Vec<Option<&str>> = values.iter().map(|s| Some(s.as_str())).collect();
    let veto = evaluate_validation_veto(NPI, &refs, &tax, &audited_safe_labels());
    assert!(veto.vetoed, "not vetoed: {veto:?}");

    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(tax);
    let r = cc
        .compose_from_sense("provider", &values, NPI, 0.9)
        .expect("composition produces a result");
    assert_eq!(
        r.label, NPI,
        "60% of the values pass the check digit, so the guard keeps the label"
    );
}

/// Completes an eight-character CUSIP body with its check digit, or with a
/// wrong one, using the library's checker so no literal check digit is written.
fn cusip_body_with(body: &str, valid: bool) -> String {
    (0..=9)
        .map(|d| format!("{body}{d}"))
        .find(|c| finetype_core::checksum::cusip(c) == valid)
        .unwrap()
}

#[test]
fn cusip_checksum_recovery_promotes_private_placement_numbers() {
    // Private placement numbers carry `*`, `@` or `#`; with a valid check digit
    // the column recovers to cusip from the word attractor.
    let values: Vec<String> = ["12345*10", "67890@A1", "24680#B2", "13579*C3", "97531@D4"]
        .iter()
        .map(|b| cusip_body_with(b, true))
        .collect();
    let refs: Vec<&str> = values.iter().map(String::as_str).collect();
    let l = recovered_label_shipped("id", &refs, "representation.text.word");
    assert_eq!(l, "finance.securities.cusip");
}

#[test]
fn cusip_checksum_recovery_declines_reserved_characters_without_a_check_digit() {
    // Codes like `ABC*12345` fit the widened shape but fail the check digit, so
    // they are not promoted from any attractor label. The >=90% check-digit bar
    // alone rejects them (the guard's shape gate counts a placement number only
    // with a valid check digit), so this passes on the old guard as well.
    let values: Vec<String> = ["ABC*1234", "XYZ@5678", "QRS#9012", "LMN*3456", "TUV@7890"]
        .iter()
        .map(|b| cusip_body_with(b, false))
        .collect();
    let refs: Vec<&str> = values.iter().map(String::as_str).collect();
    for from in [
        "representation.text.word",
        "representation.identifier.alphanumeric_id",
        "unknown",
    ] {
        let l = recovered_label_shipped("id", &refs, from);
        assert_ne!(l, "finance.securities.cusip", "{from}");
    }
}

// ── country_code_alpha3_recovery (three-letter ISO 3166-1 codes) ──

#[test]
fn alpha3_recovery_promotes_world_bank_country_codes() {
    // The model files three-letter codes under the two-letter country_code, whose
    // enum rejects every value; the alpha-3 enum recovers them, with no header.
    for (header, sense) in [
        ("Country Code", "geography.location.country_code"),
        ("iso3", "geography.transportation.iata_code"),
        ("flag", "representation.text.word"),
    ] {
        let l = recovered_label_shipped(
            header,
            &["DEU", "BRA", "USA", "FRA", "GBR", "IND", "CHN", "JPN"],
            sense,
        );
        assert_eq!(
            l, "geography.location.country_code_alpha3",
            "{header}/{sense}"
        );
    }
}

#[test]
fn alpha3_recovery_declines_airport_and_currency_columns() {
    // Other three-letter codes: airport codes and currency codes mostly sit
    // outside the 249-code set, so the 90% bar holds.
    let airports = recovered_label_shipped(
        "origin",
        &["JFK", "LAX", "CDG", "LHR", "NRT", "SFO", "ORD", "ATL"],
        "geography.transportation.iata_code",
    );
    assert_ne!(airports, "geography.location.country_code_alpha3");
    let currencies = recovered_label_shipped(
        "currency",
        &["USD", "EUR", "GBP", "JPY", "AUD", "CHF", "CAD", "ESP"],
        "finance.currency.currency_code",
    );
    assert_ne!(currencies, "geography.location.country_code_alpha3");
}

#[test]
fn alpha3_recovery_declines_constant_and_lowercase_columns() {
    // One repeated code is no distributional evidence (CAN may be a word);
    // lowercase codes fail the uppercase validator, as with the two-letter leaf.
    let constant = recovered_label_shipped(
        "status",
        &["CAN", "CAN", "CAN", "CAN", "CAN"],
        "representation.text.word",
    );
    assert_ne!(constant, "geography.location.country_code_alpha3");
    let lower = recovered_label_shipped(
        "country",
        &["deu", "bra", "usa", "fra"],
        "representation.text.word",
    );
    assert_ne!(lower, "geography.location.country_code_alpha3");
}

#[test]
fn alpha3_recovery_leaves_two_letter_codes_alone() {
    let l = recovered_label_shipped(
        "country",
        &["DE", "BR", "US", "FR", "GB"],
        "geography.location.country_code",
    );
    assert_eq!(l, "geography.location.country_code");
}

#[test]
fn alpha3_recovery_admits_world_bank_aggregates_only_with_many_countries() {
    // World Bank files mix aggregate codes (WLD, HIC) into the country column.
    // 24 countries + 8 aggregates = 75% members, 24 distinct: promoted.
    let mut wb: Vec<&str> = vec![
        "AFG", "ALB", "DZA", "AGO", "ARG", "ARM", "AUS", "AUT", "AZE", "BHS", "BHR", "BGD", "BRB",
        "BLR", "BEL", "BLZ", "BEN", "BTN", "BOL", "BIH", "BWA", "BRA", "BRN", "BGR",
    ];
    wb.extend(["WLD", "HIC", "LMC", "EUU", "ARB", "SSF", "LCN", "XKX"]);
    let l = recovered_label_shipped("Country Code", &wb, "geography.location.country_code");
    assert_eq!(l, "geography.location.country_code_alpha3");
    // The same 75% rate with only 6 distinct countries stays below both tiers.
    let few = recovered_label_shipped(
        "code",
        &["DEU", "BRA", "USA", "FRA", "GBR", "IND", "WLD", "HIC"],
        "geography.location.country_code",
    );
    assert_ne!(few, "geography.location.country_code_alpha3");
}

fn grouped_recover(header: &str, values: &[&str], sense: &str) -> ColumnResult {
    let mut cc =
        ColumnClassifier::with_defaults(Box::new(crate::inference::MockClassifier::new("unknown")));
    cc.set_taxonomy(shipped_taxonomy());
    cc.compose_from_sense(header, &vals(values), sense, 0.8)
        .unwrap()
}

#[test]
fn grouped_point_decimal_recovery_is_default_on() {
    assert!(!rhh::is_disabled("grouped_point_decimal_recovery"));
}

#[test]
fn grouped_point_decimal_recovery_promotes_all_grouped_columns() {
    // Every value grouped: the model's comma-decimal reading would cast
    // 1,234.56 to 1.23. Each attractor recovers to decimal_number.
    let vals = ["1,234.56", "12,345.67", "2,500.00", "999,999.9", "3,210.05"];
    for sense in [
        "representation.numeric.decimal_number_comma",
        "finance.currency.amount_comma",
        "representation.numeric.integer_number",
    ] {
        let r = grouped_recover("measure", &vals, sense);
        assert_eq!(
            r.label, "representation.numeric.decimal_number",
            "from {sense}: rule was {:?}",
            r.disambiguation_rule
        );
    }
}

#[test]
fn grouped_point_decimal_recovery_takes_a_mixed_column() {
    let r = grouped_recover(
        "value",
        &["1,234.56", "999.99", "12,345.67", "0.75"],
        "representation.numeric.decimal_number_comma",
    );
    assert_eq!(r.label, "representation.numeric.decimal_number");
}

#[test]
fn grouped_point_decimal_recovery_leaves_comma_decimal_columns() {
    // Point-grouped comma decimals are the genuine decimal_number_comma shape.
    let r = grouped_recover(
        "betrag",
        &["1.234,56", "12.345,67", "999,99", "0,75"],
        "representation.numeric.decimal_number_comma",
    );
    assert_eq!(r.label, "representation.numeric.decimal_number_comma");
}

#[test]
fn grouped_point_decimal_recovery_needs_an_unambiguous_value() {
    // 1,234 alone is grouping or a comma decimal; with no comma-then-point
    // value the column is left as the model read it.
    let r = grouped_recover(
        "population",
        &["1,234", "12,345", "45,678", "100,000"],
        "representation.numeric.decimal_number_comma",
    );
    assert_eq!(r.label, "representation.numeric.decimal_number_comma");
}

#[test]
fn grouped_point_decimal_recovery_declines_a_mixed_convention_column() {
    // One value in each convention: the column does not say which it is.
    let r = grouped_recover(
        "measure",
        &["1,234.56", "1.234,56", "12,345.67", "2,500.00"],
        "finance.currency.amount_comma",
    );
    assert_eq!(r.label, "finance.currency.amount_comma");
}

#[test]
fn grouped_point_decimal_recovery_leaves_other_labels() {
    // A US currency amount already validates grouped values and casts them.
    let r = grouped_recover(
        "price",
        &["1,234.56", "12,345.67", "2,500.00"],
        "finance.currency.amount",
    );
    assert_eq!(r.label, "finance.currency.amount");
}

#[test]
fn grouped_point_decimal_recovery_takes_a_grouped_whole_number_column() {
    // 1,000,000 has two commas, so it can only be grouping: the column's
    // 1,234 is a thousand and more, not 1.234.
    let r = grouped_recover(
        "population",
        &["1,234", "12,345", "999", "1,000,000", "45,678"],
        "representation.numeric.decimal_number_comma",
    );
    assert_eq!(
        r.label, "representation.numeric.decimal_number",
        "rule was {:?}",
        r.disambiguation_rule
    );
}

#[test]
fn grouped_point_decimal_recovery_takes_multi_grouped_values_from_each_source() {
    let vals = ["1,000,000", "2,500,000", "12,345,678"];
    for sense in [
        "representation.numeric.decimal_number_comma",
        "finance.currency.amount_comma",
        "representation.numeric.integer_number",
        "unknown",
    ] {
        let r = grouped_recover("count", &vals, sense);
        assert_eq!(
            r.label, "representation.numeric.decimal_number",
            "from {sense}"
        );
    }
}

#[test]
fn grouped_point_decimal_recovery_leaves_point_grouped_whole_numbers() {
    // Nine comma-grouped millions would move the column (and clear the 90%
    // rule gate), but one point-grouped 1.000.000 says the column may group
    // with points, so its commas may be decimal marks.
    let r = grouped_recover(
        "einwohner",
        &[
            "1,000,000",
            "2,500,000",
            "3,750,000",
            "4,125,000",
            "5,000,000",
            "6,200,000",
            "7,300,000",
            "8,400,000",
            "9,500,000",
            "1.000.000",
        ],
        "representation.numeric.decimal_number_comma",
    );
    assert_eq!(r.label, "representation.numeric.decimal_number_comma");
}

#[test]
fn grouped_point_decimal_recovery_moves_the_same_column_without_the_mirror() {
    // The control for the test above: the nine comma-grouped values alone move.
    let r = grouped_recover(
        "einwohner",
        &[
            "1,000,000",
            "2,500,000",
            "3,750,000",
            "4,125,000",
            "5,000,000",
            "6,200,000",
            "7,300,000",
            "8,400,000",
            "9,500,000",
        ],
        "representation.numeric.decimal_number_comma",
    );
    assert_eq!(r.label, "representation.numeric.decimal_number");
}
