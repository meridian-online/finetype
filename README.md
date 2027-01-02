# FineType

[![CI](https://github.com/meridian-online/finetype/actions/workflows/ci.yml/badge.svg)](https://github.com/meridian-online/finetype/actions/workflows/ci.yml)

A CSV or text export carries no schema: every column arrives as plain text. FineType reads the values and column names, classifies each column against a taxonomy of 265 semantic types, and pairs each type with a DuckDB target type and SQL expression (such as `strptime(value, '%m/%d/%Y')::DATE` for `datetime.date.mdy_slash`, keeping string-only formats as `VARCHAR`). Read the guides and full type reference at [meridian.online/docs/finetype](https://meridian.online/docs/finetype).

> **Early Release:** FineType is under active development. Expect breaking changes to taxonomy labels, CLI arguments, library APIs, and model formats between releases. Pin to a specific version if stability matters for your use case.

## Quick Start

Install the CLI (see [Installation](#installation) for Cargo and source builds) and ensure the `duckdb` CLI is on your `PATH`:

```bash
brew install meridian-online/tap/finetype
```

Pipe a whole column into `finetype infer` for column-mode classification. Column mode is the accurate path because FineType classifies a sample of the column (100 values by default, configurable with `--sample-size`) and then runs guards, vetoes, and recovery rules (some of which check every value in the column) rather than guessing from one string:

```bash
printf '541511\n541512\n236220\n' | finetype infer
```

```text
representation.numeric.integer_number
  disambiguation: feature_no_leading_zero:0.00
```

Single values work too when the format is self-identifying, such as IP addresses, ISO timestamps, or email addresses:

```bash
finetype infer -i "192.168.1.1"
finetype infer -i "2024-01-15T10:30:00Z"
finetype infer -i "hello@example.com"
```

```text
technology.internet.ip_v4
  disambiguation: deterministic_fast_path
datetime.timestamp.iso_8601
  disambiguation: deterministic_fast_path
identity.person.email
  disambiguation: deterministic_fast_path
```

Types with a native DuckDB target carry a SQL expression that parses matching strings, while string-only types stay `VARCHAR` (see [Known Limitations](#known-limitations) for non-English month and day names). For example, once FineType labels a column `datetime.date.mdy_slash` or `datetime.timestamp.iso_8601`, the paired DuckDB expressions parse the raw strings into typed columns:

```sql
SELECT
  strptime('01/15/2024', '%m/%d/%Y')::DATE AS order_date,
  strptime('2024-01-15T10:30:00Z', '%Y-%m-%dT%H:%M:%SZ') AS created_at;
```

```text
┌────────────┬─────────────────────┐
│ order_date │     created_at      │
│    date    │      timestamp      │
├────────────┼─────────────────────┤
│ 2024-01-15 │ 2024-01-15 10:30:00 │
└────────────┴─────────────────────┘
```

## Features

- **265 semantic types** across 7 domains: dates, times, IPs, emails, UUIDs, financial identifiers, currencies, geospatial formats, medical codes, and more.
- **DuckDB SQL expressions**: each type pairs with a DuckDB target type and SQL expression (such as `strptime(value, '%m/%d/%Y')::DATE` for `datetime.date.mdy_slash`; string-only types stay `VARCHAR`), measured at 99.9% actionability across 120 tested types.
- **Locale-aware validation**: validates 65 locales for postal codes, 46 for phone numbers, 27 for month/day names.
- **DuckDB extension**: 5 scalar functions, 2 aggregates and 3 table macros providing a `profile -> schema -> validate` workflow in SQL. Use `finetype_profile()` to type a column or table, `finetype_detail()` to inspect why a column typed as it did, `finetype_validate()` to check a table against a JSON Schema, `finetype_infer()`, `finetype_cast()`, and `finetype_unpack()` for scalar operations, and `finetype_package_labels()` to read labels recorded in a `datapackage.json`. The full surface table, checked against the loaded extension's catalog, is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#duckdb-extension).
- **Schema-driven validation**: `finetype validate data.csv schema.json --db out.db --table orders` materialises typed DuckDB tables (with per-column casts applied) plus a `finetype_reject_errors` sidecar in one pass.
- **For AI agents**: connects through [arcform](https://github.com/meridian-online/arcform), where `arc mcp` serves FineType's commands over the [Model Context Protocol](https://modelcontextprotocol.io/) and `arc skills install` adds the agent skills (see [AI agents](#ai-agents)).
- **Pure Rust**: no Python runtime or dependencies at build or runtime.

## Installation

> **Runtime dependency:** the [`duckdb`](https://duckdb.org/docs/installation) CLI must be on `PATH`. `finetype profile` and `finetype validate` shell out to it for CSV and Parquet ingestion (`brew install duckdb`, or your platform package manager). Because FineType invokes the CLI rather than linking `libduckdb`, the release binary stays self-contained across platforms.

### Homebrew (macOS / Linux)

```bash
brew install meridian-online/tap/finetype
```

### Cargo

```bash
cargo install finetype-cli
```

### From Source

```bash
git clone https://github.com/meridian-online/finetype
cd finetype
cargo build --release
./target/release/finetype --version
```

## Usage

### CLI

#### Classify a column or a single value

Column mode is the default when piping lines on `stdin` or passing a file with `-f`. Add `--confidence` to print the confidence score and sample count:

```bash
printf '541511\n541512\n236220\n' | finetype infer --confidence
```

```text
representation.numeric.integer_number
  confidence: 0.7933 (3 samples)
  disambiguation: feature_no_leading_zero:0.00
```

To classify values from a one-value-per-line file, or probe a single value:

```bash
finetype infer -f column_values.txt --mode column
finetype infer -i "bc89:60a9:23b8:c1e9:3924:56de:3eb1:3b90"
```

#### Profile and validate a CSV

Profile every column of a CSV file, export a JSON Schema, and validate the file into a typed DuckDB database:

```bash
finetype profile -f data.csv
finetype profile -f data.csv -o json-schema > schema.json
finetype validate data.csv schema.json --db out.db --table orders
```

`finetype validate` writes two tables to `out.db`: the typed target table (`orders`, with valid rows cast via `TRY`-wrapped DuckDB expressions) and a `finetype_reject_errors` sidecar. Validation checks substance as well as shape: where a column's `x-finetype-label` names a checksum-bearing type (LEI, ISIN, CUSIP, IBAN, ISBN, IMEI, NPI, and others), a value with the right shape and a bad check digit is rejected with `constraint_failed = 'checksum'`. Engine rejects record `error_type = 'SEMANTIC_TYPE'`, and values that pass validation but fail the typed cast record `error_type = 'TRANSFORM_FAILED'`. Exit codes are `0` (no rejects), `1` (rejects found), and `2` (error).

Inspect rejects directly in DuckDB:

```bash
duckdb out.db -c "SELECT column_name, error_type, constraint_failed, expected_type, type_confidence FROM finetype_reject_errors;"
```

#### Inspect and export the taxonomy

Filter the taxonomy by domain or glob pattern, export JSON Schema definitions, or write an Apache Ossie ontology (JSON output, valid YAML):

```bash
finetype taxonomy --domain datetime
finetype taxonomy "datetime.date.*" -o json-schema
finetype taxonomy -o ossie > finetype.ontology.json
```

### DuckDB Extension

Install and load the community extension in DuckDB:

```sql
INSTALL finetype FROM community;
LOAD finetype;
```

The self-contained script below loads a locally built extension (start DuckDB with `-unsigned`), creates a four-row demo table, and exercises the full SQL workflow:

```sql
-- Load a locally built extension (DuckDB started with -unsigned)
LOAD './target/release/finetype.duckdb_extension';

-- The demo table every example below queries: a date column, a JSON column and
-- four rows. Paste the whole block so the table exists for every query.
CREATE TABLE my_table (value VARCHAR, json_col VARCHAR);
INSERT INTO my_table VALUES
  ('01/15/2024', '{"host":"192.168.1.1","seen":"2024-01-15"}'),
  ('02/20/2024', '{"host":"10.0.0.8","seen":"2024-02-20"}'),
  ('03/25/2024', '{"host":"172.16.0.3","seen":"2024-03-25"}'),
  ('04/30/2024', '{"host":"192.168.1.9","seen":"2024-04-30"}');

-- Profile a whole table: one row per column. This is the everyday form.
SELECT * FROM finetype_profile('my_table');
-- ┌─────────────┬─────────────────────────┬────────────────────┬─────────────┐
-- │ column_name │          type           │     confidence     │ duckdb_type │
-- │   varchar   │         varchar         │       double       │   varchar   │
-- ├─────────────┼─────────────────────────┼────────────────────┼─────────────┤
-- │ json_col    │ container.object.json   │ 0.7428288459777832 │ JSON        │
-- │ value       │ datetime.date.mdy_slash │ 0.6156769394874573 │ DATE        │
-- └─────────────┴─────────────────────────┴────────────────────┴─────────────┘
-- Box captured verbatim from a real run over the four rows created above.
-- `confidence` is a raw DOUBLE: finetype_profile does not round it, so expect
-- the full value rather than the 3dp figure finetype_detail prints in JSON.
-- Exact confidence digits and box widths vary across builds and runs; the
-- column names, duckdb_type values, and type labels are the stable part.

-- Profile ONE column. finetype_profile is an aggregate, so DuckDB pools the
-- column into one sample and classifies it once.
SELECT finetype_profile(value) FROM my_table;
-- {'type': datetime.date.mdy_slash, 'confidence': 0.833, 'duckdb_type': DATE}

-- Pass a column name as a header hint (by position or by name). GROUP BY,
-- FILTER, DISTINCT, and aggregate-level ORDER BY all work.
SELECT finetype_profile(value, header := 'value') FROM my_table;

-- Ask WHY it typed the column that way. finetype_detail is the same aggregate
-- with the full explanation drawn from the same sample: `samples` is how many
-- values reached the model, `votes` shows candidate scores, and `disambiguation`
-- names the rule that settled the type when one fired.
SELECT finetype_detail(value) FROM my_table;
-- → {"type": "datetime.date.mdy_slash", "confidence": 0.833, "duckdb_type": "DATE", "samples": 4, "disambiguation": "date_slash_disambiguation", "votes": {"datetime.date.mdy_slash": 0.833}}

-- Validate a table against an inline JSON Schema literal (file paths and SQL
-- variables work too); this pattern checks Q1 dates and flags 04/30/2024
SELECT * FROM finetype_validate('my_table', '{"properties":{"value":{"type":"string","pattern":"^0[1-3]/\\d{2}/\\d{4}$"}}}');

-- Probe a single literal. Without column context this is weaker than
-- finetype_profile; use it to check one value, not to type a column.
SELECT finetype_infer('192.168.1.1');
-- → 'technology.internet.ip_v4'

-- Normalise values for safe TRY_CAST (dates to ISO, booleans to true/false)
SELECT finetype_cast(value) FROM my_table;

-- Recursively classify JSON fields
SELECT finetype_unpack(json_col) FROM my_table;

-- Every function describes itself in DuckDB's catalog: parameter names,
-- description, examples, and category.
SELECT function_name, function_type, parameters, description, examples
FROM duckdb_functions()
WHERE function_name LIKE 'finetype\_%' ESCAPE '\'
ORDER BY function_name, function_type;
```

Because the model is column-oriented, `finetype_profile` over a column is the accurate path, whereas `finetype_infer` on a single literal profiles a sample of size one. On first use, the extension downloads model weights from HuggingFace and caches them locally; set `FINETYPE_MODEL_DIR` to point at a local model directory instead. See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#duckdb-extension-sql-surface-finetype_-functions) for the full SQL surface, and [meridian.online/docs/finetype/duckdb-extension](https://meridian.online/docs/finetype/duckdb-extension) for the extension guide.

#### DuckDB version compatibility

The DuckDB community channel builds per DuckDB release, so the FineType version installed depends on which DuckDB version you run, and DuckDB 1.x builds lag this repository.

> **Community builds measured 2026-12-19 on `osx_arm64`:**
>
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

Check which build you loaded with `SELECT finetype_version();` (on 0.6.69 onwards and 0.2.0) or `SELECT ft_version();` (on 0.6.23 to 0.6.68, and as a deprecated alias from 0.6.69). From 0.6.69 onwards, each build targets one DuckDB release (2.0.1) because DuckDB ships the C API used to register `duckdb_functions()` metadata as unstable. To run the latest build from source, run `make build-extension` and load it with `-unsigned` (see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#duckdb-extension-build)).

#### Legacy `ft_*` aliases

Prefer the `finetype_*` function names in new queries. The older `ft_infer`, `ft_detail`, `ft_cast`, `ft_unpack`, `ft_validate_text`, `ft_version`, `ft_validate`, and `ft_profile` names remain registered as deprecated aliases backed by the same implementations (see [CHANGELOG.md](CHANGELOG.md) for the mapping).

Two names changed shape after older scalars were removed in 0.6.57: `finetype_validate` is now the table macro (use `finetype_validate_text` to check a single value), and `finetype_detail` is now an aggregate returning one row per column rather than a per-row scalar (`finetype_detail(list(col))` fails with `Binder Error: aggregate function calls cannot be nested`).

### AI agents

FineType runs no MCP server and ships no agent skills of its own. Agents connect through [arcform](https://github.com/meridian-online/arcform): `arc mcp` serves FineType's `infer`, `profile`, `taxonomy`, `validate`, and `generate` commands to MCP clients by invoking this binary, and `arc skills install` installs the agent skills. `finetype mcp` remains as a stub that exits non-zero with that pointer so legacy MCP configurations show where to connect. See [meridian.online/docs/finetype/agent-ready](https://meridian.online/docs/finetype/agent-ready) for setup details.

### As a Library

The shipped model is the column-level multi-branch classifier paired with a Model2Vec header encoder:

```rust
use finetype_model::{ColumnClassifier, ColumnConfig, Model2VecResources, MultiBranchClassifier};

let mb = MultiBranchClassifier::load("models/default")?;
let mut classifier = ColumnClassifier::with_multi_branch(mb, ColumnConfig::default());
classifier.set_model2vec(Model2VecResources::load("models/model2vec")?);

let result = classifier.classify_column(&["hello@example.com".to_string()])?;
println!("{} (confidence: {:.2})", result.label, result.confidence);
// identity.person.email (confidence: 0.97)
```

## Taxonomy

FineType recognises **265 types** across **7 domains**:

| Domain | Types | Examples |
|--------|-------|----------|
| `datetime` | 95 | ISO 8601, RFC 2822, Unix timestamps, CJK dates, Apache CLF, timezones, month/day names (27 locales) |
| `representation` | 32 | Integers, floats, booleans, numeric codes, hex colours, UUIDs, CAS numbers, SMILES, InChI |
| `technology` | 30 | IPv4/v6, MAC, URLs, ULIDs, DOIs, hashes, JWTs, AWS ARNs, Docker refs, CIDRs |
| `identity` | 35 | Names, emails, phone numbers (46 locales), SSNs, VINs, medical codes (ICD-10, CPT, LOINC), occupation codes (SOC) |
| `finance` | 29 | IBAN, SWIFT/BIC, ISIN, CUSIP, SEDOL, LEI, FIGI, currency amounts, credit cards, routing numbers |
| `geography` | 27 | Lat/lon, countries, cities, postal codes (65 locales), WKT, native GEOMETRY, H3, geohash, Plus Codes, MGRS |
| `container` | 17 | JSON objects, CSV rows, query strings, native DuckDB STRUCT, LIST, MAP, UNION, VARIANT |

Each type definition pairs with a DuckDB target type and SQL expression (types with a native DuckDB form are parsed into it; string-only types stay `VARCHAR`; see [Known Limitations](#known-limitations) for non-English dates):

| Predicted type | DuckDB type | Cast expression |
|----------------|-------------|-----------------|
| `datetime.date.mdy_slash` | `DATE` | `strptime({col}, '%m/%d/%Y')::DATE` |
| `datetime.timestamp.iso_8601` | `TIMESTAMP` | `strptime({col}, '%Y-%m-%dT%H:%M:%SZ')` |
| `datetime.epoch.unix_seconds` | `TIMESTAMPTZ` | `to_timestamp({col}::BIGINT)` |

Labels follow `{domain}.{category}.{type}` (for example, `technology.internet.ip_v4`). Where a type varies by locale, the label stays the same and the locale is reported beside it: `identity.person.phone_number`, locale `EN_AU`.

Browse [`labels/`](labels/) for the YAML definitions or explore every type interactively at [meridian.online/docs/finetype/types](https://meridian.online/docs/finetype/types).

## Performance

FineType runs a two-stage pipeline: a **semantic** classifier (the multi-branch model) predicts a broad type, then a **deterministic** refinement layer of value-based rules and vetoes sharpens it to a leaf type and validates the column's values against that type's rules.

| Metric | Value |
|--------|-------|
| Accuracy | 0.864 (897/1,038 columns, 95% CI 0.842 to 0.884) on the human-or-calibrated-verified gold corpus, `scripts/score_gold_anchor.py` (FineType 0.6.72, `m2v8m-s43`) |
| Actionability | 99.9% (232,321/232,541 values transformed across 120 types) |
| Model classes | 244 |
| Profile (model load + classify) | ~150 ms; ~180 MB peak RSS |

The gold figure was restated from 0.850 (881/1,037, measured prior to 0.6.72) to 0.864 (897/1,038) on released 0.6.72 after fixing a lookup bug in `scripts/score_gold_anchor.py` that recorded 10 headerless numeric-name columns as blank; released 0.6.72 scored 887/1,038 (0.855) before the harness fix and gained those 10 columns without FineType changing.

The dual-encoder model (potion-8M value branch + potion-4M header branch) is the main memory footprint. Value-determinable inputs (emails, IPs, ISO datetimes) take a deterministic fast path that skips the model load (~50 ms).

## Known Limitations

### DuckDB `strptime` Locale Limitation

DuckDB's `strptime` function only accepts English month and day names. Non-English dates like `6 janvier 2025` fail with `strptime(col, '%d %B %Y')`.

**Affected types:** `datetime.date.long_full_month`, `datetime.date.abbreviated_month`, and related timestamp variants with non-English month or day names.

**Workaround:** FineType's locale detection identifies non-English dates, so downstream casts must normalise month and day names to English before calling `strptime`. See [docs/LOCALE_GUIDE.md](docs/LOCALE_GUIDE.md) for details.

## Development

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for training pipelines, DuckDB extension builds, and contributor setup, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for architecture details.

```bash
cargo build --release
cargo test --all
cargo run --release -- check
make eval-report
```

## Licence

MIT. See [`LICENSE`](LICENSE).

## Contributing

Fixes, docs, tests, and new locales are welcome directly. A new feature or type label starts as an issue. See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, checks to run, and how to add a locale.

## Credits

Part of the [Meridian](https://meridian.online) project.

Built with [Candle](https://github.com/huggingface/candle) (Rust ML), [DuckDB](https://duckdb.org), [QSV](https://github.com/dathere/qsv) (CSV toolkit), and [Serde](https://serde.rs).

Training TUI dashboard inspired by [Burn](https://github.com/tracel-ai/burn)'s training renderer ([`burn-train`](https://github.com/tracel-ai/burn/tree/main/crates/burn-train/src/renderer/tui)).
