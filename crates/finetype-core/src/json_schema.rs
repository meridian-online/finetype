//! Shared helpers for emitting JSON Schema documents.
//!
//! Two emitters live here, one per shape:
//!
//! - `emit_table_schema()` — table-level, one schema per CSV/Parquet file.
//!   Call site: CLI `profile -o json-schema` (card 0003).
//! - `emit_type_schema()` — per-type, one schema per taxonomy definition.
//!   Call site: CLI `taxonomy KEY -o json-schema` (card 0006).
//!
//! Both emitters share the verbosity contract below — `x-finetype-label`
//! and `x-finetype-pii` on every typed column and per-type schema. A
//! per-type schema also carries `x-finetype-icon` when its definition names
//! an icon, and `x-finetype-docs` / `x-finetype-docs-markdown`: the type's
//! documentation page and its markdown copy on meridian.online, built from
//! the key by `type_docs_url()` and `type_docs_markdown_url()`. A table
//! column whose type declares `validation_notes` also
//! carries `x-finetype-canonical` (`{kind, name, pattern}`) and
//! `x-finetype-historic` (`[{value, until}]`), so `finetype validate` can
//! report noted values from a stored schema alone.
//!
//! The helpers live in `finetype-core` so a library consumer can emit the
//! same schemas the CLI prints without depending on the CLI.
//!
//! ## Verbosity contract (PR #51)
//!
//! Emitted JSON Schema documents carry `x-finetype-label` and
//! `x-finetype-pii` on each column property and each per-type schema. The
//! documented exceptions are a per-type schema whose definition names an
//! icon, which also carries `x-finetype-icon` (the glyph a UI draws beside
//! the type, not derivable from the label without the taxonomy), the
//! per-type schema's two documentation URLs (derivable from the label, like
//! `$id`, but carried so a reader need not know the URL rule), and a table
//! column whose type declares `validation_notes`, which also carries
//! `x-finetype-canonical` and `x-finetype-historic` (see above). The other
//! extensions (broad-type, transform,
//! transform-ext, format-string, domain, confidence) are derivable from
//! the label + bundled taxonomy, and were dropped in PR #51 to keep the
//! schema export contract tight. Do not re-introduce them in this card.
//!
//! Under `--stats`, the helper additionally attaches observed-data
//! constraints — `minLength`, `maxLength` for strings; `minimum`,
//! `maximum` for numerics; `enum` (gated by `enum_threshold`); plus the
//! `x-finetype-null-rate` and `x-finetype-cardinality` diagnostic
//! extensions. Stats are observed-from-the-input numbers, not part of
//! the type contract, and live outside the verbosity contract above.
//!
//! An `unknown` column (which carries no type, so the two-extension
//! contract does not apply to it) additionally gets `x-finetype-unknown-reason`
//! when a reason is available — a human-readable "why this is untyped" string
//! (card 0020 honest typing). Like the `--stats` diagnostics, it is an
//! analyst-facing annotation outside the typed-column verbosity contract.
//!
//! Two more table-column annotations sit outside the contract the same way:
//! `x-finetype-nominated` marks a label a person declared rather than one the
//! model inferred, and `x-finetype-enum` describes a bounded value domain when
//! one is detected. Both describe this column of this input, not the type.

use crate::enum_domain::{detect_enum_domain, label_is_enum_keyword_eligible, EnumConfig};
use crate::{Definition, Taxonomy};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Per-column input to the schema emitter.
///
/// Borrowed slices keep the call sites zero-copy. Both `cmd_profile` and
/// `cmd_schema_table` already hold the underlying `Vec<String>` for each
/// column, so threading borrows is the natural shape.
pub struct TableSchemaColumn<'a> {
    /// Raw column header.
    pub name: &'a str,
    /// FineType label (e.g. `identity.person.email`) or `unknown`.
    pub label: &'a str,
    /// Non-null observed values from the column (used only when `stats`).
    pub values: &'a [String],
    /// Number of null/empty cells observed in the column.
    pub null_count: usize,
    /// For an `unknown` column, a human-readable reason it could not be typed
    /// (card 0020 honest typing — an analyst sees WHY, not just THAT). `None`
    /// for typed columns or when no reason is available.
    pub unknown_reason: Option<&'a str>,
    /// Whether `label` was **declared** by the caller rather than inferred,
    /// surfaced as `x-finetype-nominated` beside `x-finetype-label`. Without
    /// the marker a reader cannot tell a declaration from a guess, and has to
    /// treat the two the same way.
    pub nominated: bool,
}

