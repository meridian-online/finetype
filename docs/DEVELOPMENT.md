# FineType Development

## Runtime requirements

**The `duckdb` CLI is a hard runtime dependency (choice 0100).** `finetype profile` and `finetype validate` shell out to the external `duckdb` binary for all CSV and Parquet ingestion (and for validate's materialise/transform step). It must be on `PATH`; the commands fail with a single actionable error otherwise:

```
could not invoke duckdb CLI (is duckdb on PATH?): … Install it from https://duckdb.org/docs/installation
```

Install it via your platform package manager (`brew install duckdb`, etc.) or from <https://duckdb.org/docs/installation>. This is a *shell-out*, not a link — the cross-platform release build is unchanged (no `libduckdb` compile/link), so the Windows/MSVC amalgamation issue that sank choice 0099 cannot occur. Tested against duckdb v2.0.1 (the CLI smoke job). `profile` reads `sniff_csv`'s counts through the `-json` output mode, which from 2.0.1 renders a `UBIGINT` as a quoted string, so the query casts them to `BIGINT`; a new duckdb release that changes how `-json` renders a type can break the read the same way.

## Training (Pure Rust)

All model training uses the `finetype-train` crate. No Python required.

### Prerequisites

- SOTAB CTA data at `~/datasets/sotab/cta/` (validation + test splits)
- Model2Vec artifacts at `models/model2vec/` (model.safetensors, tokenizer.json)
- Profile eval datasets listed in `eval/datasets/manifest.csv`

### Full training pipeline

```bash
# 1. Prepare training data (SOTAB + profile eval + synthetic headers)
make train-prepare-sense

# 2. Generate Model2Vec type embeddings from taxonomy
make train-prepare-model2vec

# 3. Train Sense classifier (cross-attention over Model2Vec)
make train-sense

# 4. Train Entity classifier (Deep Sets MLP)
make train-entity

# Or run everything:
make train-all
```

### Individual binaries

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

### Validation

After training, verify accuracy on profile eval:

```bash
make eval-report
```

Target: ≥170/174 label accuracy (97.7%).

### Architecture

- **Sense model (Architecture A):** Cross-attention over Model2Vec embeddings. Dual heads: broad category (6 classes) + entity subtype (4 classes). ~347k parameters.
- **Entity classifier:** Deep Sets MLP with 300-dim features (256 Model2Vec + 44 statistical). 4 entity classes. Demotion threshold configurable.
- **Data pipeline:** SOTAB parquet → DuckDB → frequency-weighted sampling → Model2Vec encoding → JSONL with pre-computed embeddings.

### Crate structure

```
crates/finetype-train/
    src/
        lib.rs              # Module declarations
        sense.rs            # SenseModelA architecture
        sense_train.rs      # Sense training loop
        entity.rs           # Entity classifier + training
        training.rs         # Shared infrastructure (loss, scheduler, early stopping)
        data.rs             # Data loading, SOTAB integration, JSONL pipeline
        model2vec_prep.rs   # FPS algorithm, type embedding generation
    src/bin/
        train_sense_model.rs      # CLI: train-sense-model
        train_entity_classifier.rs # CLI: train-entity-classifier
        prepare_sense_data.rs     # CLI: prepare-sense-data
        prepare_model2vec.rs      # CLI: prepare-model2vec
```

## DuckDB Extension Build

The DuckDB extension is the in-tree workspace crate `finetype_duckdb` (`crates/finetype-duckdb/`). Its cdylib lib name is `finetype` (set in that crate's `Cargo.toml`), so the compiled library is `libfinetype.{dylib,so,dll}` and the loadable artifact is `finetype.duckdb_extension` — the package stays `finetype_duckdb` so `cargo build -p finetype_duckdb` is unchanged. A DuckDB metadata footer must be appended to the compiled library before it will load.

There are two build paths, both producing a `finetype.duckdb_extension` that loads unsigned (`duckdb -unsigned`):

### 1. Local quick build (pure Rust, no Python)

```bash
make build-release
```

This builds the cdylib, then appends metadata with the `finetype-build-tools` crate. It detects the platform (`.dylib` on macOS, `.so` on Linux) and stamps the unstable C API (`--abi-type C_STRUCT_UNSTABLE`) at `v2.0.1`, so the artifact loads on DuckDB 2.0.1 and on no other release. The artifact lands at `target/release/finetype.duckdb_extension`. `make build-extension` builds and stamps the extension alone. The metadata tool can also be run standalone:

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

**Stripping is off on macOS.** Cargo strips debug info from a release build by default, and on macOS it does so with `rust-objcopy`. Before Rust 1.98 that can leave the library's string table off an 8-byte boundary ([rust-lang/rust#157750](https://github.com/rust-lang/rust/issues/157750)), and macOS 27 refuses to load such a library when it was built with SDK 27 or later: `mis-aligned LINKEDIT string pool`. So `.cargo/config.toml` passes `-Cstrip=none` for macOS targets. The `Makefile` and the macOS jobs of `release.yml` also set `CARGO_PROFILE_RELEASE_STRIP=none`, because a build with `--target` does not pass those flags to proc macros, which macOS can refuse in the same way. The macOS extension grows by about 4%, and other platforms build as before. Setting `RUSTFLAGS` replaces the flags in `.cargo/config.toml`, so add `-Cstrip=none` to it on a Mac. Remove all three when `rust-toolchain.toml` reaches 1.98.

### 2. Community-extensions build contract (extension-ci-tools)

This is the path `duckdb/community-extensions` CI uses when it rebuilds the registered extension. It is driven by the vendored `extension-ci-tools` submodule (pinned to the head of its `v2.0-cyanoptera` branch on 2026-10-22, since it has no tag for DuckDB 2.0) plus the `configure/` directory and the contract targets in the root `Makefile`. It needs Python 3 (for the venv + metadata script) and a Rust toolchain.

```bash
git submodule update --init --recursive   # first time only
make configure                            # creates configure/venv, detects platform + version
make release                              # builds finetype_duckdb, stamps metadata
# artifact: build/release/finetype.duckdb_extension
make test_release                         # runs test/sql/*.test via the DuckDB sqllogictest runner
```

The contract targets (`configure`, `release`, `debug`, `test_release`, `test_debug`) build the single workspace member `finetype_duckdb` — not the whole workspace — and copy the cdylib into `build/release/`. They include `extension-ci-tools/makefiles/c_api_extensions/base.Makefile` but **not** its `rust.Makefile`, because the stock rust.Makefile runs a whole-workspace `cargo build` that would pull in the heavy `finetype-train`/`finetype-eval` deps (bundled DuckDB, candle).

### Community channel versions

The DuckDB community channel builds per DuckDB version, so what you get from `INSTALL finetype FROM community; LOAD finetype;` depends on which DuckDB you run, and the DuckDB 1.x builds lag this repo. Measured 2026-12-19 on `osx_arm64`:

> | DuckDB | `SELECT ft_version()` |
> |---|---|
> | 2.0.1 | `finetype 0.6.70` |
> | 2.0.0 | `finetype 0.6.68` |
> | 1.5.6 | `finetype 0.6.57` |
> | 1.5.5 | `finetype 0.6.57` |
> | 1.5.4 | `finetype 0.6.36` |
> | 1.5.3 | `finetype 0.6.23` |
> | 1.5.2 | no build published — `INSTALL` fails with HTTP 404 |
> | 1.5.1 | `INSTALL` fails — the file served is the 1.5.0 build, which 1.5.1 refuses to load |
> | 1.5.0 | `ft_version()` does not exist — the build is `finetype 0.2.0`, from before the `ft_` verbs; `SELECT finetype_version()` answers |
> | 1.4.5 | no build published — `INSTALL` fails with HTTP 404 |
> | 1.4.4 | `ft_version()` does not exist — the build is `finetype 0.2.0`, from before the `ft_` verbs; `SELECT finetype_version()` answers |
> | 1.4.3 | no build published — `INSTALL` fails with HTTP 404 |
> | 1.4.2 | no build published — `INSTALL` fails with HTTP 404 |
> | 1.4.1 | no build published — `INSTALL` fails with HTTP 404 |
> | 1.4.0 | no build published — `INSTALL` fails with HTTP 404 |

Always check what you actually got with `SELECT finetype_version();` (on 0.6.69 onwards and 0.2.0) or `SELECT ft_version();` (on 0.6.23 to 0.6.68, and as a deprecated alias from 0.6.69) rather than assuming. The table header names `ft_version()` because it answers across 1.5.3 to 2.0.1. To run the latest, build from source with `make build-extension` and load it unsigned.

### One DuckDB release per build

The extension registers through DuckDB 2.0's v2 C API. It is the API that lets a function carry its parameter names, a description, an example and a category into `duckdb_functions()`, and DuckDB ships it as unstable: its function table changed between 2.0.0 and 2.0.1. So `USE_UNSTABLE_C_API := 1` in the `Makefile`, the metadata is stamped `C_STRUCT_UNSTABLE` at `TARGET_DUCKDB_VERSION := v2.0.1`, and DuckDB loads the artifact on 2.0.1 only. Builds up to 0.6.68 used the stable C API and loaded on DuckDB 1.2 and later; DuckDB 1.x and 2.0.0 keep those builds. The cost is that a new DuckDB release has no finetype build until this repository moves to it: `weekly-duckdb-compat.yml` opens an issue when DuckDB's newest release is not the pinned one, and "Moving to a new DuckDB release" in [RELEASE.md](RELEASE.md) is the checklist.

The bindings are the repository's own. `crates/finetype-duckdb-sys` vendors DuckDB's two v2 headers at the pinned tag (`vendor/SOURCE.txt` records the tag and commit) and commits the bindings generated from them, so no ordinary build needs libclang; the published DuckDB wrapper crates carry no v2 extension function table. `scripts/regenerate_duckdb_v2_bindings.sh` regenerates them with a pinned `bindgen`, and with `--check` fails when the committed file differs, which the `duckdb-bindings` CI job runs.

Four things were measured on DuckDB 2.0.1 before the extension moved, and the design rests on them:

| Question | Result |
|---|---|
| Can an aggregate be registered twice under one name, once per arity? | No. The second registration fails with `GetAlterInfo not implemented for this type`, and the API has no function sets. |
| Can one aggregate signature carry an optional second parameter? | Yes. A `header VARCHAR` parameter whose default is NULL accepts `f(col)`, `f(col, NULL)`, `f(col, 'h')` and `f(col, header := 'h')`, and `update` receives both vectors every time. |
| Can a table macro share a name with an aggregate? | Yes. `FROM f('t')` binds the macro and `f(col)` in a projection binds the aggregate, and the macro's body may call the aggregate of the same name. |
| Do macros registered through the API need a writable database? | No. They are built-in entries (`database_name = 'system'`), present on a read-only open, and nothing is written to the database file. |

What follows from them:

- **`finetype_profile` and `finetype_detail` have one signature each**, `(col ANY, header VARCHAR := NULL)`, with `header` optional. A v2 `bind` callback compiles argument 0's concrete DuckDB type so nested and native columns are typed in place (see [Nested and native columns](#nested-and-native-columns)). Both are registered to receive NULLs, because DuckDB otherwise drops any row where an argument is NULL, and a call without a header has a NULL header on every row.
- **The table macros are built in.** Builds up to 0.6.68 created them with `CREATE OR REPLACE MACRO` on the database being opened: a read-only open had none, and a read-write open stored a copy in the file.
- **A database file an older build was loaded into keeps its stored macros**, named `ft_validate` and `ft_profile`, and DuckDB finds a stored macro before the built-in one. They call the deprecated `ft_` aliases, so they keep working; `DROP MACRO TABLE ft_validate; DROP MACRO TABLE ft_profile;` removes the stored copies, after which the built-in ones answer.
- **The scalars keep DuckDB's default NULL handling**, as they had before: a NULL constant argument gives NULL without the function being called. A NULL row in a column reaches `finetype_cast`, `finetype_unpack` and `finetype_infer`, which return NULL for it.

The descriptions and examples are in the `DOCS` table of `crates/finetype-duckdb/src/lib.rs`, and the parameter names (`value`, `json`, `schema`, `col`, `header`, `tbl`, `path`) in its registration code. Every function is in the one category, `finetype`. An alias is described only as a deprecated alias of its twin. `test/sql/finetype_function_docs.test` fails when a function has no description, example or category, or a parameter DuckDB had to name (`col0`).

## DuckDB Extension SQL Surface (`finetype_` functions)

The extension exposes a `profile → schema → validate` flow that mirrors the CLI, so you can answer "what type is this column?" and "is this table valid?" in SQL — not just "what type is this one value?". Every function is `finetype_`-prefixed.

**Deprecated: the `ft_` names.** Each function also answers to its `ft_` name (`ft_infer`, `ft_profile`, `ft_detail`, `ft_validate`, `ft_validate_text`, `ft_cast`, `ft_unpack`, `ft_version`), the surface from 0.6.23 to 0.6.68. Each alias is the same implementation registered under the other name, so queries written against the DuckDB 1.x line keep running while new queries prefer `finetype_*`. `scripts/check_duckdb_catalog.py` fails when an `ft_` name has no `finetype_` twin of the same kind, return type and parameters, and `test/sql/finetype.test` runs each function under both names and compares the results.

**Two names were used before, with other shapes.** Scalars called `finetype_validate` and `finetype_detail` shipped until 0.6.56. `finetype_validate` is now the table macro over a whole table, so a call written for the old scalar fails at bind; the per-value check is `finetype_validate_text`, which returns a `STRUCT` where the old scalar returned a `VARCHAR`. `finetype_detail` is now an aggregate on `finetype_profile`'s state: `finetype_detail(list(col))` fails with `Binder Error: aggregate function calls cannot be nested`, and `SELECT finetype_detail(col) FROM t` returns one row for the column where the old scalar returned one per input row. The mapping is in [CHANGELOG.md](../CHANGELOG.md).

| Function | Scope | DuckDB kind | Mirrors CLI |
|------|-------|-------------|-------------|
| `finetype_infer(value)` | one value | scalar | — (weak probe) |
| `finetype_profile(table)` | whole table | SQL table macro | `profile` |
| `finetype_profile(col)` / `finetype_profile(col, header)`, and `finetype_detail(col)` / `finetype_detail(col, header)` mirroring it | a column | aggregate | `profile` |
| `finetype_validate_text(value, schema)` | one value / column | scalar → STRUCT | per-cell |
| `finetype_validate(table, schema)` | a table | SQL table macro | `validate` |
| `finetype_cast` / `finetype_unpack` / `finetype_version` | one value | scalar | utilities |
| `finetype_package_labels(path)` | a `datapackage.json` | SQL table macro | reads back `profile -o datapackage` |

The two table verbs are symmetric — both take a table name: `finetype_profile('t')` and `finetype_validate('t', schema)`. Each is a SQL table macro registered at `LOAD`, because a macro expands into SQL that reads the table through `query_table(name)`, which a table function written in Rust cannot do.

### One name per granularity

The surface is organised by *what you hand it*, not by how it is implemented:

| You have | Call | Kind |
|---|---|---|
| one value | `finetype_infer('alice@example.com')` | scalar |
| one column | `finetype_profile(email)` | aggregate |
| one column, and a name for it | `finetype_profile(val, col)` with a `GROUP BY col` | aggregate |
| a whole table | `FROM finetype_profile('people')` | table macro |

`finetype_profile` is **one name covering both column forms and the table form**, which DuckDB routes by call position: a call in `FROM` binds the table macro, a call in a projection binds the aggregate.

`finetype_detail(col)` answers the question asked straight after it: why the column typed as it did. It is a second aggregate on `finetype_profile`'s state, reservoir and seed, so over the same rows in one statement its `type` is `finetype_profile`'s and its `samples`, `votes` and `disambiguation` describe that verdict. When the values failed the predicted type's own rule and the type was replaced, `vetoed_type` names it. It returns a JSON string, one row per column or per group. The per-value *why* is `finetype_validate_text`'s, which names the constraint a value fails.

The header hint is the second argument, `header`, passed by position or by name (`finetype_profile(val, header := 'email')`). It feeds the model's header branch, which is why the table macro passes each column's own name: profiling a column called `email` is a different question from profiling the same values with no name attached.

**The extension and the command line agree.** Over the same values and column name, `finetype_profile` gives the type `finetype profile` gives, because both call `ColumnClassifier::profile_column`. Add a step that can change a column's type there, not in one caller. `make build-extension && cargo test --release -p finetype-cli --test extension_matches_cli -- --include-ignored` compares the two on the first 100 rows of every evaluation file; above 100 rows each draws its own sample, so they can still differ.

**An aggregate-level `ORDER BY` works.** `finetype_profile(col ORDER BY col)` and `finetype_detail(col ORDER BY col)` run, and `test/sql/finetype_order_by.test` runs both in every distribution build. On DuckDB 1.5, with the builds the registry still serves there, the same query reads out of bounds inside DuckDB (fixed in 2.0 by duckdb/duckdb#26455 and not backported), so on 1.5 order the statement instead.

`finetype_profile` reached this shape by giving up a scalar. It was `finetype_profile(list(col))`, a scalar over an assembled `LIST`, because the DuckDB wrapper crate it was first built on exposed no aggregate registration. DuckDB's C API does — but an aggregate cannot be registered at a name a scalar already holds, so the `list()` forms retired to free the name. `finetype_profile(list(col))` becomes `finetype_profile(col)`, and `finetype_profile(list(col), h)` becomes `finetype_profile(col, h)`.

### Why `finetype_profile`, not `finetype_infer`, is the accurate path

The model is column-oriented (5-branch: char + embed + stats + header + validation, pooled across a column's values). A single value carries no column context, so `finetype_infer(v)` is "profile with sample size 1" — strictly weaker. Reach for `finetype_infer` only to probe one literal; use `finetype_profile` over a column for a real answer.

```sql
LOAD './target/release/finetype.duckdb_extension';

-- The demo table every example below queries: a 3-row table with age, email, and
-- phone columns. Paste the whole block — none of the examples creates it.
CREATE TABLE people (age INTEGER, email VARCHAR, phone VARCHAR);
INSERT INTO people VALUES
  (34, 'jane.doe@company.co.uk', '+44 20 7946 0958'),
  (41, 'sam.patel@example.com',  '+1 202 555 0100'),
  (29, 'not-an-email',           'not-a-phone');

-- Single-value probe (no column context — weak):
SELECT finetype_infer('jane.doe@company.co.uk');   -- identity.person.email

-- Profile ONE column. The aggregate pools the column's values into a single
-- sample and returns one row:
SELECT finetype_profile(email) FROM people;
-- {'type': identity.person.email, 'confidence': 0.502, 'duckdb_type': VARCHAR}

-- With a header hint, which feeds the model's header branch:
SELECT finetype_profile(email, 'email') FROM people;
-- {'type': identity.person.email, 'confidence': 0.677, 'duckdb_type': VARCHAR}

-- It is a real aggregate, so GROUP BY works and each group is profiled on its
-- own sample. One row per group, each carrying that group's own STRUCT.
SELECT age > 30 AS older, finetype_profile(email) AS profile
FROM people GROUP BY older ORDER BY older;
-- ┌─────────┬─────────┐
-- │  older  │ profile │
-- ├─────────┼─────────┤
-- │ false   │ {…}     │
-- │ true    │ {…}     │
-- └─────────┴─────────┘

-- Profile a whole table — one row per column (the everyday form):
SELECT * FROM finetype_profile('people');
-- ┌─────────────┬───────────────────────────────────────┬────────────┬─────────────┐
-- │ column_name │ type                                  │ confidence │ duckdb_type │
-- ├─────────────┼───────────────────────────────────────┼────────────┼─────────────┤
-- │ age         │ representation.numeric.integer_number │      0.956 │ BIGINT      │
-- │ email       │ identity.person.email                 │      1.000 │ VARCHAR     │
-- │ phone       │ identity.person.phone_number          │      0.500 │ VARCHAR     │
-- └─────────────┴───────────────────────────────────────┴────────────┴─────────────┘
-- The macro bakes in USING SAMPLE 100 ROWS, so it reads a bounded number of
-- rows rather than the whole table before grouping them by column.
-- `confidence` is a raw DOUBLE (not rounded like `finetype_detail`'s JSON);
-- do not expect its low-order digits to reproduce across builds or runs. The
-- column names, `duckdb_type` values and type labels are the stable part.

-- Ask WHY it typed the column that way (`finetype_detail` shares `finetype_profile`'s
-- sample and also accepts the optional `header` argument; `LIMIT` on the statement
-- does not change `samples`):
SELECT finetype_detail(email) FROM people;
-- → {"type": "identity.person.email", "confidence": 0.502, "duckdb_type": "VARCHAR", "samples": 3, "votes": {"identity.person.email": 0.502}}

-- Normalize values for safe TRY_CAST (dates -> ISO, booleans -> true/false):
SELECT finetype_cast('01/15/2024');

-- Recursively classify JSON fields:
SELECT finetype_unpack('{"host":"192.168.1.1","seen":"2024-01-15"}');

-- Every function describes itself in DuckDB's catalog:
SELECT function_name, function_type, parameters, description, examples
FROM duckdb_functions()
WHERE function_name LIKE 'finetype\_%' ESCAPE '\'
ORDER BY function_name, function_type;
```

### profile → schema → validate

Schema **generation** stays in the CLI (`finetype taxonomy`); the extension only **consumes** a JSON Schema. The one `schema` argument auto-detects inline JSON (`trim(schema) LIKE '{%'`), a `getvariable()` variable, or a file path — DuckDB short-circuits the `CASE` so the inline path never hits `read_text`.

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

-- 2. schema: generate a JSON Schema with the CLI, save to schema.json
--    finetype taxonomy ... > schema.json

-- 3. validate: is the loaded table valid? (CLI: finetype validate)
SELECT * FROM finetype_validate('people', 'schema.json');
-- ┌─────────────┬───────┬─────────┬───────────────────────────────────────┐
-- │ column_name │ total │ rejects │            sample_message             │
-- ├─────────────┼───────┼─────────┼───────────────────────────────────────┤
-- │ email       │     3 │       1 │ "not-an-email" does not match "^…$"    │
-- │ phone       │     3 │       1 │ "not-a-phone" does not match "^…$"     │
-- └─────────────┴───────┴─────────┴───────────────────────────────────────┘

-- Inline schema works through the same one argument (no file-not-found):
SELECT * FROM finetype_validate('people',
  '{"properties":{"email":{"type":"string","pattern":"^[^@]+@[^@]+\\.[^@]+$"}}}');
```

`finetype_validate_text` is the per-cell verb behind the macro — it returns a STRUCT naming which constraint failed (mirroring the CLI `reject_errors` shape) plus the value's `grade` (`conforms`, `noted` or `fails`) and, for a noted value, its `note`, and applies the CLI null semantics (empty / `"null"` skip, and `NA` under a number or date label). It sees one value at a time, so for a column of digit codes such as postcodes, where `NA` is missing because every other value is a plain number, `finetype_validate` makes the check over the whole column. `valid` and `grade` apply the same per-value check as `finetype validate` (`finetype_core::check_value_against_property`): the fragment's JSON Schema keywords, case-folded enum membership, the check digit of the leaf named by `x-finetype-label` (constraint `checksum`), and the note extensions, so a right-shape value with a bad check digit fails. For example:

```sql
SELECT finetype_validate_text('not-an-email',
  '{"type":"string","pattern":"^[^@]+@[^@]+\\.[^@]+$"}');
-- {'valid': false, 'constraint': pattern, 'message': '"not-an-email" does not match …', 'grade': fails, 'note': NULL}
```

> **Note the JSON escaping.** A regex `\.` must be written `\\.` in the schema string — `\.` is invalid JSON. DuckDB single-quoted strings pass backslashes through literally, so `'…\\.[^@]…'` reaches the validator as valid JSON.

### Reusing accepted labels from a Data Package

`finetype_package_labels(path)` reads a Frictionless `datapackage.json` and returns one row per field of every resource: `resource`, `field`, `label` (the field's `x-finetype-label`, NULL when it has none) and `nominated` (`true` when the field carries `x-finetype-nominated: true`, the marker `profile --nominations` writes and other tools write when an explorer accepts a label). A query uses it to take an accepted label as given and run `finetype_profile` only on the columns nobody has decided yet.

```sql
LOAD './target/release/finetype.duckdb_extension';

CREATE TABLE people (age INTEGER, email VARCHAR, phone VARCHAR);
INSERT INTO people VALUES
  (34, 'jane.doe@company.co.uk', '+44 20 7946 0958'),
  (41, 'sam.patel@example.com',  '+1 202 555 0100');

-- Which columns already have an accepted label?
SELECT field, label FROM finetype_package_labels('datapackage.json') WHERE nominated;

-- Classify only the rest: the WHERE runs before the aggregate, so an
-- accepted column's values never reach the classifier. A package can hold
-- several tables, so match the resource as well as the field.
SELECT column_name, finetype_profile(val, column_name) AS p
FROM (UNPIVOT (SELECT COLUMNS(*)::VARCHAR FROM people)
      ON COLUMNS(*) INTO NAME column_name VALUE val)
WHERE column_name NOT IN (
  SELECT field FROM finetype_package_labels('datapackage.json')
  WHERE nominated AND resource = 'people'
)
GROUP BY column_name;
```

It is a table macro rather than an argument on the `finetype_profile` aggregate because an aggregate runs once per column: a path argument there would open the file once per column and still run the classifier on a column whose answer is already known.

It reads the file through `read_text`, as `finetype_validate` reads a schema file, so DuckDB's own file access rules apply: `SET enable_external_access = false` and `allowed_directories` stop it, and an `http://` or `s3://` path works once `httpfs` is loaded. The path must match exactly one file: `read_text` treats a path as a glob and returns nothing for a path that matches no file, and an empty result would read as "nothing accepted" and send every column back to the classifier, so that is an error. A file that is not a Data Package (no `resources` array), a field with no string `name`, an `x-finetype-label` that is not a string and an `x-finetype-nominated` that is not `true` or `false` are errors too, rather than being read as absent, and the whole file is checked whichever columns a query reads. A resource whose `schema` is a path to a separate Table Schema file is an error that asks for the schema inline: the macro cannot open a second file named inside the first. `profile -o datapackage` always writes the schema inline.

### Nested and native columns

`finetype_profile(col[, header])` and `finetype_detail(col[, header])` accept `ANY` DuckDB column type natively without casting containers to text. `finetype_profile(col)` returns the top-level 3-field `STRUCT` summary (for example, `container.object.struct` with the column's DuckDB `STRUCT(...)` type), while `finetype_detail(col)` returns the recursive nested profile tree over the same per-leaf reservoirs (`fields` for `STRUCT`/`TUPLE`, `element` for `LIST`/`ARRAY`, `keys`/`values` for `MAP`, `members` for `UNION`, XML `#text` unwrapping with `xml_text`/`primary_field`/`primary_type`, and passthrough for `VARIANT`). Unambiguous physical DuckDB types (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`) map directly at confidence `1.0`, while `VARCHAR`, `JSON`, `ENUM`, and numeric columns (`INTEGER`..`BIGNUM`, `DECIMAL`, finite `FLOAT`/`DOUBLE`) run through `ColumnClassifier`.

Whole-table `FROM finetype_profile('tbl')` stays one row per top-level column and short-circuits nested containers (`STRUCT`, `TUPLE`, `LIST`, `ARRAY`, `MAP`, `UNION`, `VARIANT`) and direct-mapped scalars (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`, `BLOB`, `BIT`, `"NULL"`) directly from `typeof(COLUMNS(*))` so they match single-column `finetype_profile(col)` without text-casting them. Call `finetype_detail(col)` on a nested column when you need inner leaf types.

`finetype_validate(tbl, schema)` still guards nested columns (`STRUCT` / `TUPLE` / `LIST` / `ARRAY` / `MAP` / `UNION` / `VARIANT`) because `COLUMNS(*)::VARCHAR` flattens containers to DuckDB display text, surfacing them as an explicit skip row telling you to `unnest` / `to_json` / extract before validating:

```
│ addr │ NULL │ NULL │ nested STRUCT(city VARCHAR) column — unnest / to_json / extract before validating │
```

## Related Repositories

- **meridian-online/finetype** (this repo) — Production codebase. Candle-based, DuckDB integration.
- **hughcameron/finetype** — v1 experiments. Burn+LibTorch training, Python data generation with mimesis.

---

## CLI Surface

`finetype --help` lists **only the 4 public commands**. Hidden subcommands stay callable for internal use (CI, training data prep, sweep wrappers, eval scripts) but never appear in the help surface — they're not part of the stable contract and may move or change shape between minor versions without a deprecation cycle.

```
| Tier            | Commands                                                       |
|-----------------|----------------------------------------------------------------|
| Public          | `infer`, `profile`, `validate`, `taxonomy`                     |
| Internal (hidden)| `check`, `generate`, `resharpen`, `validate-value`,           |
|                  | `extract-features`, `mcp`, `train-multi-branch`*              |
```

\* `train-multi-branch` is feature-gated behind `train` (or `cuda`/`metal`,
which enable it transitively). It is the only command that links
`finetype-train` — which bundles DuckDB's C++ — so the distributed `cpu`
binary omits it, keeping releases lean and dodging the Windows MSVC failure
that bundled DuckDB 1.5.3 triggers. Train from source with
`cargo run --features train -- train-multi-branch ...`; the GPU training
scripts already pass `--features metal`/`cuda`, so they get it automatically.

`FINETYPE_INJECT_LABEL=<label>` replaces the model's label before Sharpen runs, only in a build with the non-default `inject-label` feature. It exists so another model's predictions can be scored through the real Sharpen stack: `scripts/compose_predictions.py` builds such a binary under `target/inject-label` and uses it. No shipped build, CLI or extension, reads the variable.

The hide mechanism is `#[command(hide = true)]` on the clap variant — no wrapper scripts, no env-var gating, no separate binary. Hidden ≠ removed: `finetype check` continues to power `make ci` and `finetype generate` continues to power training data prep.

`--model` is no longer a subcommand flag. The model directory is configured exclusively via the `FINETYPE_MODEL` env var (default: `models/default`).

### Commands

```
| Command | Purpose |
|---|---|
| `finetype infer` | Classify values (single `-i`, column default via stdin or `-f <file> --mode column`, or JSONL `--batch`). In `-o plain` output, `--confidence` adds the confidence score and sample count, and `disambiguation:` prints whenever a rule fires; `-o json` and `-o csv` always include confidence and sample count, and only `-o json` names the disambiguation rule (`-o csv` prints `label,confidence,samples_used`). |
| `finetype profile -f <file>` | Profile all columns in CSV/Parquet (`-o plain\|json\|csv\|markdown\|arrow\|json-schema\|datapackage`, `--enum-threshold N`, `--verbose`). Emits **`x-finetype-enum`** per column — the observed OPEN bounded domain `{ open, domain, distinct, rows, cohesion }` for any non-denylisted column whose full-column cardinality is bounded (`distinct ≤ 32`, `distinct/rows ≤ 0.5`), **decoupled from the label** (a `country_code` column gets its domain too; choice 0102). It is DESCRIPTIVE — validators ignore `x-finetype-*`, so it never constrains `validate`; the closed validation-enforced `enum` keyword stays conservative (categorical/boolean). Present in `-o json` and `-o json-schema --stats`; json-schema and datapackage share one policy (`finetype_core::enum_domain`). **`-o datapackage`** (choice 0105) emits a conformant Frictionless **Data Package** descriptor — one Data Resource (`name`/`path`/`format`/`mediatype`/`encoding`/`bytes`/`sha256` hash) wrapping a Table Schema whose field `type`/`format` come from the authoritative per-leaf `frictionless:` map in the taxonomy (the canonical 244→16 fold FineType owns for the Meridian family; dovetail/arcform consume it via `finetype_core::frictionless_for`). Constraints come from the type's validation; a field whose `NA` cells were counted as missing declares `missingValues: ["", "NA"]`; FineType richness rides as `x-finetype-*` custom properties (`label`/`confidence`/`pii`/`locale`/`enum-domain`/`display`). `$schema` pins the v2.0 profile (vendored at `vendor/frictionless/`); descriptors validate against it (conformance test in `finetype-cli/tests/datapackage_conformance.rs`). Additive — the `json-schema` output is unchanged; the executable DuckDB `transform` is deliberately NOT in the descriptor (a Data Package *describes*, it does not *execute*). |
| `finetype taxonomy [KEY]` | Print taxonomy summary, filter by `--domain` / category, or filter to a single type / glob (`KEY` = `identity.person.email` or `identity.person.*`). Output formats: `-o plain\|json\|csv\|json-schema\|ossie`. Per-type JSON Schema export (formerly the `schema KEY` verb) lives here; output is always a JSON array even for single matches. Schema export carries `x-finetype-label` + `x-finetype-pii`, plus `x-finetype-icon` when the definition names an icon (no key otherwise), and `x-finetype-docs` / `x-finetype-docs-markdown` beside `$id`. `-o json` gives each type `schema_id`, `docs_url` and `docs_markdown_url`, and the plain listing prints `docs_url` under each type. The docs page is `https://meridian.online/docs/finetype/types/` plus the key with each dot made a slash; the markdown copy is that URL plus `.md`. **`-o ossie`** writes one Apache Ossie ontology document (spec `0.3.0.dev0`, a draft; schema vendored at `vendor/ossie/`, conformance test `finetype-cli/tests/ossie_conformance.rs`) with each type as a `ValueType` concept; the mapping is in `docs/ARCHITECTURE.md`. `profile -o ossie` is an error: the Ossie model across sources is dovetail's. |
| `finetype validate <file> <schema>` | Schema-driven quality gate. Defaults to **check-only mode** — runs the validation engine, prints a summary, exits 0/1/2 (no rejects / rejects / error). Pass `--db <out.db> --table <name>` to also materialise the user's **typed** table (per-column transforms applied via TRY-wrapped projection from each column's `x-finetype-label`) plus `finetype_reject_errors` sidecar (13-col DuckDB `reject_errors` shape + FineType extensions `type_confidence`, `expected_type`, `constraint_failed`, `constraint_value`). Reject ontology: `error_type='SEMANTIC_TYPE'` for engine validation failures; `error_type='TRANSFORM_FAILED'` (`constraint_failed='transform'`) for cells that passed validation but failed the typed cast. Engine `constraint_failed` tokens: `pattern`, `min_length`, `max_length`, `enum`, `checksum`, `type`, `required`, `other`. `checksum` is emitted where the column's `x-finetype-label` names a taxonomy leaf carrying a `checksum:` directive and a shape-valid value's check digit does not verify — distinct from `pattern` because the value HAS the leaf's shape. Staging-NULL → typed-NULL is not a transform failure. `NA` is missing, and loads as NULL, in a column of numbers or dates: one whose `x-finetype-label` is a number, date, time or timestamp type, or whose other values are all plain numbers. It is a value in every other column (`finetype_core::na_missing_columns`). ENUM emission is dropped — low-cardinality columns retain the schema's `duckdb_type`. Flags: `--append` (reuse db, scan_id++; requires `--db`), `--lenient` (force exit 0). Both modes read the input through `duckdb`, which must be on PATH. See MADR 0064 (reject pipeline) and MADR 0071 (load fold). |
| `finetype check` *(hidden)* | Validate taxonomy ↔ generator alignment. Used by `make ci`. |
| `finetype generate` *(hidden)* | Generate synthetic training data. Used by training data prep. |
```

### Type nominations (`profile --nominations`)

A nomination declares what a column IS, rather than letting FineType guess. It takes a JSON file — conventionally `nominations.finetype.json`, though `--nominations` accepts any path — keyed on the input's file stem and then on column name:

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

`resources` is required, `version` is optional and defaults to `1`, `label` is required, and `why` is free text FineType records and never interprets.

**A nomination is taken as given.** The classifier still runs for a nominated column — the model is loaded for the file regardless, and the per-column statistics every output publishes come off the same pass — but its label, confidence, quality band, runner-up and veto result are all discarded. The validation-as-veto does not run against a nominated column: the veto exists to stop the model asserting a type the data contradicts, and there is no model assertion here to stop. Data that has drifted from a declared type is a `finetype validate` finding against the schema, not grounds for FineType to publish a different type than the one it was told.

The nominated label reaches the emitters as a label and nothing else, so it goes through the same `finetype_core::Taxonomy::publication_for` every inferred label goes through and carries the same taxonomy bounds. A nominated column is marked so a reader can tell a declaration from a guess:

```
| Output | Marker | Confidence |
|---|---|---|
| `-o datapackage` | `x-finetype-nominated: true` | `x-finetype-confidence` omitted |
| `-o json-schema` | `x-finetype-nominated: true` | n/a (never carried one) |
| `-o json` | `"nominated": true` | `confidence`, `quality_band`, `runner_up` omitted |
| `-o plain` | CONF cell reads `decl` | no percentage, no band glyph |
```

**`-o csv`, `-o markdown` and `-o arrow` carry no marker, and that is a known gap.** `-o csv` writes a fixed fourteen-column header whose `confidence` and `quality_band` cells have no place for one without changing the header, which is its own contract change; `markdown` and `arrow` have the same shape problem. A nominated column in those three formats still shows the classifier's discarded confidence. Use `plain`, `json`, `json-schema` or `datapackage` when the distinction matters.

An unknown key at any level and a missing `label` are checked once, before any file is profiled, naming the JSON path to the offence. A label the taxonomy does not carry and a label whose Frictionless type the Data Package v2 profile does not admit (`container.array.comma_separated` is the one that maps to `list`) are checked in that same pass, naming the column, the stem and the label. A declared stem no input matches is checked there too, naming the stem. A declared column the file does not have is checked per file, after that file is read: in a `--files` batch, a file declared later in the nominations file can fail this check after earlier files in the run have already been profiled and written to `--out-dir`. The reverse is not an error — an input with no entry in the file is profiled by inference, which is the ordinary `--files` batch case. The asymmetry with inference is deliberate: an *inferred* `list` still emits, because that is a mid-run model answer about data the caller cannot change, while a *nominated* `list` is a deliberate declaration made before any work starts and can be refused while the person is still holding the file they can fix.

## Model-Name Env Vars

Three env vars name the model. Do not conflate. A fourth, `FINETYPE_MODEL_REVISION`, overrides the HuggingFace commit compiled in from `.github/model-revision`: `download-model.sh` and the DuckDB extension both read it when set, and otherwise fall back to `.github/model-revision` rather than `main` (see "The revision pin" in `RELEASE.md`).

```
| Env var              | Used by            | Purpose                                          |
|----------------------|--------------------|--------------------------------------------------|
| FINETYPE_CI_MODEL    | CI and release     | Authoritative model name                         |
| FINETYPE_MODEL       | CLI, eval scripts  | Model directory path (default: `models/default`) |
| FINETYPE_MODEL_DIR   | DuckDB extension   | Local path override (bypasses HF download)       |
```

CLI/DuckDB/eval code does NOT read `FINETYPE_CI_MODEL`. The runtime default remains `models/default` for every non-CI consumer.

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
./scripts/eval.sh --model models/m2v8m-s43   # Evaluate a trained model
```

## Check digits in a browser (`finetype-checksum-wasm`)

The check-digit schemes (`isbn`, `iban`, `luhn`, `gs1` and the rest) live in `crates/finetype-checksum`, a crate with no dependencies. `finetype-core` re-exports it as `finetype_core::checksum`, so every caller in the workspace runs the same code. It is its own crate because `finetype-core` does not build for `wasm32-unknown-unknown`: the build stops at `getrandom`, which `rand` and `uuid` among others reach. `tokenizers`, which used to sit behind it, is now behind the off-by-default `tokenizer` feature.

`crates/finetype-checksum-wasm` wraps it for JavaScript, so a web page gives the verdict finetype gives rather than a second implementation of it. Its README covers building with `wasm-pack`, the API (`verify`, `verifyLabel`, `schemeForLabel`, `schemes`, `checksumLabels`) and the parity check: `tests/vectors.json` holds native verdicts that `cargo test` keeps current, and `tests/parity.mjs` fails when the built package disagrees with any of them. CI runs `cargo test` in its `Test` job and `tests/parity.mjs` in the `Checksum WebAssembly package` job. The package is not yet published to npm.

## Documentation gates

Three checks fail the build when the documentation stops agreeing with the code.
Run them all with `make check-docs`. Each derives its answer from the artefact
rather than from a second copy of the prose, and each ships a `--self-test` that
mutates a scratch tree and requires the gate to redden — a gate that is only
known to pass is not known to detect.

| Gate | Derives from | Catches | CI job |
|---|---|---|---|
| `scripts/check_doc_taxonomy_counts.py` | `labels/definitions_*.yaml`, via the `include_str!` list the build embeds | Every documented type, domain and locale count, headline and table row alike | `evidence` |
| `scripts/check_duckdb_catalog.py` | `duckdb_functions()` of a **loaded local build** | Function names, kinds and return types — the STRUCT-documented-as-VARCHAR family, and any documented call to a function nobody registered — and each function's parameter names, description, example and category against the `DOCS` table | `doc-surface` |
| `scripts/check_sql_examples.py` | running every ```sql fence against that build | An example that does not run, in the docs or in `duckdb_functions()`; a result box naming a column the query does not return, a JSON key that is never emitted, a `LOAD` of an artifact no build produces | `doc-surface` |

`tests/doc_tests.sh` is **not** one of them — it exits 0 unconditionally and its
own banner says so.

The two catalog gates need `make build-extension` (the cdylib plus its metadata
stamp — not the whole workspace) and the `duckdb` CLI. `check_sql_examples.py`
additionally needs a model: it uses `FINETYPE_MODEL_DIR` if set, otherwise
`models/default`.

**What the SQL gate deliberately does not assert:** no confidence digit, no
predicted label, no score, no row count. Those move with a retrain and pinning
one would make the gate flake and then be ignored. Its self-test proves the point
by moving a confidence digit and a predicted label and requiring the gate to stay
green.

## Which self-tests a pull request runs

Every gate here ships a `--self-test` — a harness that mutates the gate, or the
tree the gate reads, and requires the gate to redden. Those proofs are routed:
`.github/gate-self-tests.tsv` says which paths invalidate which proof, and
`.github/scripts/gate-self-tests.py` diffs the pull request against its base and
publishes one boolean per gate that each self-test step in
`.github/workflows/ci.yml` is guarded by. A diff that leaves the gates alone runs
none of them; a diff that rewrites one runs that one.

```bash
make check-gate-routing     # the audit, and the router's own self-test
```

**Adding a gate means adding a row.** The audit runs on every pull request and
reddens when the manifest, the tree and the workflow disagree — a script carrying
a `--self-test` that no row watches, a registered command no step runs, or a step
that runs unguarded and so runs on every diff.

**A guard is compared whole, and the reason is worth reading once.** A routed
step carries exactly `steps.<routing step>.outputs.<id> == 'true'`. Anything else
is refused, because the near misses are not typos and do not look like defects:
`== 'false'` and `!= 'true'` invert the routing so the proof runs only when the
gate did *not* change, and an appended `&& github.event_name == 'push'` stops it
running on pull requests at all. Each still mentions the right output, so a check
that looked for the output name rather than the whole expression accepted all
three.

**Each job routes itself, and that is not a style choice.** A shared routing job
that other jobs `needs:` was measured on a probe pull request: when it failed, its
dependants were *skipped*, and a required status check that is skipped **satisfies
branch protection** — the pull request reported `UNSTABLE`, which is mergeable,
not `BLOCKED`. Two of this repository's five required contexts were among them. So
no job depends on another for routing, and `plan` runs the audit before it plans,
which puts the audit inside required contexts where a failure actually blocks.

Further shapes are refused because they leave a job *green*: a guard naming a
step that does not exist, a guard sitting above the step that sets it (Actions
resolves `steps.<id>.outputs` against what has already run), a job-level `if:` on
a job holding a proof, a `continue-on-error` letting a red proof pass — and worst,
an `if:` on the routing step itself, which empties every output in that job and
skips the audit along with the proofs. `--self-test` carries a named case for
every shape named in these paragraphs, and that case list is the enumeration; it
is not claimed to be complete.

**Everything uncertain routes more work, never less.** No base commit, an
unfetchable one, a diff that will not run, or a change to the manifest, the router
or `.github/workflows/ci.yml` each select every gate and say so in the log.
