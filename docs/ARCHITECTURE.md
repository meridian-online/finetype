# FineType Architecture

This reference explains FineType's internal inference pipeline, Rust crate layout, taxonomy specification, DuckDB extension architecture, and training and evaluation infrastructure for contributors. For installation and everyday usage, see the [README](../README.md) and [meridian.online/docs/finetype](https://meridian.online/docs/finetype).

## Inference Pipeline

FineType types a column in two stages. **Sense** is the multi-branch model: one forward pass over the whole column gives a label and a confidence. **Sharpen** is deterministic: rules that check the values, plus header hints, correct that label where the values settle it. `finetype infer` skips the model when the values settle the type on their own, as emails, IP addresses, and ISO timestamps do (`finetype_core::deterministic_fast_path`), unless a header is given.

```mermaid
flowchart TB
    subgraph column ["One column"]
        direction TB
        A["Column values + header"] --> B["Sample up to 100 values,
        evenly spaced"]
        B --> C["Extract features:
        characters, value embeddings,
        column statistics, header,
        taxonomy validation"]
        C --> D["Sense: multi-branch model
        (label + confidence)"]
        D --> E["Sharpen: feature rules,
        then value rules"]
        E --> F["Sharpen: datetime and
        structured-string formats
        read from the values"]
        F --> G["Sharpen: header hints,
        then guards on the result"]
        G --> H["Locale, from the type's
        per-locale validation"]
        H --> I["Column type
        + confidence + locale"]
    end

    subgraph profile ["finetype profile"]
        direction TB
        L["CSV/Parquet file"] --> M["Read through the duckdb CLI
        + null detection"]
        M --> N["Each column in parallel"]
        N --> O["Column type table"]
    end

    column -.->|"used by"| profile

    style column fill:#f0f7ff,stroke:#4a90d9
    style profile fill:#fff8f0,stroke:#d9904a
```

### Pipeline stages

| Stage | What it does |
|---|---|
| **Feature extraction** | Five inputs for the model: 960 character statistics, 1,024 values pooled from potion-8M embeddings of the sampled values, 27 column statistics, a 128-value potion-4M embedding of the header, and how well the values pass each of the 244 labels' validation. |
| **Multi-branch model (Sense)** | One branch per input, merged into one flat layer of 244 labels. One pass per column, not one per value. |
| **Feature and value rules (Sharpen)** | `feature_sharpen()` then `value_sharpen()`: rules on the label, the confidence, and what the values look like, such as leading zeros or the shape of a decimal. |
| **Format reading (Sharpen)** | `datetime_format_refinement()` and `structured_string_refinement()` read a delimited timestamp or a structured string from the values and name its exact type, including types the model does not predict. |
| **Header hints and guards (Sharpen)** | `apply_header_sharpen()` applies the header-hint table, then `apply_post_sharpen_guards()` checks the label it produced, check digits and code lists included. Both are skipped when there is no header, except that a column labelled as a location still passes the guards that tell country and state codes apart. |
| **Value support (Sharpen)** | `specific_type_support()` checks eleven specific types, such as an address, a country, or an EU VAT number, against the values, with or without a header. A label they do not support falls back to a generic type. What counts as support is documented in [REAL_FILE_LOOP.md](REAL_FILE_LOOP.md). |
| **Locale** | `detect_locale_from_validation()` picks the locale whose patterns the values pass. It is reported beside the type and is not part of the label. |
| **Veto and missing values** | `ColumnClassifier::profile_column()` sets `NA` aside in a column of numbers or dates, then checks the values against the label's own rule. A label they contradict is replaced by the plain type their shape fits, or by `unknown`. `finetype profile` and the DuckDB extension's two aggregates all take their label from it. `finetype infer` does not. |
| **Profile** | CSV/Parquet parsing with null detection, then column-mode inference on each column. A value is missing when it is NULL (an empty CSV cell, or a Parquet NULL), and when it is the literal `NA` in a column whose other values are numbers or dates. Anywhere else `NA` is kept as a value, because it is North America's continent code and Namibia's country code. The column is typed on its other values: when that type is stored as a number, date, time, or timestamp, or every other value is a plain number, the `NA` cells count as missing in every output, and the datapackage output declares `missingValues: ["", "NA"]` on that field (never on the whole schema, where it would cover the continent column too). The cost is that a number column using `NA` as a real code loses it. The other null-like strings (`N/A`, `null`, `None`) are always values, and so is `NA` in a column of nothing but `NA` or of flags written as words (`TRUE`/`FALSE`, `Y`/`N`); a 0/1 flag column is numbers, so its `NA` is missing. `validate` and the extension's `finetype_validate` apply the same test, taking the type from the schema's `x-finetype-label`; the rule lives in `finetype_core::missing`, whose label table a test compares with `labels/`. |

`profile` JSON reports the validation veto's evidence as `validation_pass_rate`. For a type with a discrimination detector (`username`, `npi`, `tsid`; see `finetype_core::discrimination::detector_for`) that rate counts values by the detector, which is stricter than the type's published rule, so it can differ from what `finetype validate` reports for the same column.

### Why Sense to Sharpen

The two stages do different jobs. The model weighs weak evidence across the whole column, the header included, which suits questions no single value answers. Rules suit the questions a value does answer: a delimited timestamp has one reading, and a failed check digit is a fact. New disambiguation rules inspect column values rather than hardcoded header regexes, and retraining is generally preferred over accumulating ad-hoc rules (with the exception of residual-precedence and precision guards).