/// Emit a table-level JSON Schema document.
///
/// `file_stem` and `file_id` populate `title` and `$id`. The function
/// returns a `serde_json::Value`; callers are responsible for choosing
/// pretty-printing and the output destination (stdout / sidecar file).
///
/// `stats` toggles the observed-data constraints described in the
/// module-level docs. `enum_threshold` controls when an `enum` keyword is
/// emitted under `--stats` — set to 0 to suppress entirely.
pub fn emit_table_schema(
    cols: &[TableSchemaColumn<'_>],
    file_stem: &str,
    file_id: &str,
    taxonomy: &Taxonomy,
    stats: bool,
    enum_threshold: usize,
) -> Value {
    let mut properties = serde_json::Map::new();
    let mut required: Vec<String> = Vec::new();

    for col in cols {
        if col.label == "unknown" {
            // Unknown columns ship as plain string with the label extension.
            let mut prop = serde_json::Map::new();
            prop.insert("type".into(), json!("string"));
            prop.insert("x-finetype-label".into(), json!("unknown"));
            if let Some(reason) = col.unknown_reason {
                prop.insert("x-finetype-unknown-reason".into(), json!(reason));
            }
            properties.insert(col.name.to_string(), Value::Object(prop));
            continue;
        }

        let mut prop = serde_json::Map::new();

        let pii = if let Some(def) = taxonomy.get(col.label) {
            // Merge validation keywords from the type definition.
            if let Some(validation) = &def.validation {
                let val_schema = validation.to_json_schema();
                if let Value::Object(val_obj) = val_schema {
                    for (k, v) in val_obj {
                        prop.insert(k, v);
                    }
                }
            } else {
                prop.insert("type".into(), json!("string"));
            }
            def.pii.unwrap_or(false)
        } else {
            // Label not found in taxonomy — basic string schema.
            prop.insert("type".into(), json!("string"));
            false
        };

        // Verbosity contract: label + pii.
        prop.insert("x-finetype-label".into(), json!(col.label));
        if col.nominated {
            prop.insert("x-finetype-nominated".into(), json!(true));
        }
        prop.insert("x-finetype-pii".into(), json!(pii));
        if let Some(notes) = taxonomy
            .get(col.label)
            .and_then(|d| d.validation_notes.as_ref())
        {
            if let Some(canonical) = &notes.canonical {
                prop.insert("x-finetype-canonical".into(), json!(canonical));
            }
            if !notes.historic.is_empty() {
                prop.insert("x-finetype-historic".into(), json!(notes.historic));
            }
        }

        // x-finetype-enum surfaces by DEFAULT (not gated on --stats): a bounded value
        // domain is a first-class analyst signal — a `level` / `status` column shows its
        // members without a flag. `detect_enum_domain` returns None for open /
        // high-cardinality / denylisted columns, so it emits only where a real domain
        // exists. Descriptive only (validators ignore `x-finetype-*`), so the round-trip
        // is unaffected. The heavier observed-data constraints stay under --stats.
        if !col.values.is_empty() {
            attach_enum_domain(&mut prop, col);
        }

        if stats && !col.values.is_empty() {
            attach_stats(&mut prop, col, taxonomy, enum_threshold);
        }

        if col.null_count == 0 {
            required.push(col.name.to_string());
        }

        properties.insert(col.name.to_string(), Value::Object(prop));
    }

    let mut schema = serde_json::Map::new();
    schema.insert(
        "$schema".into(),
        json!("https://json-schema.org/draft/2020-12/schema"),
    );
    schema.insert("$id".into(), json!(format!("finetype://{}", file_id)));
    schema.insert("title".into(), json!(file_stem));
    schema.insert("type".into(), json!("object"));
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        required.sort();
        schema.insert("required".into(), json!(required));
    }

    Value::Object(schema)
}

/// Whether a DuckDB SQL type name is a numeric type.
///
/// Matches exact base type names (ignoring any `(p, s)` parameters) so
/// non-numeric types whose names happen to contain `"INT"` (`INTERVAL`,
/// `POINT`) are excluded.
fn is_numeric_broad_type(broad_type: &str) -> bool {
    let base = broad_type
        .split('(')
        .next()
        .unwrap_or(broad_type)
        .trim()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "TINYINT"
            | "SMALLINT"
            | "INTEGER"
            | "INT"
            | "BIGINT"
            | "HUGEINT"
            | "UTINYINT"
            | "USMALLINT"
            | "UINTEGER"
            | "UBIGINT"
            | "UHUGEINT"
            | "FLOAT"
            | "DOUBLE"
            | "DECIMAL"
            | "NUMERIC"
    )
}

