# Native In-Place Typing of DuckDB Nested Types

**Date:** 2026-12-10
**Status:** Approved
**Scope:** FineType's unified taxonomy (`labels/`, `finetype-core`) and DuckDB 2.0 extension (`finetype-duckdb`).

## 1. Intent and Why

Analysts loading real-world JSON, NDJSON, Parquet, GeoJSON, and XML files into DuckDB 2.0 work directly with DuckDB's native nested and spatial types (`STRUCT`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`, and core `GEOMETRY`). Today every function in FineType's DuckDB extension accepts only `VARCHAR`. Callers must either cast whole columns to text (flattening nested containers into DuckDB display strings and throwing away DuckDB's physical types) or write manual SQL to extract and cast every leaf path one by one. Whole-table profiling (`FROM finetype_profile('tbl')`) skips `STRUCT`, `LIST`, `ARRAY`, `MAP`, and `UNION` columns with a placeholder message, and silently lets `VARIANT` columns fall through into a text cast.

This design keeps FineType strictly on value-shaped questions while preserving DuckDB's native type fidelity. Given any DuckDB column, FineType reads the values as DuckDB presents them without casting containers to text, types every inner leaf field or element across rows in place, and leaves relational reshaping (deciding which nested collections should become separate tables) to downstream tools such as dovetail.

## 2. Goals, Non-Goals, and Anti-Goals

### Goals

- **Preserve DuckDB native types in `finetype_profile` and `finetype_detail`:** accept `ANY` column type through DuckDB 2.0's v2 C API instead of `VARCHAR` only, reading `STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, and typed scalar vectors directly without casting containers to text.
- **Type every nested leaf across rows in place:** recursively inspect `STRUCT`/`TUPLE` fields (carrying field names as header hints), `LIST`/`ARRAY` elements, `MAP` keys and values, and `UNION` members, pooling an independent reservoir sample per leaf path across all non-null rows and merging proportionally across parallel workers.
- **Handle XML `#text` structs cleanly:** when a `STRUCT` carries a `#text` field alongside XML attributes or inline markup fields (as produced by DuckDB XML readers), surface `#text` as the struct's primary semantic value while still typing sibling attribute fields beside it.
- **Trust unambiguous DuckDB physical types directly:** map `DATE`, `TIME`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, and `GEOMETRY` directly from their DuckDB logical type at confidence `1.0` (and map literal `SQLNULL` cleanly to `unknown` at confidence `0.0`) without running text-based model inference, while still running `ColumnClassifier` on `VARCHAR`, `ENUM`, and numeric (`INTEGER`, `BIGINT`, `FLOAT`, `DOUBLE`, `DECIMAL`, `HUGEINT`, `BIGNUM`, etc.) columns and leaves where DuckDB's storage type is broader than the semantic type.
- **Keep one unified taxonomy:** add six DuckDB-native container and geometry types to `labels/` (`container.object.struct`, `container.array.list`, `container.key_value.map`, `container.object.variant`, `container.object.union`, and `geography.format.geometry`) so the extension, CLI taxonomy exports, Frictionless descriptors, docs, and Brightfield icons never diverge.
- **Preserve full backwards compatibility for existing SQL callers:** keep `finetype_profile(col)` returning its fixed 3-field `STRUCT("type" VARCHAR, "confidence" DOUBLE, "duckdb_type" VARCHAR)`, keep `finetype_detail(col)` returning a JSON `VARCHAR` over the exact same aggregate state with all existing top-level keys unchanged (extending the JSON object with the recursive nested profile tree), and keep all deprecated `ft_*` aliases in lockstep until their scheduled removal.
- **Align whole-table profiling:** keep `FROM finetype_profile('tbl')` at one row per top-level column, updating its nested/native branch to handle `STRUCT`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`, and `GEOMETRY` cleanly with their taxonomy label and DuckDB type instead of emitting a placeholder warning or casting `VARIANT` to text.

### Non-Goals

- **No relational reshaping or table extraction in FineType.** FineType leaves nested columns in place and reports value-shaped types only; proposing child tables, unnesting, or repacking belongs to downstream modelling tools.
- **No direct C-API child traversal of `VARIANT` in v1.** DuckDB 2.0.1's v2 C API does not expose a vector view layout, child vectors, or child-value getters for `VARIANT`. In v1, `VARIANT` is reported cleanly as `container.object.variant`; downstream SQL callers extract `VARIANT` paths in DuckDB SQL until DuckDB adds v2 C-API child access, at which point FineType can adopt it behind the same `ANY` signature without breaking callers.
- **No retraining of the 244-label Sense model.** The six new leaves are taxonomy-live and produced deterministically from DuckDB's logical type, matching the established pattern for recent taxonomy additions (`identity.occupation.soc`, `technology.filesystem.filename`, `finance.securities.ticker`).
- **No change to scalar functions (`finetype_infer`, `finetype_cast`, `finetype_unpack`, `finetype_validate_text`) or `finetype_validate(tbl, schema)` in this design.** Those stay `VARCHAR`-typed; nested validation or sentinel quality checks on DuckDB-typed columns are separate work.
- **No expansion of `FROM finetype_profile('tbl')` into dotted sub-path rows.** Whole-table profiling stays one row per top-level column; callers needing inner leaf types call `finetype_detail(col)` on nested columns.

### Anti-Goals (Failure Modes to Prevent)

- **Taxonomy divergence:** emitting ad-hoc label strings from the DuckDB extension that do not exist in `labels/` would break icon lookups, Frictionless mappings, and taxonomy-wide invariants across downstream tools.
- **Penalising sparse struct fields for parent NULLs:** if a struct field is populated in 20 of 1,000 rows, pooling must sample from those 20 non-null field values rather than filling the reservoir with empty entries or treating the field as `unknown`.
- **Silent text-cast fallback on nested or `VARIANT` columns:** neither `finetype_profile(col)` nor `FROM finetype_profile('tbl')` may flatten a `STRUCT`, `LIST`, `MAP`, `UNION`, `VARIANT`, or `GEOMETRY` column into DuckDB display text and feed that text to the classifier.
- **Unbounded memory on wide or deeply nested columns:** deeply nested or very wide structs must stay bounded in aggregate state memory and recursion depth rather than exhausting memory or overflowing the stack during `update` and `combine`.
- **Breaking `finetype_profile` and `finetype_detail` sample parity:** over the same rows, `finetype_detail(col)` must continue to explain the exact verdict and sample that `finetype_profile(col)` produces.

## 3. Empirical Constraints (DuckDB 2.0.1 v2 C API & Classifier Boundary)

Verified directly against the vendored DuckDB 2.0.1 headers (`crates/finetype-duckdb-sys/vendor/duckdb_v2.h`), `crates/finetype-duckdb`, and DuckDB `v2.0.1`:

1. **One signature per aggregate name:** DuckDB's v2 C API refuses a second aggregate registered under an existing name and has no aggregate function sets. Accepting both scalars and nested types therefore uses one signature `(col ANY, header VARCHAR := NULL)` with `DUCKDB_V2_LOGICAL_TYPE_ID_ANY` on `col` and `header` optional.
2. **Bind-time inspection and bind data:** `duckdb_v2_aggregate_function_set_bind_callback` receives `duckdb_v2_function_bind_info_handle`, exposes the concrete bound argument type via `duckdb_v2_function_bind_get_arg_type`, walks every composite type parameter via `duckdb_v2_logical_type_get_id`, `duckdb_v2_logical_type_get_name`, `duckdb_v2_logical_type_get_param_count`, and `duckdb_v2_logical_type_get_param`, and attaches immutable `bind_data` via `duckdb_v2_function_bind_set_bind_data` that every later callback (`size`, `init`, `update`, `combine`, `finalize`, `destroy`) reads via `*_get_bind_data`. Note that `duckdb_v2_function_bind_get_arg_name` returns the parameter name (`col`), not the SQL column name.
3. **Native nested vector reading in `update`:** `duckdb_v2_vector_flatten` materialises `CONSTANT`, `DICTIONARY`, `FSST`, `SEQUENCE`, and `SHREDDED` vectors to `FLAT`. `duckdb_v2_vector_get_child` and `duckdb_v2_vector_get_view` read `STRUCT`/`TUPLE` field vectors, `LIST` entries (`duckdb_v2_list_entry { offset, length }` over child `0`), `ARRAY` strided elements (child `0`, stride = array size), `MAP` entries (`list_entry` over child `0` `STRUCT(key, value)`), `UNION` tag (`UTINYINT` child `0`) plus members (`1..=N`), and typed leaf arrays without SQL casts.
4. **Hard v2 C-API boundary on `VARIANT`:** `DUCKDB_V2_LOGICAL_TYPE_ID_VARIANT` (109) is detectable at bind time, but `vector_get_view` has no committed layout for `VARIANT`, `vector_get_child_count` returns `0`, `value_get_child_count` returns `0`, there are no `duckdb_v2_variant_*` functions, and aggregate `update` receives no `context`/`factory` handle to run `value_cast` or `vector_cast` (and `bind`'s factory does not outlive `bind`).
5. **Text-in classifier boundary:** `finetype_model::ColumnClassifier` classifies `&[String]` samples (with optional `&str` header hint). Reading DuckDB vectors natively eliminates container-level text casts and preserves DuckDB's physical leaf types, while numeric and `VARCHAR` leaves sent to `ColumnClassifier` format natively in Rust into their canonical text representation.
6. **Extension catalog and taxonomy gates:** CI runs `scripts/check_duckdb_catalog.py` (which verifies `DOCS`, parameter names, return types, `docs/ARCHITECTURE.md`, `README.md`, and `ft_*` alias parity against a loaded local build), `test/sql/finetype_function_docs.test`, `scripts/check_sql_examples.py`, `finetype check` (100% taxonomy-to-generator alignment), `precise_audit`, and `random_confirm_rate`.

## 4. Approaches Considered

| Approach | Summary | Trade-offs |
|---|---|---|
| **A: Native DuckDB v2 C-API `ANY` aggregates + unified taxonomy leaves** *(Selected)* | Change `finetype_profile(col, header)` and `finetype_detail(col, header)` to take `ANY` with a `bind` callback, traverse `STRUCT`/`LIST`/`ARRAY`/`MAP`/`UNION` child vectors directly across rows with per-leaf reservoirs, fast-path unambiguous DuckDB scalar types, keep `finetype_profile` as its 3-field `STRUCT`, extend `finetype_detail`'s JSON with the nested tree, and add the six native container/geometry leaves to `labels/`. | Preserves DuckDB's native nested and scalar fidelity without text casts, keeps value-shaped typing inside FineType where it belongs, keeps one unified taxonomy across CLI/extension/Brightfield, and stays backwards-compatible for every existing SQL caller. Requires v2 C-API bind/vector plumbing in `capi.rs` and recursive reservoir state in `profile_agg.rs`. |
| **B: Keep extension `VARCHAR`-only and use SQL path-extraction macros** | Leave `finetype_profile` and `finetype_detail` accepting `VARCHAR` only; callers or generated SQL extract every nested path, cast leaves to `VARCHAR`, and call `finetype_profile` per path. | Zero C-API changes, but discards DuckDB's native types via text casts, requires dynamic SQL generation for arbitrary nesting depths, cannot handle `GEOMETRY`/`MAP`/`#text` cleanly inside one call, and leaves `finetype_profile(struct_col)` failing or flattening to display text. |
| **C: Extension-only container labels outside `labels/`** | Implement Approach A's v2 C-API traversal, but emit two-part extension-only strings (`container.struct`, `container.list`) without adding them to `labels/`. | Avoids touching `finetype-core` and taxonomy tests, but diverges the extension's output vocabulary from FineType's taxonomy, breaking icon lookups, Frictionless type mappings, and the invariant that every emitted non-`unknown` label exists in `labels/`. |

**Selected:** **Approach A**, chosen because preserving DuckDB's native types without casting to text and keeping a single unified taxonomy across the extension, CLI, docs, and Brightfield are both core product requirements.

## 5. Architecture and Design

### 5.1 Unified Taxonomy Additions (`labels/`, `finetype-core`)

Add six DuckDB-native leaves to `labels/` (bringing the taxonomy from 253 to 259 definitions), taxonomy-live and not predicted by the 244-label Sense model:

| Key | File | `broad_type` | `frictionless.type` | `icon` | Role |
|---|---|---|---|---|---|
| `container.object.struct` | `labels/definitions_container.yaml` | `STRUCT` | `object` | `braces` | Native DuckDB `STRUCT` and unnamed `TUPLE` columns |
| `container.array.list` | `labels/definitions_container.yaml` | `LIST` | `array` | `list` | Native DuckDB `LIST` (`T[]`) and fixed-size `ARRAY` (`T[N]`) columns; `duckdb_type` preserves `T[]` vs `T[N]` |
| `container.key_value.map` | `labels/definitions_container.yaml` | `MAP` | `object` | `key` | Native DuckDB `MAP(K, V)` columns |
| `container.object.variant` | `labels/definitions_container.yaml` | `VARIANT` | `any` | `package` | Native DuckDB 2.0 `VARIANT` columns |
| `container.object.union` | `labels/definitions_container.yaml` | `UNION` | `any` | `git-branch` | Native DuckDB `UNION(...)` columns |
| `geography.format.geometry` | `labels/definitions_geography.yaml` | `GEOMETRY` | `geojson` | `map-pin` | Native DuckDB 2.0 core `GEOMETRY` (including CRS-parameterised forms such as `GEOMETRY('OGC:CRS84')`) |

Contract for these six definitions:

- **`validation: null` and `generate: on_request`:** per the Precision Principle, these types are recognised from DuckDB's logical type rather than text regexes; `validation: null` avoids permissive regexes that confirm random strings and is already supported cleanly by `checker.rs`, `precise_audit.rs`, and `random_confirm_rate.rs`. Marking all six with `generate: on_request` keeps default `finetype generate` from emitting synthetic DuckDB display-text strings into text-model training datasets where they would collide with JSON or WKT, while still generating under `--all` and passing `finetype check`.
- **Plain-English descriptions:** each entry opens with a plain sentence for an explorer, matching repository style, and carries `designation: universal`, `locales: [UNIVERSAL]`, `format_string: null`, `transform: "{col}"`, representative `samples`, and an appropriate `tier`.
- **Generators:** add generators in `crates/finetype-core/src/generator/container.rs` and `crates/finetype-core/src/generator/geography.rs` so `finetype check` keeps 100% generator alignment.
- **Taxonomy tests, CLI scope tests, and fixtures:** update the embedded count test and `DdlInfo::duckdb_type_from_broad_type` in `crates/finetype-core/src/taxonomy.rs` (adding arms for `MAP`, `UNION`, `VARIANT`, and `GEOMETRY` alongside `STRUCT` and `LIST` so core DDL mappings match the extension), the row-count assertion in `crates/finetype-core/tests/precise_audit.rs`, `tests/fixtures/precise_audit.tsv`, `ON_REQUEST` in `crates/finetype-cli/tests/generate_scope.rs` (expanding from 3 to 9 leaves), and `crates/finetype-duckdb/src/type_mapping.rs` (mapping the six keys to `"STRUCT"`, `"LIST"`, `"MAP"`, `"VARIANT"`, `"UNION"`, `"GEOMETRY"` respectively).

### 5.2 Aggregate Surface and Registration (`finetype-duckdb`)

Both `finetype_profile` and `finetype_detail` (and their deprecated `ft_profile` and `ft_detail` aliases while active) change parameter `col` from `VARCHAR` to `ANY`, keeping `header` as optional `VARCHAR` defaulting to `NULL`:

- **Signature:** `(col ANY, header VARCHAR := NULL)` registered with `receives_nulls = true` and a v2 `bind` callback (`duckdb_v2_aggregate_function_set_bind_callback`).
- **Return types stay fixed and backwards-compatible:**
  - `finetype_profile(col[, header])` returns `STRUCT("type" VARCHAR, "confidence" DOUBLE, "duckdb_type" VARCHAR)`.
  - `finetype_detail(col[, header])` returns `VARCHAR` (JSON string).
- **Shared state and sample parity:** both aggregates keep sharing the exact same `bind`, `size`, `init`, `update`, `combine`, and `destroy` callbacks; only `finalize` differs.
- **Catalog docs:** update `DOCS` in `crates/finetype-duckdb/src/lib.rs`, `docs/ARCHITECTURE.md`, and `README.md` so `scripts/check_duckdb_catalog.py`, `test/sql/finetype_function_docs.test`, and `scripts/check_sql_examples.py` pass cleanly.

### 5.3 Bind-Time Type Tree and Scalar Classification Policy

During `bind`, FineType reads argument 0's `duckdb_v2_logical_type_handle`, builds an immutable Rust `TypeNode` tree (including DuckDB's formatted type text from `duckdb_v2_logical_type_to_text`), assigns every sampled leaf a dense slot index, and stores the tree in `bind_data` (freed by the `duckdb_v2_opaque` destructor).

