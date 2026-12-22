//! Frictionless Data Package emitter (choice 0105, spec
//! 2026-06-24-frictionless-datapackage-profile-output ac-02 + ac-03).
//!
//! Emits a conformant Frictionless **Data Package** descriptor for a profiled
//! file: one Data Resource wrapping a Table Schema whose `type`/`format` come
//! from the authoritative `frictionless` map on each taxonomy definition (the
//! 244→16 fold FineType owns for the Meridian family). This is the standard
//! interoperable envelope alongside the existing `json-schema` output —
//! additive, never a replacement.
//!
//! Boundary (decision shared with arcform 0017): a Data Package *describes*, it
//! does not *execute* — the DuckDB `transform`/`broad_type`/`format_string` are
//! NOT emitted; they are recoverable from the label via the bundled taxonomy.
//!
//! - ac-02: the standard core `{name, type, format?, constraints?}`.
//! - ac-03: FineType richness as `x-finetype-*` custom properties (never fork
//!   the core spec). A descriptor stripped of all `x-` keys is a valid plain
//!   Data Package — the vendored v2.0 profile sets `additionalProperties: false`
//!   nowhere, so the extensions validate cleanly.

use crate::enum_domain::{detect_enum_domain, label_is_enum_keyword_eligible, EnumConfig};
use crate::{LabelPublication, PatternSource, Taxonomy};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// The Frictionless v2.0 Data Package profile this emitter targets.
pub const DATAPACKAGE_PROFILE: &str = "https://datapackage.org/profiles/2.0/datapackage.json";

/// Per-column input to the Data Package emitter. Carries the profile-derived
/// signals the shared [`crate::json_schema::TableSchemaColumn`] does not
/// (`confidence`, `locale`), so the json-schema surface stays untouched.
pub struct DatapackageColumn<'a> {
    /// Raw column header.
    pub name: &'a str,
    /// FineType label (e.g. `identity.person.email`) or `unknown`.
    pub label: &'a str,
    /// Observed column values (used for the closed-categorical `enum`
    /// constraint and the open `x-finetype-enum-domain`).
    pub values: &'a [String],
    /// Inference confidence (0..1), surfaced as `x-finetype-confidence`.
    ///
    /// **Ignored when `nominated`.** A declared type was not inferred, so there
    /// is no confidence to publish and a number here would read as one. The
    /// suppression is decided in this emitter rather than in each caller so
    /// every caller answers it the same way.
    pub confidence: Option<f32>,
    /// Detected locale for locale-specific types, surfaced as
    /// `x-finetype-locale`. `None` / `UNIVERSAL` is omitted.
    ///
    /// **Ignored when `nominated`.** A declared type was not inferred, so a
    /// locale detected against the discarded classifier label does not apply.
    /// Suppressed here for the same reason `confidence` is: a caller that
    /// passes an inferred locale alongside a nomination cannot publish it.
    pub locale: Option<&'a str>,
    /// Whether `label` was **declared** by the caller rather than inferred,
    /// surfaced as `x-finetype-nominated`. A reader that cannot tell a
    /// declaration from a guess has to treat both the same way, which is what
    /// the marker exists to prevent.
    pub nominated: bool,
    /// Tokens the caller counted as missing in this column and left out of
    /// `values`, such as `NA` in a date column. The field declares them, with
    /// the empty string, as its `missingValues`. Leave it empty when only empty
    /// cells are missing: that is the Table Schema default.
    pub missing_values: &'a [&'a str],
}

/// Resource-level metadata for the single Data Resource. Computed by the caller
/// (which holds the file path) so this crate stays free of filesystem/hashing
/// dependencies.
pub struct ResourceMeta {
    /// URL-usable resource/package identifier (slug of the file stem).
    pub name: String,
    /// POSIX path to the data, relative to the descriptor (the file basename).
    pub path: String,
    /// Format token, e.g. `csv`, `parquet`, `json`, `ndjson`.
    pub format: String,
    /// IANA media type, e.g. `text/csv`.
    pub mediatype: String,
    /// Character encoding (`utf-8`) for text formats; `None` for binary
    /// formats like Parquet, where Frictionless `encoding` does not apply.
    pub encoding: Option<String>,
    /// File size in bytes.
    pub bytes: u64,
    /// `sha256:<hex>` content hash.
    pub hash: String,
    /// ISO-8601 descriptor-creation timestamp (package level).
    pub created: String,
}

impl ResourceMeta {
    /// Build resource metadata for a file on disk (`content` is its raw bytes,
    /// already read by the caller): format/mediatype from the extension, sha256
    /// hash + size from the bytes, `encoding` for text formats, `created` = now.
    pub fn for_path(path: &std::path::Path, content: &[u8]) -> Self {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("table");
        let name = slugify(stem);
        let rel = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("data")
            .to_string();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let (format, mediatype, text) = format_for_ext(&ext);
        Self::assemble(name, rel, format, mediatype, text, content)
    }

