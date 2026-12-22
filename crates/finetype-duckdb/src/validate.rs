//! `finetype_validate_text(value, schema)` -- per-cell validation against a JSON Schema fragment.
//!
//! Returns a [`ValueDetail`] (`valid`, `constraint`, `message`, `grade`, `note`); the `finetype_validate` table macro
//! calls it once per cell.

use finetype_core::missing::is_na;
use finetype_core::table_validator::na_is_missing_for_property;
use finetype_core::{Note, NotesMatcher, PropertyValidator, TableValidatorError};
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// The result of validating one value: the pass/fail verdict with its reason,
/// and the value's grade.
#[derive(Debug, PartialEq)]
pub struct ValueDetail {
    pub valid: bool,
    pub constraint: Option<String>,
    pub message: Option<String>,
    /// `conforms` | `noted` | `fails`; `None` for a skipped (null) value or an
    /// unconstrained column.
    pub grade: Option<&'static str>,
    /// `<kind>: <detail>` when the grade is `noted`.
    pub note: Option<String>,
}

impl ValueDetail {
    /// Valid with no grade: a skipped null value, or a column with no constraint.
    fn skipped() -> Self {
        Self {
            valid: true,
            constraint: None,
            message: None,
            grade: None,
            note: None,
        }
    }

    fn fails(constraint: String, message: String) -> Self {
        Self {
            valid: false,
            constraint: Some(constraint),
            message: Some(message),
            grade: Some("fails"),
            note: None,
        }
    }
}

/// `<kind snake_case>: <detail>`, the note column's text.
fn note_text(note: &Note) -> String {
    let kind = serde_json::to_value(note.kind)
        .ok()
        .and_then(|k| k.as_str().map(str::to_string))
        .unwrap_or_default();
    format!("{kind}: {}", note.detail)
}

struct CompiledReady {
    validator: PropertyValidator,
    notes: Option<NotesMatcher>,
    /// The schema's label is a number or date type, so `NA` is missing.
    na_is_missing: bool,
}

/// Compiled JSON Schema property checks and note matcher for one schema
/// fragment, cached across rows so repeated calls do not re-parse JSON or
/// recompile JSON Schema validators and regexes.
enum CompiledSchema {
    Ready(Box<CompiledReady>),
    Error(String),
}

#[cfg(test)]
thread_local! {
    static TEST_SCHEMA_COMPILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl CompiledSchema {
    fn compile(schema_str: &str) -> Self {
        #[cfg(test)]
        TEST_SCHEMA_COMPILES.with(|n| n.set(n.get() + 1));

        let schema_json = match serde_json::from_str::<JsonValue>(schema_str) {
            Ok(v) => v,
            Err(e) => return Self::Error(format!("schema error: {e}")),
        };
        let notes = match NotesMatcher::from_schema_property(&schema_json) {
            Ok(m) => m,
            Err(e) => return Self::Error(format!("schema error: {e}")),
        };
        let validator = match PropertyValidator::compile(&schema_json) {
            Ok(v) => v,
            Err(e) => {
                let detail = match e {
                    TableValidatorError::SchemaCompilation { detail, .. } => detail,
                    other => other.to_string(),
                };
                return Self::Error(format!("schema error: {detail}"));
            }
        };
        Self::Ready(Box::new(CompiledReady {
            validator,
            notes,
            na_is_missing: na_is_missing_for_property(&schema_json),
        }))
    }

    fn evaluate(&self, val: &str) -> ValueDetail {
        match self {
            Self::Error(message) => ValueDetail::fails("schema".to_string(), message.clone()),
            Self::Ready(ready) => {
                if ready.na_is_missing && is_na(val) {
                    return ValueDetail::skipped();
                }
                let check = ready.validator.check(val);
                if !check.valid {
                    return ValueDetail::fails(
                        check.constraint.unwrap_or_else(|| "other".to_string()),
                        check.message.unwrap_or_default(),
                    );
                }
                let note = ready.notes.as_ref().and_then(|m| m.note(val));
                ValueDetail {
                    valid: true,
                    constraint: None,
                    message: None,
                    grade: Some(if note.is_some() { "noted" } else { "conforms" }),
                    note: note.as_ref().map(note_text),
                }
            }
        }
    }
}

/// Bounded process-wide LRU cache of compiled schema fragments keyed by
/// trimmed schema JSON text. 512 entries hold wide multi-column tables and the
/// full taxonomy without unbounded memory growth.
const SCHEMA_CACHE_CAPACITY: usize = 512;

struct SchemaLruCache {
    capacity: usize,
    clock: u64,
    entries: HashMap<String, (u64, Arc<CompiledSchema>)>,
}

impl SchemaLruCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get(&mut self, key: &str) -> Option<Arc<CompiledSchema>> {
        let tick = self.next_tick();
        if let Some((last_used, value)) = self.entries.get_mut(key) {
            *last_used = tick;
            Some(Arc::clone(value))
        } else {
            None
        }
    }

    fn insert(&mut self, key: String, value: Arc<CompiledSchema>) -> Arc<CompiledSchema> {
        if self.capacity == 0 {
            return value;
        }
        let tick = self.next_tick();
        if let Some((last_used, existing)) = self.entries.get_mut(&key) {
            *last_used = tick;
            return Arc::clone(existing);
        }
        if self.entries.len() >= self.capacity {
            if let Some(evict_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&evict_key);
            }
        }
        self.entries.insert(key, (tick, Arc::clone(&value)));
        value
    }
}