### Why Candle

Candle is pure Rust with no Python runtime and no external C++ dependencies. The CLI ships as a single binary with embedded weights, the DuckDB extension shares the same inference crate and downloads weights on first use, and training uses Candle's Metal and CUDA backends.

## Crates

| Crate | Role | Key Dependencies |
|---|---|---|
| `finetype-checksum` | Check-digit schemes (ISBN, IBAN, ISIN, LEI, Luhn, GS1, and others) and the label-to-scheme table; re-exported as `finetype_core::checksum`; builds for `wasm32` | None |
| `finetype-checksum-wasm` | `wasm-bindgen` wrapper exposing FineType's check-digit verdicts to browsers; built as an npm package via `wasm-pack`, not published on crates.io | `wasm-bindgen` |
| `finetype-core` | Taxonomy parsing, tokenizer, synthetic data generation, validation, JSON Schema, Data Package, and Ossie ontology emitters | `serde_yaml`, `fake`, `chrono`, `uuid`, `jsonschema`, `sha2` |
| `finetype-model` | Multi-branch inference, feature extraction, the Sharpen rules, Model2Vec. The older CharCNN, Sense, and entity classifiers remain in the crate; no shipped command uses them | `candle-core`, `candle-nn` |
| `finetype-cli` | Binary: CLI commands (`infer`, `profile`, `validate`, `taxonomy`, and hidden internal commands such as `check` and `generate`) | `clap`, `csv` |
| `finetype-duckdb` | DuckDB extension: 5 scalar functions + 2 aggregates + 3 table macros; the model is downloaded on first use | `finetype-duckdb-sys` |
| `finetype-duckdb-sys` | Bindings to DuckDB 2.0.1's v2 C extension API, generated from the two headers vendored in the crate and committed; not published | None |
| `finetype-eval` | Evaluation binaries (profile, actionability, GitTables, SOTAB) | `csv`, `duckdb`, `arrow` |
| `finetype-train` | Pure Rust ML training (multi-branch, sibling-context attention, the older Sense and entity classifiers, data pipeline) | `candle-core`, `candle-nn`, `duckdb` |
| `finetype-build-tools` | Build utilities (DuckDB extension metadata) | None |

### Dependency graph

```text
finetype-checksum  (no deps: check-digit schemes)
    |
    +--- finetype-checksum-wasm (depends on checksum: browser package)
    |
finetype-core  (depends on checksum: taxonomy, generators, validation)
    |
finetype-model (depends on core: multi-branch inference, column mode)
    |
    +--- finetype-cli    (depends on core + model: CLI binary)
    +--- finetype-duckdb (depends on core + model: DuckDB extension)

finetype-eval  (standalone: eval binaries)
finetype-train (depends on core + model: training pipelines)
```

## Repository Structure

```text
finetype/
├── crates/                         # Rust workspace members (see Crates above)
├── labels/                         # Taxonomy definitions (265 types, 7 domains, YAML)
├── models/                         # Pre-trained models (`default` links to the shipped one)
├── eval/                           # Evaluation infrastructure (gold corpus, GitTables, SOTAB)
├── docs/                           # Architecture and development guides
└── .github/workflows/              # CI/CD: fmt, clippy, test, check; release cross-compile
```

## Taxonomy Definitions

Each of the 265 types is defined in YAML under `labels/`:

```yaml
datetime.timestamp.iso_8601:
  title: "ISO 8601"
  description: >
    A date and time in ISO 8601 form, ending in Z for UTC, such as
    2024-01-15T10:30:00Z. You'll meet it in APIs, logs and data passed
    between systems.

    Standard international datetime format with UTC indicator.
  designation: universal
  locales: [UNIVERSAL]
  broad_type: TIMESTAMP
  format_string: "%Y-%m-%dT%H:%M:%SZ"
  transform: "strptime({col}, '%Y-%m-%dT%H:%M:%SZ')"
  validation:
    type: string
    pattern: "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}Z$"
  tier: [TIMESTAMP, timestamp]
  samples:
    - "2024-01-15T10:30:00Z"
```

Key fields: `broad_type` (target DuckDB type), `transform` (DuckDB SQL expression using the `{col}` placeholder), and `validation` (JSON Schema fragment for data quality).

**A description opens for a reader.** The first paragraph of every `description` is a plain sentence or two saying what the type is and where you meet it, with an example value, in at most 160 characters. It is the description's first line once YAML folds it, and it is what the type's page on `meridian.online` displays first and uses as its search description. The opening claims nothing the type's rule does not check: it never calls a value valid, registered, or real. The technical detail (format, standard, check digit, how it is told apart) follows in later paragraphs. `crates/finetype-core/tests/description_openings.rs` enforces the length, closing full stop, and banned-word rules on every opening.

**No priority field; nine leaves generate on request.** Definitions carry no rank because every leaf is released. Nine leaves carry `generate: on_request` instead: `container.object.s_expression`, `identity.person.password`, `representation.text.plain_text`, and the six produced from DuckDB's own types (`container.object.struct`, `.variant` and `.union`, `container.array.list`, `container.key_value.map`, `geography.format.geometry`). `finetype generate` omits them unless passed `--all`, which `scripts/prepare_multibranch_data.py` passes so the training set covers every label. Plain text and password are catch-all leaves whose synthetic values have no tight shape; the S-expression leaf is recovered at profile time by a rule and is not model-predicted. Each leaf's `notes` gives its reason. `on_request` is the only value the field takes, and any other value fails taxonomy load.