/// Whether a DuckDB transform casts raw column values directly as plain
/// dot-decimal numbers (without stripping currency symbols, units, European
/// decimal commas, or rescaling).
///
/// Text-formatted numeric labels (`finance.currency.*`, `finance.rate.*`,
/// `representation.numeric.decimal_number_comma`, `percentage`, `si_number`,
/// `height`, `weight`, `file_size`) rewrite formatted text into a number, so
/// their raw CSV cells are formatted strings rather than plain numbers.
fn is_plain_numeric_transform(transform: &str) -> bool {
    let s = transform.trim().trim_end_matches(';').trim();

    // Form 1: `{col}::<numeric_type>`
    if let Some((lhs, rhs)) = s.split_once("::") {
        return lhs.trim() == "{col}" && is_numeric_broad_type(rhs);
    }

    // Form 2: `CAST(<expr> AS <numeric_type>)` or `TRY_CAST(<expr> AS <numeric_type>)`
    let inner = if s.len() >= 6
        && s.is_char_boundary(5)
        && s[..5].eq_ignore_ascii_case("CAST(")
        && s.ends_with(')')
    {
        &s[5..s.len() - 1]
    } else if s.len() >= 10
        && s.is_char_boundary(9)
        && s[..9].eq_ignore_ascii_case("TRY_CAST(")
        && s.ends_with(')')
    {
        &s[9..s.len() - 1]
    } else {
        return false;
    };

    // Split `<expr> AS <numeric_type>` on the last ASCII whitespace-bounded `AS`.
    let upper = inner.to_ascii_uppercase();
    let Some(as_idx) = upper.rfind(" AS ") else {
        return false;
    };
    let expr = inner[..as_idx].trim();
    let target = inner[as_idx + 4..].trim();
    if !is_numeric_broad_type(target) {
        return false;
    }

    if expr == "{col}" {
        return true;
    }

    // `REPLACE({col}, ',', '')` — plain dot-decimal with optional US thousands commas.
    if expr.len() >= 9
        && expr.is_char_boundary(8)
        && expr[..8].eq_ignore_ascii_case("REPLACE(")
        && expr.ends_with(')')
    {
        let args_str = &expr[8..expr.len() - 1];
        // Split carefully: `','` itself contains a comma, so match the exact
        // three-argument form `REPLACE({col}, ',', '')`.
        let Some((arg0, rest)) = args_str.split_once(',') else {
            return false;
        };
        let rest = rest.trim();
        let Some(after_comma_lit) = rest.strip_prefix("','") else {
            return false;
        };
        let Some(arg2) = after_comma_lit.trim().strip_prefix(',') else {
            return false;
        };
        return arg0.trim() == "{col}" && arg2.trim() == "''";
    }

    false
}

