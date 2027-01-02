# FineType

[![CI](https://github.com/meridian-online/finetype/actions/workflows/ci.yml/badge.svg)](https://github.com/meridian-online/finetype/actions/workflows/ci.yml)

A CSV or text export carries no schema: every column arrives as plain text. FineType classifies columns into a taxonomy of 265 semantic types, pairing text-format types with JSON Schema validation rules and DuckDB SQL expressions (such as `strptime(value, '%m/%d/%Y')::DATE` for `datetime.date.mdy_slash`, keeping string-only types as `VARCHAR`; the DuckDB extension also recognises DuckDB-native nested and spatial types from the column's logical type and passes them through unchanged). Read the guides and full type reference at [meridian.online/docs/finetype](https://meridian.online/docs/finetype).

> **Early Release**: FineType is under active development. Expect breaking changes to taxonomy labels, CLI arguments, library APIs, and model formats between releases. Pin to a specific version if stability matters for your use case.

## Quick Start

Install the CLI (see [Installation](#installation) for Cargo and source builds) with the `duckdb` CLI on your `PATH`:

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

Types with a native DuckDB target carry a SQL expression that parses matching strings, while string-only types stay `VARCHAR` (see [Known Limitations](#known-limitations) for non-English month and day names). For example, once FineType labels a column `datetime.date.mdy_slash` or `datetime.timestamp.iso_8601`, the paired DuckDB expressions parse the raw text into typed columns:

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
- **DuckDB SQL expressions and JSON Schema rules**: each type defines a DuckDB target type and SQL expression (such as `strptime(value, '%m/%d/%Y')::DATE` for `datetime.date.mdy_slash`; string-only types stay `VARCHAR`), and every text-format type carries a JSON Schema validation rule (99.9% actionability across 120 tested types).
- **Locale-aware**: validates 65 locales for postal codes, 46 for phone numbers, 27 for month/day names.
- **DuckDB extension**: 5 scalar functions, 2 aggregates and 3 table macros for profiling and validating tables in SQL ([extension docs](https://meridian.online/docs/finetype/duckdb-extension), [function table](docs/ARCHITECTURE.md#duckdb-extension)).
- **Schema-driven validation**: validate CSV and Parquet against JSON Schema with typed DuckDB output and a `finetype_reject_errors` sidecar.
- **For AI agents**: connects through [arcform](https://github.com/meridian-online/arcform) (`arc mcp` and `arc skills install`; see [agent docs](https://meridian.online/docs/finetype/agent-ready)).
- **Pure Rust**: no Python runtime or dependencies.

## Installation

> **Runtime dependency:** `finetype profile` and `finetype validate` shell out to the [`duckdb`](https://duckdb.org/docs/installation) CLI on `PATH` (`brew install duckdb` or your platform package manager).

### Homebrew (macOS / Linux)

```bash
brew install meridian-online/tap/finetype
```

### Cargo

```bash
cargo install finetype-cli
```

### From Source

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full contributor setup:

```bash
git clone https://github.com/meridian-online/finetype
cd finetype
.github/scripts/download-model.sh
cargo build --release
```

## Usage

### CLI

Classify a column from `stdin` (with `--confidence` to print the score and sample count) or from a one-value-per-line file:

```bash
printf '541511\n541512\n236220\n' | finetype infer --confidence
```

```text
representation.numeric.integer_number
  confidence: 0.7933 (3 samples)
  disambiguation: feature_no_leading_zero:0.00
```

```bash
finetype infer -f column_values.txt --mode column
```

Profile a CSV or Parquet file, export a JSON Schema, and validate into a typed DuckDB database with a `finetype_reject_errors` sidecar:

```bash
finetype profile -f data.csv
finetype profile -f data.csv -o json-schema > schema.json
finetype validate data.csv schema.json --db out.db --table orders
```

Browse or export the taxonomy (`plain`, `json`, `csv`, `json-schema`, `ossie`):

```bash
finetype taxonomy --domain datetime
finetype taxonomy "datetime.date.*" -o json-schema
```

See the [CLI reference](https://meridian.online/docs/finetype/cli) and [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#cli-surface) for all flags, reject sidecar rules, checksum checks, and Data Package or Ossie export.

### DuckDB Extension

```sql
INSTALL finetype FROM community;
LOAD finetype;
```

```sql
CREATE TABLE my_table (value VARCHAR, json_col VARCHAR);
INSERT INTO my_table VALUES
  ('01/15/2024', '{"host":"192.168.1.1","seen":"2024-01-15"}'),
  ('02/20/2024', '{"host":"10.0.0.8","seen":"2024-02-20"}'),
  ('03/25/2024', '{"host":"172.16.0.3","seen":"2024-03-25"}'),
  ('04/30/2024', '{"host":"192.168.1.9","seen":"2024-04-30"}');

-- Profile a whole table (one row per column) or a single column:
SELECT * FROM finetype_profile('my_table');
SELECT finetype_profile(value) FROM my_table;
```

Current builds target DuckDB 2.0.1 and download model weights on first use (set `FINETYPE_MODEL_DIR` for a local model path). See the [DuckDB extension docs](https://meridian.online/docs/finetype/duckdb-extension) and [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#duckdb-extension-build) for version compatibility, the full `finetype_*` SQL surface, deprecated `ft_*` aliases, and building from source.

### As a Library

```rust
use finetype_model::{ColumnClassifier, ColumnConfig, Model2VecResources, MultiBranchClassifier};

let mb = MultiBranchClassifier::load("models/default")?;
let mut classifier = ColumnClassifier::with_multi_branch(mb, ColumnConfig::default());
classifier.set_model2vec(Model2VecResources::load("models/model2vec")?);

let result = classifier.classify_column(&["hello@example.com".to_string()])?;
println!("{} (confidence: {:.2})", result.label, result.confidence);
```

See [docs.rs/finetype-model](https://docs.rs/finetype-model) for the Rust API.

## Taxonomy

FineType recognises **265 types** across **7 domains** (`{domain}.{category}.{type}`; a locale is reported alongside the label when per-locale validation uniquely identifies one - see [docs/LOCALE_GUIDE.md](docs/LOCALE_GUIDE.md)):

| Domain | Types | Examples |
|--------|-------|----------|
| `datetime` | 95 | ISO 8601, RFC 2822, Unix timestamps, CJK dates, month/day names (27 locales) |
| `identity` | 35 | Names, emails, phone numbers (46 locales), SSNs, VINs, ICD-10, SOC |
| `representation` | 32 | Integers, floats, booleans, hex colours, UUIDs, CAS, SMILES |
| `technology` | 30 | IPv4/v6, MAC, URLs, ULIDs, DOIs, hashes, JWTs, AWS ARNs, CIDRs |
| `finance` | 29 | IBAN, SWIFT/BIC, ISIN, CUSIP, SEDOL, LEI, FIGI, currencies |
| `geography` | 27 | Lat/lon, countries, cities, postal codes (65 locales), WKT, GEOMETRY, H3 |
| `container` | 17 | JSON objects, CSV rows, query strings, DuckDB STRUCT, LIST, MAP, UNION, VARIANT |

Each type definition pairs with a DuckDB target type and SQL expression (types with a native DuckDB form are parsed into it; string-only types stay `VARCHAR`; see [Known Limitations](#known-limitations) for non-English dates):

| Predicted type | DuckDB type | Cast expression |
|----------------|-------------|-----------------|
| `datetime.date.mdy_slash` | `DATE` | `strptime({col}, '%m/%d/%Y')::DATE` |
| `datetime.timestamp.iso_8601` | `TIMESTAMP` | `strptime({col}, '%Y-%m-%dT%H:%M:%SZ')` |
| `datetime.epoch.unix_seconds` | `TIMESTAMPTZ` | `to_timestamp({col}::BIGINT)` |

Browse every type at [meridian.online/docs/finetype/types](https://meridian.online/docs/finetype/types) or in [`labels/`](labels/).

## Performance

FineType pairs a multi-branch neural classifier with a deterministic refinement layer. Non-batch `finetype infer` without `--header` takes a deterministic fast path (~50 ms) that skips model loading when values match a value-determinable type conclusively.

| Metric | Value |
|--------|-------|
| Accuracy | 0.864 (897/1,038 columns, 95% CI 0.842 to 0.884) on the human-or-calibrated-verified gold corpus, `scripts/score_gold_anchor.py` (FineType 0.6.72, `m2v8m-s43`) |
| Actionability | 99.9% (232,321/232,541 values transformed across 120 types) |
| Model classes | 244 |
| Profile (model load + classify) | ~150 ms; ~180 MB peak RSS |

## Known Limitations

DuckDB's `strptime` accepts English month and day names only, so non-English dates (such as `6 janvier 2025`) require month and day names normalised to English before casting. The CLI reports a locale alongside the type when per-locale validation uniquely identifies one (for example, `datetime.date.long_full_month` in French); types without per-locale validation and the DuckDB extension do not report a locale. See [docs/LOCALE_GUIDE.md](docs/LOCALE_GUIDE.md).

## Documentation & Development

- **[meridian.online/docs/finetype](https://meridian.online/docs/finetype)**: [quick start](https://meridian.online/docs/finetype/quick-start), [CLI](https://meridian.online/docs/finetype/cli), [DuckDB extension](https://meridian.online/docs/finetype/duckdb-extension), [guides](https://meridian.online/docs/finetype/guides), and [type reference](https://meridian.online/docs/finetype/types)
- **[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)**: build, test, DuckDB extension build and SQL surface, training pipelines
- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)**: pipeline internals, crate layout, extension catalog
- **[CONTRIBUTING.md](CONTRIBUTING.md)**: setup, checks, and adding a locale

```bash
cargo build --release
cargo test --all
cargo run --release -- check
```

## Licence & Credits

MIT - see [`LICENSE`](LICENSE). Part of the [Meridian](https://meridian.online) project.

Built with [Candle](https://github.com/huggingface/candle) (Rust ML), [DuckDB](https://duckdb.org), and [Serde](https://serde.rs). Training TUI dashboard inspired by [Burn](https://github.com/tracel-ai/burn)'s [`burn-train`](https://github.com/tracel-ai/burn/tree/main/crates/burn-train/src/renderer/tui).
