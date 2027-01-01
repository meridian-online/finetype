# FineType

[![CI](https://github.com/meridian-online/finetype/actions/workflows/ci.yml/badge.svg)](https://github.com/meridian-online/finetype/actions/workflows/ci.yml)

> **Early Release** — FineType is under active development. Expect breaking changes to taxonomy labels, CLI arguments, library APIs, and model formats between releases. Pin to a specific version if stability matters for your use case.

Precision format detection for text data. FineType classifies strings into a rich taxonomy of 265 semantic types — each type is a **transformation contract** that guarantees a DuckDB cast expression will succeed.

```
# Point it at a whole column — the accurate path. A column types more
# accurately than a lone value: FineType samples the column and runs its
# guard → veto → recovery stack over the distribution, so it has more
# context than a single isolated value.
$ printf '541511\n541512\n236220\n' | finetype infer
representation.numeric.integer_number
  disambiguation: feature_no_leading_zero:0.00

# Single values work too — conclusive for value-determinable types:
$ finetype infer -i "192.168.1.1"
technology.internet.ip_v4
  disambiguation: deterministic_fast_path

$ finetype infer -i "2024-01-15T10:30:00Z"
datetime.timestamp.iso_8601
  disambiguation: deterministic_fast_path

$ finetype infer -i "hello@example.com"
identity.person.email
  disambiguation: deterministic_fast_path
```

## Features

- **265 semantic types** across 7 domains — dates, times, IPs, emails, UUIDs, financial identifiers, currencies, geospatial formats, medical codes, and more
- **Transformation contracts** — each type maps to a DuckDB SQL expression that guarantees successful parsing. 99.9% actionability across 120 tested types.
- **Locale-aware** — validates 65 locales for postal codes, 46 for phone numbers, 27 for month/day names
- **For AI agents** — through arcform: `arc mcp` serves finetype's commands over the [Model Context Protocol](https://modelcontextprotocol.io/), and `arc skills install` adds the agent skills (see [AI agents](#ai-agents))
- **DuckDB extension** — 5 scalar functions, 2 aggregates and 3 table macros, a `profile → schema → validate` surface in SQL: `finetype_profile()` types a column or every column of a table, `finetype_detail()` explains why a column typed as it did, `finetype_validate()` checks a table against a JSON Schema, plus `finetype_infer()` / `finetype_cast()` / `finetype_unpack()` scalars, and `finetype_package_labels()` reads back the labels a `datapackage.json` records. The full table, gated against the loaded extension's catalog, is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#duckdb-extension)
- **Schema-driven validation** — `finetype validate data.csv schema.json --db out.db --table orders` materialises typed DuckDB tables (per-column transforms applied) plus a `finetype_reject_errors` sidecar in a single pass
- **Pure Rust** — no Python runtime or dependencies

## Installation

> **Runtime dependency:** the [`duckdb`](https://duckdb.org/docs/installation) CLI must be on `PATH`. `finetype profile` and `finetype validate` shell out to it for all CSV/Parquet ingestion (`brew install duckdb`, or your platform package manager). This is a shell-out, not a link — the release binary is unchanged across platforms.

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

```bash
# Classify a column of values — the accurate path (distribution-based).
# Pipe one value per line, or pass a file with -f. FineType samples the
# column and types from the whole distribution, so the guard/veto stack
# has more context than it would from a single value. Column is the
# default mode; add --confidence to see the sample count.
printf '541511\n541512\n236220\n' | finetype infer --confidence
#   representation.numeric.integer_number
#     confidence: 0.7933 (3 samples)
#     disambiguation: feature_no_leading_zero:0.00
finetype infer -f column_values.txt --mode column

# Classify a single value (conclusive for value-determinable types)
finetype infer -i "bc89:60a9:23b8:c1e9:3924:56de:3eb1:3b90"

# Profile a CSV file — detect all column types
finetype profile -f data.csv

# Show taxonomy (filter by domain, category)
finetype taxonomy --domain datetime

# Export JSON Schema for a type (supports glob patterns)
finetype taxonomy "datetime.date.*" -o json-schema

# Export the taxonomy as an Apache Ossie ontology: one ValueType per type
finetype taxonomy -o ossie > finetype.ontology.yaml

# Validate a CSV against a JSON Schema — writes a DuckDB .db file with
# the user's typed table (valid rows, per-column transforms applied via
# TRY-wrapped projection) + `finetype_reject_errors` sidecar (engine
# rejects as error_type='SEMANTIC_TYPE'; cells that passed validation but
# failed the typed cast as error_type='TRANSFORM_FAILED').
# Validation is substance-checking, not shape-only: where a column's
# `x-finetype-label` names a type that carries a check digit (LEI, ISIN,
# CUSIP, IBAN, ISBN, IMEI, NPI, ...), a value with the right shape and a
# bad check digit is rejected with constraint_failed='checksum'.
# Exit codes: 0 no rejects / 1 rejects / 2 error. Requires `duckdb` on PATH.
finetype profile -f data.csv -o json-schema > schema.json
finetype validate data.csv schema.json --db out.db --table orders
duckdb out.db -c "SELECT column_name, error_type, constraint_failed, expected_type, type_confidence FROM finetype_reject_errors;"
```

### DuckDB Extension

```sql
INSTALL finetype FROM community;
LOAD finetype;
```

> **Version note:** the community channel builds per DuckDB version, so what you get depends on
> which DuckDB you run, and the DuckDB 1.x builds lag this repo. Measured 2026-12-19 on `osx_arm64`:
>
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
>
> Always check what you actually got with `SELECT finetype_version();` (on 0.6.69 onwards and
> 0.2.0) or `SELECT ft_version();` (on 0.6.23 to 0.6.68, and as a deprecated alias from 0.6.69)
> rather than assuming. The table header names `ft_version()` because it answers across
> 1.5.3 to 2.0.1.
> To run the latest, build from source with `make build-extension` and load it unsigned — see
> [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#duckdb-extension-build).
>
> **From 0.6.69 a build is for one DuckDB release: 2.0.1.** That is the release whose C API lets
> an extension describe its functions in `duckdb_functions()`, and DuckDB ships that API as
> unstable, so a build loads on exactly the release it was made for. DuckDB 1.x and 2.0.0 keep
> the builds in the table above.

```sql
-- Load a locally-built extension (DuckDB started with -unsigned)
LOAD './target/release/finetype.duckdb_extension';

-- The demo table every example below queries: a date column, a JSON column and
-- four rows. Paste the whole block — none of the examples creates it.
CREATE TABLE my_table (value VARCHAR, json_col VARCHAR);
INSERT INTO my_table VALUES
  ('01/15/2024', '{"host":"192.168.1.1","seen":"2024-01-15"}'),
  ('02/20/2024', '{"host":"10.0.0.8","seen":"2024-02-20"}'),
  ('03/25/2024', '{"host":"172.16.0.3","seen":"2024-03-25"}'),
  ('04/30/2024', '{"host":"192.168.1.9","seen":"2024-04-30"}');

-- Profile a whole table — one row per column. This is the everyday form.
SELECT * FROM finetype_profile('my_table');
-- ┌─────────────┬─────────────────────────┬────────────────────┬─────────────┐
-- │ column_name │          type           │     confidence     │ duckdb_type │
-- │   varchar   │         varchar         │       double       │   varchar   │
-- ├─────────────┼─────────────────────────┼────────────────────┼─────────────┤
-- │ json_col    │ container.object.json   │ 0.7428288459777832 │ JSON        │
-- │ value       │ datetime.date.mdy_slash │ 0.6156769394874573 │ DATE        │
-- └─────────────┴─────────────────────────┴────────────────────┴─────────────┘
-- Box captured verbatim from a real run, type row and all, over the four rows
-- created above. `confidence` is a raw DOUBLE — finetype_profile does not round
-- it, so expect the full value rather than the tidy 3dp that finetype_detail's JSON
-- prints.
--
-- Do not expect the confidence DIGITS to reproduce, and note the box GEOMETRY
-- moves with them: a value one character longer widens the column and shifts
-- every border. Different builds disagree, and there is float jitter in the
-- low-order digits between runs of a single build. The column names, the
-- duckdb_type values and the type labels are the stable part.

-- Profile ONE column. finetype_profile is an aggregate, so this is the plain SQL
-- shape: DuckDB pools the column into one sample and hands it over once.
SELECT finetype_profile(value) FROM my_table;
-- {'type': datetime.date.mdy_slash, 'confidence': 0.833, 'duckdb_type': DATE}
-- A second argument is a header hint, fed to the model's header branch. Pass
-- it by position or by name. GROUP BY, FILTER, DISTINCT and an aggregate-level
-- ORDER BY inside the call all work.
SELECT finetype_profile(value, header := 'value') FROM my_table;

-- Ask WHY it typed the column that way. finetype_detail is the same aggregate with the
-- full answer, drawn from the same sample, so over the same rows it explains the
-- verdict finetype_profile gave: `samples` is how many values reached the model,
-- `votes` what they looked like, and `disambiguation` names the rule, when one
-- fired, that settled the type. One row per column, or per group under GROUP BY.
SELECT finetype_detail(value) FROM my_table;
-- → {"type": "datetime.date.mdy_slash", "confidence": 0.833, "duckdb_type": "DATE", "samples": 4, "disambiguation": "date_slash_disambiguation", "votes": {"datetime.date.mdy_slash": 0.833}}
-- finetype_detail(value, 'value') takes the same header hint. LIMIT on the
-- statement does not change `samples`: the aggregate has read the column
-- before the limit applies.

-- Validate a table against a JSON Schema (inline literal, variable, or file path)
SELECT * FROM finetype_validate('my_table', 'schema.json');

-- Probe a single literal. No column context, so this is deliberately weaker
-- than finetype_profile — reach for it to check one value, not to type a column.
SELECT finetype_infer('192.168.1.1');
-- → 'technology.internet.ip_v4'

-- Normalize values for safe TRY_CAST (dates → ISO, booleans → true/false)
SELECT finetype_cast(value) FROM my_table;

-- Recursively classify JSON fields
SELECT finetype_unpack(json_col) FROM my_table;

-- Every function describes itself in DuckDB's catalog: its parameter names,
-- what it does, an example and a category.
SELECT function_name, function_type, parameters, description, examples
FROM duckdb_functions()
WHERE function_name LIKE 'finetype\_%' ESCAPE '\'
ORDER BY function_name, function_type;
```

> **The model is column-oriented**, so `finetype_profile` over a column is the accurate
> path and `finetype_infer` over one literal is "profile with a sample size of one".
> Full surface, including the table macros and the `profile → schema → validate`
> flow, in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#duckdb-extension-sql-surface-finetype_-functions).

> **Preferred surface: `finetype_*`, with `ft_*` kept as deprecated aliases.**
> `ft_infer`, `ft_detail`, `ft_cast`, `ft_unpack`, `ft_validate_text`, `ft_version` and the
> table macros `ft_validate` and `ft_profile` remain registered as deprecated aliases with
> the same implementation so existing queries keep working. Prefer the `finetype_` names in
> new queries; the pairs are in [CHANGELOG.md](CHANGELOG.md).
>
> Two of the names were used once before, by scalars removed in 0.6.57, with other shapes.
> `finetype_validate` is now the table macro `ft_validate` was, not the old scalar that
> returned `'valid'` or a message; to check one value, call **`finetype_validate_text`**.
> `finetype_detail` is now an aggregate over a column, not the old scalar that answered per
> row: `finetype_detail(list(col))` fails with `Binder Error: aggregate function calls cannot be nested`,
> and `SELECT finetype_detail(col) FROM t` returns one row for the column where the old
> scalar returned one per input row.

On first use, the extension downloads model weights from HuggingFace and caches them locally. Set `FINETYPE_MODEL_DIR` to use a local model path instead.

### AI agents

finetype runs no MCP server and ships no agent skills. Agents connect through [arcform](https://github.com/meridian-online/arcform): `arc mcp` serves finetype's `infer`, `profile`, `taxonomy`, `validate` and `generate` to an MCP client by calling this binary, and `arc skills install` installs the skills that teach an agent how to use them. `finetype --help` says the same. `finetype mcp` remains only as a stub that exits non-zero with that message, so an MCP client still configured for it reports where to connect.

### As a Library

The shipped model is the column-level multi-branch classifier paired with a
Model2Vec header encoder:

```rust
use finetype_model::{ColumnClassifier, ColumnConfig, Model2VecResources, MultiBranchClassifier};

let mb = MultiBranchClassifier::load("models/default")?;
let mut classifier = ColumnClassifier::with_multi_branch(mb, ColumnConfig::default());
classifier.set_model2vec(Model2VecResources::load("models/model2vec")?);

let result = classifier.classify_column(&["hello@example.com".to_string()])?;
println!("{} (confidence: {:.2})", result.label, result.confidence);
// → identity.person.email (confidence: 0.97)
```

## Taxonomy

FineType recognizes **265 types** across **7 domains**:

| Domain | Types | Examples |
|--------|-------|----------|
| `datetime` | 95 | ISO 8601, RFC 2822, Unix timestamps, CJK dates, Apache CLF, timezones, month/day names (27 locales) |
| `representation` | 32 | Integers, floats, booleans, numeric codes, hex colors, UUIDs, CAS numbers, SMILES, InChI |
| `technology` | 30 | IPv4/v6, MAC, URLs, ULIDs, DOIs, hashes, JWTs, AWS ARNs, Docker refs, CIDRs |
| `identity` | 35 | Names, emails, phone numbers (46 locales), SSNs, VINs, medical codes (ICD-10, CPT, LOINC), occupation codes (SOC) |
| `finance` | 29 | IBAN, SWIFT/BIC, ISIN, CUSIP, SEDOL, LEI, FIGI, currency amounts, credit cards, routing numbers |
| `geography` | 27 | Lat/lon, countries, cities, postal codes (65 locales), WKT, native GEOMETRY, H3, geohash, Plus Codes, MGRS |
| `container` | 17 | JSON objects, CSV rows, query strings, native DuckDB STRUCT, LIST, MAP, UNION, VARIANT |

Each type is a **transformation contract** — if FineType predicts `datetime.date.mdy_slash`, that guarantees `strptime(value, '%m/%d/%Y')::DATE` will succeed.

Label format: `{domain}.{category}.{type}` (e.g., `technology.internet.ip_v4`). Where a type varies by locale the label stays the same, and the locale is reported beside it: `identity.person.phone_number`, locale `EN_AU`.

See [`labels/`](labels/) for the complete taxonomy definitions.

## Performance

FineType runs a two-stage pipeline: a **semantic** classifier (the multi-branch
model) predicts a broad type, then a **deterministic** refinement layer
(value-based rules and vetoes) sharpens it to a leaf type and enforces the
transformation contract.

| Metric | Value |
|--------|-------|
| Accuracy | 0.864 (897/1,038 columns, 95% CI 0.842 to 0.884) on the human-or-calibrated-verified gold corpus, `scripts/score_gold_anchor.py` (FineType 0.6.72, `m2v8m-s43`) |
| Actionability | 99.9% (232,321/232,541 values transformed across 120 types) |
| Model classes | 244 |
| Profile (model load + classify) | ~150 ms; ~180 MB peak RSS |

The gold figure was restated from 0.850 (881/1,037, measured prior to 0.6.72) to 0.864 (897/1,038) on released 0.6.72 after fixing a lookup bug in `scripts/score_gold_anchor.py` that recorded 10 headerless numeric-name columns as blank; released 0.6.72 scored 887/1,038 (0.855) before the harness fix and gained those 10 columns without FineType changing.

The dual-encoder model (potion-8M value branch + potion-4M header branch) is the
dominant footprint; value-determinable inputs (emails, IPs, ISO datetimes) take a
deterministic fast path that skips the model load entirely (~50 ms).

## Known Limitations

### DuckDB `strptime` Locale Limitation

DuckDB's `strptime` function only accepts English month and day names. Non-English dates like `6 janvier 2025` will fail with `strptime(col, '%d %B %Y')`.

**Affected types:** `datetime.date.long_full_month`, `datetime.date.abbreviated_month`, and related timestamp variants with non-English month/day names.

**Workaround:** FineType's locale detection correctly identifies non-English dates, but transformation must normalize to English first. See [Locale Support Guide](docs/LOCALE_GUIDE.md) for details.

## Development

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for training pipelines, DuckDB extension builds, and contributor setup. For architecture details, see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

```bash
cargo build --release          # Build
cargo test --all               # Run tests
cargo run --release -- check   # Validate taxonomy alignment
make eval-report               # Run evaluation suite
```

## License

MIT — see [`LICENSE`](LICENSE)

## Contributing

Fixes, docs, tests and new locales are welcome directly. A new feature or type label starts as an issue. [CONTRIBUTING.md](CONTRIBUTING.md) has the setup, the checks to run and how to add a locale.

## Credits

Part of the [Meridian](https://meridian.online) project.

Built with [Candle](https://github.com/huggingface/candle) (Rust ML), [DuckDB](https://duckdb.org), [QSV](https://github.com/dathere/qsv) (CSV toolkit), and [Serde](https://serde.rs).

Training TUI dashboard inspired by [Burn](https://github.com/tracel-ai/burn)'s training renderer ([`burn-train`](https://github.com/tracel-ai/burn/tree/main/crates/burn-train/src/renderer/tui)).
