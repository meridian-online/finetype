# Native In-Place Typing of DuckDB Nested Types Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable `finetype_profile(col[, header])`, `finetype_detail(col[, header])`, and `FROM finetype_profile('tbl')` on DuckDB 2.0.1 to accept `ANY` column type natively, type nested `STRUCT`/`TUPLE`/`LIST`/`ARRAY`/`MAP`/`UNION` leaves in place (including XML `#text` structs), direct-map unambiguous native DuckDB scalars and `GEOMETRY`/`VARIANT`, and unify the six new native container and geometry leaves in FineType's taxonomy.

**Architecture:** Six new DuckDB-native leaves join `labels/` (`finetype-core`) with `validation: null` and `generate: on_request` so taxonomy, DDL, CLI, Frictionless, and extension vocabularies stay unified without retraining the 244-label Sense model. In `finetype-duckdb`, `finetype_profile` and `finetype_detail` (plus `ft_*` aliases) bind an `ANY` column argument via DuckDB 2.0's v2 C API `bind` callback into an immutable `BoundSchema` (`TypeNode` tree with depth cap 16 and leaf-slot cap 256), sample active non-null rows/elements recursively into per-leaf Algorithm R reservoirs and per-node non-null counters, direct-map unambiguous physical types at confidence `1.0`, format numeric/enum leaves natively in Rust for `ColumnClassifier`, and serialize `finetype_detail`'s recursive tree through `serde_json` while keeping `finetype_profile`'s 3-field `STRUCT` unchanged. Whole-table `FROM finetype_profile('tbl')` (`PROFILE_BODY`) short-circuits containers and direct-mapped scalars before `UNPIVOT` and `LEFT JOIN`s back so all-null sampled columns never disappear.

**Tech Stack:** Rust (workspace crates `finetype-core`, `finetype-cli`, `finetype-duckdb`, `finetype-duckdb-sys`), DuckDB 2.0.1 v2 C API (`C_STRUCT_UNSTABLE`), `serde` / `serde_json`, DuckDB SQL tests (`test/sql/`), Python catalog/doc gates (`scripts/`).

**Spec:** `docs/superpowers/specs/2026-12-10-nested-types-in-place-design.md`

## Global Constraints

