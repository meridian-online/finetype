# FineType Development

This guide covers building, testing, and extending FineType: runtime requirements, the DuckDB extension build and SQL surface, the CLI contract, model environment variables, training pipelines, WebAssembly check-digit bindings, and repository quality gates.

## Runtime Requirements

**The `duckdb` CLI is a hard runtime dependency.** `finetype profile` and `finetype validate` shell out to the external `duckdb` binary for all CSV and Parquet ingestion and for `validate`'s materialisation step. It must be on `PATH`; otherwise both commands fail with:

```text
could not invoke duckdb CLI (is duckdb on PATH?): … Install it from https://duckdb.org/docs/installation
```

Install DuckDB via your platform package manager (`brew install duckdb`) or from [duckdb.org/docs/installation](https://duckdb.org/docs/installation). Because this is a shell-out rather than a static link, the cross-platform release build links no `libduckdb` and avoids Windows/MSVC amalgamation failures. Tested against DuckDB `v2.0.1` (the CLI smoke job). `profile` reads `sniff_csv`'s counts through DuckDB's `-json` output mode, which from 2.0.1 renders `UBIGINT` as a quoted string, so the query casts counts to `BIGINT`; a future DuckDB release that changes `-json` type rendering can break the read the same way.

## Training (Pure Rust)

All model training runs in pure Rust via the `finetype-train` crate, with no Python runtime dependency inside the training binaries.

### Multi-branch model (shipped default)

The shipped default model (`m2v8m-s43`) is a 5-branch multi-branch classifier trained through the `train-multi-branch` CLI subcommand (feature-gated behind `--features train`, `--features metal`, or `--features cuda`):

```bash
cargo run --release -p finetype-cli --features metal -- train-multi-branch ...
```

For reproducible 3-seed research runs, see `./scripts/research_potion.sh` under [Build & Test](#build--test).

### Legacy Sense, Entity, and Model2Vec binaries

The standalone binaries and `Makefile` targets below remain in `crates/finetype-train` for the older Sense and Entity classifier pipelines (not used by the shipped multi-branch inference path).

#### Prerequisites

- SOTAB CTA data at `~/datasets/sotab/cta/` (validation and test splits)
- Model2Vec artefacts at `models/model2vec/` (`model.safetensors`, `tokenizer.json`)
- Profile evaluation datasets listed in `eval/datasets/manifest.csv`

#### Pipeline targets

```bash
# 1. Prepare training data (SOTAB + profile eval + synthetic headers)
make train-prepare-sense

# 2. Generate Model2Vec type embeddings from taxonomy
make train-prepare-model2vec

# 3. Train Sense classifier (cross-attention over Model2Vec)
make train-sense

# 4. Train Entity classifier (Deep Sets MLP)
make train-entity

# Or run all four stages:
make train-all
```

#### Individual binaries

```bash
# Data preparation with custom options
cargo run --release -p finetype-train --bin prepare-sense-data -- \
    --sotab-dir ~/datasets/sotab/cta \
    --output data/sense_prod \
    --include-profile \
    --synthetic-headers \
    --header-fraction 0.5 \
    --val-fraction 0.2

# Sense model training with custom hyperparameters
cargo run --release -p finetype-train --bin train-sense-model -- \
    --data data/sense_prod \
    --output models/sense_prod/arch_a \
    --epochs 50 \
    --batch-size 64 \
    --lr 5e-4 \
    --patience 10 \
    --header-dropout 0.5

# Entity classifier training
cargo run --release -p finetype-train --bin train-entity-classifier -- \
    --sotab-dir ~/datasets/sotab/cta \
    --model2vec-dir models/model2vec \
    --output models/entity-classifier

# Model2Vec type embedding generation
cargo run --release -p finetype-train --bin prepare-model2vec -- \
    --labels-dir labels \
    --model2vec-dir models/model2vec \
    --output models/model2vec
```

#### Crate structure

```text
crates/finetype-train/
    src/
        lib.rs              # Module declarations
        multi_branch.rs     # Multi-branch training loop and table-grouped split
        sense.rs            # Legacy SenseModelA architecture
        sense_train.rs      # Legacy Sense training loop
        entity.rs           # Legacy Entity classifier + training
        training.rs         # Shared infrastructure (loss, scheduler, early stopping)
        data.rs             # Data loading, SOTAB integration, JSONL pipeline
        model2vec_prep.rs   # FPS algorithm, type embedding generation
    src/bin/
        predict_multibranch.rs      # Offline multi-branch predictor
        train_sibling_context.rs    # CLI: train-sibling-context
        train_sense.rs              # CLI: train-sense-model
        train_entity.rs             # CLI: train-entity-classifier
        prepare_sense_data.rs       # CLI: prepare-sense-data
        prepare_model2vec.rs        # CLI: prepare-model2vec
```

## DuckDB Extension Build

The DuckDB extension is the in-tree workspace crate `finetype_duckdb` (`crates/finetype-duckdb/`). Its cdylib name is `finetype` (set in `Cargo.toml`), so the compiled library is `libfinetype.{dylib,so,dll}` and the loadable artefact is `finetype.duckdb_extension`; the Cargo package stays `finetype_duckdb` so `cargo build -p finetype_duckdb` is unchanged. A DuckDB metadata footer must be appended to the compiled library before DuckDB will load it.

There are two build paths, both producing a `finetype.duckdb_extension` that loads unsigned (`duckdb -unsigned`):

### 1. Local quick build (pure Rust, no Python)

```bash
make build-release
```

This builds the cdylib and appends metadata with `finetype-build-tools`. It detects the platform (`.dylib` on macOS, `.so` on Linux) and stamps the unstable C API (`--abi-type C_STRUCT_UNSTABLE`) at `v2.0.1`, so the artefact loads on DuckDB 2.0.1 only. The extension lands at `target/release/finetype.duckdb_extension`. `make build-extension` builds and stamps the extension alone. Run the metadata tool directly when customising flags:

```bash
cargo run -p finetype-build-tools --bin append-duckdb-metadata -- \
    -l target/release/libfinetype.dylib \
    -n finetype \
    -o target/release/finetype.duckdb_extension \
    -p osx_arm64 \
    --duckdb-version v2.0.1 \
    --extension-version 0.6.68 \
    --abi-type C_STRUCT_UNSTABLE
```

The metadata format follows DuckDB's extension specification: a custom section (`duckdb_signature`) carrying platform, version, and ABI type fields, plus 256 bytes reserved for signing.

**Stripping is off on macOS.** Cargo strips debug info from release builds by default using `rust-objcopy`. Before Rust 1.98 that can leave the library's string table off an 8-byte boundary ([rust-lang/rust#157750](https://github.com/rust-lang/rust/issues/157750)), and macOS 27 refuses to load such a library when built with SDK 27 or later (`mis-aligned LINKEDIT string pool`). `.cargo/config.toml` passes `-Cstrip=none` for macOS targets, and both the `Makefile` and the macOS jobs in `release.yml` set `CARGO_PROFILE_RELEASE_STRIP=none` because `--target` builds do not forward rustflags to proc macros. The macOS extension grows by about 4%, while other platforms build as before. Setting `RUSTFLAGS` overrides `.cargo/config.toml`, so include `-Cstrip=none` when setting `RUSTFLAGS` on macOS. Remove all three workarounds once `rust-toolchain.toml` reaches Rust 1.98.

### 2. Community-extensions build contract (`extension-ci-tools`)

This is the path `duckdb/community-extensions` CI uses to rebuild the registered extension. It uses the vendored `extension-ci-tools` submodule (pinned to the head of `v2.0-cyanoptera` on 2026-10-22, as there is no tag for DuckDB 2.0), the `configure/` directory, and the contract targets in the root `Makefile`. It requires Python 3 (for the venv and metadata script) and a Rust toolchain:

```bash
git submodule update --init --recursive   # first time only
make configure                            # creates configure/venv, detects platform + version
make release                              # builds finetype_duckdb, stamps metadata
# artefact: build/release/finetype.duckdb_extension
make test_release                         # runs test/sql/*.test via the DuckDB sqllogictest runner
```

The contract targets (`configure`, `release`, `debug`, `test_release`, `test_debug`) build only `finetype_duckdb` rather than the whole workspace and copy the cdylib into `build/release/`. They include `extension-ci-tools/makefiles/c_api_extensions/base.Makefile` without `rust.Makefile`, because `rust.Makefile` runs a whole-workspace build that pulls in `finetype-train` and `finetype-eval` dependencies.

### Community channel versions

The DuckDB community channel builds per DuckDB version, so what `INSTALL finetype FROM community; LOAD finetype;` installs depends on your DuckDB version, and DuckDB 1.x builds lag this repository. Measured 2026-12-19 on `osx_arm64`:

> | DuckDB | `SELECT ft_version()` |
> |---|---|
> | 2.0.1 | `finetype 0.6.70` |
> | 2.0.0 | `finetype 0.6.68` |
> | 1.5.6 | `finetype 0.6.57` |
> | 1.5.5 | `finetype 0.6.57` |
> | 1.5.4 | `finetype 0.6.36` |
> | 1.5.3 | `finetype 0.6.23` |
> | 1.5.2 | no build published: `INSTALL` fails with HTTP 404 |
> | 1.5.1 | `INSTALL` fails: the file served is the 1.5.0 build, which 1.5.1 refuses to load |
> | 1.5.0 | `ft_version()` does not exist: the build is `finetype 0.2.0`, from before the `ft_` verbs; `SELECT finetype_version()` answers |
> | 1.4.5 | no build published: `INSTALL` fails with HTTP 404 |
> | 1.4.4 | `ft_version()` does not exist: the build is `finetype 0.2.0`, from before the `ft_` verbs; `SELECT finetype_version()` answers |
> | 1.4.3 | no build published: `INSTALL` fails with HTTP 404 |
> | 1.4.2 | no build published: `INSTALL` fails with HTTP 404 |
> | 1.4.1 | no build published: `INSTALL` fails with HTTP 404 |
> | 1.4.0 | no build published: `INSTALL` fails with HTTP 404 |

Verify the installed build with `SELECT finetype_version();` (on 0.6.69 onwards and 0.2.0) or `SELECT ft_version();` (on 0.6.23 to 0.6.68, and as a deprecated alias from 0.6.69). The table header uses `ft_version()` because it responds across 1.5.3 to 2.0.1. To run the latest build, compile from source with `make build-extension` and load it unsigned.

### One DuckDB release per build

The extension registers through DuckDB 2.0's v2 C API so each function exposes parameter names, a description, an example, and a category in `duckdb_functions()`. DuckDB ships that API as unstable (its function table changed between 2.0.0 and 2.0.1), so `USE_UNSTABLE_C_API := 1` in the `Makefile`, metadata is stamped `C_STRUCT_UNSTABLE` at `TARGET_DUCKDB_VERSION := v2.0.1`, and the artefact loads on DuckDB 2.0.1 only. Builds up to 0.6.68 used the stable C API and loaded on DuckDB 1.2 and later; DuckDB 1.x and 2.0.0 retain those builds. When DuckDB publishes a new release, `weekly-duckdb-compat.yml` opens an issue, and "Moving to a new DuckDB release" in [RELEASE.md](RELEASE.md) lists the upgrade steps.

`crates/finetype-duckdb-sys` vendors DuckDB's two v2 headers at the pinned tag (`vendor/SOURCE.txt` records tag and commit) and commits the generated bindings, so ordinary builds require no `libclang`. `scripts/regenerate_duckdb_v2_bindings.sh` regenerates them with a pinned `bindgen`, and `--check` fails if the committed file drifts (verified in the `duckdb-bindings` CI job).

Four measurements on DuckDB 2.0.1 determined the registration design:

| Question | Result |
|---|---|
| Can an aggregate be registered twice under one name, once per arity? | No. The second registration fails with `GetAlterInfo not implemented for this type`, and the API has no function sets. |
| Can one aggregate signature carry an optional second parameter? | Yes. A `header VARCHAR` parameter defaulting to `NULL` accepts `f(col)`, `f(col, NULL)`, `f(col, 'h')`, and `f(col, header := 'h')`, and `update` receives both vectors every time. |
| Can a table macro share a name with an aggregate? | Yes. `FROM f('t')` binds the macro and `f(col)` in a projection binds the aggregate, and the macro body may call the aggregate of the same name. |
| Do macros registered through the API need a writable database? | No. They register as built-in entries (`database_name = 'system'`), work on read-only databases, and write nothing to the database file. |

Design consequences:

- **`finetype_profile` and `finetype_detail` each have one signature**, `(col ANY, header VARCHAR := NULL)`, with `header` optional. A v2 `bind` callback compiles argument 0's concrete DuckDB type so nested and native columns are typed in place (see [Nested and native columns](#nested-and-native-columns)). Both register to receive NULLs, because DuckDB otherwise skips rows with a NULL argument and calls without a header pass NULL on every row.
- **The table macros are built in.** Builds up to 0.6.68 executed `CREATE OR REPLACE MACRO` on the opened database, failing on read-only files and persisting copies into writable files.
- **Legacy stored macros shadow built-ins.** A database file that an older build opened read-write keeps stored `ft_validate` and `ft_profile` macros, which DuckDB resolves before built-ins. They continue working via the deprecated `ft_` aliases; run `DROP MACRO TABLE ft_validate; DROP MACRO TABLE ft_profile;` to switch to the built-in macros.
- **Scalars keep DuckDB's default NULL handling.** A NULL constant argument returns NULL without invoking the function; NULL rows in a column reach `finetype_cast`, `finetype_unpack`, and `finetype_infer`, which return NULL for them.

Function descriptions and examples live in the `DOCS` table of `crates/finetype-duckdb/src/lib.rs`, and parameter names (`value`, `json`, `schema`, `col`, `header`, `tbl`, `path`) live in its registration code. Every function sits in the `finetype` category, and aliases describe themselves only as deprecated aliases of their twins. `test/sql/finetype_function_docs.test` fails if any function lacks a description, example, category, or explicit parameter names.

## DuckDB Extension SQL Surface (`finetype_` functions)

The extension exposes a `profile -> schema -> validate` flow mirroring the CLI so you can classify columns and validate tables directly in SQL. Every preferred function carries the `finetype_` prefix.

**Deprecated `ft_` aliases.** Every function except `finetype_package_labels` (the eight functions shipped as the primary surface from 0.6.23 to 0.6.68: `ft_infer`, `ft_profile`, `ft_detail`, `ft_validate`, `ft_validate_text`, `ft_cast`, `ft_unpack`, `ft_version`) remains registered as a deprecated alias from 0.6.69 onwards. Every alias shares the exact implementation of its `finetype_` twin; `scripts/check_duckdb_catalog.py` checks signature parity and `test/sql/finetype.test` compares results under both names. `finetype_package_labels`, added after the `ft_` surface, has no `ft_` alias.

**Renamed scalars from pre-0.6.57.** Earlier builds shipped scalars named `finetype_validate` and `finetype_detail` with different shapes. `finetype_validate` is now a table macro over a whole table; the per-value check is `finetype_validate_text`, returning a `STRUCT` instead of `VARCHAR`. `finetype_detail` is now an aggregate sharing `finetype_profile`'s state, returning one JSON row per column or group rather than one row per input value (`finetype_detail(list(col))` fails with `Binder Error: aggregate function calls cannot be nested`). See [CHANGELOG.md](../CHANGELOG.md) for the full mapping.

| Function | Scope | DuckDB kind | Mirrors CLI |
|---|---|---|---|
| `finetype_infer(value)` | one value | scalar | Single-value probe |
| `finetype_profile(table)` | whole table | SQL table macro | `profile` |
| `finetype_profile(col[, header])` and `finetype_detail(col[, header])` | a column | aggregate | `profile` |
| `finetype_validate_text(value, schema)` | one value / column | scalar -> STRUCT | per-cell validation |
| `finetype_validate(table, schema)` | a table | SQL table macro | `validate` |
| `finetype_cast` / `finetype_unpack` / `finetype_version` | one value | scalar | utilities |
| `finetype_package_labels(path)` | a `datapackage.json` | SQL table macro | reads back `profile -o datapackage` |

The two table verbs are symmetric (`finetype_profile('t')` and `finetype_validate('t', schema)`). Both are SQL table macros registered at `LOAD`, because macros expand into SQL calling `query_table(name)`, which Rust table functions cannot call directly.

### One name per granularity

The SQL surface is organised by what you pass it rather than how it is implemented:

| Input | Call | Kind |
|---|---|---|
| One value | `finetype_infer('alice@example.com')` | scalar |
| One column | `finetype_profile(email)` | aggregate |
| One column with a name | `finetype_profile(val, col)` with `GROUP BY col` | aggregate |
| A whole table | `FROM finetype_profile('people')` | table macro |

DuckDB routes `finetype_profile` by call position: `FROM finetype_profile('people')` binds the table macro, while `finetype_profile(email)` in a projection binds the aggregate.

`finetype_detail(col)` explains why a column received its label. It is a second aggregate sharing `finetype_profile`'s state, reservoir, and seed, so over the same rows in one statement its `type` matches `finetype_profile` and its `samples`, `votes`, and `disambiguation` describe that verdict. When the values fail the predicted type's rule and the veto replaces it, `vetoed_type` names the discarded prediction. It returns a JSON string, one row per column or group. For per-cell failure reasons, use `finetype_validate_text`.

The optional second argument, `header`, passes by position or by name (`finetype_profile(val, header := 'email')`) and feeds the model's header branch. The table macro passes each column's own name automatically.

**Extension and CLI parity.** Over the same values and column name, `finetype_profile` returns the same label as `finetype profile`, because both call `ColumnClassifier::profile_column`. Put any column-typing logic there rather than in one caller. `make build-extension && cargo test --release -p finetype-cli --test extension_matches_cli -- --include-ignored` checks parity on the first 100 rows of every evaluation file; above 100 rows each caller draws its own sample.

**Aggregate `ORDER BY` support.** `finetype_profile(col ORDER BY col)` and `finetype_detail(col ORDER BY col)` work on DuckDB 2.0+ and are tested in `test/sql/finetype_order_by.test`. On DuckDB 1.5 builds, order the outer statement instead (a DuckDB 1.5 aggregate ordering bug fixed in 2.0 by `duckdb/duckdb#26455`).

Earlier builds exposed `finetype_profile(list(col))` as a scalar over an assembled `LIST` before DuckDB's C API aggregate registration was wired in. Because DuckDB does not allow a scalar and aggregate to share a name, the `list()` form was replaced by the native aggregate `finetype_profile(col)` and `finetype_profile(col, h)`.

### Why `finetype_profile` is more accurate than `finetype_infer`

FineType's model is column-oriented (5 branches: character statistics, value embeddings, column statistics, header embedding, and validation pass rates pooled across values). A single value carries no column context, making `finetype_infer(v)` equivalent to profiling with sample size 1. Use `finetype_infer` only to probe a single literal; use `finetype_profile` over a column or table for accurate typing.

```sql
LOAD './target/release/finetype.duckdb_extension';

-- Demo table used in this block: a 3-row table with age, email, and phone
-- columns. Paste the whole block so the table exists for every query below.
CREATE TABLE people (age INTEGER, email VARCHAR, phone VARCHAR);
INSERT INTO people VALUES
  (34, 'jane.doe@company.co.uk', '+44 20 7946 0958'),
  (41, 'sam.patel@example.com',  '+1 202 555 0100'),
  (29, 'not-an-email',           'not-a-phone');

-- Single-value probe (no column context; weaker than column profiling):
SELECT finetype_infer('jane.doe@company.co.uk');   -- identity.person.email

-- Profile ONE column. The aggregate pools the column's values into a single
-- sample and returns one row:
SELECT finetype_profile(email) FROM people;
-- {'type': identity.person.email, 'confidence': 0.502, 'duckdb_type': VARCHAR}

-- With a header hint feeding the model's header branch:
SELECT finetype_profile(email, 'email') FROM people;
-- {'type': identity.person.email, 'confidence': 0.677, 'duckdb_type': VARCHAR}

-- As an aggregate, GROUP BY profiles each group on its own sample:
SELECT age > 30 AS older, finetype_profile(email) AS profile
FROM people GROUP BY older ORDER BY older;
-- ┌─────────┬─────────┐
-- │  older  │ profile │
-- ├─────────┼─────────┤
-- │ false   │ {…}     │
-- │ true    │ {…}     │
-- └─────────┴─────────┘

-- Profile a whole table (one row per column, the everyday form):
SELECT * FROM finetype_profile('people');
-- ┌─────────────┬───────────────────────────────────────┬────────────┬─────────────┐
-- │ column_name │ type                                  │ confidence │ duckdb_type │
-- ├─────────────┼───────────────────────────────────────┼────────────┼─────────────┤
-- │ age         │ representation.numeric.integer_number │      0.956 │ BIGINT      │
-- │ email       │ identity.person.email                 │      1.000 │ VARCHAR     │
-- │ phone       │ identity.person.phone_number          │      0.500 │ VARCHAR     │
-- └─────────────┴───────────────────────────────────────┴────────────┴─────────────┘
-- The macro uses USING SAMPLE 100 ROWS to bound work before grouping by column.
-- `confidence` is a raw DOUBLE (not rounded like `finetype_detail`'s JSON);
-- column names, `duckdb_type` values, and type labels are the stable outputs.

-- Inspect WHY a column typed as it did (`finetype_detail` shares `finetype_profile`'s
-- sample and accepts the optional `header` argument; `LIMIT` on the statement
-- does not change `samples`):
SELECT finetype_detail(email) FROM people;
-- → {"type": "identity.person.email", "confidence": 0.502, "duckdb_type": "VARCHAR", "samples": 3, "votes": {"identity.person.email": 0.502}}

-- Normalise values for safe TRY_CAST (dates -> ISO, booleans -> true/false):
SELECT finetype_cast('01/15/2024');

-- Recursively classify JSON fields:
SELECT finetype_unpack('{"host":"192.168.1.1","seen":"2024-01-15"}');

-- Every function describes itself in DuckDB's catalog:
SELECT function_name, function_type, parameters, description, examples
FROM duckdb_functions()
WHERE function_name LIKE 'finetype\_%' ESCAPE '\'
ORDER BY function_name, function_type;
```

### `profile -> schema -> validate`

Schema generation stays in the CLI (`finetype taxonomy` or `finetype profile -o json-schema`); the extension consumes a JSON Schema. The `schema` argument auto-detects inline JSON (`trim(schema) LIKE '{%'`), a `getvariable()` variable, or a file path; DuckDB short-circuits the `CASE` so inline schemas never call `read_text`.

```sql
LOAD './target/release/finetype.duckdb_extension';

-- Recreate the demo table for this section (each code fence runs independently)
CREATE TABLE people (age INTEGER, email VARCHAR, phone VARCHAR);
INSERT INTO people VALUES
  (34, 'jane.doe@company.co.uk', '+44 20 7946 0958'),
  (41, 'sam.patel@example.com',  '+1 202 555 0100'),
  (29, 'not-an-email',           'not-a-phone');

-- 1. profile: see what each column is (CLI: finetype profile)
SELECT * FROM finetype_profile('people');

-- 2. schema: generate a JSON Schema with the CLI and save to schema.json
--    finetype profile -f people.csv -o json-schema > schema.json

-- 3. validate: check the loaded table against the schema (CLI: finetype validate)
SELECT * FROM finetype_validate('people', 'schema.json');
-- ┌─────────────┬───────┬─────────┬───────────────────────────────────────┐
-- │ column_name │ total │ rejects │            sample_message             │
-- ├─────────────┼───────┼─────────┼───────────────────────────────────────┤
-- │ email       │     3 │       1 │ "not-an-email" does not match "^…$"    │
-- │ phone       │     3 │       1 │ "not-a-phone" does not match "^…$"     │
-- └─────────────┴───────┴─────────┴───────────────────────────────────────┘

-- Inline schema works through the same argument (no file required):
SELECT * FROM finetype_validate('people',
  '{"properties":{"email":{"type":"string","pattern":"^[^@]+@[^@]+\\.[^@]+$"}}}');
```

`finetype_validate_text` is the per-cell verb behind the macro. It returns a `STRUCT` naming which constraint failed (matching the CLI's `reject_errors` shape) plus `grade` (`conforms`, `noted`, or `fails`) and `note`, applying the CLI null rules (empty / `"null"` skip, and `NA` under a number or date label). Because it inspects one value at a time, whole-column `NA` detection on digit-code columns (such as postal codes where every other value is numeric) happens in `finetype_validate`. Both `valid` and `grade` use `finetype_core::check_value_against_property` (JSON Schema keywords, case-folded enum membership, check digits for `x-finetype-label` via constraint `checksum`, and note extensions), so a shape-valid value with a bad check digit fails:

```sql
SELECT finetype_validate_text('not-an-email',
  '{"type":"string","pattern":"^[^@]+@[^@]+\\.[^@]+$"}');
-- {'valid': false, 'constraint': pattern, 'message': '"not-an-email" does not match …', 'grade': fails, 'note': NULL}
```

> **JSON escaping in DuckDB SQL:** Write regex escapes such as `\.` as `\\.` inside a JSON schema string (`\.` is invalid JSON). DuckDB single-quoted strings pass backslashes literally, so `'…\\.[^@]…'` reaches the validator as valid JSON.

### Reusing accepted labels from a Data Package

`finetype_package_labels(path)` reads a Frictionless `datapackage.json` and returns one row per field across every resource: `resource`, `field`, `label` (`x-finetype-label`, or `NULL` if absent), and `nominated` (`true` when `x-finetype-nominated: true` is set, as written by `profile --nominations`). Use it to keep accepted labels fixed and run `finetype_profile` only on undecided columns:

```sql
LOAD './target/release/finetype.duckdb_extension';

CREATE TABLE people (age INTEGER, email VARCHAR, phone VARCHAR);
INSERT INTO people VALUES
  (34, 'jane.doe@company.co.uk', '+44 20 7946 0958'),
  (41, 'sam.patel@example.com',  '+1 202 555 0100');

-- Which columns already have an accepted label?
SELECT field, label FROM finetype_package_labels('datapackage.json') WHERE nominated;

-- Classify only the remaining columns: WHERE runs before the aggregate so
-- accepted columns never reach the classifier. Match resource as well as field
-- because a Data Package can contain several tables.
SELECT column_name, finetype_profile(val, column_name) AS p
FROM (UNPIVOT (SELECT COLUMNS(*)::VARCHAR FROM people)
      ON COLUMNS(*) INTO NAME column_name VALUE val)
WHERE column_name NOT IN (
  SELECT field FROM finetype_package_labels('datapackage.json')
  WHERE nominated AND resource = 'people'
)
GROUP BY column_name;
```

It is a table macro rather than an argument to `finetype_profile` because an aggregate runs once per column and would otherwise reopen the file per column while still classifying already-accepted columns.

It reads via `read_text`, so DuckDB's file access settings (`enable_external_access = false`, `allowed_directories`, and `http://` or `s3://` with `httpfs`) apply directly. The path must match one file (an unmatched glob raises an error rather than silently returning no accepted labels). Non-Data-Package JSON (missing `resources`), a field without a string `name`, a non-string `x-finetype-label`, or a non-boolean `x-finetype-nominated` all raise errors across the whole file regardless of which columns the query selects. External Table Schema paths on a resource also raise an error asking for an inline schema (which `profile -o datapackage` always emits).

### Nested and native columns

`finetype_profile(col[, header])` and `finetype_detail(col[, header])` accept `ANY` DuckDB column type natively without casting containers to text. `finetype_profile(col)` returns the top-level 3-field `STRUCT` summary (for example, `container.object.struct` with the column's DuckDB `STRUCT(...)` type), while `finetype_detail(col)` returns the recursive nested profile tree over the per-leaf reservoirs (`fields` for `STRUCT`/`TUPLE`, `element` for `LIST`/`ARRAY`, `keys`/`values` for `MAP`, `members` for `UNION`, XML `#text` unwrapping with `xml_text`/`primary_field`/`primary_type`, and passthrough for `VARIANT`). Unambiguous physical DuckDB types (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`) map directly at confidence `1.0`, while `VARCHAR`, `JSON`, `ENUM`, and numeric columns (`INTEGER` to `BIGNUM`, `DECIMAL`, finite `FLOAT`/`DOUBLE`) run through `ColumnClassifier`.

Whole-table `FROM finetype_profile('tbl')` returns one row per top-level column and short-circuits nested containers (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`) and direct-mapped scalars (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`, `BLOB`, `BIT`, `"NULL"`) directly from `typeof(COLUMNS(*))` so they match single-column `finetype_profile(col)` without text-casting. Call `finetype_detail(col)` on a nested column when you need inner leaf types.

`finetype_validate(tbl, schema)` guards nested columns (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`) because `COLUMNS(*)::VARCHAR` flattens containers to DuckDB display text, reporting an explicit skip row advising `unnest`, `to_json`, or field extraction before validating:

```text
│ addr │ NULL │ NULL │ nested STRUCT(city VARCHAR) column — unnest / to_json / extract before validating │
```

## CLI Surface

`finetype --help` lists **only the 4 public commands**. Hidden subcommands remain callable for internal tooling (CI, training data prep, sweeps, and evaluation scripts) without appearing in `--help`; they are not part of the stable public CLI contract and may change between minor versions.

| Tier | Commands |
|---|---|
| Public | `infer`, `profile`, `validate`, `taxonomy` |
| Internal (hidden) | `check`, `generate`, `resharpen`, `validate-value`, `extract-features`, `mcp`, `train-multi-branch`* |

\* `train-multi-branch` is feature-gated behind `train` (or `cuda`/`metal`, which enable it transitively). It is the only subcommand that links `finetype-train` (which bundles DuckDB's C++ library), so distributed CPU binaries omit it to keep releases small and avoid Windows MSVC build failures. Train from source with `cargo run -p finetype-cli --features train -- train-multi-branch ...`; GPU training scripts build the `finetype` binary with `--features metal` or `--features cuda` (for example, `--bin finetype --no-default-features --features metal`).

`FINETYPE_INJECT_LABEL=<label>` replaces the model's prediction before Sharpen runs, only when compiled with the non-default `inject-label` feature. `scripts/compose_predictions.py` builds a binary under `target/inject-label` to score another model's predictions through FineType's real Sharpen stack. No shipped CLI or extension binary reads this variable.

Hidden subcommands use `#[command(hide = true)]` in `clap` with no wrapper scripts or separate binaries. Hidden does not mean removed: `finetype check` still powers `make ci` and `finetype generate` still powers training data preparation.

There is no `--model` CLI flag; configure the model directory via the `FINETYPE_MODEL` environment variable (default: `models/default`).

### Commands

| Command | Purpose |
|---|---|
| `finetype infer` | Classify values (single `-i`, column default via stdin or `-f <file> --mode column`, or JSONL `--batch`). In `-o plain`, `--confidence` adds score and sample count, and `disambiguation:` prints whenever a rule fires; `-o json` and `-o csv` always include confidence and sample count, and only `-o json` names the disambiguation rule (`-o csv` prints `label,confidence,samples_used`). |
| `finetype profile -f <file>` | Profile all columns in CSV or Parquet (`-o plain\|json\|csv\|markdown\|arrow\|json-schema\|datapackage`, `--enum-threshold N`, `--verbose`). Emits **`x-finetype-enum`** per column (the observed open bounded domain `{ open, domain, distinct, rows, cohesion }` for any non-denylisted column with `distinct <= 32` and `distinct/rows <= 0.5`), decoupled from the type label. It is descriptive only and ignored by validators; validation-enforced `enum` stays conservative (`categorical`/`boolean`, added to JSON Schema when `--stats` is passed). Emitted by default in `-o json` and `-o json-schema` (without requiring `--stats`), and as `x-finetype-enum-domain` in `-o datapackage`, all sharing `finetype_core::enum_domain`. **`-o datapackage`** emits a conformant Frictionless **Data Package** descriptor (`name`/`path`/`format`/`mediatype`/`encoding`/`bytes`/`sha256`) wrapping a Table Schema mapped from each leaf's `frictionless:` entry (`finetype_core::frictionless_for`). Fields whose `NA` cells count as missing declare `missingValues: ["", "NA"]`; FineType metadata rides in `x-finetype-*` properties (`label`, `confidence`, `pii`, `locale`, `enum-domain`, `display`). `$schema` pins the v2.0 profile vendored at `vendor/frictionless/` (tested by `finetype-cli/tests/datapackage_conformance.rs`). Executable DuckDB `transform` expressions are intentionally omitted from Data Packages. |
| `finetype taxonomy [KEY]` | Print taxonomy summary, filter by `--domain` or category, or filter by exact key or glob (`identity.person.email`, `identity.person.*`). Output formats: `-o plain\|json\|csv\|json-schema\|ossie`. Schema export always returns a JSON array carrying `x-finetype-label`, `x-finetype-pii`, optional `x-finetype-icon`, and `x-finetype-docs` / `x-finetype-docs-markdown` beside `$id`. `-o json` includes `schema_id`, `docs_url`, and `docs_markdown_url`; `-o plain` prints `docs_url` under each type (`https://meridian.online/docs/finetype/types/<domain>/<category>/<type>`, plus `.md` for Markdown). **`-o ossie`** emits an Apache Ossie ontology document (`0.3.0.dev0` draft; vendored schema at `vendor/ossie/`, tested by `finetype-cli/tests/ossie_conformance.rs`) mapping each type to a `ValueType` concept; see [ARCHITECTURE.md](ARCHITECTURE.md#the-taxonomy-as-an-apache-ossie-ontology). `profile -o ossie` is an error because multi-source Ossie models belong to Dovetail. |
| `finetype validate <file> <schema>` | Schema-driven quality gate. Defaults to **check-only mode**, printing a summary and exiting `0` (no rejects), `1` (rejects), or `2` (error). Pass `--db <out.db> --table <name>` to materialise a typed table (applying per-column `TRY`-wrapped transforms from `x-finetype-label`) plus a `finetype_reject_errors` sidecar (13-column DuckDB `reject_errors` shape plus `type_confidence`, `expected_type`, `constraint_failed`, `constraint_value`). Reject types: `error_type='SEMANTIC_TYPE'` for validation failures and `error_type='TRANSFORM_FAILED'` (`constraint_failed='transform'`) for cells passing validation but failing the typed cast. Engine `constraint_failed` tokens: `pattern`, `min_length`, `max_length`, `enum`, `checksum`, `type`, `required`, `other`. `checksum` fires when a shape-valid value fails the leaf's `checksum:` check digit. Staging-NULL to typed-NULL is not a transform failure. `NA` is missing (and loads as NULL) in columns of numbers or dates (`finetype_core::na_missing_columns`) and kept as a value elsewhere. Low-cardinality columns retain the schema's `duckdb_type` rather than emitting DuckDB `ENUM`. Flags: `--append` (reuse db, increment `scan_id`; requires `--db`), `--lenient` (exit `0`). Reads inputs via `duckdb` on `PATH`. |
| `finetype check` *(hidden)* | Validate taxonomy and generator alignment. Used by `make ci`. |
| `finetype generate` *(hidden)* | Generate synthetic training data. Used by training data prep. |

### Type nominations (`profile --nominations`)

A nomination declares a column's type explicitly rather than relying on inference. Pass a JSON file (conventionally `nominations.finetype.json`, though `--nominations` accepts any path) keyed by input file stem and column name:

```json
{
  "version": 1,
  "resources": {
    "naics": {
      "description": { "label": "representation.text.plain_text", "why": "free-form descriptions" }
    }
  }
}
```

`resources` is required, `version` defaults to `1`, `label` is required, and `why` is free text recorded without interpretation.

**Nominations are taken as given.** The classifier still runs on the file so column statistics are computed uniformly, but for nominated columns its label, confidence, quality band, runner-up, and validation veto are discarded. Data drifting from a declared type is a `finetype validate` finding rather than a reason for `profile` to override the declaration.

Nominated labels pass through `finetype_core::Taxonomy::publication_for` like inferred labels and are marked so readers can separate declarations from predictions:

| Output | Marker | Confidence |
|---|---|---|
| `-o datapackage` | `x-finetype-nominated: true` | `x-finetype-confidence` omitted |
| `-o json-schema` | `x-finetype-nominated: true` | Not applicable (never carried one) |
| `-o json` | `"nominated": true` | `confidence`, `quality_band`, `runner_up` omitted |
| `-o plain` | `CONF` cell reads `decl` | No percentage or band glyph |

**Known gap for `-o csv`, `-o markdown`, and `-o arrow`:** those three formats carry fixed column layouts with no nomination marker and still emit the classifier's discarded confidence. Use `plain`, `json`, `json-schema`, or `datapackage` when distinguishing declarations from guesses matters.

Unknown keys, missing `label`, unknown taxonomy labels, labels whose Frictionless type the Data Package v2 profile rejects (`container.array.comma_separated`, which maps to `list`), and declared stems matching no input are validated upfront before profiling begins. A declared column absent from an input file is checked when that file is read (in a `--files` batch, earlier files may already have been written to `--out-dir`). Unlisted inputs or columns profile normally by inference. An *inferred* `list` still emits because it reports observed data mid-run, whereas a *nominated* `list` is rejected upfront while the caller can fix the nominations file.

## Model-Name Env Vars

Three environment variables configure model selection, plus a fourth (`FINETYPE_MODEL_REVISION`) overriding the Hugging Face commit compiled in from `.github/model-revision` (`download-model.sh` and the DuckDB extension fall back to `.github/model-revision` rather than `main`; see "The revision pin" in [RELEASE.md](RELEASE.md)):

| Env var | Used by | Purpose |
|---|---|---|
| `FINETYPE_CI_MODEL` | CI and release | Authoritative model name |
| `FINETYPE_MODEL` | CLI, eval scripts | Model directory path (default: `models/default`) |
| `FINETYPE_MODEL_DIR` | DuckDB extension | Local path override (bypasses Hugging Face download) |

CLI, DuckDB, and evaluation code do not read `FINETYPE_CI_MODEL`; the runtime default stays `models/default`.

## Build & Test

```bash
make setup              # Install git hooks (first time)
cargo build             # Build core, model, cli
cargo test              # Run test suite
cargo run -- check      # Validate taxonomy/generator alignment
make ci                 # fmt + clippy + test + check + types + check-gate-routing (default-members)
make workspace-clippy   # clippy across all workspace crates, targets, and cli train feature
make workspace-test     # test across all workspace crates
cargo build -p finetype_duckdb --release  # DuckDB extension
make eval-report        # Profile eval + actionability + dashboard

# Golden integration tests (infer, profile, validate, taxonomy)
cargo test -p finetype-cli --test cli_golden -- --ignored

# Train and evaluate a model. The script stops unless the config's valid_dim equals the
# taxonomy's label count, so for today's taxonomy make a config of that width first. The
# shipped 244-label recipe runs only from a checkout whose taxonomy has 244 labels.
./scripts/research_potion.sh --config models/<config>.json --tag <tag>   # Three seeds
./scripts/eval.sh --model models/m2v8m-s43                               # Evaluate a trained model
```

## Check Digits in a Browser (`finetype-checksum-wasm`)

All check-digit schemes (`isbn`, `iban`, `luhn`, `gs1`, and others) live in `crates/finetype-checksum`, a zero-dependency crate re-exported by `finetype-core` as `finetype_core::checksum`. It is separate because `finetype-core` does not compile for `wasm32-unknown-unknown` (its `rand` and `uuid` dependencies pull in `getrandom`; `tokenizers` now sits behind the off-by-default `tokenizer` feature).

`crates/finetype-checksum-wasm` wraps `finetype-checksum` for JavaScript so browser applications share FineType's exact check-digit verdicts. Its [README](../crates/finetype-checksum-wasm/README.md) documents building with `wasm-pack`, the JS API (`verify`, `verifyLabel`, `schemeForLabel`, `schemes`, `checksumLabels`), and parity testing: `tests/vectors.json` stores native verdicts kept current by `cargo test`, and `tests/parity.mjs` fails if the WebAssembly build disagrees with any vector. CI runs `cargo test` in the `Test` job and `tests/parity.mjs` in the `Checksum WebAssembly package` job. The package is not yet published to npm.

## Documentation Gates

Three checks fail the build when documentation drifts from code. Run all three with `make check-docs`. Each derives ground truth directly from code or build artefacts and ships a `--self-test` that mutates a scratch tree to prove the gate detects failures:

| Gate | Derives from | Catches | CI job |
|---|---|---|---|
| `scripts/check_doc_taxonomy_counts.py` | `labels/definitions_*.yaml`, via the `include_str!` list the build embeds | Every documented type, domain, and locale count across headlines and table rows | `evidence` |
| `scripts/check_duckdb_catalog.py` | `duckdb_functions()` of a **loaded local build** | Function names, kinds, return types (such as a `STRUCT` documented as `VARCHAR`), calls to unregistered functions, and parameter names, descriptions, examples, and categories against `DOCS` | `doc-surface` |
| `scripts/check_sql_examples.py` | Executing every ```` ```sql ```` fence against that build | Non-runnable examples in docs or `duckdb_functions()`, mismatched result column headers, missing JSON keys, or a `LOAD` naming an artefact no build produces | `doc-surface` |

`tests/doc_tests.sh` is not a CI gate; it exits `0` unconditionally as stated in its banner.

The two catalog gates require `make build-extension` (the cdylib plus metadata stamp, not the whole workspace) and the `duckdb` CLI. `check_sql_examples.py` also requires a model (`FINETYPE_MODEL_DIR` if set, otherwise `models/default`).

**What the SQL gate intentionally skips:** confidence digits, predicted labels, scores, and row counts. Those can shift with retrains and pinning them would cause flaky failures; the gate's self-test mutates a confidence digit and predicted label and verifies the gate stays green.

## Which Self-Tests a Pull Request Runs

Every gate ships a `--self-test` proving it detects mutations. Those proofs are routed by diff: `.github/gate-self-tests.tsv` maps changed paths to proofs, and `.github/scripts/gate-self-tests.py` compares the pull request against its base and emits one boolean per gate to guard each self-test step in `.github/workflows/ci.yml`. A diff that touches no gate runs no gate self-tests; a diff that changes a gate re-proves that gate.

```bash
make check-gate-routing     # run the routing audit and the router's own self-test
```

**Adding a gate requires a manifest row.** The audit runs on every pull request and fails when `.github/gate-self-tests.tsv`, the repository tree, and `.github/workflows/ci.yml` disagree (for example, a `--self-test` script with no manifest row, a registered command with no workflow step, or an unguarded proof step).

**Guards are compared whole.** Each routed step must match `steps.<routing step>.outputs.<id> == 'true'` verbatim. Checking only for the output name would accept inverted guards (`== 'false'`, `!= 'true'`) or event filters (`&& github.event_name == 'push'`) that skip proofs on pull requests.

**Every job routes itself.** A shared routing job that other jobs depend on via `needs:` causes dependants to be skipped if routing fails, and a skipped required status check satisfies GitHub branch protection (marking the pull request mergeable instead of blocked). Running `plan` inside each job audits and routes within the required contexts themselves.

The audit also rejects broken guards that leave jobs green: referencing an unknown step, placing a guard above the step that sets its output, putting a job-level `if:` on a job holding a proof, adding `continue-on-error` to a proof or routing step, or putting an `if:` on the routing step itself. `--self-test` tests each of those failure shapes directly.

**Uncertainty routes more work, never less.** A missing or unfetchable base commit, a failed diff, or any edit to the manifest, router, or `.github/workflows/ci.yml` selects every gate and logs why.