static SCHEMA_CACHE: OnceLock<Mutex<SchemaLruCache>> = OnceLock::new();

fn cached_schema(schema_str: &str) -> Arc<CompiledSchema> {
    let cache = SCHEMA_CACHE.get_or_init(|| Mutex::new(SchemaLruCache::new(SCHEMA_CACHE_CAPACITY)));
    if let Some(hit) = cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(schema_str)
    {
        return hit;
    }
    // Compile outside the lock so concurrent DuckDB workers do not block on
    // regex compilation for other columns.
    let compiled = Arc::new(CompiledSchema::compile(schema_str));
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(schema_str.to_owned(), compiled)
}

/// CLI null-value skip: None, empty, ASCII whitespace, or `"null"` (any case)
/// is skipped rather than validated. NBSP and other Unicode whitespace are
/// data and are validated.
fn non_null_value(value: Option<&str>) -> Option<&str> {
    let s = value?;
    let t = finetype_core::fast_path::trim_sample(s);
    if t.is_empty() || t.eq_ignore_ascii_case("null") {
        None
    } else {
        Some(s)
    }
}

/// No-constraint schema check: None, empty, `"null"`, or not starting with `{`
/// imposes no constraint. Returns the trimmed schema string otherwise.
fn constrained_schema(schema: Option<&str>) -> Option<&str> {
    let t = schema?.trim();
    if t.is_empty() || !t.starts_with('{') || t.eq_ignore_ascii_case("null") {
        None
    } else {
        Some(t)
    }
}

/// Per-chunk local cache sitting in front of the process-wide schema cache so
/// `validate_text` avoids mutex acquisitions on repeated schemas within a
/// DuckDB vector chunk (both single-column chunks and multi-column UNPIVOT
/// chunks).
#[derive(Default)]
pub struct ChunkValidator<'a> {
    last: Option<(&'a str, Arc<CompiledSchema>)>,
    seen: HashMap<&'a str, Arc<CompiledSchema>>,
}

impl<'a> ChunkValidator<'a> {
    pub fn new() -> Self {
        Self {
            last: None,
            seen: HashMap::new(),
        }
    }

    pub fn validate(&mut self, value: Option<&str>, schema: Option<&'a str>) -> ValueDetail {
        let Some(val) = non_null_value(value) else {
            return ValueDetail::skipped();
        };
        let Some(schema_str) = constrained_schema(schema) else {
            return ValueDetail::skipped();
        };

        if let Some((last_key, ref compiled)) = self.last {
            if last_key == schema_str {
                return compiled.evaluate(val);
            }
        }

        if let Some(compiled) = self.seen.get(schema_str) {
            return compiled.evaluate(val);
        }

        let compiled = cached_schema(schema_str);
        if self.last.is_none() && self.seen.is_empty() {
            self.last = Some((schema_str, Arc::clone(&compiled)));
        } else {
            if let Some((prev_key, prev_val)) = self.last.take() {
                self.seen.insert(prev_key, prev_val);
            }
            self.seen.insert(schema_str, Arc::clone(&compiled));
        }
        compiled.evaluate(val)
    }
}