- **Unified taxonomy count:** Base `main` has 259 definitions across 7 domains (container 12, datetime 95, finance 29, geography 26, identity 35, representation 32, technology 30). Adding the six DuckDB-native leaves brings the taxonomy to **265** definitions (container 17, geography 27). No retraining of the 244-label Sense model.
- **Exact six new taxonomy keys:** `container.object.struct` (`broad_type: STRUCT`, `frictionless.type: object`, `icon: braces`), `container.array.list` (`LIST`, `array`, `list`), `container.key_value.map` (`MAP`, `object`, `key`), `container.object.variant` (`VARIANT`, `any`, `package`), `container.object.union` (`UNION`, `any`, `git-branch`), `geography.format.geometry` (`GEOMETRY`, `geojson`, `map-pin`). All six have `validation: null`, `generate: on_request`, `designation: universal`, `locales: [UNIVERSAL]`, `format_string: null`, `transform: "{col}"`, plain-English descriptions, and synthetic generators so `finetype check` holds 100% alignment.
- **Aggregate signatures and return types:** `finetype_profile(col ANY, header VARCHAR := NULL)` returns `STRUCT("type" VARCHAR, "confidence" DOUBLE, "duckdb_type" VARCHAR)`. `finetype_detail(col ANY, header VARCHAR := NULL)` returns `VARCHAR` (JSON). Both share `bind`, `size`, `init`, `update`, `combine`, `destroy` callbacks with `receives_nulls = true`; deprecated `ft_profile` and `ft_detail` aliases stay registered in lockstep.
- **Wire-format compatibility for `finetype_detail`:** Existing top-level keys (`type`, `confidence`, `duckdb_type`, `samples`, plus `votes` and optional `disambiguation` on model-classified leaves, optional `error` on failure) stay unchanged and ordered with `"type"` first and `": "` / `", "` spacing (required by `test/sql/finetype.test` assertions such as `LIKE '%"samples": 4,%'` and `LIKE '{"type": "' || ...`). All JSON strings and keys are serialized through `serde_json` so arbitrary field names (`"`, `\`, `#text`) always emit valid JSON.
- **`samples` semantics (resolves spec review Low #1):** Every `TypeNode` carries a `node_id` backed by a per-node `u64` non-null counter in aggregate state (summed in `combine`). For model-classified leaves, `samples` reports `ColumnResult::samples_used` (capped at `PROFILE_SAMPLE_CAP = 100`, or `0` when empty). For direct-mapped leaves and containers (both top-level and nested), `samples` reports the node's observed non-null count.
- **Zero-sample (all-NULL / 0-row) contract:** Direct-mapped native types (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`), containers (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`), and `JSON` keep their DuckDB-derived label at `confidence: 1.0`, `duckdb_type: <logical_type_text>`, `samples: 0`. Model-classified columns/leaves (`VARCHAR`, `ENUM`, integers, floats, `DECIMAL`, `HUGEINT`, `UHUGEINT`, `BIGNUM`) with zero non-null values return `("unknown", 0.0, <logical_type_text>)`, `samples: 0`. Literal `SQLNULL` returns `("unknown", 0.0, "VARCHAR")`, `samples: 0`. `BLOB`/`BIT` return `("unknown", 0.0, <logical_type_text>)`, `confidence: 0.0`, `samples: <non-null count>`.
- **Numeric parity scope (resolves spec review Low #2):** Native numeric formatting matches DuckDB `::VARCHAR` on finite values (`DECIMAL(w, s)` preserves trailing scale zeros like `5.00`; whole `FLOAT`/`DOUBLE` preserves `.0` like `100.0`; `-0.0` formats as `"-0.0"`; integers, `HUGEINT`/`UHUGEINT`, and `BIGNUM` match DuckDB). Non-finite floats (`NaN`, `Infinity`, `-Infinity`) are skipped on the native float/double path so they do not pollute text-model samples; parity between `finetype_profile(col, header)`, `finetype_profile(col::VARCHAR, header)`, and `FROM finetype_profile('tbl')` applies to finite numeric values.
- **Safety bounds:** Cap nested traversal at `MAX_NESTED_DEPTH = 16` and `MAX_LEAF_SLOTS = 256` per column; subtrees past either limit stop cleanly at bind time and emit `"truncated": true` in `finetype_detail`.
- **No `vector_get_view` on `VARIANT` or `GEOMETRY`:** DuckDB 2.0.1 v2 C API documents no committed view layout for `VARIANT` or `GEOMETRY`; check row validity via `duckdb_v2_vector_get_value` + `duckdb_v2_value_is_null` (with a `CONSTANT` fast path checking row 0 once).
- **Public repo hygiene:** Keep planning refs, internal paths, and non-public terminology out of branch commits, PR text, and tracked files.

## Review Focus

1. **Nested `GEOMETRY` and `VARIANT` inside `STRUCT`/`LIST`:** Neither type has a `vector_get_view` layout in DuckDB 2.0.1, so reading them inside a `STRUCT` or `LIST` must also use the `vector_get_value` + `value_is_null` path rather than panicking or failing in `vector_get_view` -> pinned in Task 4 and Task 6 SQL tests (`STRUCT(g GEOMETRY, v VARIANT)` and `LIST<GEOMETRY>`).
2. **`CONSTANT` and `DICTIONARY` parent/child vectors (e.g. `SELECT finetype_detail({'a': 1})` or filtered `STRUCT`/`LIST` columns):** Passing a literal struct/list/geometry/variant gives DuckDB a `CONSTANT` vector; flattening non-`FLAT` vectors (or handling `CONSTANT` explicitly for `VARIANT`/`GEOMETRY`) ensures child alignment and avoids out-of-bounds reads -> pinned in Task 4 and Task 6 SQL tests.
3. **Struct field names with quotes, backslashes, or `#text`, plus unnamed `TUPLE`s:** Field names like `a"b` or `c\d` must produce valid JSON parseable by DuckDB `json_valid()` and `json_extract_string()`, XML `STRUCT("#text", "@unit")` must inherit `enclosing_header` for `#text` rather than passing literal `"#text"`, and `TUPLE` must emit positional keys `"0"`, `"1"` with `None` header hint -> pinned in Task 3 unit tests, Task 4 unit tests, and Task 6 SQL tests.
4. **Wide/deep nesting hitting depth 16 or leaf cap 256, and large `LIST` chunks:** Schemas exceeding depth 16 or 256 leaves must bind cleanly and emit `"truncated": true` without panicking; large `LIST`/`ARRAY`/`MAP` batches must stream in bounded slices (4096 entries) so peak memory stays bounded -> pinned in Task 3 unit tests and Task 4 implementation.
5. **All-null columns and `BLOB`/`VARIANT`/`GEOMETRY` in `FROM finetype_profile('tbl')`:** `PROFILE_BODY` must never cast `BLOB`, `VARIANT`, `GEOMETRY`, or nested columns to `VARCHAR` in `melted`, must preserve all-null `JSON` as `('container.object.json', 1.0, 'JSON')` and all-null `INTEGER`/`VARCHAR` as `('unknown', 0.0, <column_type>)` on non-empty tables, and must return 0 rows on a 0-row table -> pinned in Task 5 and Task 6 SQL tests.

---

### Task 1: Unified Taxonomy Additions, Core DDL/Tests, and Type Mapping

**Files:**
- Modify: `labels/definitions_container.yaml` (add 5 leaves: `container.object.struct`, `container.array.list`, `container.key_value.map`, `container.object.variant`, `container.object.union`)
- Modify: `labels/definitions_geography.yaml` (add 1 leaf: `geography.format.geometry`)
- Modify: `crates/finetype-core/src/generator/container.rs` (5 generator arms)
- Modify: `crates/finetype-core/src/generator/geography.rs` (1 generator arm)
- Modify: `crates/finetype-core/src/taxonomy.rs` (`DdlInfo::duckdb_type_from_broad_type` arms for `MAP`, `UNION`, `VARIANT`, `GEOMETRY`, plus unit test and embedded count `259` -> `265`)
- Modify: `crates/finetype-core/tests/precise_audit.rs` (`259 ± 1` -> `265 ± 1`) and regenerate `tests/fixtures/precise_audit.tsv`
- Modify: `crates/finetype-cli/tests/generate_scope.rs` (`ON_REQUEST` 3 -> 9 leaves)
- Modify: `crates/finetype-cli/tests/cli_golden.rs` (`259` -> `265`)
- Modify: `crates/finetype-duckdb/src/type_mapping.rs` (map the 6 new keys to `"STRUCT"`, `"LIST"`, `"MAP"`, `"VARIANT"`, `"UNION"`, `"GEOMETRY"` + unit tests)
- Modify: `README.md`, `CLAUDE.md`, `docs/ARCHITECTURE.md`, `docs/TAXONOMY_COMPARISON.md`, `crates/finetype-core/src/lib.rs`, `crates/finetype-core/README.md` (update taxonomy counts 259 -> 265, container 12 -> 17, geography 26 -> 27 so `scripts/check_doc_taxonomy_counts.py` passes)

**Interfaces:**
- Consumes: existing `Taxonomy`, `Generator`, `DdlInfo::duckdb_type_from_broad_type`, `type_mapping::to_duckdb_type`.
- Produces: 6 taxonomy definitions embedded in `finetype-core` and `finetype-duckdb`, `DdlInfo::duckdb_type_from_broad_type` handling `MAP`/`UNION`/`VARIANT`/`GEOMETRY`, and `type_mapping::to_duckdb_type` returning `"STRUCT"`, `"LIST"`, `"MAP"`, `"VARIANT"`, `"UNION"`, `"GEOMETRY"` for the 6 keys.

- [ ] **Step 1: Add the 6 taxonomy definitions and generators**
  - In `labels/definitions_container.yaml`, add `container.object.struct` (`broad_type: STRUCT`, `frictionless: { type: object }`, `icon: braces`, `tier: [STRUCT, object]`), `container.object.variant` (`VARIANT`, `any`, `package`, `[VARIANT, object]`), `container.object.union` (`UNION`, `any`, `git-branch`, `[UNION, object]`), `container.array.list` (`LIST`, `array`, `list`, `[LIST, array]`), `container.key_value.map` (`MAP`, `object`, `key`, `[MAP, key_value]`).
  - In `labels/definitions_geography.yaml` under `CATEGORY: format`, add `geography.format.geometry` (`broad_type: GEOMETRY`, `frictionless: { type: geojson }`, `icon: map-pin`, `tier: [GEOMETRY, format]`).
  - All six carry `designation: universal`, `locales: [UNIVERSAL]`, `format_string: null`, `transform: "{col}"`, `transform_ext: null`, `decompose: null`, `validation: null`, `generate: on_request`, plain-English explorer opening sentence, and representative `samples`.
  - Add matching generator arms in `crates/finetype-core/src/generator/container.rs` (`("object", "struct")`, `("object", "variant")`, `("object", "union")`, `("array", "list")`, `("key_value", "map")`) and `crates/finetype-core/src/generator/geography.rs` (`("format", "geometry")`).
- [ ] **Step 2: Update `DdlInfo`, `type_mapping.rs`, core/CLI tests, and doc taxonomy counts**
  - Add `"MAP" => "MAP"`, `"UNION" => "UNION"`, `"VARIANT" => "VARIANT"`, `"GEOMETRY" => "GEOMETRY"` to `DdlInfo::duckdb_type_from_broad_type` in `crates/finetype-core/src/taxonomy.rs` and assert them in `test_duckdb_type_from_broad_type`.
  - Update embedded count assertion (`265`) in `crates/finetype-core/src/taxonomy.rs`, row count range (`264..=266`) in `crates/finetype-core/tests/precise_audit.rs`, `ON_REQUEST` array (9 items) in `crates/finetype-cli/tests/generate_scope.rs`, and `265` in `crates/finetype-cli/tests/cli_golden.rs`.
  - Add the 6 label arms and unit test assertions to `crates/finetype-duckdb/src/type_mapping.rs`.
  - Update taxonomy count references (259 -> 265, container 12 -> 17, geography 26 -> 27) across `README.md`, `CLAUDE.md`, `docs/ARCHITECTURE.md`, `docs/TAXONOMY_COMPARISON.md`, `crates/finetype-core/src/lib.rs`, and `crates/finetype-core/README.md`.
- [ ] **Step 3: Run verification commands**
  - `cargo test -p finetype-core` (regenerates `tests/fixtures/precise_audit.tsv` and checks `random_confirm_rate`, `taxonomy`, `generator`, `precise_audit`)
  - `cargo test -p finetype-cli --test generate_scope --test cli_golden`
  - `cargo test -p finetype_duckdb type_mapping`
  - `cargo run -- check` (must report 100% alignment across 265 definitions)
  - `python3 scripts/check_doc_taxonomy_counts.py && python3 scripts/check_doc_taxonomy_counts.py --self-test`
- [ ] **Step 4: Commit Task 1**

---

### Task 2: DuckDB v2 C-API Bind, Logical-Type Inspection, and Vector Primitives (`capi.rs`)

**Files:**
- Modify: `crates/finetype-duckdb/src/capi.rs`

**Interfaces:**
- Consumes: `finetype_duckdb_sys` v2 C-API bindings (`duckdb_v2_aggregate_function_set_bind_callback`, `duckdb_v2_function_bind_*`, `duckdb_v2_aggregate_function_*_get_bind_data`, `duckdb_v2_logical_type_*`, `duckdb_v2_value_*`, `duckdb_v2_vector_*`, `duckdb_v2_bignum_decode`).
- Produces (all `pub` or `pub(crate)` in `crate::capi`):
  - `Parameter::any(name: &'static str) -> Self` (and `describe` routing `"ANY"` via `registrar.any_type()`)
  - `AggregateCallbacks.bind: Option<unsafe extern "C" fn(duckdb_v2_function_bind_info_handle, duckdb_v2_aggregate_function_bind_info_handle, duckdb_v2_context_handle, *mut duckdb_v2_error_info_handle)>`
  - `pub struct OwnedType` with `id(&self) -> Result<DUCKDB_V2_LOGICAL_TYPE_ID, String>`, `name(&self) -> Result<String, String>`, `to_text(&self) -> Result<String, String>`, `param_count(&self) -> Result<usize, String>`, `param(&self, index: usize) -> Result<(Option<String>, OwnedValue), String>`
  - `pub struct OwnedValue` with `as_type(&self) -> Result<OwnedType, String>`, `as_utinyint(&self) -> Result<u8, String>`, `as_bigint(&self) -> Result<i64, String>`, `as_varchar(&self) -> Result<String, String>`, `is_null(&self) -> Result<bool, String>`
  - `pub struct BindInfo` with `unsafe fn new(info: duckdb_v2_function_bind_info_handle) -> Self`, `arg_type(&self, index: usize) -> Result<OwnedType, String>`, `set_bind_data<T: 'static>(&self, data: Box<T>) -> Result<(), String>`
  - `Update::arg_vector(&self, col: usize) -> Result<duckdb_v2_vector_handle, String>`, `Update::bind_data<T>(&self) -> Result<*const T, String>`, `combine_bind_data<T>(info)`, `Finalize::bind_data<T>(&self) -> Result<*const T, String>`
  - `pub unsafe fn vector_type(vector: duckdb_v2_vector_handle) -> Result<DUCKDB_V2_VECTOR_TYPE, String>`
  - `pub unsafe fn flatten_if_needed(vector: duckdb_v2_vector_handle) -> Result<(), String>` (flattens whenever `kind != FLAT`)
  - `pub unsafe fn vector_view(vector: duckdb_v2_vector_handle) -> Result<duckdb_v2_vector_view, String>` (flattens if `kind != FLAT`, then returns `duckdb_v2_vector_view`)
  - `pub unsafe fn vector_child(vector: duckdb_v2_vector_handle, index: usize) -> Result<duckdb_v2_vector_handle, String>`
  - `pub unsafe fn vector_value_is_null(vector: duckdb_v2_vector_handle, row: usize) -> Result<bool, String>` (uses `duckdb_v2_vector_get_value` + `OwnedValue::is_null`, destroying the value on drop — safe for `VARIANT` and `GEOMETRY`)
  - `pub fn bignum_decode(raw: &[u8]) -> Result<(Vec<u8>, bool), String>`
  - `pub unsafe fn decode_bytes_slice(b: &duckdb_v2_bytes) -> &[u8]`
  - `pub unsafe fn is_valid_row(validity: *const u64, row: usize) -> bool`

- [ ] **Step 1: Write unit tests in `crates/finetype-duckdb/src/capi.rs`**
  - Test `Parameter::any("col")` sets `ty == "ANY"` and `optional == false`.
  - Test `is_valid_row` with null pointer (all valid), single-word bitmask, and multi-word bitmask (indices 0, 63, 64, 65, 127).
- [ ] **Step 2: Implement the v2 C-API wrappers in `crates/finetype-duckdb/src/capi.rs`**
  - Make `OwnedType` and `OwnedValue` `pub`, implement all inspection getters listed in Interfaces (using two-pass sizing for `duckdb_v2_logical_type_to_text` and `duckdb_v2_bignum_decode`).
  - Update `describe` so a parameter with `parameter.ty == "ANY"` calls `registrar.any_type()` instead of `registrar.create_type("ANY")`.
  - Add `bind: Option<duckdb_v2_aggregate_function_bind_callback_fn>` to `AggregateCallbacks` and register it with `duckdb_v2_aggregate_function_set_bind_callback` when `Some`. (Update `profile_agg.rs` `callbacks()` with `bind: None` so Task 2 compiles standalone.)
  - Add `BindInfo`, `drop_bind_data::<T>` (guarded with `catch_unwind`), `bind_data` getters on `Update`, `Finalize`, and free helper `combine_bind_data`.
  - Add vector helpers (`vector_type`, `flatten_if_needed`, `vector_view`, `vector_child`, `vector_value_is_null`, `bignum_decode`, `decode_bytes_slice`, `is_valid_row`).
- [ ] **Step 3: Run verification**
  - `cargo test -p finetype_duckdb capi`
  - `cargo clippy -p finetype_duckdb --all-targets -- -D warnings`
- [ ] **Step 4: Commit Task 2**

---

### Task 3: `TypeNode` Schema Tree, Native Scalar Formatting, and Ordered `serde_json` Wire Format

**Files:**
- Modify: `crates/finetype-duckdb/Cargo.toml` (add `serde = { workspace = true }`)
- Create: `crates/finetype-duckdb/src/type_tree.rs`
- Create: `crates/finetype-duckdb/src/native_format.rs`
- Create: `crates/finetype-duckdb/src/detail_json.rs`
- Modify: `crates/finetype-duckdb/src/lib.rs` (declare `mod detail_json; mod native_format; mod type_tree;`)

**Interfaces:**
- Consumes: `crate::capi::OwnedType`, `crate::type_mapping`, `finetype_duckdb_sys::DUCKDB_V2_LOGICAL_TYPE_ID`, `finetype_model::ColumnResult`.
- Produces:
  - `type_tree`:
    - `pub const MAX_NESTED_DEPTH: usize = 16;`
    - `pub const MAX_LEAF_SLOTS: usize = 256;`
    - `pub struct BoundSchema { pub root: TypeNode, pub leaf_count: usize, pub node_count: usize }`
    - `pub enum ModelLeafKind { Varchar, Json, Enum(Vec<String>), TinyInt, SmallInt, Int, BigInt, UTinyInt, USmallInt, UInt, UBigInt, HugeInt, UHugeInt, Float, Double, Decimal { width: u8, scale: u8 }, BigNum }`
    - `pub enum DirectLeafKind { Date, Time, TimeNs, TimeTz, Timestamp, TimestampS, TimestampMs, TimestampNs, TimestampTz, TimestampTzNs, Interval, Uuid, Boolean, Geometry, SqlNull, Blob, Bit }` with `pub fn label(&self) -> &'static str` and `pub fn confidence(&self) -> f64` and `pub fn uses_value_api(&self) -> bool` (`Geometry`) and `pub fn duckdb_type_override(&self, logical_text: &str) -> String` (`SqlNull` -> `"VARCHAR"`, others -> `logical_text`)
    - `pub struct StructField { pub name: String, pub is_positional: bool, pub node: TypeNode }`
    - `pub struct UnionMember { pub name: String, pub node: TypeNode }`
    - `pub enum TypeNodeKind { ModelLeaf { slot: usize, kind: ModelLeafKind }, DirectLeaf { kind: DirectLeafKind }, Struct { is_tuple: bool, has_xml_text: bool, fields: Vec<StructField> }, List { element: Box<TypeNode> }, Array { array_size: usize, element: Box<TypeNode> }, Map { keys: Box<TypeNode>, values: Box<TypeNode> }, Union { members: Vec<UnionMember> }, Variant, Truncated { label: &'static str, confidence: f64, uses_value_api: bool } }`
    - `pub struct TypeNode { pub node_id: usize, pub duckdb_type: String, pub kind: TypeNodeKind }`
    - `pub fn build_bound_schema(ty: &OwnedType) -> Result<BoundSchema, String>` (backed by a pure `TypeDescriptor` trait + `build_from_descriptor` for full unit testing without DuckDB).
  - `native_format`:
    - `pub fn format_f64(v: f64) -> Option<String>` (returns `None` for non-finite; matches DuckDB `::VARCHAR` including `.0` on whole numbers and `-0.0`)
    - `pub fn format_f32(v: f32) -> Option<String>`
    - `pub fn format_decimal(unscaled: i128, scale: u8) -> String` (preserves trailing scale zeros such as `5.00`, `-0.05`, `0.00`, and handles `i128::MIN` without overflow)
    - `pub fn hugeint_to_i128(lower: u64, upper: i64) -> i128`
    - `pub fn uhugeint_to_u128(lower: u64, upper: u64) -> u128`
    - `pub fn format_bignum_magnitude(be_bytes: &[u8], is_negative: bool) -> String`
  - `detail_json`:
    - `pub struct DetailNode` (with `Serialize` preserving exact field order: `type`, `confidence`, `duckdb_type`, `samples`, optional `disambiguation`, optional `votes`, optional `truncated`, optional `container`, optional `array_size`, optional `xml_text`, optional `primary_field`, optional `primary_type`, optional `fields`, optional `element`, optional `keys`, optional `values`, optional `members`, optional `error`)
    - `pub fn to_json_string(node: &DetailNode) -> String` (uses `serde_json::Serializer::with_formatter` with `": "` and `", "` spacing and `OrderedMap` for `fields`/`members`/`votes`)
    - `pub fn from_column_result(result: &ColumnResult, duckdb_type: String) -> DetailNode`

- [ ] **Step 1: Write `native_format.rs` with thorough unit tests**
  - Test `format_f64` / `format_f32`: `0.0` -> `"0.0"`, `-0.0` -> `"-0.0"`, `100.0` -> `"100.0"`, `-42.5` -> `"-42.5"`, `1e20` -> `"1e+20"`, `1e-5` -> `"1e-05"`, `f64::NAN` -> `None`, `f64::INFINITY` -> `None`, `f64::NEG_INFINITY` -> `None`.
  - Test `format_decimal`: `(500, 2)` -> `"5.00"`, `(-5, 2)` -> `"-0.05"`, `(0, 2)` -> `"0.00"`, `(12345, 0)` -> `"12345"`, `(-12345, 3)` -> `"-12.345"`, `i128::MIN` at scale 4.
  - Test `hugeint_to_i128`, `uhugeint_to_u128`, and `format_bignum_magnitude` (`0`, small positive/negative, 128-bit+, 256-bit+).
- [ ] **Step 2: Write `type_tree.rs` with thorough unit tests**
  - Verify all 14 direct-mapped logical types from spec Section 5.3 map to their exact taxonomy label, confidence (`1.0` vs `0.0`), and `duckdb_type`.
  - Verify `VARCHAR` with alias `"JSON"` produces `ModelLeafKind::Json`; `STRUCT` with `#text` + sibling sets `has_xml_text = true`; `STRUCT` with ONLY `#text` sets `has_xml_text = false`; `TUPLE` assigns positional field names `"0"`, `"1"`, ... with `is_positional = true`.
  - Verify depth cap (`16`) and leaf-slot cap (`256`) produce `TypeNodeKind::Truncated` cleanly with valid `node_id`s and bounded `leaf_count <= 256`.
  - Implement `OwnedType` -> `TypeDescriptor` adapter reading `DECIMAL` `(width, scale)` via `param(0)`/`param(1)`, `ARRAY` `(element, size)` via `param(0)`/`param(1)`, `ENUM` dictionary strings via `param(0..count)`, `STRUCT`/`TUPLE`/`UNION` named/positional children, `LIST` element, `MAP` key & value.
- [ ] **Step 3: Write `detail_json.rs` with thorough unit tests**
  - Verify flat model leaf matches existing format (`{"type": "...", "confidence": 0.833, "duckdb_type": "DATE", "samples": 4, "disambiguation": "...", "votes": {...}}`).
  - Verify nested `LIST<STRUCT<id, email, joined>>`, `TUPLE`, XML `#text` struct, `ARRAY` (`"array_size"`), `MAP`, `UNION`, `VARIANT`, `truncated: true`, `error`, and field names containing quotes, backslashes, and newlines parse cleanly via `serde_json::from_str` and preserve declared field order.
- [ ] **Step 4: Run verification**
  - `cargo test -p finetype_duckdb`
  - `cargo clippy -p finetype_duckdb --all-targets -- -D warnings`
- [ ] **Step 5: Commit Task 3**

---

### Task 4: Recursive Aggregate State, Native Vector Sampling, and `ANY`-Typed `finetype_profile` / `finetype_detail`

**Files:**
- Modify: `crates/finetype-duckdb/src/profile_agg.rs`
- Modify: `crates/finetype-duckdb/src/column_fn.rs` (update docs; route or retire old `format_column_result_json` if superseded by `detail_json`)
- Modify: `crates/finetype-duckdb/src/lib.rs` (update `DOCS` descriptions for `finetype_profile` and `finetype_detail` and module doc)

**Interfaces:**
- Consumes: `crate::capi` (Task 2), `crate::type_tree`, `crate::native_format`, `crate::detail_json` (Task 3), `crate::type_mapping` (Task 1).
- Produces: Registered `finetype_profile(col ANY, header VARCHAR := NULL)` and `finetype_detail(col ANY, header VARCHAR := NULL)` (plus `ft_profile` and `ft_detail` aliases) backed by `profile_bind`, recursive batched vector sampling in `profile_update`, per-node count summing + per-leaf proportional reservoir merge in `profile_combine`, top-level `profile_finalize`, and recursive `detail_finalize`.

- [ ] **Step 1: Update `ProfileState` and write unit tests for multi-leaf state, sparse fields, `combine`, and header propagation**
  - `#[repr(C)] struct ProfileState { inited: u64, body: *mut ProfileBody, header: *mut String, rng: u64 }`.
  - `struct ProfileBody { leaves: Vec<LeafReservoir>, node_non_null: Vec<u64> }` where `struct LeafReservoir { sample: Vec<String>, seen: u64 }`.
  - Unit tests in `profile_agg.rs`:
    - Algorithm R push & proportional merge per leaf slot (preserving all existing reservoir invariants).
    - Sparse leaf isolation (pushing only on 20/1000 rows keeps all 20 samples and `seen == 20`, while parent `node_non_null == 1000`).
    - `combine` sums `node_non_null` across every node ID and merges every leaf reservoir independently.
    - Header-hint propagation helper (`child_header`): named `STRUCT` field -> `Some(field_name)`, XML `#text` field -> `enclosing_header`, `TUPLE` field -> `None`, `LIST`/`ARRAY` element -> `enclosing_header`, `MAP` keys -> `Some("key")`, `MAP` values -> `enclosing_header.or(Some("value"))`, `UNION` member -> `Some(member_name)`.
    - Zero-sample finalize rules for direct-mapped leaves (`DATE`, `GEOMETRY`), containers (`STRUCT`, `VARIANT`), `JSON`, model-classified `INTEGER`/`VARCHAR`, `SQLNULL`, `BLOB`/`BIT`.
- [ ] **Step 2: Implement `profile_bind`, recursive batched `sample_node`, `profile_update`, `profile_combine`, `profile_finalize`, `detail_finalize`, `profile_destroy`**
  - `profile_bind`: reads `arg_type(0)`, builds `BoundSchema` via `type_tree::build_bound_schema`, attaches via `set_bind_data`.
  - `sample_node(vec, node, active, leaf_count, node_count)`:
    - Handles `Struct`/`Tuple`, `List` (4096-entry batched slices), `Array` (4096-entry batched strided slices), `Map` (4096-entry batched slices over `entries` struct's key & value children), `Union` (tag `u8` child 0 -> member children `1..=N`), `Variant` & `DirectLeaf(Geometry)` (`vector_type == CONSTANT` fast path, else `vector_value_is_null` per row), `DirectLeaf(SqlNull)` (no-op), other `DirectLeaf` (flatten + view validity count), `ModelLeaf` (flatten + view + native decoder -> Algorithm R push), `Truncated` (count non-null without descending).
    - For `ModelLeafKind::Varchar` / `Json`: `decode_bytes_slice` -> `String::from_utf8_lossy` -> `trim_sample` -> skip empty.
    - For `ModelLeafKind::Enum(dict)`: read `u8` (len <= 255), `u16` (len <= 65535), or `u32` (> 65535) index -> look up in `dict` -> `trim_sample` -> skip empty.
    - For `ModelLeafKind::Decimal { width, scale }`: read `i16` (<=4), `i32` (<=9), `i64` (<=18), or `duckdb_v2_hugeint_t` (<=38) -> `native_format::format_decimal`.
    - For `ModelLeafKind::BigNum`: `decode_bytes_slice` -> `capi::bignum_decode` -> `native_format::format_bignum_magnitude`.
    - For `Float`/`Double`: `native_format::format_f32` / `format_f64` (skipping `None` for non-finite).
  - `profile_finalize`:
    - For top-level `ModelLeaf`: classify slot 0 (with `header`, falling back to `("container.object.json", 1.0, "JSON")` when `Json` has 0 samples, or `("unknown", 0.0, root.duckdb_type)` when other model leaf has 0 samples; on non-empty classification, `type_mapping::to_duckdb_type(&result.label)`).
    - For top-level `DirectLeaf` or container (`Struct`/`List`/`Array`/`Map`/`Union`/`Variant`/`Truncated`): emit `(label, confidence, duckdb_type)` directly without calling `ColumnClassifier`.
  - `detail_finalize`: recursively evaluate `TypeNode` with `enclosing_header` into `DetailNode`, serialize via `detail_json::to_json_string`. For XML `#text` structs, extract `#text` field's classified `type` and attach `xml_text: true`, `primary_field: "#text"`, `primary_type`.
  - Update `PARAMETERS` in `profile_agg.rs` to `[Parameter::any("col"), Parameter::optional("header", "VARCHAR")]` and register `bind: Some(profile_bind)`.
  - Update `DOCS` in `crates/finetype-duckdb/src/lib.rs` for `finetype_profile` (aggregate) and `finetype_detail` (aggregate).
- [ ] **Step 3: Run verification**
  - `cargo test -p finetype_duckdb`
  - `cargo clippy -p finetype_duckdb --all-targets -- -D warnings`
  - `make build-extension` and smoke test in `duckdb -unsigned` on `STRUCT`, `LIST`, `DATE`, `GEOMETRY`, `VARIANT`, `VARCHAR`.
- [ ] **Step 4: Commit Task 4**

---

### Task 5: Whole-Table Macro `PROFILE_BODY` Alignment

**Files:**
- Modify: `crates/finetype-duckdb/src/lib.rs` (`PROFILE_BODY` and its doc comment + `DOCS` entry for `finetype_profile` table macro if wording mentions nested skip)

**Interfaces:**
- Consumes: `finetype_profile(col, header)` aggregate (Task 4), unified taxonomy labels (Task 1).
- Produces: `FROM finetype_profile('tbl')` returning `(column_name VARCHAR, type VARCHAR, confidence DOUBLE, duckdb_type VARCHAR)` with one row per top-level column, short-circuiting nested containers and direct-mapped scalars before `UNPIVOT` and `LEFT JOIN`ing model-classified columns back so all-null sampled columns never disappear.

- [ ] **Step 1: Update `PROFILE_BODY` in `crates/finetype-duckdb/src/lib.rs`**
  - In `types` CTE, classify `ty` (`typeof(COLUMNS(*))` from `LIMIT 1`):
    - Short-circuit `short_circuit` boolean + exact `direct_type`, `direct_confidence`, `direct_duckdb_type`:
      - `ty LIKE 'STRUCT%' OR ty LIKE 'TUPLE%'` -> `('container.object.struct', 1.0, ty)`
      - `ty LIKE 'MAP%'` -> `('container.key_value.map', 1.0, ty)`
      - `ty LIKE 'UNION%'` -> `('container.object.union', 1.0, ty)`
      - `ty LIKE '%]'` -> `('container.array.list', 1.0, ty)`
      - `ty = 'VARIANT'` -> `('container.object.variant', 1.0, ty)`
      - `ty LIKE 'GEOMETRY%'` -> `('geography.format.geometry', 1.0, ty)`
      - `ty = 'DATE'` -> `('datetime.date.iso', 1.0, ty)`
      - `ty = 'TIME'` -> `('datetime.time.hms_24h', 1.0, ty)`
      - `ty = 'TIME_NS'` -> `('datetime.time.iso', 1.0, ty)`
      - `ty IN ('TIMETZ', 'TIME WITH TIME ZONE')` -> `('datetime.time.hms_24h', 1.0, ty)`
      - `ty IN ('TIMESTAMP', 'TIMESTAMP_S')` -> `('datetime.timestamp.sql_standard', 1.0, ty)`
      - `ty = 'TIMESTAMP_MS'` -> `('datetime.timestamp.sql_milliseconds', 1.0, ty)`
      - `ty = 'TIMESTAMP_NS'` -> `('datetime.timestamp.sql_microseconds', 1.0, ty)`
      - `ty IN ('TIMESTAMPTZ', 'TIMESTAMP WITH TIME ZONE', 'TIMESTAMP_TZ_NS')` -> `('datetime.timestamp.pg_short_offset', 1.0, ty)`
      - `ty = 'INTERVAL'` -> `('datetime.duration.iso_8601', 1.0, ty)`
      - `ty = 'UUID'` -> `('representation.identifier.uuid', 1.0, ty)`
      - `ty = 'BOOLEAN'` -> `('representation.boolean.terms', 1.0, ty)`
      - `ty IN ('BLOB', 'BIT')` -> `('unknown', 0.0, ty)`
      - `ty = '"NULL"'` -> `('unknown', 0.0, 'VARCHAR')`
  - In `melted` CTE, guard every column with `CASE WHEN typeof(COLUMNS(*)) LIKE 'STRUCT%' OR typeof(COLUMNS(*)) LIKE 'TUPLE%' OR typeof(COLUMNS(*)) LIKE 'MAP%' OR typeof(COLUMNS(*)) LIKE 'UNION%' OR typeof(COLUMNS(*)) LIKE '%]' OR typeof(COLUMNS(*)) = 'VARIANT' OR typeof(COLUMNS(*)) LIKE 'GEOMETRY%' OR typeof(COLUMNS(*)) IN ('DATE', 'TIME', 'TIME_NS', 'TIMETZ', 'TIME WITH TIME ZONE', 'TIMESTAMP', 'TIMESTAMP_S', 'TIMESTAMP_MS', 'TIMESTAMP_NS', 'TIMESTAMPTZ', 'TIMESTAMP WITH TIME ZONE', 'TIMESTAMP_TZ_NS', 'INTERVAL', 'UUID', 'BOOLEAN', 'BLOB', 'BIT', '"NULL"') THEN NULL::VARCHAR ELSE COLUMNS(*)::VARCHAR END` before `UNPIVOT` (ensuring `UNPIVOT` skips short-circuited columns without ever casting `BLOB`, `VARIANT`, `GEOMETRY`, or nested containers to `VARCHAR`).
  - `LEFT JOIN` `profiled` back onto `types` where `NOT tp.short_circuit`, emitting:
    - `COALESCE(p.type, CASE WHEN tp.column_type = 'JSON' THEN 'container.object.json' ELSE 'unknown' END)`
    - `COALESCE(p.confidence, CASE WHEN tp.column_type = 'JSON' THEN 1.0 ELSE 0.0 END)`
    - `COALESCE(p.duckdb_type, tp.column_type)`
  - `UNION ALL` the short-circuited rows and `ORDER BY column_name`.
- [ ] **Step 2: Build extension and verify `FROM finetype_profile('tbl')` live on DuckDB 2.0.1**
  - `make build-extension`
  - Test against a mixed table (all direct types, nested types, `BLOB`, `BIT`, `VARIANT`, `GEOMETRY`, all-null `JSON`, all-null `INTEGER`, all-null `DATE`, finite `DOUBLE`/`DECIMAL`) and a 0-row table via `duckdb -unsigned`.
- [ ] **Step 3: Commit Task 5**

---

### Task 6: DuckDB 2.0.1 SQL Test Suite, Doc Gates, Taxonomy Examples Baseline, and Doc Fold

**Files:**
- Modify: `test/sql/finetype.test` (update `parameter_types` assertion `[VARCHAR, VARCHAR]` -> `[ANY, VARCHAR]` and `finetype_detail(l)` over `VARCHAR[]` to verify native `LIST` profiling while keeping `finetype_detail(list(value))` nested-aggregate error)
- Create: `test/sql/finetype_nested_types.test` (comprehensive SQL logic tests covering every item in spec Section 5.7)
- Modify: `docs/ARCHITECTURE.md`, `README.md`, `docs/DEVELOPMENT.md`, `CLAUDE.md` (document native `ANY` aggregates, direct-mapped scalar policy, nested `finetype_detail` JSON tree including XML `#text`, `samples` semantics, finite-float parity scope, and updated `FROM finetype_profile('tbl')`)
- Modify: `output/taxonomy-examples/baseline.json` (refresh via `scripts/test_taxonomy_examples.py --update-baseline` for the 6 new DuckDB-native leaves)
- Delete: `docs/superpowers/specs/2026-12-10-nested-types-in-place-design.md`, `docs/superpowers/plans/2026-12-14-nested-types-in-place.md` (after folding into repo docs, before final branch review)

**Interfaces:**
- Consumes: built `target/release/finetype.duckdb_extension`, `target/release/finetype`, `models/default`.
- Produces: green Rust workspace tests, green SQL tests, green doc/catalog/example/readonly gates, and folded durable docs.

- [ ] **Step 1: Update `test/sql/finetype.test` and create `test/sql/finetype_nested_types.test`**
  - Cover every requirement in spec Section 5.7 and Review Focus items 1 to 5:
    - All direct-mapped native types (`DATE`, `TIME`, `TIME_NS`, `TIMETZ`, `TIMESTAMP`, `TIMESTAMP_S`, `TIMESTAMP_MS`, `TIMESTAMP_NS`, `TIMESTAMPTZ`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`, `GEOMETRY('OGC:CRS84')`, `SQLNULL`, `BLOB`, `BIT`)
    - Model-classified scalars (`VARCHAR`, `JSON`, all-null `JSON`, `ENUM`, integers, `HUGEINT`, `UHUGEINT`, `FLOAT`, `DOUBLE` incl. `100.0` and `NaN`/`Infinity`, `DECIMAL` across widths 4/9/18/38 incl. `5.00`/`-0.05`, `BIGNUM`)
    - Containers (`STRUCT`, `TUPLE`, nested `STRUCT`, special-character field names `"a\"b"`/`"c\\d"`, XML `STRUCT("#text", "@unit")` with header propagation, `LIST<scalar>`, `LIST<STRUCT>`, `LIST<LIST>`, `ARRAY`, `MAP`, `UNION`, `VARIANT`, nested `STRUCT(g GEOMETRY, v VARIANT)`, `LIST<GEOMETRY>`, constant literals)
    - Sparse struct fields (20/1000 populated), NULL parent rows, empty lists, all-null columns/leaves, multi-group `GROUP BY`, `FILTER`, `ORDER BY`, multi-threaded `combine` (>10,000 rows), `ft_profile`/`ft_detail` alias parity
    - Whole-table `FROM finetype_profile('tbl')` on a mixed table (<= 100 rows) + 0-row table + parity assertions across `finetype_profile(col, '<col>')`, `finetype_profile(col::VARCHAR, '<col>')`, and `FROM finetype_profile('tbl')` for finite `DOUBLE` (`100.0`) and `DECIMAL(10, 2)` (`5.00`).
- [ ] **Step 2: Refresh `output/taxonomy-examples/baseline.json` and fold durable docs**
  - Build release binary (`cargo build --release -p finetype-cli`) and run `FINETYPE_BIN=target/release/finetype python3 scripts/test_taxonomy_examples.py --update-baseline`, verifying zero regressions on all 259 prior types and the 6 new DuckDB-native leaves cleanly recorded in `acknowledged_gaps`.
  - Update `docs/ARCHITECTURE.md`, `README.md`, `docs/DEVELOPMENT.md`, and `CLAUDE.md` with the durable architecture, wire-format, and usage documentation (including `samples` semantics and finite-float parity scope).
- [ ] **Step 3: Run full verification suite**
  - `cargo fmt --all -- --check`
  - `cargo clippy --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo run -- check`
  - `cargo machete`
  - `make build-extension`
  - Run all SQL tests in `test/sql/` (`finetype.test`, `finetype_function_docs.test`, `finetype_order_by.test`, `finetype_nested_types.test`) against `target/release/finetype.duckdb_extension`
  - `make check-docs` (`check_doc_taxonomy_counts.py`, `check_duckdb_catalog.py`, `check_sql_examples.py` + all `--self-test`s)
  - `make check-extension-readonly`
  - `FINETYPE_BIN=target/release/finetype python3 scripts/test_taxonomy_examples.py`
- [ ] **Step 4: Commit Task 6**