    fn assemble(
        name: String,
        path: String,
        format: String,
        mediatype: &str,
        text: bool,
        content: &[u8],
    ) -> Self {
        use sha2::{Digest, Sha256};
        ResourceMeta {
            name,
            path,
            format,
            mediatype: mediatype.to_string(),
            encoding: text.then(|| "utf-8".to_string()),
            bytes: content.len() as u64,
            hash: format!("sha256:{:x}", Sha256::digest(content)),
            created: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        }
    }
}

/// (format token, mediatype, is-text). Text formats carry `encoding`.
fn format_for_ext(ext: &str) -> (String, &'static str, bool) {
    match ext {
        "csv" | "" => ("csv".into(), "text/csv", true),
        "tsv" => ("tsv".into(), "text/tab-separated-values", true),
        "parquet" => ("parquet".into(), "application/vnd.apache.parquet", false),
        "ndjson" | "jsonl" => ("ndjson".into(), "application/x-ndjson", true),
        "json" => ("json".into(), "application/json", true),
        other => (other.to_string(), "application/octet-stream", false),
    }
}

/// Slug a file stem into a Frictionless-legal name: lowercase, keeping only
/// `[a-z0-9._-]`, other chars → `-`.
fn slugify(s: &str) -> String {
    let slug: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "resource".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Emit a Frictionless Data Package descriptor for one profiled file.
///
/// `enum_threshold` gates the closed-categorical `enum` constraint (0 to
/// suppress). The caller chooses pretty-printing and output destination.
pub fn emit_datapackage(
    cols: &[DatapackageColumn<'_>],
    resource: &ResourceMeta,
    taxonomy: &Taxonomy,
    enum_threshold: usize,
) -> Value {
    let fields: Vec<Value> = cols
        .iter()
        .map(|col| field_object(col, taxonomy, enum_threshold))
        .collect();

    let mut resource_obj = Map::new();
    resource_obj.insert("name".into(), json!(resource.name));
    resource_obj.insert("path".into(), json!(resource.path));
    resource_obj.insert("format".into(), json!(resource.format));
    resource_obj.insert("mediatype".into(), json!(resource.mediatype));
    if let Some(encoding) = &resource.encoding {
        resource_obj.insert("encoding".into(), json!(encoding));
    }
    resource_obj.insert("bytes".into(), json!(resource.bytes));
    resource_obj.insert("hash".into(), json!(resource.hash));
    resource_obj.insert("schema".into(), json!({ "fields": Value::Array(fields) }));

    json!({
        "$schema": DATAPACKAGE_PROFILE,
        "name": resource.name,
        "created": resource.created,
        "resources": [Value::Object(resource_obj)],
    })
}

/// Adjust a datetime field's Frictionless `type` and `format` for leaves that
/// carry a Python-strptime-compatible `format_string_alt` (such as
/// `datetime.timestamp.dmy_dash_24h`):
/// - Pure primary columns keep `type: "datetime"` and `published.format`.
/// - Pure alternate columns keep `type: "datetime"` and emit `format_string_alt`.
/// - Columns that mix both precisions cannot be parsed by any single `strptime`
///   string (and `format: any` would hand day-first values to month-first
///   `dateutil` parsing), so they fall back to `type: "string"` with no `format`
///   and the fitted `pattern` routed into `constraints`.
fn resolve_datetime_publication(
    published: &mut crate::taxonomy::LabelPublication,
    def: Option<&crate::taxonomy::Definition>,
    values: &[String],
) {
    let Some(primary) = published.format.as_deref() else {
        return;
    };
    if published.ftype != "datetime" || primary == "any" || primary == "default" {
        return;
    }
    let Some(alt) = def.and_then(|d| d.format_string_alt.as_deref()) else {
        return;
    };
    // Skip DuckDB-only / non-Python strptime directives (`%g`, `%-...`).
    if alt.contains("%g") || alt.contains("%-") {
        return;
    }
    let present: Vec<&str> = values
        .iter()
        .map(|v| crate::fast_path::trim_sample(v))
        .filter(|v| !v.is_empty())
        .collect();
    if present.is_empty() {
        return;
    }
    let mut only_primary = 0usize;
    let mut only_alt = 0usize;
    for v in &present {
        let p = crate::validation_veto::parses_under(v, primary);
        let a = crate::validation_veto::parses_under(v, alt);
        match (p, a) {
            (true, false) => only_primary += 1,
            (false, true) => only_alt += 1,
            _ => {}
        }
    }
    if only_alt == 0 {
        // Primary format already covers every value that either format parses
        // (including overlapping formats such as rfc_3339 `%z` accepting `Z`).
        return;
    }
    if only_primary == 0 {
        published.format = Some(alt.to_string());
    } else {
        // Genuinely mixed column: some values parse only under primary and
        // others only under alt, so no single strptime string parses every row.
        // Fall back to `string` and re-route constraints under string vocabulary
        // so the fitted `pattern` lives in `constraints` and every row validates.
        published.ftype = "string".to_string();
        published.format = None;
        if let Some(vocabulary) = crate::frictionless_vocabulary::constraint_vocabulary("string") {
            let mut all = Map::new();
            all.append(&mut published.constraints);
            all.append(&mut published.unsupported_constraints);
            for (keyword, value) in all {
                if vocabulary.contains(&keyword.as_str()) {
                    published.constraints.insert(keyword, value);
                } else {
                    published.unsupported_constraints.insert(keyword, value);
                }
            }
        }
    }
}

/// Build one Table Schema field: `{name, type, format?, constraints?}` plus the
/// `x-finetype-*` custom properties (ac-03).
fn field_object(col: &DatapackageColumn<'_>, taxonomy: &Taxonomy, enum_threshold: usize) -> Value {
    let def = taxonomy.get(col.label);

    let mut field = Map::new();
    field.insert("name".into(), json!(col.name));

    // The published `pattern` is fitted to the values observed in THIS column,
    // not taken from the type. A correct label whose column carries legitimate
    // variants the type's canonical pattern rejects would otherwise ship a
    // constraint the data violates.
    let fit = def
        .and_then(|d| d.validation.as_ref())
        .and_then(|v| v.fit_pattern(col.values));

    // ── ac-02 core: type, format and the type's own constraints, all from the
    // one function in `finetype-core` that decides what a label publishes. A
    // nomination reaches this emitter as a label and nothing else, so it takes
    // exactly this route and there is no second constraint path to bypass it.
    let mut published = taxonomy.publication_for(
        col.label,
        PatternSource::Observed(fit.as_ref().and_then(|f| f.published())),
    );
    resolve_datetime_publication(&mut published, def, col.values);
    let ftype = published.ftype.as_str();
    field.insert("type".into(), json!(ftype));
    if let Some(fmt) = &published.format {
        field.insert("format".into(), json!(fmt));
    }

    // `values` leaves these tokens out, so the type and constraints below do not
    // allow for them and a reader has to be told. A field's own list replaces
    // the default rather than adding to it, hence the empty string.
    if !col.missing_values.is_empty() {
        let mut tokens = vec![""];
        tokens.extend(col.missing_values);
        field.insert("missingValues".into(), json!(tokens));
    }

    // A boolean whose values are not the spec's defaults declares its own.
    if ftype == "boolean" {
        if let Some(t) = &published.true_values {
            field.insert("trueValues".into(), json!(t));
        }
        if let Some(f) = &published.false_values {
            field.insert("falseValues".into(), json!(f));
        }
    }

    let FieldConstraints { kept, off_type } =
        constraints_for(col.label, col.values, published, enum_threshold);
    if !kept.is_empty() {
        field.insert("constraints".into(), Value::Object(kept));
    }

    // ── ac-03 custom properties (lossless carriers the fold drops) ──
    field.insert("x-finetype-label".into(), json!(col.label));
    // How the type's values are shown, copied verbatim; absent when the type
    // has no block.
    if let Some(d) = def.and_then(|d| d.display.as_ref()) {
        field.insert(
            "x-finetype-display".into(),
            serde_json::to_value(d).expect("DisplayBlock serialises"),
        );
    }
    // Constraints the type's own validation states but v2 has no place for on
    // THIS declared type. Kept beside the field rather than dropped: a
    // `datetime.date.iso` column really does match that pattern and really is
    // ten characters long, and a reader may already be using it.
    if !off_type.is_empty() {
        field.insert(
            "x-finetype-unsupported-constraints".into(),
            Value::Object(off_type),
        );
    }
    // A widened or dropped pattern is stated rather than done silently: the
    // consumer can see which rule the type would have imposed and that the
    // column's own values are why it did not survive verbatim.
    if let Some(fit) = &fit {
        if let Some(outcome) = fit.outcome() {
            field.insert(
                "x-finetype-pattern-fit".into(),
                json!({ "outcome": outcome, "canonical": fit.canonical() }),
            );
        }
    }
    // A declared type is marked as one, and publishes no confidence: the
    // classifier's answer for a nominated column is discarded, and a number
    // here would be a claim about a guess nobody made.
    if col.nominated {
        field.insert("x-finetype-nominated".into(), json!(true));
    } else if let Some(conf) = col.confidence {
        field.insert(
            "x-finetype-confidence".into(),
            json!((conf as f64 * 10000.0).round() / 10000.0),
        );
    }
    if def.and_then(|d| d.pii).unwrap_or(false) {
        field.insert("x-finetype-pii".into(), json!(true));
    }
    if !col.nominated {
        if let Some(loc) = col.locale {
            if !loc.is_empty() && loc != "UNIVERSAL" {
                field.insert("x-finetype-locale".into(), json!(loc));
            }
        }
    }
    // The OPEN observed domain — distinct from the constraining `enum`.
    if let Some(ed) = detect_enum_domain(col.label, col.values, &EnumConfig::default()) {
        field.insert(
            "x-finetype-enum-domain".into(),
            json!({
                "open": ed.open,
                "distinct": ed.distinct,
                "rows": ed.rows,
                "cohesion": (ed.cohesion * 1000.0).round() / 1000.0,
                "domain": ed.domain,
            }),
        );
    }

    Value::Object(field)
}

/// A field's `constraints`, split by whether Data Package v2 has a place for
/// each keyword on the field's **declared type**.
struct FieldConstraints {
    /// Goes into `constraints`.
    kept: Map<String, Value>,
    /// Goes into `x-finetype-unsupported-constraints`.
    off_type: Map<String, Value>,
}

/// A field's `constraints`, split as [`crate::Taxonomy::publication_for`]
/// splits them, plus the one keyword that is a fact about THIS column rather
/// than about its label: the closed-categorical `enum`.
///
/// Everything type-derived — `pattern`/`minLength`/`maxLength`/`minimum`/
/// `maximum`, and which of them the declared type has a place for — is decided
/// in `finetype-core`, because dovetail's emitter asks the same question and
/// must get the same answer. What is left here is the observed `enum`, which
/// needs the column's values and so cannot be answered from a label alone.
///
/// `enum` is legal beside every one of the profile's fifteen types, so adding
/// it after the split is the same answer as adding it before.
fn constraints_for(
    label: &str,
    values: &[String],
    published: LabelPublication,
    enum_threshold: usize,
) -> FieldConstraints {
    let LabelPublication {
        ftype,
        constraints: mut kept,
        unsupported_constraints: off_type,
        ..
    } = published;

    // Closed-categorical enum: same eligibility gate as the json-schema emitter,
    // but only on `string` fields — an observed-value enum (raw strings) is only
    // type-consistent there; on a boolean field the profile's field `oneOf`
    // rightly rejects a string enum.
    if ftype == "string"
        && enum_threshold > 0
        && !values.is_empty()
        && label_is_enum_keyword_eligible(label)
    {
        let unique: BTreeSet<&str> = values.iter().map(|s| s.as_str()).collect();
        if unique.len() <= enum_threshold {
            let mut vals: Vec<&str> = unique.into_iter().collect();
            vals.sort();
            kept.insert("enum".into(), json!(vals));
        }
    }

    FieldConstraints { kept, off_type }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Taxonomy;

    fn test_taxonomy() -> Taxonomy {
        // A string/email with validation + pii, and a bare date/pattern.
        Taxonomy::from_yaml(
            r#"
representation.text.plain_text:
  broad_type: VARCHAR
  frictionless:
    type: string
  validation:
    type: string
    minLength: 1
    maxLength: 65536
identity.person.email:
  broad_type: VARCHAR
  pii: true
  frictionless:
    type: string
    format: email
  validation:
    type: string
    pattern: "^.+@.+$"
    minLength: 5
    maxLength: 254
datetime.date.dmy_slash:
  broad_type: DATE
  frictionless:
    type: date
    format: "%d/%m/%Y"
geography.location.country_code:
  broad_type: VARCHAR
  frictionless:
    type: string
  validation:
    type: string
    pattern: "^[A-Z]{2}$"
datetime.date.iso:
  broad_type: DATE
  frictionless:
    type: date
    format: "%Y-%m-%d"
  validation:
    type: string
    pattern: '^\d{4}-\d{2}-\d{2}$'
    minLength: 10
    maxLength: 10
representation.numeric.integer_number:
  broad_type: BIGINT
  frictionless:
    type: integer
  validation:
    type: string
    pattern: '^-?\d+$'
    minimum: 0
test.display.shown:
  broad_type: DOUBLE
  display:
    number: "d"
  frictionless:
    type: number
"#,
        )
        .expect("test taxonomy parses")
    }

    /// One column, emitted, with the values it was profiled from.
    fn field_for(label: &str, values: &[&str]) -> Value {
        let owned: Vec<String> = values.iter().map(|s| s.to_string()).collect();
        let cols = vec![DatapackageColumn {
            name: "col",
            label,
            values: &owned,
            confidence: Some(0.9),
            locale: None,
            nominated: false,
            missing_values: &[],
        }];
        let dp = emit_datapackage(&cols, &meta(), &test_taxonomy(), 32);
        dp["resources"][0]["schema"]["fields"][0].clone()
    }

    #[test]
    fn field_carries_display_block() {
        let shown = field_for("test.display.shown", &["1"]);
        assert_eq!(shown["x-finetype-display"], json!({"number": "d"}));
        let bare = field_for("representation.numeric.integer_number", &["1"]);
        assert!(bare.get("x-finetype-display").is_none());
    }

    fn meta() -> ResourceMeta {
        ResourceMeta {
            name: "sample".into(),
            path: "sample.csv".into(),
            format: "csv".into(),
            mediatype: "text/csv".into(),
            encoding: Some("utf-8".into()),
            bytes: 42,
            hash: "sha256:deadbeef".into(),
            created: "2026-06-24T00:00:00Z".into(),
        }
    }

    #[test]
    fn emits_core_shape_and_custom_properties() {
        let tax = test_taxonomy();
        let cols = vec![
            DatapackageColumn {
                name: "email",
                label: "identity.person.email",
                values: &[],
                confidence: Some(0.875), // exactly representable → stable rounding
                locale: None,
                nominated: false,
                missing_values: &[],
            },
            DatapackageColumn {
                name: "d",
                label: "datetime.date.dmy_slash",
                values: &[],
                confidence: Some(0.5),
                locale: Some("UNIVERSAL"), // sentinel → omitted
                nominated: false,
                missing_values: &[],
            },
            DatapackageColumn {
                name: "mystery",
                label: "unknown",
                values: &[],
                confidence: None,
                locale: None,
                nominated: false,
                missing_values: &[],
            },
        ];
        let dp = emit_datapackage(&cols, &meta(), &tax, 32);

        assert_eq!(dp["$schema"], json!(DATAPACKAGE_PROFILE));
        let res = &dp["resources"][0];
        assert_eq!(res["format"], json!("csv"));
        assert_eq!(res["hash"], json!("sha256:deadbeef"));
        let fields = res["schema"]["fields"].as_array().unwrap();
        assert_eq!(fields.len(), 3);

        // email: ac-02 core + ac-03 props (label, confidence rounded, pii).
        assert_eq!(fields[0]["type"], json!("string"));
        assert_eq!(fields[0]["format"], json!("email"));
        assert_eq!(fields[0]["constraints"]["minLength"], json!(5));
        assert_eq!(
            fields[0]["x-finetype-label"],
            json!("identity.person.email")
        );
        assert_eq!(fields[0]["x-finetype-confidence"], json!(0.875));
        assert_eq!(fields[0]["x-finetype-pii"], json!(true));

        // date: no validation → no constraints; non-pii → no x-finetype-pii;
        // UNIVERSAL locale sentinel omitted.
        assert_eq!(fields[1]["type"], json!("date"));
        assert_eq!(fields[1]["format"], json!("%d/%m/%Y"));
        assert!(fields[1].get("constraints").is_none());
        assert!(fields[1].get("x-finetype-pii").is_none());
        assert!(fields[1].get("x-finetype-locale").is_none());

        // unknown: string, no format/constraints, but label still carried.
        assert_eq!(fields[2]["type"], json!("string"));
        assert!(fields[2].get("format").is_none());
        assert_eq!(fields[2]["x-finetype-label"], json!("unknown"));
        assert!(fields[2].get("x-finetype-confidence").is_none());
    }

    #[test]
    fn for_path_emits_relative_basename() {
        // v2.0 rejects an absolute resource.path (also ../, ~, scheme). The
        // emitter must reduce an absolute source path to the descriptor-relative
        // basename. (Found downstream: dovetail emitted the absolute path and
        // every fixture failed 2.0 conformance.)
        let m = ResourceMeta::for_path(std::path::Path::new("/abs/dir/data.csv"), b"x");
        assert_eq!(m.path, "data.csv");
        assert!(!m.path.starts_with('/'));
        assert!(!m.path.contains(".."));
        assert!(!m.path.contains(':'));
        assert_eq!(m.name, "data");
        assert_eq!(m.format, "csv");
    }

    #[test]
    fn omits_encoding_when_none() {
        let tax = test_taxonomy();
        let mut m = meta();
        m.encoding = None;
        let cols = vec![DatapackageColumn {
            name: "email",
            label: "identity.person.email",
            values: &[],
            confidence: None,
            locale: None,
            nominated: false,
            missing_values: &[],
        }];
        let dp = emit_datapackage(&cols, &m, &tax, 32);
        assert!(dp["resources"][0].get("encoding").is_none());
    }

    #[test]
    fn a_column_matching_its_type_publishes_the_canonical_pattern() {
        let field = field_for("geography.location.country_code", &["US", "FR", "JP"]);
        assert_eq!(field["constraints"]["pattern"], json!("^[A-Z]{2}$"));
        assert!(field.get("x-finetype-pattern-fit").is_none());
    }

    #[test]
    fn a_column_with_a_few_extra_shapes_publishes_a_widened_pattern() {
        // The label is right — this is a country-code column — and a minority of
        // its values are subdivision codes. The emitted rule admits both.
        let field = field_for(
            "geography.location.country_code",
            &["US", "FR", "US-DE", "US-CA", "CA-ON"],
        );
        assert_eq!(
            field["constraints"]["pattern"],
            json!("^[A-Z]{2}$|^[A-Z]{2}-[A-Z]{2}$")
        );
        assert_eq!(
            field["x-finetype-pattern-fit"],
            json!({ "outcome": "widened", "canonical": "^[A-Z]{2}$" })
        );
        // The label is untouched: widening a constraint is not re-typing.
        assert_eq!(
            field["x-finetype-label"],
            json!("geography.location.country_code")
        );
    }

    #[test]
    fn a_column_too_varied_to_enumerate_publishes_no_pattern() {
        let field = field_for(
            "geography.location.country_code",
            &[
                "United States",
                "France",
                "Japan",
                "The Netherlands",
                "Cote d'Ivoire",
            ],
        );
        assert!(
            field
                .get("constraints")
                .and_then(|c| c.get("pattern"))
                .is_none(),
            "expected no pattern, got {}",
            field["constraints"]
        );
        assert_eq!(
            field["x-finetype-pattern-fit"],
            json!({ "outcome": "omitted", "canonical": "^[A-Z]{2}$" })
        );
    }

    #[test]
    fn stripping_x_keys_leaves_valid_core() {
        // ac-03 invariant: a descriptor with all x- keys removed is still the
        // standard core (type present on every field).
        let tax = test_taxonomy();
        let cols = vec![DatapackageColumn {
            name: "email",
            label: "identity.person.email",
            values: &[],
            confidence: Some(0.9),
            locale: None,
            nominated: false,
            missing_values: &[],
        }];
        let dp = emit_datapackage(&cols, &meta(), &tax, 32);
        let field = &dp["resources"][0]["schema"]["fields"][0];
        let obj = field.as_object().unwrap();
        let core: Vec<_> = obj.keys().filter(|k| !k.starts_with("x-")).collect();
        assert!(core.contains(&&"name".to_string()));
        assert!(core.contains(&&"type".to_string()));
    }

    #[test]
    fn a_date_field_carries_its_off_type_constraints_beside_it() {
        // `datetime.date.iso` states a pattern and a fixed length, and all three
        // are true of the column. v2's `date` branch has a place for none of
        // them, and `frictionless==5.19.0` refuses the package over each one
        // ("constraint \"maxLength\" is not supported by type \"date\"").
        let field = field_for("datetime.date.iso", &["2026-08-28", "1999-01-01"]);
        assert_eq!(field["type"], json!("date"));
        assert!(
            field.get("constraints").is_none(),
            "nothing in this label's validation is legal on a v2 `date`, so the \
             field should carry no `constraints` at all: {field}"
        );

        // Filtered, not dropped: every keyword is readable beside the field.
        let off = &field["x-finetype-unsupported-constraints"];
        assert_eq!(off["pattern"], json!(r"^\d{4}-\d{2}-\d{2}$"));
        assert_eq!(off["minLength"], json!(10));
        assert_eq!(off["maxLength"], json!(10));
        assert_eq!(
            off.as_object().map(|o| o.len()),
            Some(3),
            "exactly the three keywords the type has no place for"
        );
    }

    #[test]
    fn an_integer_field_keeps_minimum_and_sheds_pattern() {
        // The routing is per keyword, not per field: `minimum` IS in v2's
        // `integer` vocabulary and stays; `pattern` is not and moves.
        let field = field_for("representation.numeric.integer_number", &["42", "7"]);
        assert_eq!(field["type"], json!("integer"));
        assert_eq!(field["constraints"]["minimum"], json!(0.0));
        assert!(
            field["constraints"].get("pattern").is_none(),
            "a v2 `integer` field may not carry `pattern`: {field}"
        );
        assert_eq!(
            field["x-finetype-unsupported-constraints"]["pattern"],
            json!(r"^-?\d+$")
        );
    }

    #[test]
    fn a_string_field_is_untouched_by_the_routing() {
        // The vocabulary is per type, so the type that owns `pattern`,
        // `minLength` and `maxLength` keeps all three in `constraints` and gains
        // no custom key.
        let field = field_for("identity.person.email", &["a@b.com"]);
        assert_eq!(field["type"], json!("string"));
        assert_eq!(field["constraints"]["pattern"], json!("^.+@.+$"));
        assert_eq!(field["constraints"]["minLength"], json!(5));
        assert_eq!(field["constraints"]["maxLength"], json!(254));
        assert!(field.get("x-finetype-unsupported-constraints").is_none());
    }

    #[test]
    fn the_routing_loses_no_keyword() {
        // The two halves partition: whatever the emitter computed is in exactly
        // one of `constraints` and `x-finetype-unsupported-constraints`.
        for (label, values) in [
            ("datetime.date.iso", &["2026-08-28"][..]),
            ("representation.numeric.integer_number", &["42"][..]),
            ("identity.person.email", &["a@b.com"][..]),
        ] {
            let field = field_for(label, values);
            let kept: BTreeSet<String> = field
                .get("constraints")
                .and_then(|c| c.as_object())
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default();
            let off: BTreeSet<String> = field
                .get("x-finetype-unsupported-constraints")
                .and_then(|c| c.as_object())
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default();
            assert!(
                kept.is_disjoint(&off),
                "{label}: a keyword appears on both sides"
            );

            let def = test_taxonomy()
                .get(label)
                .cloned()
                .expect("label in fixture");
            let v = def
                .validation
                .as_ref()
                .expect("fixture labels all validate");
            let mut expected: BTreeSet<String> = BTreeSet::new();
            if v.pattern.is_some() {
                expected.insert("pattern".into());
            }
            if v.min_length.is_some() {
                expected.insert("minLength".into());
            }
            if v.max_length.is_some() {
                expected.insert("maxLength".into());
            }
            if v.minimum.is_some() {
                expected.insert("minimum".into());
            }
            if v.maximum.is_some() {
                expected.insert("maximum".into());
            }
            let seen: BTreeSet<String> = kept.union(&off).cloned().collect();
            assert_eq!(
                seen, expected,
                "{label}: the routing must move every keyword, not lose one"
            );
        }
    }
    // ── Nomination ───────────────────────────────────────────────────────────
    //
    // A nomination reaches this emitter as a LABEL and a flag, and nothing
    // else. There is no second constraint path for it, which is why the two
    // tests below can pin what a nominated field publishes by building the
    // column directly.

    #[test]
    fn a_nominated_field_publishes_its_taxonomy_bounds_and_no_confidence() {
        let taxonomy = test_taxonomy();
        let values: Vec<String> = (0..4)
            .map(|i| format!("row {i} of registry prose"))
            .collect();
        let cols = vec![DatapackageColumn {
            name: "corpus",
            label: "representation.text.plain_text",
            values: &values,
            // Deliberately Some: the emitter, not the caller, decides that a
            // declared type publishes no confidence and no inferred locale. A
            // caller that forgets must not be able to publish either.
            confidence: Some(0.42),
            locale: Some("EN_US"),
            nominated: true,
            missing_values: &[],
        }];
        let descriptor = emit_datapackage(&cols, &meta(), &taxonomy, 32);
        let field = &descriptor["resources"][0]["schema"]["fields"][0];

        assert_eq!(field["type"], "string");
        assert_eq!(field["x-finetype-label"], "representation.text.plain_text");
        assert_eq!(field["x-finetype-nominated"], true);
        assert_eq!(field["constraints"]["minLength"], 1);
        assert_eq!(field["constraints"]["maxLength"], 65536);
        assert!(
            field.get("x-finetype-confidence").is_none(),
            "a declared type published a confidence: {field}"
        );
        assert!(
            field.get("x-finetype-locale").is_none(),
            "a declared type published an inferred locale: {field}"
        );
    }

    #[test]
    fn an_inferred_field_still_publishes_its_locale_while_a_nominated_one_drops_it() {
        let taxonomy = test_taxonomy();
        let values: Vec<String> = vec!["10001".into(), "90210".into()];

        let inferred = emit_datapackage(
            &[DatapackageColumn {
                name: "sitc",
                label: "representation.text.plain_text",
                values: &values,
                confidence: Some(0.95),
                locale: Some("EN_US"),
                nominated: false,
                missing_values: &[],
            }],
            &meta(),
            &taxonomy,
            32,
        );
        assert_eq!(
            inferred["resources"][0]["schema"]["fields"][0]["x-finetype-locale"],
            "EN_US"
        );

        let nominated = emit_datapackage(
            &[DatapackageColumn {
                name: "sitc",
                label: "representation.text.plain_text",
                values: &values,
                confidence: Some(0.95),
                locale: Some("EN_US"),
                nominated: true,
                missing_values: &[],
            }],
            &meta(),
            &taxonomy,
            32,
        );
        assert!(
            nominated["resources"][0]["schema"]["fields"][0]
                .get("x-finetype-locale")
                .is_none(),
            "a nominated field must carry no x-finetype-locale: {}",
            nominated["resources"][0]["schema"]["fields"][0]
        );
    }

    #[test]
    fn a_nominated_date_routes_its_off_type_constraints_exactly_as_an_inferred_one() {
        // AC4's pin, taken through the nomination path: `date` has no place for
        // `pattern`/`minLength`/`maxLength`, so a nominated date must carry no
        // `constraints` key at all and exactly three off-type keywords. A
        // second constraint path that bypassed the vocabulary filter would
        // show up here as a `constraints` object.
        let taxonomy = test_taxonomy();
        let values: Vec<String> = vec!["2026-01-01".into(), "2026-02-02".into()];
        let cols = vec![DatapackageColumn {
            name: "observed_on",
            label: "datetime.date.iso",
            values: &values,
            confidence: None,
            locale: None,
            nominated: true,
            missing_values: &[],
        }];
        let descriptor = emit_datapackage(&cols, &meta(), &taxonomy, 32);
        let field = &descriptor["resources"][0]["schema"]["fields"][0];

        assert_eq!(field["type"], "date");
        assert_eq!(field["x-finetype-nominated"], true);
        assert!(
            field.get("constraints").is_none(),
            "a nominated date carried a constraints object: {field}"
        );
        let off = field["x-finetype-unsupported-constraints"]
            .as_object()
            .expect("off-type carrier");
        assert_eq!(off.len(), 3, "off-type keywords: {off:?}");
        assert_eq!(off["pattern"], r"^\d{4}-\d{2}-\d{2}$");
        assert_eq!(off["minLength"], 10);
        assert_eq!(off["maxLength"], 10);
    }

    #[test]
    fn nominating_a_column_changes_nothing_outside_its_own_field() {
        // The same two columns, emitted once with the first nominated and once
        // without. Everything but that field's own object is byte-identical —
        // including the resource's bytes/hash/path and the second field.
        let taxonomy = test_taxonomy();
        let corpus: Vec<String> = vec!["some prose".into(), "more prose".into()];
        let dates: Vec<String> = vec!["2026-01-01".into(), "2026-02-02".into()];
        let build = |nominated: bool| {
            let cols = vec![
                DatapackageColumn {
                    name: "corpus",
                    label: "representation.text.plain_text",
                    values: &corpus,
                    confidence: Some(0.9),
                    locale: None,
                    nominated,
                    missing_values: &[],
                },
                DatapackageColumn {
                    name: "observed_on",
                    label: "datetime.date.iso",
                    values: &dates,
                    confidence: Some(0.9),
                    locale: None,
                    nominated: false,
                    missing_values: &[],
                },
            ];
            emit_datapackage(&cols, &meta(), &taxonomy, 32)
        };
        let mut with = build(true);
        let mut without = build(false);
        // `created` is `Utc::now()` at emit time, so two runs a microsecond
        // apart differ there with no nomination involved.
        assert!(with.get("created").is_some(), "created is emitted");
        with["created"] = serde_json::Value::Null;
        without["created"] = serde_json::Value::Null;

        let strip_first_field = |d: &mut Value| {
            d["resources"][0]["schema"]["fields"][0] = Value::Null;
        };
        let mut with_stripped = with.clone();
        let mut without_stripped = without.clone();
        strip_first_field(&mut with_stripped);
        strip_first_field(&mut without_stripped);
        assert_eq!(
            with_stripped, without_stripped,
            "nominating `corpus` changed something outside its own field"
        );
        assert_ne!(
            with["resources"][0]["schema"]["fields"][0],
            without["resources"][0]["schema"]["fields"][0],
            "nominating `corpus` changed nothing at all"
        );
    }

    fn live_taxonomy() -> Taxonomy {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../labels");
        Taxonomy::from_directory(dir).expect("load labels/")
    }

    #[test]
    fn dmy_dash_24h_publishes_day_first_format_matching_column_precision() {
        let taxonomy = live_taxonomy();
        let mins: Vec<String> = vec!["15-05-2024 16:00".into(), "05-03-2024 08:30".into()];
        let secs: Vec<String> = vec!["28-11-2024 07:29:32".into(), "05-03-2024 16:00:00".into()];
        let mixed: Vec<String> = vec!["15-05-2024 16:00".into(), "28-11-2024 07:29:32".into()];
        let cols = vec![
            DatapackageColumn {
                name: "minute_ts",
                label: "datetime.timestamp.dmy_dash_24h",
                values: &mins,
                confidence: Some(0.99),
                locale: None,
                nominated: false,
                missing_values: &[],
            },
            DatapackageColumn {
                name: "second_ts",
                label: "datetime.timestamp.dmy_dash_24h",
                values: &secs,
                confidence: Some(0.99),
                locale: None,
                nominated: false,
                missing_values: &[],
            },
            DatapackageColumn {
                name: "mixed_ts",
                label: "datetime.timestamp.dmy_dash_24h",
                values: &mixed,
                confidence: Some(0.99),
                locale: None,
                nominated: false,
                missing_values: &[],
            },
        ];
        let pkg = emit_datapackage(&cols, &meta(), &taxonomy, 32);
        let fields = pkg["resources"][0]["schema"]["fields"].as_array().unwrap();
        assert_eq!(fields[0]["type"], json!("datetime"));
        assert_eq!(fields[0]["format"], json!("%d-%m-%Y %H:%M"));
        assert_eq!(fields[1]["type"], json!("datetime"));
        assert_eq!(fields[1]["format"], json!("%d-%m-%Y %H:%M:%S"));
        // Mixed-precision column falls back to string + fitted pattern constraint
        // so neither precision is rejected and day/month order is never swapped.
        assert_eq!(fields[2]["type"], json!("string"));
        assert!(fields[2].get("format").is_none());
        assert!(fields[2]["constraints"]["pattern"].is_string());
        assert_eq!(
            fields[2]["x-finetype-label"],
            json!("datetime.timestamp.dmy_dash_24h")
        );
    }

    #[test]
    fn rfc_3339_z_stays_datetime_and_mixed_clf_falls_back_to_string() {
        let taxonomy = live_taxonomy();
        let all_z: Vec<String> = vec!["2024-03-15 10:30:00Z".into(), "2024-03-16 11:45:00Z".into()];
        let mixed_z: Vec<String> = vec![
            "2024-03-15 10:30:00Z".into(),
            "2024-03-16 11:45:00+00:00".into(),
        ];
        let mixed_clf: Vec<String> = vec![
            "10/Oct/2000:13:55:36 -0700".into(),
            "[10/Oct/2000:13:55:36 -0700]".into(),
        ];
        let cols = vec![
            DatapackageColumn {
                name: "rfc_z",
                label: "datetime.timestamp.rfc_3339",
                values: &all_z,
                confidence: Some(0.99),
                locale: None,
                nominated: false,
                missing_values: &[],
            },
            DatapackageColumn {
                name: "rfc_mixed",
                label: "datetime.timestamp.rfc_3339",
                values: &mixed_z,
                confidence: Some(0.99),
                locale: None,
                nominated: false,
                missing_values: &[],
            },
            DatapackageColumn {
                name: "clf_mixed",
                label: "datetime.timestamp.clf",
                values: &mixed_clf,
                confidence: Some(0.99),
                locale: None,
                nominated: false,
                missing_values: &[],
            },
        ];
        let pkg = emit_datapackage(&cols, &meta(), &taxonomy, 32);
        let fields = pkg["resources"][0]["schema"]["fields"].as_array().unwrap();
        assert_eq!(fields[0]["type"], json!("datetime"));
        assert_eq!(fields[0]["format"], json!("%Y-%m-%d %H:%M:%S%z"));
        assert_eq!(fields[1]["type"], json!("datetime"));
        assert_eq!(fields[1]["format"], json!("%Y-%m-%d %H:%M:%S%z"));
        assert_eq!(fields[2]["type"], json!("string"));
        assert!(fields[2].get("format").is_none());
    }
}