Scalar leaves follow a two-way policy based on their DuckDB logical type:

1. **Direct native mapping (confidence `1.0`, no ML call, count non-null observations only):**

   Already-typed DuckDB temporal, boolean, UUID, and interval columns have binary storage and no text format of their own. Each maps to its closest semantic representative in the taxonomy (providing `broad_type`, icon, and display category while `duckdb_type` carries DuckDB's exact logical type text, preserving timezone awareness and sub-second precision); text-only metadata on those taxonomy definitions (`format_string`, `transform`, and regex `validation`) applies to text columns and does not describe a DuckDB binary column's storage encoding.

| DuckDB logical type | FineType label | `duckdb_type` | Notes |
|---|---|---|---|
| `DATE` | `datetime.date.iso` | `DATE` | Matches `DATE::VARCHAR` (`YYYY-MM-DD`) |
| `TIME` | `datetime.time.hms_24h` | `TIME` | Matches `TIME::VARCHAR` (`HH:MM:SS` and fractional seconds up to 6 digits) |
| `TIME_NS` | `datetime.time.iso` | `TIME_NS` | Semantic representative covering nanosecond fractional precision |
| `TIME_TZ` | `datetime.time.hms_24h` | `TIME WITH TIME ZONE` (logical type text) | Taxonomy has no zoned time-only leaf; `duckdb_type` preserves timezone awareness |
| `TIMESTAMP` / `TIMESTAMP_S` | `datetime.timestamp.sql_standard` | Logical type text (`TIMESTAMP`, `TIMESTAMP_S`) | Zoneless SQL timestamp representative (never `iso_8601`, which claims UTC `Z`; fractional `TIMESTAMP` rows print a decimal suffix in DuckDB `::VARCHAR`) |
| `TIMESTAMP_MS` | `datetime.timestamp.sql_milliseconds` | `TIMESTAMP_MS` | Zoneless millisecond SQL timestamp representative |
| `TIMESTAMP_NS` | `datetime.timestamp.sql_microseconds` | `TIMESTAMP_NS` | Closest zoneless sub-second SQL timestamp representative (`duckdb_type` preserves nanosecond precision) |
| `TIMESTAMP_TZ` / `TIMESTAMP_TZ_NS` | `datetime.timestamp.pg_short_offset` | Logical type text (`TIMESTAMP WITH TIME ZONE`, `TIMESTAMP_TZ_NS`) | Matches DuckDB's default UTC and whole-hour `TIMESTAMPTZ::VARCHAR` output (`YYYY-MM-DD HH:MM:SS+HH`); semantic representative for minute-offset sessions |
| `INTERVAL` | `datetime.duration.iso_8601` | `INTERVAL` | Semantic duration representative (DuckDB `INTERVAL::VARCHAR` uses SQL text such as `1 day`, not ISO-8601 duration text) |
| `UUID` | `representation.identifier.uuid` | `UUID` | Matches `UUID::VARCHAR` |
| `BOOLEAN` | `representation.boolean.terms` | `BOOLEAN` | Matches `BOOLEAN::VARCHAR` (`true` / `false`) |
| `GEOMETRY` (including CRS forms like `GEOMETRY('OGC:CRS84')`) | `geography.format.geometry` | Logical type text (e.g. `GEOMETRY` or `GEOMETRY('OGC:CRS84')`) | Native DuckDB 2.0 core geometry |
| `SQLNULL` (all-null literal / JSON inference) | `unknown` | `VARCHAR` (confidence `0.0`, `samples: 0`) | No concrete type |
| `BLOB` / `BIT` | `unknown` | Logical type text (`BLOB` / `BIT`, confidence `0.0`, no text decode) | Binary storage, never UTF-8 decoded |

   - **Zero-sample (all-NULL or 0-row) contract:**
     - **Direct-mapped native types (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`), containers (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`), and `JSON`:** keep the DuckDB-derived label with `confidence: 1.0`, `duckdb_type: <logical_type_text>`, and `samples: 0`. The label is known deterministically from DuckDB's schema (preserving Parquet's schema fidelity on all-null slices), while `samples: 0` honestly reports that no non-null values were observed.
     - **Model-classified native columns and leaves (`VARCHAR`, `ENUM`, integers, floats, `DECIMAL`, `HUGEINT`, `BIGNUM`):** when zero non-null values are observed (including sparse `STRUCT` fields, empty `LIST`s, inactive `UNION` members, or 0-row tables), return `("unknown", 0.0, <logical_type_text>)` with `samples: 0`. For `VARCHAR`, `<logical_type_text>` is `"VARCHAR"`, keeping existing empty-`VARCHAR` tests unchanged while preserving DuckDB's concrete type (`INTEGER`, `DOUBLE`, `DECIMAL(10,2)`, etc.) on all-null numeric/enum leaves.
     - **Literal `SQLNULL` and `BLOB`/`BIT`:** return `("unknown", 0.0, "VARCHAR")` for `SQLNULL` and `("unknown", 0.0, <logical_type_text>)` for `BLOB`/`BIT`, with `samples: 0` (or non-null row count for `BLOB`/`BIT`).