/// Detailed single-value validation for `finetype_validate_text`.
///
/// Returns a [`ValueDetail`] mirroring the CLI `RejectRecord` shape (see
/// `finetype_core::table_validator`) plus the value's grade:
///   - `valid` - true if the value passes (or is null-skipped, or carries no
///     constraint).
///   - `constraint` - canonical token of the first failed constraint
///     (`pattern` | `min_length` | `max_length` | `enum` | `type` |
///     `required` | `checksum` | `other`), or `None` when valid.
///   - `message` - the human-readable reason for the first failed constraint, or `None` when valid.
///
/// Scope: `valid` and `grade` reflect the fragment's JSON Schema keywords, its
/// enum matched case-insensitively, the check digit of the taxonomy leaf named
/// by `x-finetype-label` (token `checksum`), and its note extensions
/// (`x-finetype-canonical`, `x-finetype-historic`): the per-value check
/// `finetype validate` applies (`finetype_core::PropertyValidator`).
///
///   - `grade` / `note` - `conforms`, or `noted` with the note the fragment's
///     `x-finetype-canonical` / `x-finetype-historic` extensions give the value
///     (the same matcher `finetype validate` uses), or `fails`.
///
/// Null semantics match `finetype validate`: a value that is empty, only space /
/// tab / CR / LF, or `"null"` (case-insensitive) is *skipped*, not rejected ->
/// `(true, ...)`. NBSP or other Unicode whitespace is data and is validated.
/// `"NA"` is skipped too when the fragment's `x-finetype-label` is a number or
/// date type. One value cannot show that a column of digit codes holds only
/// numbers, so the `finetype_validate` macro makes that check itself.
/// A null / empty / non-object schema means "no constraint for this column"
/// (e.g. a column absent from `$.properties`) -> `(true, ...)`, so the table macro
/// reports zero rejects for unconstrained columns rather than rejecting every
/// row.
#[cfg(test)]
pub fn validate_value_detail(value: Option<&str>, schema: Option<&str>) -> ValueDetail {
    let Some(val) = non_null_value(value) else {
        return ValueDetail::skipped();
    };
    let Some(schema_str) = constrained_schema(schema) else {
        return ValueDetail::skipped();
    };
    cached_schema(schema_str).evaluate(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A schema that looks like an object but does not parse is REJECTED with
    /// the `schema` token, not skipped as unconstrained. The two are one
    /// character apart in the input and opposite in the output, and the
    /// no-constraint arm above returns valid for everything that fails the
    /// `starts_with('{')` test — so without this, a malformed schema silently
    /// passing every row would leave the suite green.
    #[test]
    fn malformed_schema_object_is_rejected_not_skipped() {
        let d = validate_value_detail(Some("x"), Some(r#"{"type":"string",}"#));
        assert!(!d.valid);
        assert_eq!(d.constraint.as_deref(), Some("schema"));
        assert!(
            d.message.is_some_and(|m| m.starts_with("schema error:")),
            "the message names the schema as the fault"
        );
    }

    /// ac-04: finetype_validate_text detail — a conforming value is valid with no
    /// constraint / message.
    #[test]
    fn test_detail_valid() {
        let d = validate_value_detail(Some("hello"), Some(r#"{"type":"string","minLength":3}"#));
        assert!(d.valid);
        assert_eq!(d.constraint, None);
        assert_eq!(d.message, None);
        assert_eq!(d.grade, Some("conforms"));
        assert_eq!(d.note, None);
    }

    /// ac-04: a failing value names the canonical constraint token and carries
    /// a non-empty message, mirroring the CLI reject_errors shape.
    #[test]
    fn test_detail_constraint_token() {
        let d = validate_value_detail(Some("ab"), Some(r#"{"type":"string","minLength":5}"#));
        assert!(!d.valid);
        assert_eq!(d.constraint.as_deref(), Some("min_length"));
        assert!(d.message.is_some_and(|s| !s.is_empty()));

        let d2 = validate_value_detail(
            Some("nope"),
            Some(r#"{"type":"string","pattern":"^[0-9]+$"}"#),
        );
        assert_eq!(d2.constraint.as_deref(), Some("pattern"));
    }

    /// A value of only NBSP is data, not a null: it is validated and rejected.
    #[test]
    fn test_detail_nbsp_value_is_validated() {
        let d = validate_value_detail(
            Some("\u{a0}"),
            Some(r#"{"type":"string","pattern":"^[0-9]+$"}"#),
        );
        assert!(!d.valid, "NBSP-only value must not be skipped as null");
        assert_eq!(d.constraint.as_deref(), Some("pattern"));
    }

    /// ac-04: CLI null semantics — an empty / "null" value is skipped (valid),
    /// not rejected.
    #[test]
    fn test_detail_null_value_skipped() {
        for v in ["", "   ", "null", "NULL"] {
            let d = validate_value_detail(Some(v), Some(r#"{"type":"string","minLength":5}"#));
            assert!(d.valid, "value {v:?} should be skipped as null");
            assert_eq!(d.constraint, None);
            assert_eq!(d.grade, None);
        }
        let none = validate_value_detail(None, Some(r#"{"type":"string","minLength":5}"#));
        assert!(none.valid);
        assert_eq!(none.grade, None);
        assert_eq!(none.note, None);
    }

    /// `NA` is skipped under a number or date label and validated elsewhere.
    #[test]
    fn test_detail_na_follows_the_label() {
        let check = |label: &str| {
            let schema = format!(
                r#"{{"type":"string","pattern":"^[0-9-]+$","x-finetype-label":"{label}"}}"#
            );
            validate_value_detail(Some("NA"), Some(&schema))
        };
        let date = check("datetime.date.iso");
        assert_eq!((date.valid, date.grade), (true, None));
        assert!(!check("geography.address.postal_code").valid);
    }

    /// ac-04/ac-05: a NULL / empty / non-object schema means "no constraint"
    /// (column absent from $.properties) → valid, so the table macro reports
    /// zero rejects for unconstrained columns instead of rejecting every row.
    #[test]
    fn test_detail_no_constraint_schema() {
        for s in [None, Some(""), Some("   "), Some("null")] {
            let d = validate_value_detail(Some("anything"), s);
            assert!(d.valid, "schema {s:?} should impose no constraint");
            assert_eq!(d.constraint, None);
        }
    }

    const UUID_FRAGMENT: &str = r#"{"type":"string","x-finetype-canonical":{"kind":"non_canonical","name":"lowercase","pattern":"^[^A-F]*$"}}"#;

    /// A value that passes the schema but misses the canonical form is
    /// accepted with a note; a failing value is graded `fails` with no note.
    #[test]
    fn test_detail_grade_and_note() {
        let d = validate_value_detail(
            Some("550E8400-E29B-41D4-A716-446655440000"),
            Some(UUID_FRAGMENT),
        );
        assert!(d.valid);
        assert_eq!(d.grade, Some("noted"));
        assert_eq!(d.note.as_deref(), Some("non_canonical: lowercase"));

        let ok = validate_value_detail(
            Some("550e8400-e29b-41d4-a716-446655440000"),
            Some(UUID_FRAGMENT),
        );
        assert_eq!(
            (ok.valid, ok.grade, ok.note),
            (true, Some("conforms"), None)
        );

        let bad = validate_value_detail(
            Some("bad"),
            Some(
                r#"{"type":"string","pattern":"^[0-9a-fA-F-]{36}$","x-finetype-canonical":{"kind":"non_canonical","name":"lowercase","pattern":"^[^A-F]*$"}}"#,
            ),
        );
        assert!(!bad.valid);
        assert_eq!(bad.grade, Some("fails"));
        assert_eq!(bad.note, None);
        assert_eq!(bad.constraint.as_deref(), Some("pattern"));
    }

    /// A right-shape ISBN-10 with a bad check digit fails the `checksum`
    /// constraint, as it does under `finetype validate`; the correct digit passes.
    #[test]
    fn test_detail_checksum_label_applied() {
        let frag = r#"{"type":"string","pattern":"^[0-9]{9}[0-9X]$","x-finetype-label":"identity.commerce.isbn"}"#;
        let bad = validate_value_detail(Some("0306406153"), Some(frag)); // correct check digit is 2
        assert!(!bad.valid);
        assert_eq!(bad.grade, Some("fails"));
        assert_eq!(bad.constraint.as_deref(), Some("checksum"));
        assert!(bad.message.is_some_and(|m| m.contains("check digit")));
        let good = validate_value_detail(Some("0306406152"), Some(frag));
        assert!(good.valid);
        assert_eq!(good.grade, Some("conforms"));
    }

    /// Enum membership is case-insensitive, as under `finetype validate`: a
    /// Title-case value conforms to a lower-case enum; a non-member still fails.
    #[test]
    fn test_detail_enum_is_case_folded() {
        let frag = r#"{"type":"string","enum":["male","female"]}"#;
        for v in ["Male", "FEMALE", "male"] {
            let d = validate_value_detail(Some(v), Some(frag));
            assert!(d.valid, "{v} conforms");
            assert_eq!(d.grade, Some("conforms"));
        }
        let d = validate_value_detail(Some("other"), Some(frag));
        assert!(!d.valid);
        assert_eq!(d.constraint.as_deref(), Some("enum"));
        assert_eq!(d.grade, Some("fails"));
    }

    /// A historic value is noted as withdrawn.
    #[test]
    fn test_detail_withdrawn_note() {
        let frag = r#"{"type":"string","x-finetype-historic":[{"value":"OLD","until":"2023-01"}]}"#;
        let d = validate_value_detail(Some("old"), Some(frag));
        assert!(d.valid);
        assert_eq!(d.grade, Some("noted"));
        assert_eq!(d.note.as_deref(), Some("withdrawn: withdrawn 2023-01"));
    }

    /// A malformed note extension is a schema error, like any malformed fragment.
    #[test]
    fn test_detail_malformed_note_extension_is_schema_error() {
        let d = validate_value_detail(
            Some("x"),
            Some(
                r#"{"type":"string","x-finetype-canonical":{"kind":"non_canonical","name":"n","pattern":"("}}"#,
            ),
        );
        assert!(!d.valid);
        assert_eq!(d.constraint.as_deref(), Some("schema"));
        assert_eq!(d.grade, Some("fails"));
    }

    #[test]
    fn validate_value_detail_compiles_once_for_many_values() {
        let frag = r#"{"type":"string","pattern":"^[0-9a-fA-F-]{36}$","x-finetype-canonical":{"kind":"non_canonical","name":"lowercase","pattern":"^[^A-F]*$"},"description":"duckdb-single-compile-detail"}"#;
        let before = TEST_SCHEMA_COMPILES.with(|n| n.get());
        for i in 0..1_000 {
            let (val, expected_valid, expected_grade) = match i % 3 {
                0 => (
                    "550e8400-e29b-41d4-a716-446655440000",
                    true,
                    Some("conforms"),
                ),
                1 => ("550E8400-E29B-41D4-A716-446655440000", true, Some("noted")),
                _ => ("not-a-uuid", false, Some("fails")),
            };
            let d = validate_value_detail(Some(val), Some(frag));
            assert_eq!(d.valid, expected_valid, "row {i}");
            assert_eq!(d.grade, expected_grade, "row {i}");
        }
        let compiles = TEST_SCHEMA_COMPILES.with(|n| n.get()) - before;
        assert_eq!(
            compiles, 1,
            "validating 1,000 values against one schema must compile once, got {compiles}"
        );
    }

    #[test]
    fn chunk_validator_reuses_compiled_schemas_within_and_across_chunks() {
        // Simulate 22 distinct columns interleaved across two 2,048-row chunks
        // (as produced by the `finetype_validate` UNPIVOT macro).
        let schemas: Vec<String> = (0..22)
            .map(|c| {
                format!(
                    r#"{{"type":"string","pattern":"^col{c}_[0-9]+$","description":"chunk-22col-test-{c}"}}"#
                )
            })
            .collect();

        let before_chunk1 = TEST_SCHEMA_COMPILES.with(|n| n.get());
        {
            let mut chunk1 = ChunkValidator::new();
            for row in 0..2_048 {
                let col = row % 22;
                let value = if row % 5 == 0 {
                    "bad".to_string()
                } else {
                    format!("col{col}_{row}")
                };
                let d = chunk1.validate(Some(&value), Some(&schemas[col]));
                assert_eq!(d.valid, row % 5 != 0, "chunk1 row {row}");
            }
        }
        let compiles_chunk1 = TEST_SCHEMA_COMPILES.with(|n| n.get()) - before_chunk1;
        assert_eq!(
            compiles_chunk1, 22,
            "first chunk with 22 distinct schemas must compile each once, got {compiles_chunk1}"
        );

        let before_chunk2 = TEST_SCHEMA_COMPILES.with(|n| n.get());
        {
            let mut chunk2 = ChunkValidator::new();
            for row in 0..2_048 {
                let col = row % 22;
                let value = format!("col{col}_{row}");
                let d = chunk2.validate(Some(&value), Some(&schemas[col]));
                assert!(d.valid, "chunk2 row {row}");
            }
        }
        let compiles_chunk2 = TEST_SCHEMA_COMPILES.with(|n| n.get()) - before_chunk2;
        assert_eq!(
            compiles_chunk2, 0,
            "second chunk with same 22 schemas must not recompile, got {compiles_chunk2}"
        );
    }

    #[test]
    fn chunk_validator_single_schema_and_malformed_schema_compile_once() {
        let good = r#"{"type":"string","pattern":"^[0-9]+$","description":"chunk-single-good"}"#;
        let bad_json = r#"{"type":"string", "description":"chunk-single-bad-json",}"#;
        let bad_pattern = r#"{"type":"string","pattern":"(","description":"chunk-single-bad-pat"}"#;

        for (schema, expect_valid) in [(good, true), (bad_json, false), (bad_pattern, false)] {
            let before = TEST_SCHEMA_COMPILES.with(|n| n.get());
            let mut chunk = ChunkValidator::new();
            for _ in 0..200 {
                let d = chunk.validate(Some("12345"), Some(schema));
                assert_eq!(d.valid, expect_valid);
                if !expect_valid {
                    assert_eq!(d.constraint.as_deref(), Some("schema"));
                }
            }
            let compiles = TEST_SCHEMA_COMPILES.with(|n| n.get()) - before;
            assert_eq!(compiles, 1, "schema {schema} must compile once");
        }
    }

    #[test]
    fn schema_lru_cache_evicts_least_recently_used() {
        let mut cache = SchemaLruCache::new(2);
        let a = cache.insert(
            "a".into(),
            Arc::new(CompiledSchema::compile(
                r#"{"type":"string","pattern":"^a$"}"#,
            )),
        );
        let b = cache.insert(
            "b".into(),
            Arc::new(CompiledSchema::compile(
                r#"{"type":"string","pattern":"^b$"}"#,
            )),
        );
        // Touch `a` so `b` becomes least recently used.
        assert!(Arc::ptr_eq(&cache.get("a").unwrap(), &a));
        let c = cache.insert(
            "c".into(),
            Arc::new(CompiledSchema::compile(
                r#"{"type":"string","pattern":"^c$"}"#,
            )),
        );
        assert!(
            cache.get("b").is_none(),
            "least recently used entry evicted"
        );
        assert!(Arc::ptr_eq(&cache.get("a").unwrap(), &a));
        assert!(Arc::ptr_eq(&cache.get("c").unwrap(), &c));
        drop(b);
    }
}