/// Attach the `--stats` observed-data constraints + diagnostic extensions
/// to a per-column property map.
///
/// Emits `minimum`/`maximum` only when the column's schema type is numeric or
/// its taxonomy definition represents plain (unformatted) numbers AND every
/// observed non-null value parses directly as a finite `f64` without stripping
/// commas. Formatted numeric labels (`finance.currency.*`, `finance.rate.*`,
/// `decimal_number_comma`, `percentage`, etc.) and any column with unparseable
/// raw values receive Unicode-character `minLength`/`maxLength` instead.
fn attach_stats(
    prop: &mut serde_json::Map<String, Value>,
    col: &TableSchemaColumn<'_>,
    taxonomy: &Taxonomy,
    enum_threshold: usize,
) {
    let total = col.values.len() + col.null_count;
    let null_rate = if total > 0 {
        col.null_count as f64 / total as f64
    } else {
        0.0
    };
    prop.insert(
        "x-finetype-null-rate".into(),
        json!((null_rate * 10000.0).round() / 10000.0),
    );

    let unique: BTreeSet<&str> = col.values.iter().map(|s| s.as_str()).collect();
    let cardinality = unique.len();
    prop.insert("x-finetype-cardinality".into(), json!(cardinality));

    let accepts_plain_numbers = matches!(
        prop.get("type").and_then(|v| v.as_str()),
        Some("number" | "integer")
    ) || taxonomy.get(col.label).is_some_and(|def| {
        def.broad_type.as_deref().is_some_and(is_numeric_broad_type)
            && def
                .transform
                .as_deref()
                .is_none_or(is_plain_numeric_transform)
    });

    let parsed_nums: Option<Vec<f64>> = if accepts_plain_numbers {
        col.values
            .iter()
            .map(|v| v.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
            .collect()
    } else {
        None
    };

    if let Some(mut nums) = parsed_nums {
        if !nums.is_empty() {
            nums.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            prop.insert("minimum".into(), json!(nums[0]));
            prop.insert("maximum".into(), json!(nums[nums.len() - 1]));
        }
    } else {
        let lengths: Vec<usize> = col.values.iter().map(|v| v.chars().count()).collect();
        if let (Some(&min_len), Some(&max_len)) = (lengths.iter().min(), lengths.iter().max()) {
            prop.insert("minLength".into(), json!(min_len));
            prop.insert("maxLength".into(), json!(max_len));
        }
    }

    // Conservative standard `enum` keyword (a CLOSED validation constraint):
    // categorical/boolean only, to avoid enum_overfit (card 0014). Shared gate so
    // json-schema and datapackage emit the SAME keyword (was cardinality-only — an
    // enum_overfit hazard; spec 2026-06-17-enum-domain-emission).
    if enum_threshold > 0
        && cardinality <= enum_threshold
        && label_is_enum_keyword_eligible(col.label)
    {
        let mut enum_vals: Vec<&str> = unique.iter().copied().collect();
        enum_vals.sort();
        prop.insert("enum".into(), json!(enum_vals));
    }

    // x-finetype-enum moved OUT of the --stats block to the default path
    // (`attach_enum_domain`, called by `emit_table_schema`) so a bounded domain
    // surfaces without a flag.
}

/// `x-finetype-enum`: the OPEN observed value domain for any non-denylisted bounded
/// column (choice 0102). Emitted by DEFAULT (not gated on --stats) — descriptive
/// metadata analysts rely on to see a column's membership ("this is one of these N
/// values"); validators ignore `x-finetype-*`, so the round-trip is unaffected.
/// `detect_enum_domain` returns None for open / high-cardinality / denylisted
/// (numeric/coordinate/datetime/identifier/url) columns, so nothing is emitted where a
/// bounded domain does not genuinely exist.
fn attach_enum_domain(prop: &mut serde_json::Map<String, Value>, col: &TableSchemaColumn<'_>) {
    if let Some(ed) = detect_enum_domain(col.label, col.values, &EnumConfig::default()) {
        prop.insert(
            "x-finetype-enum".into(),
            json!({
                "open": ed.open,
                "distinct": ed.distinct,
                "rows": ed.rows,
                "cohesion": (ed.cohesion * 1000.0).round() / 1000.0,
                "domain": ed.domain,
            }),
        );
    }
}

/// Emit a per-type JSON Schema document for a single taxonomy definition.
///
/// Used by `taxonomy KEY -o json-schema` (CLI, card 0006). The emitter merges validation
/// keywords from the taxonomy definition (pattern, type, minLength, etc.)
/// alongside the `$schema` / `$id` / `title` / `description` envelope and
/// surfaces sample values as JSON Schema `examples`.
///
/// Verbosity contract (PR #51, extended to type-mode in card 0006): the
/// returned schema carries `x-finetype-label` (the canonical type key),
/// `x-finetype-pii` (boolean from the taxonomy) and, when the definition
/// names one, `x-finetype-icon` (its library-agnostic icon name, the glyph a
/// UI draws beside the type; absent for a definition without an icon, never
/// null or empty). The icon is the one extension here not derivable from the
/// label by a reader without the taxonomy, which is why it is carried.
/// `x-finetype-docs` and `x-finetype-docs-markdown` name the type's
/// documentation page and its markdown copy, beside `$id`.
/// (`x-finetype-canonical` and
/// `x-finetype-historic` are the documented exception, and only on a table
/// column schema; a per-type schema never carries them.) The pre-existing CLI emitter only
/// surfaced `x-finetype-pii`; card 0006 adds `x-finetype-label` so both
/// emitter surfaces match. Other extensions (broad-type, transform,
/// transform-ext, format-string, domain, confidence) are derivable from
/// the label plus the bundled taxonomy and are deliberately omitted.
pub fn emit_type_schema(label: &str, def: &Definition) -> Value {
    let mut schema = serde_json::Map::new();

    schema.insert(
        "$schema".into(),
        json!("https://json-schema.org/draft/2020-12/schema"),
    );
    schema.insert("$id".into(), json!(type_schema_id(label)));

    if let Some(title) = &def.title {
        schema.insert("title".into(), json!(title));
    }
    if let Some(desc) = &def.description {
        schema.insert("description".into(), json!(desc.trim()));
    }

    // Merge validation keywords from the type's validation schema.
    if let Some(validation) = &def.validation {
        let val_schema = validation.to_json_schema();
        if let Value::Object(val_obj) = val_schema {
            for (k, v) in val_obj {
                schema.insert(k, v);
            }
        }
    } else {
        // No validation — default to plain string.
        schema.insert("type".into(), json!("string"));
    }

    // Examples from the definition's sample list (when present).
    if !def.samples.is_empty() {
        if let Ok(samples) = serde_json::to_value(&def.samples) {
            schema.insert("examples".into(), samples);
        }
    }

    // Verbosity contract: label + pii, the icon when the definition names one,
    // and the type's documentation page and markdown copy.
    schema.insert("x-finetype-label".into(), json!(label));
    schema.insert("x-finetype-pii".into(), json!(def.pii.unwrap_or(false)));
    if let Some(icon) = def.icon.as_deref().filter(|i| !i.trim().is_empty()) {
        schema.insert("x-finetype-icon".into(), json!(icon));
    }
    schema.insert("x-finetype-docs".into(), json!(type_docs_url(label)));
    schema.insert(
        "x-finetype-docs-markdown".into(),
        json!(type_docs_markdown_url(label)),
    );

    Value::Object(schema)
}

/// Prefix of every per-type schema `$id`.
pub const TYPE_SCHEMA_ID_BASE: &str = "https://meridian.online/schemas/";

/// Prefix of every type's documentation page on meridian.online.
pub const TYPE_DOCS_BASE: &str = "https://meridian.online/docs/finetype/types/";

/// The `$id` of a type's JSON Schema: `https://meridian.online/schemas/<key>`.
pub fn type_schema_id(label: &str) -> String {
    format!("{TYPE_SCHEMA_ID_BASE}{label}")
}

/// A type's documentation page: the key with each dot made a slash, under
/// `https://meridian.online/docs/finetype/types/`, with no trailing slash.
pub fn type_docs_url(label: &str) -> String {
    format!("{TYPE_DOCS_BASE}{}", label.replace('.', "/"))
}

/// The markdown copy of a type's documentation page (served as
/// `text/markdown`): the page URL plus `.md`.
pub fn type_docs_markdown_url(label: &str) -> String {
    format!("{}.md", type_docs_url(label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn labels_path() -> PathBuf {
        // Walk up from CARGO_MANIFEST_DIR (crates/finetype-core) to
        // workspace root, then into `labels`.
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        manifest.parent().unwrap().parent().unwrap().join("labels")
    }

    #[test]
    fn table_schema_carries_validation_notes_only_when_declared() {
        let tax = Taxonomy::from_yaml(
            r#"
identity.test.uuid:
  validation:
    type: string
    pattern: '^[0-9a-fA-F-]+$'
  validation_notes:
    canonical: { kind: non_canonical, name: lowercase, pattern: '^[^A-F]*$' }
    historic:
      - { value: ABC, until: "2023-01" }
identity.test.plain:
  validation:
    type: string
"#,
        )
        .unwrap();
        let col = |name, label| TableSchemaColumn {
            name,
            label,
            values: &[],
            null_count: 0,
            unknown_reason: None,
            nominated: false,
        };
        let cols = [
            col("a", "identity.test.uuid"),
            col("b", "identity.test.plain"),
        ];
        let schema = emit_table_schema(&cols, "t", "t", &tax, false, 0);
        let a = &schema["properties"]["a"];
        assert_eq!(
            a["x-finetype-canonical"],
            json!({ "kind": "non_canonical", "name": "lowercase", "pattern": "^[^A-F]*$" })
        );
        assert_eq!(
            a["x-finetype-historic"],
            json!([{ "value": "ABC", "until": "2023-01" }])
        );
        let b = schema["properties"]["b"].as_object().unwrap();
        assert!(!b.contains_key("x-finetype-canonical"));
        assert!(!b.contains_key("x-finetype-historic"));
    }

    // ac-03 parity / behaviour guard (spec 2026-06-17-enum-domain-emission).
    // emit_table_schema is the json-schema emitter behind `profile -o
    // json-schema`, so this locks its enum policy.
    #[test]
    fn table_schema_enum_policy_open_domain_denylist_conservative_keyword() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let country = v(&["US", "GB", "FR", "US", "GB", "FR", "US", "GB", "FR", "US"]);
        let word = v(&[
            "red", "green", "blue", "red", "green", "blue", "red", "green",
        ]);
        let ints = v(&["1", "2", "3", "1", "2", "3", "1", "2"]);
        let cols = vec![
            TableSchemaColumn {
                name: "country",
                label: "geography.location.country_code",
                values: &country,
                null_count: 0,
                unknown_reason: None,
                nominated: false,
            },
            TableSchemaColumn {
                name: "colour",
                label: "representation.text.word",
                values: &word,
                null_count: 0,
                unknown_reason: None,
                nominated: false,
            },
            TableSchemaColumn {
                name: "n",
                label: "representation.numeric.integer_number",
                values: &ints,
                null_count: 0,
                unknown_reason: None,
                nominated: false,
            },
        ];
        let schema = emit_table_schema(&cols, "t", "id", &taxonomy, true, 32);
        let props = schema
            .get("properties")
            .and_then(|p| p.as_object())
            .expect("properties");

        // Decoupled open-domain emission: country_code (NOT categorical) gets its domain.
        let c = props.get("country").unwrap();
        assert_eq!(
            c.get("x-finetype-enum").and_then(|e| e.get("domain")),
            Some(&json!(["FR", "GB", "US"])),
            "country_code should emit its open enum domain regardless of label",
        );

        // A `word` column gets the open domain but NOT the conservative `enum`
        // keyword (word is not keyword-eligible — the over-emission fix).
        let w = props.get("colour").unwrap();
        assert!(
            w.get("x-finetype-enum").is_some(),
            "word should get an open domain"
        );
        assert!(
            w.get("enum").is_none(),
            "word must NOT get the closed `enum` keyword (conservative gate)",
        );

        // Denylist: a numeric column gets no enum domain even at low cardinality.
        let n = props.get("n").unwrap();
        assert!(
            n.get("x-finetype-enum").is_none(),
            "integer_number is denylisted — no enum domain",
        );
    }

    // The enum domain is a DEFAULT signal (not gated on --stats): a bounded column
    // shows its members without a flag, while the heavier observed-data constraints
    // (cardinality, null-rate, min/max) stay under --stats.
    #[test]
    fn table_schema_enum_domain_surfaces_without_stats() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // A NAICS-style `level` column: a small bounded numeric-looking vocabulary that
        // the model calls `word` — exactly the enum the author wants visible by default.
        let level = v(&["2", "3", "4", "5", "6", "2", "3", "4", "5", "6", "2", "3"]);
        let cols = vec![TableSchemaColumn {
            name: "level",
            label: "representation.text.word",
            values: &level,
            null_count: 0,
            unknown_reason: None,
            nominated: false,
        }];
        let schema = emit_table_schema(&cols, "t", "id", &taxonomy, false, 0);
        let props = schema
            .get("properties")
            .and_then(|p| p.as_object())
            .expect("properties");
        let lvl = props.get("level").unwrap();

        // The domain surfaces even with stats=false / enum_threshold=0.
        assert_eq!(
            lvl.get("x-finetype-enum").and_then(|e| e.get("domain")),
            Some(&json!(["2", "3", "4", "5", "6"])),
            "a bounded `word` column must surface its enum domain without --stats",
        );
        // But the --stats-only observed-data fields must NOT appear. (minLength/
        // maxLength are excluded here deliberately — for a `word` label those come
        // from the taxonomy validation merge, not from --stats, so they are present
        // either way; cardinality and null-rate are set ONLY in attach_stats.)
        assert!(
            lvl.get("x-finetype-cardinality").is_none(),
            "cardinality is a --stats field, absent without the flag",
        );
        assert!(
            lvl.get("x-finetype-null-rate").is_none(),
            "null-rate is a --stats field, absent without the flag",
        );
    }

    #[test]
    fn unknown_column_carries_reason_when_present() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let vals: Vec<String> = vec![];
        let cols = vec![
            TableSchemaColumn {
                name: "mystery",
                label: "unknown",
                values: &vals,
                null_count: 3,
                unknown_reason: Some(
                    "validation rejected 'npi': only 12% of values matched its format",
                ),
                nominated: false,
            },
            TableSchemaColumn {
                name: "bare",
                label: "unknown",
                values: &vals,
                null_count: 3,
                unknown_reason: None,
                nominated: false,
            },
        ];
        let schema = emit_table_schema(&cols, "t", "id", &taxonomy, false, 0);
        let props = schema
            .get("properties")
            .and_then(|p| p.as_object())
            .unwrap();
        // Reason surfaces alongside the unknown label.
        let m = props.get("mystery").unwrap();
        assert_eq!(m.get("x-finetype-label"), Some(&json!("unknown")));
        assert_eq!(
            m.get("x-finetype-unknown-reason").and_then(|r| r.as_str()),
            Some("validation rejected 'npi': only 12% of values matched its format"),
        );
        // No reason → the key is simply absent (no empty noise).
        let b = props.get("bare").unwrap();
        assert_eq!(b.get("x-finetype-label"), Some(&json!("unknown")));
        assert!(b.get("x-finetype-unknown-reason").is_none());
    }

    #[test]
    fn emit_type_schema_carries_the_definition_icon() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let def = taxonomy
            .get("finance.banking.aba_routing")
            .expect("aba_routing definition present");
        let schema = emit_type_schema("finance.banking.aba_routing", def);
        assert_eq!(
            schema.get("x-finetype-icon").and_then(|v| v.as_str()),
            Some("building-bank"),
        );
    }

    #[test]
    fn emit_type_schema_omits_the_icon_when_the_definition_has_none() {
        let taxonomy = Taxonomy::from_yaml(
            r#"
identity.test.noicon:
  title: "No icon"
  validation:
    type: string
"#,
        )
        .expect("parse taxonomy");
        let def = taxonomy.get("identity.test.noicon").expect("definition");
        let schema = emit_type_schema("identity.test.noicon", def);
        assert!(schema.get("x-finetype-icon").is_none());
        assert_eq!(schema.get("x-finetype-pii"), Some(&json!(false)));
    }

    #[test]
    fn type_urls_are_built_from_the_key_with_each_dot_a_slash() {
        let key = "finance.securities.figi";
        assert_eq!(
            type_schema_id(key),
            "https://meridian.online/schemas/finance.securities.figi"
        );
        assert_eq!(
            type_docs_url(key),
            "https://meridian.online/docs/finetype/types/finance/securities/figi"
        );
        assert_eq!(
            type_docs_markdown_url(key),
            "https://meridian.online/docs/finetype/types/finance/securities/figi.md"
        );
    }

    #[test]
    fn emit_type_schema_carries_its_docs_urls() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let key = "container.object.yaml";
        let schema = emit_type_schema(key, taxonomy.get(key).expect("yaml present"));
        assert_eq!(
            schema["$id"],
            json!("https://meridian.online/schemas/container.object.yaml")
        );
        assert_eq!(
            schema["x-finetype-docs"],
            json!("https://meridian.online/docs/finetype/types/container/object/yaml")
        );
        assert_eq!(
            schema["x-finetype-docs-markdown"],
            json!("https://meridian.online/docs/finetype/types/container/object/yaml.md")
        );
    }

    #[test]
    fn emit_type_schema_email_carries_label_pii_and_icon_only() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let def = taxonomy
            .get("identity.person.email")
            .expect("email definition present");

        let schema = emit_type_schema("identity.person.email", def);

        // Envelope present.
        assert!(
            schema.get("$schema").and_then(|v| v.as_str()).is_some(),
            "$schema should be set"
        );
        assert!(
            schema.get("$id").and_then(|v| v.as_str()).is_some(),
            "$id should be set"
        );

        // Verbosity-contract extensions present.
        assert_eq!(
            schema.get("x-finetype-label").and_then(|v| v.as_str()),
            Some("identity.person.email"),
            "x-finetype-label should equal the queried key"
        );
        assert_eq!(
            schema.get("x-finetype-pii").and_then(|v| v.as_bool()),
            Some(true),
            "email is PII"
        );
        assert_eq!(
            schema.get("x-finetype-icon").and_then(|v| v.as_str()),
            Some("mail"),
            "x-finetype-icon should carry the definition's icon"
        );

        // Dropped extensions absent (verbosity contract from PR #51).
        for dropped in [
            "x-finetype-broad-type",
            "x-finetype-transform",
            "x-finetype-transform-ext",
            "x-finetype-format-string",
            "x-finetype-domain",
            "x-finetype-confidence",
        ] {
            assert!(
                schema.get(dropped).is_none(),
                "{} should not appear on emitted type schema",
                dropped
            );
        }
    }
    #[test]
    fn a_nominated_property_is_marked_as_declared_beside_its_label() {
        // Without the marker a reader sees a label and cannot tell whether a
        // person declared it or a model guessed it, and has to treat both the
        // same way — which is the whole of what nominating buys.
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let vals: Vec<String> = vec!["some registry prose".into(), "more of it".into()];
        let cols = vec![
            TableSchemaColumn {
                name: "corpus",
                label: "representation.text.plain_text",
                values: &vals,
                null_count: 0,
                unknown_reason: None,
                nominated: true,
            },
            TableSchemaColumn {
                name: "guessed",
                label: "representation.text.plain_text",
                values: &vals,
                null_count: 0,
                unknown_reason: None,
                nominated: false,
            },
        ];
        let schema = emit_table_schema(&cols, "t", "t.csv", &taxonomy, false, 32);
        let props = &schema["properties"];

        assert_eq!(
            props["corpus"]["x-finetype-label"],
            "representation.text.plain_text"
        );
        assert_eq!(props["corpus"]["x-finetype-nominated"], true);
        assert!(
            props["guessed"].get("x-finetype-nominated").is_none(),
            "an inferred property claimed to be nominated: {}",
            props["guessed"]
        );
    }

    #[test]
    fn attach_stats_treats_formatted_numeric_labels_as_strings_not_numbers() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        // amount_space with European decimal comma: must NOT strip ',' to 99999;
        // must count Unicode chars (not UTF-8 bytes) so '1 234,56 €' (10 chars,
        // 12 bytes) round-trips through validate_table.
        let space_vals = v(&["999,99", "1 234,56 €"]);
        // amount_comma with currency symbol and comma-decimal, plus dot-grouped thousands.
        let comma_vals = v(&["€1.234,56", "999,99"]);
        let comma_thousands = v(&["1.234", "2.500"]);
        let code_prefix = v(&["USD 1,234.56", "EUR 1.234,56"]);
        let yield_vals = v(&["+2.5%", "-1.25%"]);
        let dec_comma = v(&["1.234", "2.500"]);
        let file_sizes = v(&["1024", "1.5 MB", "2 GB"]);
        let durations = v(&["PT30M", "P1Y6M"]);
        let coords = v(&["40.7128,-74.0060", "51.5074,-0.1278"]);

        let col = |name, label, values| TableSchemaColumn {
            name,
            label,
            values,
            null_count: 0,
            unknown_reason: None,
            nominated: false,
        };
        let cols = vec![
            col("amt_space", "finance.currency.amount_space", &space_vals),
            col("amt_comma", "finance.currency.amount_comma", &comma_vals),
            col(
                "amt_comma_k",
                "finance.currency.amount_comma",
                &comma_thousands,
            ),
            col(
                "amt_code",
                "finance.currency.amount_code_prefix",
                &code_prefix,
            ),
            col("yld", "finance.rate.yield", &yield_vals),
            col(
                "dec_comma",
                "representation.numeric.decimal_number_comma",
                &dec_comma,
            ),
            col("size", "representation.file.file_size", &file_sizes),
            col("dur", "datetime.duration.iso_8601", &durations),
            col("pt", "geography.coordinate.coordinates", &coords),
        ];

        let schema = emit_table_schema(&cols, "t", "id", &taxonomy, true, 0);
        let props = schema["properties"].as_object().expect("properties");

        for (name, expected_min_len, expected_max_len) in [
            ("amt_space", 6, 10),
            ("amt_comma", 6, 9),
            ("amt_comma_k", 5, 5),
            ("amt_code", 12, 12),
            ("yld", 5, 6),
            ("dec_comma", 5, 5),
            ("size", 4, 6),
            ("dur", 5, 5),
            ("pt", 15, 16),
        ] {
            let prop = props.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(
                prop.get("minimum").is_none() && prop.get("maximum").is_none(),
                "{name} must not emit minimum/maximum: {prop}"
            );
            assert_eq!(
                prop.get("minLength"),
                Some(&json!(expected_min_len)),
                "{name} minLength: {prop}"
            );
            assert_eq!(
                prop.get("maxLength"),
                Some(&json!(expected_max_len)),
                "{name} maxLength: {prop}"
            );
        }

        // Round-trip check: the Unicode-char minLength/maxLength emitted for
        // `amt_space` must validate the very multi-byte values it was built from.
        let headers = vec!["amt_space".to_string()];
        let rows: Vec<Vec<Option<String>>> =
            space_vals.iter().map(|s| vec![Some(s.clone())]).collect();
        let single_schema = emit_table_schema(&cols[..1], "t", "id", &taxonomy, true, 0);
        let res = crate::table_validator::validate_table(&headers, &rows, &single_schema)
            .expect("validate_table compiles");
        assert_eq!(
            res.invalid_rows, 0,
            "emitted --stats schema must accept its own multi-byte values: {:?}",
            res.rejects
        );
    }

    #[test]
    fn attach_stats_emits_numeric_bounds_only_for_plain_parseable_numbers() {
        let taxonomy = Taxonomy::from_directory(labels_path()).expect("load taxonomy");
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        let ints = v(&["42", "-17", "100"]);
        let decs = v(&["3.14", "-0.5", "1000.001"]);
        let lats = v(&["-33.8688", "51.5074"]);
        let years = v(&["1999", "2024"]);
        let sci = v(&["1.23e-4", "5E+6"]);
        // Plain-numeric label whose raw cells include comma grouping or bad/non-finite cells:
        // must fall back to minLength/maxLength rather than silently dropping or misparsing.
        let decs_grouped = v(&["1,234.56", "999.99"]);
        let decs_nan = v(&["1.0", "NaN"]);
        let ints_dirty = v(&["1", "bad"]);
        // VARCHAR label with digit strings must stay string stats.
        let codes = v(&["001", "840"]);

        let col = |name, label, values| TableSchemaColumn {
            name,
            label,
            values,
            null_count: 0,
            unknown_reason: None,
            nominated: false,
        };
        let cols = vec![
            col("ints", "representation.numeric.integer_number", &ints),
            col("decs", "representation.numeric.decimal_number", &decs),
            col("lats", "geography.coordinate.latitude", &lats),
            col("years", "datetime.component.year", &years),
            col("sci", "representation.numeric.scientific_notation", &sci),
            col(
                "decs_grouped",
                "representation.numeric.decimal_number",
                &decs_grouped,
            ),
            col(
                "decs_nan",
                "representation.numeric.decimal_number",
                &decs_nan,
            ),
            col(
                "ints_dirty",
                "representation.numeric.integer_number",
                &ints_dirty,
            ),
            col("codes", "representation.identifier.numeric_code", &codes),
        ];

        let schema = emit_table_schema(&cols, "t", "id", &taxonomy, true, 0);
        let props = schema["properties"].as_object().expect("properties");

        for (name, expected_min, expected_max) in [
            ("ints", -17.0, 100.0),
            ("decs", -0.5, 1000.001),
            ("lats", -33.8688, 51.5074),
            ("years", 1999.0, 2024.0),
            ("sci", 1.23e-4, 5e6),
        ] {
            let prop = props.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(prop.get("minimum"), Some(&json!(expected_min)), "{name}");
            assert_eq!(prop.get("maximum"), Some(&json!(expected_max)), "{name}");
        }

        for (name, expected_min_len, expected_max_len) in [
            ("decs_grouped", 6, 8),
            ("decs_nan", 3, 3),
            ("ints_dirty", 1, 3),
            ("codes", 3, 3),
        ] {
            let prop = props.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(
                prop.get("minimum").is_none() && prop.get("maximum").is_none(),
                "{name} must fall back to string lengths: {prop}"
            );
            assert_eq!(prop.get("minLength"), Some(&json!(expected_min_len)));
            assert_eq!(prop.get("maxLength"), Some(&json!(expected_max_len)));
        }
    }
}