### The four roles of a type's rule

A type's rule used to serve four roles at once, so changing one moved the other three. They are now separated:

| Role | What reads it | Where it lives |
|---|---|---|
| Model input | The multi-branch model's validation branch (per-type pass rates as features) | The model's frozen `validation_snapshot.json` |
| Published conformance | JSON Schema output, `finetype validate`, `finetype_validate_text`, the type's grade | The taxonomy's `validation` block, following the type's defining source |
| Discrimination | The validation veto, `schema_fail_demotion`, ceded-leaf recovery, the two text-attractor demotions, the `infer` fast path | The published rule, or the type's detector where one is registered |
| Transform | `validate` materialisation, `finetype_cast` | The taxonomy's `transform` |

**The model reads a frozen snapshot.** `finetype_core::validator_snapshot::ValidatorSnapshot` holds the `validation` block of every type in the model's `type_index_keys`, written beside `config.json` by `write_validation_snapshot` (the research-run training script runs it after recording the keys). The CLI embeds the default model's snapshot (`build.rs`, `MB_VALIDATION_SNAPSHOT`), `MultiBranchClassifier::load` reads it from a model directory, and the DuckDB extension fetches it from Hugging Face before the model files. A model directory without a snapshot reads the live taxonomy. A snapshot whose keys disagree with the model's, that fails to parse, or that cannot be applied is a load error, never a silent fallback. A listed key with no rule is a frozen "no rule". Fixing a published rule therefore does not shift a shipped model; a retrain adopts new rules deliberately.

**Patterns use Unicode semantics.** Published patterns are JSON Schema 2020-12 `pattern` strings, and FineType compiles them with the `jsonschema` crate's `fancy-regex`, which matches code points. The patterns of ten types use Unicode property escapes: `\p{Sc}` in the five `finance.currency.amount*` types and `currency_symbol`, `\p{L}` in `first_name`, `last_name` and `full_name`, and `\p{So}`, `\p{Sk}`, `\p{Mn}` and `\p{Cf}` in `representation.text.emoji`. A consumer must compile these with Unicode semantics, which in ECMA-262 is the `u` flag. Without it, ECMA-262 reads `\p{So}` as the literal characters `p{So}` and evaluates the wrong set of values. For emoji the two readings cannot be reconciled: most emoji are above U+FFFF, which FineType matches as one code point and ECMA-262 without `u` sees as two UTF-16 surrogates. Where a pattern can be written to behave identically under both readings, it is (the `xml` pattern omits supplementary-plane name characters for this reason). Characters outside ASCII are written literally rather than with `fancy-regex`'s `\x{...}` escape, which ECMA-262 rejects with `u` and reads as literal text without it.

**Values get a grade.** `finetype_core::grade_value_for_label` returns `Skipped` (empty or null), `Conforms`, `Noted(Note)`, or `Fails { constraint, message }`. Notes come from an optional `validation_notes` block beside `validation`:

```yaml
validation_notes:
  canonical: { kind: non_canonical, name: lowercase, pattern: "^…$" }   # accepted, but not the source's preferred form
  historic: [ { value: HRK, until: "2023-01" } ]                       # once valid, now withdrawn
```

The published rule is always the full accepting set; notes only classify accepted values. `kind` is `non_canonical` (a form the source allows but does not prefer) or `nonstandard` (a real-world form the source does not define, kept because no other type accepts it); a historic value is noted `withdrawn <until>`. One `NotesMatcher` implements the rule for the taxonomy, for `finetype validate`, and for DuckDB. JSON Schema column properties carry it as `x-finetype-canonical` and `x-finetype-historic`. `finetype validate` reports noted values in an additive `column_notes` section; reject records, quarantine, and valid rows are unchanged, so a value with a note is never a failure. `finetype_validate_text`'s STRUCT includes `grade` and `note`. `taxonomy check` refuses a historic value the rule does not accept, a canonical pattern that does not compile, and a type whose own samples fail its rule.

**Detectors keep discrimination precise.** Where a source-conformant rule is too broad to distinguish a type from its neighbours, the type registers a detector in `finetype_core::discrimination::detector_for`, stricter than the published rule. The discrimination sites apply the published rule and the detector together through `passes_detector_or_rule`: the validation veto, schema-fail demotion, ceded-leaf recovery, the fast path, and the value-sharpen guards. A detector only narrows the rule there, and the rule's length bounds always hold. The per-value vote's candidate elimination reads the published rule alone; the demotion and veto that follow it apply the detector.

Notable detector rules include:

- `username` keeps its 3 to 32 character shape (the published rule follows `useradd(8)` up to 256, so UUIDs and hashes would otherwise pass as usernames).
- `npi` requires the issued range (first digit 1 or 2) and the check digit.
- `tsid` requires the published rule and at least one letter (the rule accepts every 13-digit number, which covers every 13-digit Unix-millisecond timestamp).
- Most other detectors keep the type's previous shape while the published rule follows the source, so newly accepted forms conform in grading without counting toward inference: `container.object.csv`, `yaml`, `xml` (which also excludes HTML documents), `query_string` (`name=value` pairs only, excluding raw C0 control, DEL, space, `"`, `#`, `<`, or `>` and any web address prefix before the first `=`), `geography.format.wkt` (a keyword in any case with a coordinate pair or `EMPTY`), `plus_code`, `mgrs`, `geohash` (6 to 12 characters), `street_suffix` (full words rather than two- and three-letter abbreviations), `state_code` (two letters or an Australian three-letter code), `smiles`, `protein_sequence` (the 20 standard letters, `X`, and `*`), `calver` (a two-digit month or a third part, excluding `2024.1`), `ticker` (alphabetic), `ein` (hyphenated), `ndc`, `gender_code`, and `hs_code` (6 to 10 digits excluding chapter `00`, so 2-digit chapters and 4-digit headings conform without counting toward inference).
- `icd10` keeps its previous shape and adds dotted `U` and `QA` codes (`U07.1`), so a code without its dot (`S0000XA`) conforms without counting.
- Targeted narrowings: `json` counts single-line `{...}` only when empty or containing a colon, and multi-line values only when they parse as a JSON object; `ip_v6` excludes bare `::`; `hostname` counts a trailing full stop only after a real label; `jwt` counts unsecured and JWE forms only when the header decodes to JSON with `alg`; `cusip` counts a private-placement character only with a valid check digit; `currency_code` excludes `XXX`, `XTS`, and historic codes withdrawn before 2010; and `abbreviated_month` counts a month token only when it is a CLDR abbreviation for one of the type's locales.

A type's `samples` hold forms its detector counts, so its own examples profile as the type. A type with no detector can hold back a form in one step only: `ceded_leaf_recovery` recovers `geography.location.continent` from spelled-out names and not from two-letter codes, because a column of `NA` or `SA` is seldom a continent, while a column the model already reads as a continent passes the veto on its codes. A detector never accepts what the published rule rejects. `crates/finetype-core/tests/random_confirm_rate.rs` measures every type's published and discrimination rates on seeded random printable text, digit strings, and ID-shaped tokens (`tests/fixtures/random_confirm_rate.tsv`): no type may confirm more than half of random text except the recorded baseline exceptions, which may not rise, and no detector may be looser than its rule.

### How a type's values are shown

A definition says how to read a type's values; its `display` block says how to format them. Without it, a caller that charts or tabulates a typed column has to guess (for example, printing a year as `2,024`, an accounting amount as `-1234.5`, or a rate as `0.045`). Frictionless's field `format` is a parsing pattern and carries no display format, so FineType states it directly.

```yaml
finance.currency.amount_lakh:
  display:
    number: ",.2f"
    money: true
    currency: INR
```

The fields are `number` (a d3-format specifier for the stored number), `time` (a d3-time-format specifier for the stored date, time, or timestamp), `money`, `currency` (an ISO 4217 code), `fraction`, and `bytes`. Booleans are written only when true; an absent flag means false. The block uses these snake_case keys everywhere it appears so callers can copy it verbatim. `finetype check` validates every block in `finetype_core::display`:

- Exactly one of `number` and `time`; each must parse as a specifier, and `number` never contains `$`.
- `money`, `currency`, `fraction`, and `bytes` require `number`. `currency` requires `money` and is three uppercase letters. `fraction` requires a `%` or `p` type. `bytes` and `money` exclude each other, and `fraction` excludes both.
- `fraction` also requires a transform that divides by 100 or 10,000, or appends `e-2` or `e-4` before a `DOUBLE` cast. The percentage cast uses `e-2` so `99.99%` becomes `0.9999` exactly.