2. **Model + Sharpen classification (formatted natively in Rust from typed vectors, no SQL text cast):**

   - **`VARCHAR` (including `JSON` alias):** read bytes directly from `duckdb_v2_bytes` as today. When `logical_type_get_name` is `"JSON"`, pass values through `ColumnClassifier` as normal so JSON objects/arrays classify as `container.object.json` / `container.object.json_array` (falling back cleanly to `container.object.json` if an all-null `JSON` column has `0` samples).
   - **Numeric types (`TINYINT`, `SMALLINT`, `INTEGER`, `BIGINT`, `UTINYINT`, `USMALLINT`, `UINTEGER`, `UBIGINT`, `HUGEINT`, `UHUGEINT`, `FLOAT`, `DOUBLE`, `DECIMAL(w, s)`, `BIGNUM`):** decode values directly from the vector's native memory layout into strings matching DuckDB's `::VARCHAR` representation (specifically preserving trailing scale zeros on `DECIMAL(w, s)` such as `5.00`, preserving `.0` on whole-valued `FLOAT`/`DOUBLE` such as `100.0`, and matching DuckDB's formatting for integers, `HUGEINT`/`UHUGEINT`, and `BIGNUM`) and feed the pooled reservoir (plus header hint) to `ColumnClassifier` so semantic distinctions (`year`, `unix_seconds`, `increment`, `latitude`, `longitude`, `postal_code`, `integer_number`, `decimal_number`, etc.) remain accurate and `finetype_profile(col, header)` agrees with `finetype_profile(col::VARCHAR, header)` (and with `FROM finetype_profile('tbl')` when `header` matches the column name and the table has at most 100 rows so the macro samples every row). Non-finite floats (`NaN`, `Infinity`) are skipped when sampling for the classifier.
   - **`ENUM`:** resolve dictionary index (`u8`/`u16`/`u32` per dictionary size) via the dictionary captured at `bind` time and feed strings to `ColumnClassifier`.

### 5.4 Nested Vector Traversal and Per-Path Reservoir State

#### Container handling and header-hint propagation

During `finalize`, FineType threads a dynamic `enclosing_header: Option<&str>` down the `TypeNode` tree, starting from the group's captured `ProfileState.header`:

- **`STRUCT` and `TUPLE`:** inspect field count, field names, and child logical types at `bind`. In `update`, flatten if needed, respect parent row validity (skipping rows where the parent struct is NULL), and recurse into each child vector `vector_get_child(vec, i)`. For named `STRUCT` fields, pass `Some(field_name)` as the child's header hint (so `contact.email` passes `"email"` to `ColumnClassifier` without the caller supplying a header). For unnamed `TUPLE`s, emit positional string keys `"0"`, `"1"`, `"2"`, ... in the JSON `"fields"` object (avoiding empty-key collisions) and pass `None` as the classifier header hint (never passing synthetic positional names to the model).
- **XML `STRUCT("#text", ...)` special case:** at `bind`, detect any `STRUCT` that contains a field named `#text` alongside one or more sibling fields. All fields (including `#text` and siblings) are sampled and classified independently as normal; the `#text` field inherits `enclosing_header` (such as `"price"` or `"pmid"`) rather than literal `"#text"` so the classifier receives the real element/column name. During `finalize`, `finetype_detail` surfaces the `#text` field's classified result on that struct node (with `"xml_text": true`, `"primary_field": "#text"`, and `"primary_type"`) while keeping every sibling attribute inside `"fields"`. On `finetype_profile(col)`, a top-level `STRUCT("#text", ...)` still reports `container.object.struct` (consistent with every `STRUCT` column).
- **`LIST` and `ARRAY`:**
  - `LIST`: flatten if needed, read `duckdb_v2_list_entry { offset, length }` from `vector_get_view` for every non-null parent row, and recurse into `vector_get_child(vec, 0)` over each entry's `[offset .. offset + length)` slice. Empty lists (`length == 0`) contribute no element samples and do not pollute the child reservoir.
  - `ARRAY`: read fixed `array_size` at `bind`, flatten if needed, and for each non-null parent row `r`, recurse into `vector_get_child(vec, 0)` over `[r * array_size .. (r + 1) * array_size)`.
  - The child element inherits `enclosing_header` (so `finetype_detail(emails, 'emails')` and `contact.emails VARCHAR[]` pass `"emails"` into the element classifier). Recursive nesting (`LIST<STRUCT<...>>`, `STRUCT<LIST<...>>`, `LIST<LIST<...>>`, `LIST<MAP<...>>`) works uniformly by passing active row/element index slices to the recursive sampler.
- **`MAP`:** read `duckdb_v2_list_entry { offset, length }` for non-null parent rows, obtain `entries = vector_get_child(vec, 0)` (`STRUCT(key, value)`), and recurse separately into `vector_get_child(entries, 0)` (keys) and `vector_get_child(entries, 1)` (values) over the active entry ranges. Keys and values maintain separate reservoirs; keys pass `Some("key")` and values pass `enclosing_header.or(Some("value"))` as their header hints.
- **`UNION`:** read `tag = vector_get_child(vec, 0)` (`UTINYINT`) and member vectors `vector_get_child(vec, 1..=N)`. For each non-null parent row, sample only from the active member vector indicated by `tag[row]`. Each member keeps its own reservoir and passes `Some(member_name)` as its header hint.
- **`VARIANT`:** at `bind`, record `TypeNode::Variant`. In `update`, count non-null rows only (via validity check or `vector_get_value` / `value_is_null` without calling `vector_get_view` or `vector_get_child`). In `finalize`, emit `container.object.variant`, confidence `1.0`, `duckdb_type: "VARIANT"`, and `samples` equal to non-null row count.

#### Aggregate state, sampling, and bounds

- **Per-leaf independent reservoirs:** each `ProfileState` allocates one slot per leaf in the `TypeNode` tree (a flat `Vec<LeafReservoir>` indexed by the leaf's slot ID, lazily allocated on first row). Every leaf runs the existing Algorithm R reservoir (cap `PROFILE_SAMPLE_CAP = 100`, SplitMix64 PRNG) and proportional-weight `combine` (already proven in `profile_agg.rs`).
- **Sparse fields stay healthy:** a NULL value in a struct field (or an empty list row) never enters that leaf's reservoir and never increments its `seen` count, so sparse fields inside wide structs or union members accumulate up to 100 real non-null samples across the whole column.
- **Top-level row count and container non-null count:** `ProfileState` tracks `non_null_rows` for the top-level column so nested containers report accurate `samples` counts even when child lists are empty or sparse.
- **Safety bounds (calls made on the author's behalf):** cap recursive traversal at max depth `16` and max distinct leaf slots `256` per column. Any subtree past those limits is stopped cleanly at bind time and reported in `finetype_detail` with `"truncated": true` (never panicking or exhausting memory on degenerate schemas).

### 5.5 Output Wire Format (`finetype_profile` and `finetype_detail`)

#### `finetype_profile(col[, header])`

Unchanged 3-field `STRUCT("type" VARCHAR, "confidence" DOUBLE, "duckdb_type" VARCHAR)`:

- **Scalar column:** identical to today for `VARCHAR`; native-typed scalars return their direct or model-classified label, confidence, and `duckdb_type` (using DuckDB's logical type text for direct-mapped native types like `GEOMETRY('OGC:CRS84')` or `type_mapping::to_duckdb_type(&label)` for model-classified columns).
- **Nested column (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`):** returns `(container_label, 1.0, logical_type_text)`, e.g. `('container.object.struct', 1.0, 'STRUCT(id INTEGER, email VARCHAR)')` or `('container.object.variant', 1.0, 'VARIANT')`.

#### `finetype_detail(col[, header])`

Keeps its JSON `VARCHAR` return type and preserves **every existing top-level key** (`type`, `confidence`, `duckdb_type`, `samples`, plus `votes` and optional `disambiguation` on model-classified leaves, and optional `error` on failure). For nested columns, adds `"container"` plus the recursive child key(s):

- **`STRUCT` / `TUPLE`:** adds `"container": "struct"` (or `"tuple"`) and `"fields": { "<field_name>": <Node>, ... }` in declared field order (for XML `#text` structs, also adds `"xml_text": true`, `"primary_field": "#text"`, and `"primary_type": "<#text label>"`).
- **`LIST` / `ARRAY`:** adds `"container": "list"` (or `"array"`, with `"array_size": N` for fixed-size `ARRAY`) and `"element": <Node>`.
- **`MAP`:** adds `"container": "map"`, `"keys": <Node>`, and `"values": <Node>`.
- **`UNION`:** adds `"container": "union"` and `"members": { "<member_name>": <Node>, ... }`.
- **`VARIANT`:** adds `"container": "variant"` (no child tree in v1).

Illustrative `finetype_detail(col)` JSON for `LIST<STRUCT<id INTEGER, email VARCHAR, joined DATE>>`:

```json
{
  "type": "container.array.list",
  "confidence": 1.0,
  "duckdb_type": "STRUCT(id INTEGER, email VARCHAR, joined DATE)[]",
  "samples": 50,
  "container": "list",
  "element": {
    "type": "container.object.struct",
    "confidence": 1.0,
    "duckdb_type": "STRUCT(id INTEGER, email VARCHAR, joined DATE)",
    "samples": 124,
    "container": "struct",
    "fields": {
      "id": {
        "type": "representation.identifier.increment",
        "confidence": 0.94,
        "duckdb_type": "BIGINT",
        "samples": 100,
        "votes": { "representation.identifier.increment": 0.94 }
      },
      "email": {
        "type": "identity.person.email",
        "confidence": 0.99,
        "duckdb_type": "VARCHAR",
        "samples": 100,
        "votes": { "identity.person.email": 0.99 }
      },
      "joined": {
        "type": "datetime.date.iso",
        "confidence": 1.0,
        "duckdb_type": "DATE",
        "samples": 124
      }
    }
  }
}
```

Every nested JSON string is built with `serde_json` (rather than `format!` string interpolation) so arbitrary field names containing quotes, backslashes, or `#text` always produce valid JSON.

### 5.6 Table Macro `finetype_profile(tbl)`

Update `PROFILE_BODY` in `crates/finetype-duckdb/src/lib.rs` so whole-table profiling stays consistent with single-column `finetype_profile(col)`:

- Keep one row per top-level column (`column_name`, `type`, `confidence`, `duckdb_type`).
- Short-circuit both nested containers (`STRUCT%`, `TUPLE%`, `MAP%`, `UNION%`, `%[]` / `%]`, `VARIANT`) and direct-mapped native scalar types (`DATE`, `TIME`, `TIME_NS`, `TIMETZ`, `TIME WITH TIME ZONE`, `TIMESTAMP%`, `INTERVAL`, `UUID`, `BOOLEAN`, `BLOB`, `BIT`, `GEOMETRY%`, `"NULL"`) directly in the `types` CTE, returning the exact same taxonomy label, confidence (`1.0`, or `0.0` for `BLOB`/`BIT`/`"NULL"`), and `duckdb_type` as `finetype_profile(col)`.
- Guard the `melted` CTE with `CASE WHEN <direct_or_nested_type> THEN NULL::VARCHAR ELSE COLUMNS(*)::VARCHAR END` before `UNPIVOT` so only model-classified columns (`VARCHAR`, `JSON`, `ENUM`, numeric types) are cast and profiled, preventing `BLOB` text decoding, `VARIANT` stringification, or `GEOMETRY` cast failures.
- `LEFT JOIN` the `profiled` CTE back onto the model-classified columns in `types` so, on any table with at least one row, a column with no non-null values in the macro's bounded `USING SAMPLE 100 ROWS` scan does not vanish from the output: when `tp.column_type = 'JSON'` and `profiled` has no rows, return `('container.object.json', 1.0, 'JSON')`; for all other model-classified columns (`VARCHAR`, `ENUM`, numeric types) with no sampled non-null values, return `('unknown', 0.0, tp.column_type)`. Note: because `types` reads `SELECT typeof(COLUMNS(*)) FROM query_table(tbl) LIMIT 1`, a 0-row table continues to return 0 rows from `FROM finetype_profile('tbl')`; and because `finetype_profile(tbl)` intentionally bounds its scan to 100 rows while single-column `finetype_profile(col)` scans every row, very sparse model-classified columns can hit this fallback in the table macro even when non-null values exist outside the 100-row sample.

### 5.7 Verification and Gates

Implementation must pass all existing repository gates plus targeted new coverage:

- **Rust unit tests (`cargo test`):**
  - `finetype-core`: taxonomy count (259), `finetype check` (100% generator alignment), `precise_audit`, `random_confirm_rate`, Frictionless lookup for all six new leaves.
  - `finetype-duckdb`: `TypeNode` construction and depth/slot cap handling, native scalar formatting (integers, floats, `DECIMAL` across all 4 storage tiers, `DATE`, `TIME`, `TIMESTAMP*`, `UUID`, `INTERVAL`, `ENUM`, `BIGNUM`), per-leaf reservoir sampling and proportional `combine`, XML `#text` struct detection, and `serde_json` output structure.
- **DuckDB 2.0.1 SQL integration tests (`test/sql/`):**
  - Compiled extension spike / end-to-end tests proving `finetype_profile(col)` and `finetype_detail(col)` bind and run on `VARCHAR`, `INTEGER`, `DOUBLE`, `DECIMAL`, `DATE`, `TIMESTAMP`, `TIMESTAMPTZ`, `UUID`, `BOOLEAN`, `ENUM`, `JSON`, `GEOMETRY`, `SQLNULL`, `STRUCT`, `TUPLE`, nested `STRUCT`, XML `STRUCT("#text", ...)`, `LIST<scalar>`, `LIST<STRUCT>`, fixed-size `ARRAY`, `MAP`, `UNION`, and `VARIANT`.
  - Sparse fields inside `STRUCT`, NULL parent rows, empty lists, multi-group `GROUP BY`, `FILTER`, `ORDER BY`, and multi-threaded scans (`combine` across >10,000 rows).
  - `FROM finetype_profile('tbl')` on a table (<= 100 rows) mixing scalar, all-null `JSON`, all-null `INTEGER`/`DATE`, `STRUCT`, `TUPLE`, `LIST`, `MAP`, `VARIANT`, and `GEOMETRY` columns (plus a 0-row table case verifying `FROM finetype_profile('empty_tbl')` returns 0 rows), parity tests asserting that `finetype_profile(col, '<col>')`, `finetype_profile(col::VARCHAR, '<col>')`, and `FROM finetype_profile('tbl')` agree on `DOUBLE` (including whole values like `100.0`) and `DECIMAL(10, 2)` (including scaled values like `5.00`), and verifying every direct-mapped temporal/boolean/UUID label from Section 5.3 (`TIMESTAMP`/`TIMESTAMP_S` -> `datetime.timestamp.sql_standard`, `TIMESTAMP_MS` -> `datetime.timestamp.sql_milliseconds`, `TIMESTAMP_NS` -> `datetime.timestamp.sql_microseconds`, `TIMESTAMPTZ`/`TIMESTAMP_TZ_NS` -> `datetime.timestamp.pg_short_offset`, `TIME` -> `datetime.time.hms_24h`, `TIME_NS` -> `datetime.time.iso`, `TIMETZ` -> `datetime.time.hms_24h` with `duckdb_type = 'TIME WITH TIME ZONE'`, `DATE` -> `datetime.date.iso`, `INTERVAL` -> `datetime.duration.iso_8601`, `UUID` -> `representation.identifier.uuid`, `BOOLEAN` -> `representation.boolean.terms`).
- **Catalog and doc gates:** `scripts/check_duckdb_catalog.py`, `test/sql/finetype_function_docs.test`, `scripts/check_sql_examples.py`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo machete`.

## 6. Calls Made on the Author's Behalf

Review these defaults while reading; any can be changed before planning:

1. **Exact six taxonomy leaf names, `validation: null`, and `generate: on_request`:** `container.object.struct`, `container.array.list` (covering both `LIST` and fixed-size `ARRAY`, with `duckdb_type` preserving `T[]` vs `T[N]`), `container.key_value.map`, `container.object.variant`, `container.object.union`, and `geography.format.geometry`, all with `validation: null`, synthetic generators for `finetype check`, and `generate: on_request` so default `finetype generate` does not emit non-text DuckDB display strings into text-model training data.
2. **Zero-sample (all-NULL / 0-row) behaviour:** direct-mapped native types (`DATE`, `UUID`, `GEOMETRY`, etc.), containers, and `JSON` keep their DuckDB-derived label at `confidence: 1.0` with `samples: 0` (preserving Parquet schema fidelity on all-null slices). Model-classified native columns and leaves (`VARCHAR`, `ENUM`, integers, floats, `DECIMAL`) with zero non-null values return `("unknown", 0.0, <logical_type_text>)` with `samples: 0`. Literal `SQLNULL` returns `("unknown", 0.0, "VARCHAR")`.
3. **Header-hint propagation and `TUPLE` keys:** dynamic `enclosing_header` threads from `ProfileState.header` into nested nodes during `finalize`: named `STRUCT` fields pass their field name, XML `#text` fields inherit `enclosing_header` rather than literal `"#text"`, `LIST`/`ARRAY` elements inherit `enclosing_header`, `MAP` uses `"key"` and `enclosing_header.or("value")`, `UNION` uses member names, and unnamed `TUPLE`s use positional JSON keys `"0"`, `"1"`, ... with `None` as header hint.
4. **Top-level `STRUCT("#text", ...)` in `finetype_profile(col)`:** `finetype_profile(col)` still reports `container.object.struct` on the top-level summary, while `finetype_detail(col)` surfaces `"xml_text": true`, `"primary_field": "#text"`, and `"primary_type"` alongside all typed fields.
5. **Recursion bounds:** cap nested traversal at depth `16` and `256` leaf slots per column, setting `"truncated": true` in `finetype_detail` if exceeded.
6. **`BLOB` and `BIT` passthrough:** map `BLOB` and `BIT` to `unknown` (`confidence: 0.0`, preserving `duckdb_type: "BLOB"` / `"BIT"`) without attempting UTF-8 decoding.
7. **Full whole-table parity in `finetype_profile(tbl)`:** short-circuit both nested containers (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`) and direct-mapped native scalars (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `BLOB`, `BIT`, `GEOMETRY`, `"NULL"`) in `PROFILE_BODY`, guarding `melted` before `UNPIVOT` and `LEFT JOIN`ing back so all-null scalar columns never disappear.

## 7. Left to the Builder

The builder owns these details during planning and implementation without coming back to the author:

- Exact Rust module breakdown inside `crates/finetype-duckdb/src/` (for example `nested.rs`, `type_tree.rs`, extensions to `capi.rs` and `profile_agg.rs`).
- Exact helper structures for native vector decoding (`DATE` days-since-epoch to ISO, `DECIMAL` scaling across `i16`/`i32`/`i64`/`i128`, `UUID` bit-flipping per DuckDB's `HUGEINT` UUID representation, `BIGNUM` decoding via `duckdb_v2_bignum_decode`).
- Exact `serde_json` struct definitions for `finetype_detail`'s nested output (provided all existing top-level keys remain unchanged and `fields`/`element`/`keys`/`values`/`members` carry `type`, `confidence`, `duckdb_type`, `samples`, and model `votes`/`disambiguation` where applicable).
- Exact sample strings and icons in `labels/definitions_container.yaml` and `labels/definitions_geography.yaml` (provided `finetype check` and all taxonomy tests pass).
- Exact SQL test file organisation under `test/sql/` and task ordering in the implementation plan.