**Which definitions take a block.** A definition takes one when its cast yields a number or a temporal value, decided from `broad_type`. Numeric means `SMALLINT`, `INTEGER`, `BIGINT`, `HUGEINT`, `DECIMAL`, `DOUBLE`, `FLOAT`, or `REAL`. Temporal means `DATE`, `TIME`, `TIMESTAMP`, `TIMESTAMPTZ`, or `TIMESTAMP_NS` (27 number blocks and 85 time blocks). A DuckDB test runs every transform on its first sample and checks that the returned base type matches `broad_type` (with `datetime.timestamp.syslog_bsd` as the sole documented exception, staying `VARCHAR` because its transform guesses the year). `BOOLEAN`, `UUID`, `JSON`, `STRUCT`, `INTERVAL`, and `VARCHAR` definitions take none, and a block on one fails `check`. `datetime.component.year` is `SMALLINT` and takes `number: "d"`. `technology.identifier.snowflake_id` declares `TIMESTAMP` (its cast stores the ID's creation timestamp), so it takes `time: "%Y-%m-%d %H:%M:%S.%L"`. `datetime.duration.iso_8601` casts to `INTERVAL`, which neither specifier language formats, so it has no block.

**What the block leaves to the caller.** Anything that depends on the column's data: scale (`bn`, `MiB`), precision chosen from the spread (`.1%` against `.0%`), the currency symbol a file used, and locale. Specifiers are written for d3's default English locale.

**Export.** The YAML at a release tag is the primary surface. A caller that vendors `transform` writes the blocks into its own displays file beside `transforms.json`; FineType publishes none. `finetype taxonomy -o json` includes `display` on each label that has one, in both the short and `--full` forms. `finetype profile -o datapackage` writes `x-finetype-display` on each field whose label has a block, beside `x-finetype-label`. JSON Schema output carries none, and the DuckDB extension is unchanged.

**Design conventions:**

1. **Inline on each definition:** keeping `display` in the taxonomy YAML (validated by `check`) avoids splitting one type across files and losing blocks on rename; runtime derivation cannot express `money`, `currency`, `fraction`, or `bytes`.
2. **Absent flags mean false:** one snake_case shape across YAML and JSON keeps output compact and consistent.
3. **No `$` in number specifiers:** d3's `$` prints the locale's symbol (printing dollars on a sterling column); callers read the currency symbol from the column data. `amount_accounting` therefore uses `(,.2f`.
4. **Fixed currency only where format pins it:** only `amount_lakh` (`INR`) and `amount_apostrophe` (`CHF`) fix a currency. `amount_accounting` does not because its cast strips `$`, which names multiple currencies, and its values may omit any symbol.
5. **Strict two-way `broad_type` rule:** prevents `broad_type` edits from leaving stale display blocks behind.
6. **Number specifier conventions:** grouped for quantities, ungrouped for identifiers and coordinates, `~` trimming trailing zeros where precision belongs to the caller. Percentage types use `~%` rather than `%` (avoiding d3's default six decimal places). Basis points format as percentages because the cast divides by 10,000. `increment` stays ungrouped because `1,234,567` reads as a quantity rather than a row number. `finance.rate.yield` uses `~%` without a forced `+`.
7. **`snowflake_id` uses a time block:** its cast stores the ID's creation timestamp, and an ungrouped `d` would lose precision on 17-to-20-digit integers in JavaScript numbers.
8. **Time specifiers mirror the source format:** translated from `format_string` (`%g` -> `%L`, `%z` -> `%Z`, and literal `Z` -> `%Z` so local-time formatting never mislabels a value as UTC). Compact forms (`compact_ymd` and siblings) display as ISO dates, epochs display as timestamps, and Japanese eras or ordinal RFC 2822 forms display cleanly without unsupported suffixes. Labels without `format_string` (`julian`, `chinese_ymd`, `korean_ymd`, `period.quarter`) are hand-written.
9. **Datapackage yes, JSON Schema no:** `x-finetype-display` belongs on Data Package descriptors so readers can format columns without the taxonomy, while JSON Schema describes validity alone.
10. **No separate published displays artefact:** downstream callers that generate `transforms.json` from the YAML generate displays the same way.
11. **Round-trip test coverage:** the time-specifier round-trip test translates each specifier to chrono's dialect (`%L` to `%3f`, `%f` to `%6f`, `%Z` to an offset), formats the definition's sample, and parses it back with the definition's own format, exempting the four literal-`Z` labels where `%Z` emits an offset.

### The taxonomy as an Apache Ossie ontology

`finetype taxonomy -o ossie` writes the taxonomy (or a filtered subset) as an Apache Ossie ontology document. FineType describes each source as a Data Package, while Dovetail describes how sources fit together as an Ossie semantic model. Ossie's `ValueType` concept kind ("a datatype with additional semantics") maps directly to FineType types so an Ossie field can reference its FineType type through a standard ontology mapping.

Each type becomes one concept:

| Ossie field | From | Why |
|---|---|---|
| `concept` | The label in PascalCase (`identity.person.email` -> `IdentityPersonEmail`) | Ossie expressions follow relationships with a dot, so a dotted name would read as a path. |
| `type` | Always `ValueType` | A FineType type narrows a built-in data type; none is an entity. |
| `extends` | The built-in for `broad_type`: `BIGINT`/`SMALLINT` -> `Integer`, `DOUBLE` -> `Float`, `DECIMAL` -> `Decimal`, `DATE` -> `Date`, `TIMESTAMP`/`TIMESTAMPTZ`/`TIMESTAMP_NS` -> `DateTime`, `BOOLEAN` -> `Boolean`, anything else -> `String` | Ossie has no built-in for `TIME`, `INTERVAL`, `UUID`, `JSON`, or `STRUCT`, and the value is text in the source. |
| `iri` | `finetype:<label>`, prefix `https://meridian.online/schemas/` | The same identifier as the `$id` of the type's JSON Schema (`-o json-schema`). |
| `description` | Title, then description | Readable definition text. |
| `requires` | Left out | Ossie writes constraints as ANSI SQL. FineType's rules are JSON Schema patterns, enums, check digits, and code lists, and a partial translation would state a constraint FineType does not enforce. |
| `annotations` | `finetype:label`, `finetype:broad_type`, `finetype:designation`, `finetype:validation` (the rule as the taxonomy states it, numeric `minimum`/`maximum` included), `finetype:validation_by_locale`, `finetype:checksum`, `finetype:membership`, `finetype:transform` | Carries FineType constraints that Ossie has no built-in field for, including check digits and membership lists. |

`taxonomy -o ossie` with a filter that matches no type returns an error because Ossie requires at least one concept. The document root carries `version: 0.3.0.dev0` (pinned by the schema), `prefixes`, and `annotations.finetype:version`. Output is JSON, which YAML-reading Ossie tools accept verbatim. Because Ossie is a draft specification, updating to a newer version requires re-vendoring `vendor/ossie/ontology.json`, re-checking this mapping, and bumping `OSSIE_ONTOLOGY_VERSION`.

## Sense Stage Implementation: Multi-Branch

The Sense stage is implemented by the **multi-branch model**. The shipped default is **`m2v8m-s43`** (potion-8M dual-encoder, 244 labels, shipped in v0.6.36; `sherlock-v19-relu-s42` was retired as the default on 2026-06-24 and remains only as the prior baseline). Multi-branch is the only inference path at the CLI and DuckDB call sites; the older Sense/late-fusion/CharCNN value-level paths were removed from the runtime pipeline.

The Sharpen stage is shared deterministic post-processing that runs on top of Sense output.

### Column-level inference flow

Vector of strings + header -> single column type:

1. Sample up to 100 values and extract five branches of features: 960 character statistics, 1,024 value-embedding features, 27 column statistics, 128 header-embedding features, and 244 validation pass-rate features.
2. Run one multi-branch forward pass over the column to produce a type label and confidence.
3. Run deterministic Sharpen post-processing in `run_sharpen()`:
   - `feature_sharpen()`: rules over label and `ColumnFeatures`.
   - `value_sharpen()`: rules over label, values, and confidence.
   - `apply_header_sharpen()`: header-hint table matching, followed by `apply_post_sharpen_guards()` (both require a header, except the country and state code guards on location labels).
   - `specific_type_support()`: refuses eleven specific types when the values do not support them, with or without a header.
4. Run post-hoc locale detection via `validation_by_locale` patterns.

Key implementation files: `crates/finetype-model/src/column/mod.rs` (Sharpen rules and pipeline) and `crates/finetype-model/src/column/header_sharpen.rs` (header-hint table).

### Current taxonomy

265 definitions across 7 domains (container: 17, datetime: 95, finance: 29, geography: 27, identity: 35, representation: 32, technology: 30). Labels follow `domain.category.type` and live in `labels/definitions_*.yaml`. The shipped model predicts 244 labels; leaves added after the last retrain (such as `identity.industry.naics`, `identity.occupation.soc`, `container.object.s_expression`, and the six DuckDB-native container and geometry leaves) are taxonomy-live and recovered deterministically.

## DuckDB Extension

Every row below is checked against `duckdb_functions()` of a loaded local build by `scripts/check_duckdb_catalog.py`: name, kind, return type, parameter names, description, example, and category. `finetype_profile` appears twice because it is registered both as an aggregate over a column and as a table macro DuckDB routes to when the call sits in `FROM`.

This table lists the preferred surface. Every function except `finetype_package_labels` (the eight functions shipped as the primary surface from 0.6.23 to 0.6.68) also answers to its deprecated `ft_` alias with the same implementation; the catalog gate verifies every `ft_` alias matches its `finetype_` twin in kind, return type, and parameters. `finetype_package_labels` was added later and has no `ft_` alias. `finetype_validate` and `finetype_detail` reuse names of scalars removed in 0.6.57 with new shapes; see [CHANGELOG.md](../CHANGELOG.md) for the migration mapping.

| Function | Kind | Returns | Purpose |
|---|---|---|---|
| `finetype_infer(value)` | scalar | VARCHAR | Single-value probe: profile with sample size 1 |
| `finetype_profile(col, header?)` | aggregate | STRUCT("type" VARCHAR, confidence DOUBLE, duckdb_type VARCHAR) | Column-level classification over a column |
| `finetype_profile(tbl)` | table macro | TABLE | One row per column of `tbl` (the everyday form) |
| `finetype_validate(tbl, schema)` | table macro | TABLE | One row per column: totals, rejects, and a sample message |
| `finetype_validate_text(value, schema)` | scalar | STRUCT("valid" BOOLEAN, "constraint" VARCHAR, message VARCHAR, grade VARCHAR, note VARCHAR) | Per-cell validation naming the failed constraint, and the value's grade (`conforms`, `noted`, or `fails`) with its note; `valid` and `grade` follow the fragment's JSON Schema keywords, its case-folded enum, the check digit of the leaf named by `x-finetype-label` (constraint `checksum`), and its note extensions via `finetype_core::check_value_against_property` |
| `finetype_detail(col, header?)` | aggregate | VARCHAR | Explains why the column typed as it did as a JSON string, from `finetype_profile`'s own sample |
| `finetype_cast(value)` | scalar | VARCHAR | Normalise a value for `TRY_CAST` |
| `finetype_unpack(json)` | scalar | VARCHAR | Recursively classify JSON fields |
| `finetype_version()` | scalar | VARCHAR | Extension version and model identity (weights SHA-256, label count, and source or pinned revision) |
| `finetype_package_labels(path)` | table macro | TABLE | One row per field of a `datapackage.json`: `resource`, `field`, its `x-finetype-label`, and whether it was nominated |

**Registration.** The extension registers through DuckDB 2.0's v2 C API, which lets each function carry parameter names, a description, an example, and a category into `duckdb_functions()`. Because DuckDB ships that API as unstable, the artefact is stamped `C_STRUCT_UNSTABLE` and loads on one DuckDB release only (`2.0.1`). The bindings live in `finetype-duckdb-sys`, `crates/finetype-duckdb/src/capi.rs` provides the safe wrapper over them, and the `DOCS` table in `lib.rs` holds the catalog text. A failure or panic inside a scalar function surfaces as a DuckDB query error. The aggregates catch classifier failures themselves: `finetype_profile` returns `unknown` at confidence `0` and `finetype_detail` returns JSON with an `error` key.

Each aggregate has one signature, `(col ANY, header VARCHAR := NULL)`: the API refuses a second aggregate under the same name. `finetype_profile(col)`, `finetype_profile(col, 'email')`, and `finetype_profile(col, header := 'email')` all bind it. A v2 `bind` callback compiles argument 0's concrete logical type into an immutable `BoundSchema` (`crates/finetype-duckdb/src/type_tree.rs`, capped at nesting depth 16 and 256 leaf slots; subtrees past either limit emit `"truncated": true` in `finetype_detail`). Unambiguous physical types (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`) map directly at confidence `1.0` (`SQLNULL`, `BLOB`, and `BIT` map to `unknown` at `0.0`); `VARCHAR`, `JSON`, `ENUM`, and numeric leaves (`TINYINT` to `BIGNUM`, `DECIMAL`, finite `FLOAT`/`DOUBLE`) decode natively in Rust (`native_format.rs`) and run through `ColumnClassifier`. Non-finite floats (`NaN`, `+/-Infinity`) are skipped on the native sampling path, so numeric parity between `finetype_profile(col, header)`, `finetype_profile(col::VARCHAR, header)`, and `FROM finetype_profile('tbl')` applies to finite values. `VARIANT` and `GEOMETRY` check row validity via `duckdb_v2_vector_get_value` and `value_is_null` (no committed view layout in DuckDB 2.0.1); `VARIANT` reports `container.object.variant` without child traversal in v1.

The three table macros register through the same API as built-in catalog entries: they work on read-only databases, and `LOAD finetype` writes nothing into the database file. A database file that a build up to 0.6.68 was loaded into read-write still holds stored macro copies that shadow the built-in ones; [DEVELOPMENT.md](DEVELOPMENT.md#duckdb-extension-build) explains how to drop them. `scripts/check_extension_readonly.sh` (`make check-extension-readonly` and CI) verifies both paths.

The extension uses the default multi-branch model named by `models/default` (currently `m2v8m-s43`, 244 classes), downloaded at runtime via `hf_hub` at the commit pinned in `.github/model-revision` along with both encoders (the shared `model2vec/` header encoder and any `value_embed_model` encoder declared in `config.json`) and its optional `validation_snapshot.json` (cached after first download; `FINETYPE_MODEL_REVISION` overrides the commit). `FINETYPE_MODEL_DIR` overrides with a local directory path. The two aggregates share one state per group (an independent seeded Algorithm R reservoir capped at 100 per model-classified leaf plus a per-node non-null counter summed in `combine`), so `finetype_detail` explains the exact verdict `finetype_profile` produces over the same rows and returns the recursive tree on nested `STRUCT`/`TUPLE`/`LIST`/`ARRAY`/`MAP`/`UNION` columns and XML `#text` structs via `detail_json.rs`. In `finetype_detail`, `samples` reports `samples_used` (up to 100) on model-classified leaves and the observed non-null count on direct-mapped leaves and containers.

**Checks around the surface.** Two additional checks guard the extension surface. `.github/scripts/check-ci-model-drift.sh` runs on every pull request and fails when any of the five places naming the default model disagrees with `models/default` ([RELEASE.md](RELEASE.md) lists them). `scripts/check_readme_version_table.py` re-measures `docs/DEVELOPMENT.md`'s per-DuckDB-version table against the community registry every Monday (`.github/workflows/weekly-readme-version-table.yml`) and opens an issue if a cell is stale, a DuckDB release is missing, or a row fails to measure. It is a scheduled signal rather than a pull-request gate, and never edits the doc automatically because each cell is a dated measurement.

## AI Agents

FineType serves no MCP server and ships no agent skills. [Arcform](https://github.com/meridian-online/arcform) provides the MCP server (`arc mcp`) for the family by running FineType's `infer`, `profile`, `taxonomy`, `validate`, and `generate` subcommands as subprocesses, so those five commands, their flags, and their output shapes form the stable contract `arc` depends on. Agent skills teaching those commands ship from `arc skills install`.

`finetype mcp` remains as a hidden stub for clients configured against the removed server: it exits non-zero with a message pointing to `arc mcp` and `arc skills install`, and `finetype --help` carries the same pointer.

## Training Infrastructure

**Crate:** `finetype-train` (pure Rust ML training on Candle; Metal is auto-detected on macOS).

**`TrainingRenderer` trait** (`crates/finetype-train/src/tui.rs`): display-only interface for training progress with two implementations:

- **`TuiRenderer`:** ratatui alternate-screen dashboard (live loss/accuracy charts, epoch table, progress bar), feature-gated behind `tui` (default on) without `enable_raw_mode()` so it stays safe for unattended runs.
- **`LogRenderer`:** `tracing::info!` fallback when TUI initialisation fails or `--no-tui` is passed.

**Structured training outputs:**

- **`results.json`:** canonical training metrics written incrementally (atomic temp + rename after each epoch) to the model output directory (for example, `models/m2v8m-s43/results.json`) as a JSON array of `EpochMetrics`.
- **`epochs.jsonl`:** one compact JSON line per epoch appended during training, surviving `tee` capture without TUI escape codes for `tail -f` monitoring.
- **`TrainingSummary`:** returned by `train_multi_branch()` with `best_epoch`, `best_val_accuracy`, `total_epochs`, `total_time_secs`, and `epoch_metrics: Vec<EpochMetrics>`.

Research scripts, comparison queries, and post-hoc analyses should read `results.json` or `epochs.jsonl` directly rather than parsing terminal logs.

**Table-grouped validation split.** `split_by_table_group` (`crates/finetype-train/src/multi_branch.rs`) places each FTMB table group wholly in training or wholly in validation so columns from one table cannot span both sides. Distilled table groups are cut by row proximity in the source CSV (Sherlock carries no source file), approximating a source table.

**Distilled column parity in corpus builds.** `scripts/prepare_multibranch_data.py` holds distilled columns both per type (`distilled`, where the cap, decontamination, and eval-leakage filter run) and in source order (`ordered_distilled`, which table-grouped v3/v4 builds group and write). Every step that mutates one updates the other, and the build exits if the two disagree before augmentation. `scripts/test_prepare_corpus_wiring.py` runs `main()` with a stubbed binary to verify all four pipeline stages reach the output corpus.

## Evaluation Infrastructure

**Gold corpus (canonical headline evaluation).** `eval/gold/gold_corpus.tsv` holds 1,038 human-or-calibrated-verified columns with per-row provenance, leakage-firewalled via `make leakage-guard`, and scored by `scripts/score_gold_anchor.py` (`build-gold` -> `predict` -> `score`; per-type precision/recall with Wilson CIs plus one headline accuracy figure). The full promotion order runs: gold-anchor efficacy -> destination-drift proxy precheck -> **gold corpus and rare-type scoreboard** (headline) -> representative band (`eval/repr/representative_corpus.tsv`, advisory) -> paired-disagreement gate for model retrains (`scripts/paired_disagreement_gate.py`, advisory; see [PAIRED_DISAGREEMENT_GATE.md](PAIRED_DISAGREEMENT_GATE.md)) -> **corpus-honest gate** (`scripts/corpus_honest_gate.py`, blocking relocation detector run fresh-vs-fresh via `--gate-baseline`) -> model swap. The legacy `eval/profile_eval.sh` + m-19 manifest (448 curated columns, 7-column schema) remains as a curated-breadth check rather than the headline.

**Changing a `file_path` in the gold corpus.** `file_path` is a join key against the corpus-pass parquets; rewriting it on one side silently drops rows. Before and after any edit that touches those strings, run `scripts/gold_join_count.sh <gold_corpus.tsv>` on both versions and verify every count matches (runs locally where the gitignored parquets live, not in CI).

**Standing gate baseline freshness.** When `scripts/eval_rule.sh` runs without `--gate-baseline`, it compares against `output/corpus-honest-gate/standing/baseline_m2v8m-s43.parquet` (the shipped default's composed labels on the stratified sample). Any Sharpen rule, taxonomy, or model change merged after that baseline was built appears in later runs as an unrelated transition and can trigger a false NO-GO. `scripts/build_standing_baseline.sh` writes `baseline_<tag>.provenance.json` beside the parquet recording the newest commit touching `crates/`, `labels/`, or `models/default`, and `scripts/standing_baseline_check.sh` warns when `main` has moved on those paths since. Rebuild from a clean checkout of current `main` (about 20 minutes) when it warns; without an explicit binary argument the script builds the release binary itself so the recorded commit matches the binary that produced the labels. Passing a binary by path records commit `unknown` and triggers a warning.

The CLI reads `FINETYPE_MODEL` from the environment (default: `models/default`) and exposes no `--model` CLI flag; evaluation wrapper scripts such as `scripts/eval.sh --model <dir>` select a model by repointing `models/default` or setting `FINETYPE_MODEL`. `FINETYPE_MODEL_DIR` is a separate variable read by the DuckDB extension only; see [DEVELOPMENT.md](DEVELOPMENT.md#model-name-env-vars).

- **Actionability evaluation:** 578,903/578,949 (100%) transform success rate, with 2 below-target columns remaining (`multilingual/date`, `tech_systems/version`).
- **External benchmarks:** GitTables 1M (47.1% label) and SOTAB CTA (43.6% label) on the format-detectable subset only.
- **Dashboard:** `make eval-report` generates `eval/eval_output/report.md`.

## Key File Reference

| What | Where |
|---|---|
| Taxonomy definitions | `labels/definitions_*.yaml` (7 domain files) |
| Column disambiguation + pipeline | `crates/finetype-model/src/column/mod.rs` |
| Multi-branch model (Sense) | `crates/finetype-model/src/multi_branch/` |
| Header hints | `crates/finetype-model/src/column/header_sharpen.rs` |
| Sibling-context attention (training only) | `crates/finetype-model/src/sibling_context.rs` |
| Table validator (core engine) | `crates/finetype-core/src/table_validator.rs` |
| CLI entry point | `crates/finetype-cli/src/main.rs` |
| JSON Schema + Data Package emitters | `crates/finetype-core/src/json_schema.rs`, `crates/finetype-core/src/datapackage.rs` |
| Apache Ossie ontology emitter (`taxonomy -o ossie`) | `crates/finetype-core/src/ossie.rs` |
| DuckDB extension | `crates/finetype-duckdb/src/` |
| Training crate | `crates/finetype-train/src/` |
| Training TUI + renderer trait | `crates/finetype-train/src/tui.rs` |
| Multi-branch training loop | `crates/finetype-train/src/multi_branch.rs` |
| Training metrics (per model) | `models/<name>/results.json`, `models/<name>/epochs.jsonl` |
| Eval binaries | `crates/finetype-eval/src/bin/` |
| Golden integration tests | `crates/finetype-cli/tests/cli_golden.rs` |
| Eval config + schema mapping | `eval/config.env`, `eval/schema_mapping.yaml` |
| Eval manifest (7-col, 448 rows) | `eval/datasets/manifest.csv` |
| Source role manifest | `eval/datasets/sources.yaml` |
| Row-hash leakage firewall | `eval/row_hashes.tsv`, `scripts/eval_leakage/__init__.py`, `scripts/compute_row_hashes.py` |
| Eval pre-screen | `scripts/prescreen_eval.py`, `eval/pre-screen_floors.yaml` |
| Coverage gate | `scripts/eval_coverage_check.py`, `eval/datasets/csv/coverage_closure_phase_ab.csv` |
