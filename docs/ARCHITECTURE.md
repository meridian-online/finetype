# FineType Architecture

This document covers the internal architecture for contributors and developers. For user-facing documentation, see the [README](../README.md).

## Inference Pipeline

FineType types a column in two stages. **Sense** is the multi-branch model: one forward pass over the whole column gives a label and a confidence. **Sharpen** is deterministic: rules that check the values, and header hints, correct that label where the values settle it. `finetype infer` skips the model when the values settle the type on their own, as emails, IP addresses and ISO timestamps do (`finetype_core::deterministic_fast_path`), unless a header is given.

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

### Pipeline Stages

| Stage | What it does |
|---|---|
| **Feature extraction** | Five inputs for the model: 960 character statistics, 1,024 values pooled from potion-8M embeddings of the sampled values, 27 column statistics, a 128-value potion-4M embedding of the header, and how well the values pass each of the 244 labels' validation. |
| **Multi-branch model (Sense)** | One branch per input, merged into one flat layer of 244 labels. One pass per column, not one per value. |
| **Feature and value rules (Sharpen)** | `feature_sharpen()` then `value_sharpen()`: rules on the label, the confidence and what the values look like, such as leading zeros or the shape of a decimal. |
| **Format reading (Sharpen)** | `datetime_format_refinement()` and `structured_string_refinement()` read a delimited timestamp or a structured string from the values and name its exact type, including types the model does not predict. |
| **Header hints and guards (Sharpen)** | `apply_header_sharpen()` applies the header-hint table, then `apply_post_sharpen_guards()` checks the label it produced, check digits and code lists included. Both are skipped when there is no header, except that a column labelled as a location still passes the guards that tell country and state codes apart. |
| **Value support (Sharpen)** | `specific_type_support()` checks eleven specific types, such as an address, a country or an EU VAT number, against the values, with or without a header. A label they do not support falls back to a generic type. What counts as support is in `docs/REAL_FILE_LOOP.md`. |
| **Locale** | `detect_locale_from_validation()` picks the locale whose patterns the values pass. It is reported beside the type and is not part of the label. |
| **Veto and missing values** | `ColumnClassifier::profile_column()` sets `NA` aside in a column of numbers or dates, then checks the values against the label's own rule. A label they contradict is replaced by the plain type their shape fits, or by `unknown`. `finetype profile` and the DuckDB extension's two aggregates all take their label from it. `finetype infer` does not. |
| **Profile** | CSV/Parquet parsing with null detection, then column-mode inference on each column. A value is missing when it is NULL (an empty CSV cell, or a Parquet NULL), and when it is the literal `NA` in a column whose other values are numbers or dates. Anywhere else `NA` is kept as a value, because it is North America's continent code and Namibia's country code. The column is typed on its other values: when that type is stored as a number, date, time or timestamp, or every other value is a plain number, the `NA` cells count as missing in every output, and the datapackage output declares `missingValues: ["", "NA"]` on that field (never on the whole schema, where it would cover the continent column too). The cost is that a number column using `NA` as a real code loses it. The other null-like strings (`N/A`, `null`, `None`) are always values, and so is `NA` in a column of nothing but `NA` or of flags written as words (`TRUE`/`FALSE`, `Y`/`N`); a 0/1 flag column is numbers, so its `NA` is missing. `validate` and the extension's `finetype_validate` apply the same test, taking the type from the schema's `x-finetype-label`; the rule lives in `finetype_core::missing`, whose label table a test compares with `labels/`. |

`profile` JSON reports the validation veto's evidence as `validation_pass_rate`. For a type with a discrimination detector (`username`, `npi`, `tsid`; see `finetype_core::discrimination::detector_for`) that rate counts values by the detector, which is stricter than the type's published rule, so it can differ from what `finetype validate` reports for the same column.

### Why Sense→Sharpen?

The two stages do different jobs. The model weighs weak evidence across the whole column, the header included, which suits questions no single value answers. Rules suit the questions a value does answer: a delimited timestamp has one reading, and a failed check digit is a fact. New rules check values, not headers (decision 0048), and retraining is preferred to adding a rule (decision 0038).

### Why Candle?

Pure Rust, no Python runtime, no external C++ dependencies. The command line is a single binary with embedded weights, and the DuckDB extension uses the same code and downloads its model on first use. Good Metal/CUDA support for training.

## Crates

| Crate | Role | Key Dependencies |
|-------|------|------------------|
| `finetype-checksum` | Check-digit schemes (ISBN, IBAN, ISIN, LEI, Luhn, GS1 and the rest) and the label-to-scheme table; re-exported as `finetype_core::checksum`; builds for wasm32 | — |
| `finetype-checksum-wasm` | `wasm-bindgen` wrapper so a browser gets finetype's check-digit verdicts; shipped as an npm package built by `wasm-pack`, not on crates.io | `wasm-bindgen` |
| `finetype-core` | Taxonomy parsing, tokenizer, synthetic data generation, validation, JSON Schema, Data Package and Ossie ontology emitters | `serde_yaml`, `fake`, `chrono`, `uuid`, `jsonschema`, `sha2` |
| `finetype-model` | Multi-branch inference, feature extraction, the Sharpen rules, Model2Vec. The older CharCNN, Sense and entity classifiers are still in the crate; no shipped command uses them | `candle-core`, `candle-nn` |
| `finetype-cli` | Binary: CLI commands (infer, profile, validate, taxonomy, and hidden ones such as check and generate) | `clap`, `csv` |
| `finetype-duckdb` | DuckDB extension: 5 scalar functions + 2 aggregates + 3 table macros; the model is downloaded on first use | `finetype-duckdb-sys` |
| `finetype-duckdb-sys` | Bindings to DuckDB 2.0.1's v2 C extension API, generated from the two headers vendored in the crate and committed; not published | — |
| `finetype-eval` | Evaluation binaries (profile, actionability, GitTables, SOTAB) | `csv`, `duckdb`, `arrow` |
| `finetype-train` | Pure Rust ML training (multi-branch, sibling-context attention, the older Sense and entity classifiers, data pipeline) | `candle-core`, `candle-nn`, `duckdb` |
| `finetype-build-tools` | Build utilities (DuckDB extension metadata) | — |

### Dependency graph

```
finetype-checksum  (no deps — check-digit schemes)
    |
    +--- finetype-checksum-wasm (depends on checksum — browser package)
    |
finetype-core  (depends on checksum — taxonomy, generators, validation)
    |
finetype-model (depends on core — multi-branch inference, column mode)
    |
    +--- finetype-cli   (depends on core + model — CLI binary)
    +--- finetype-duckdb (depends on core + model — DuckDB extension)

finetype-eval  (standalone — eval binaries)
finetype-train (depends on core + model — training pipelines)
```

## Repository Structure

```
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

Key fields: `broad_type` (target DuckDB type), `transform` (DuckDB SQL expression using `{col}` placeholder), `validation` (JSON Schema fragment for data quality).

**A description opens for a reader.** The first paragraph of every `description` is a plain sentence or two saying what the type is and where you would meet it, with an example value, in at most 160 characters. It is the description's first line once YAML folds it, and it is what the type's page on meridian.online shows first and uses as its search description, so a rewrite here reaches the site on its next taxonomy refresh with no change there. The opening claims nothing the type's rule does not check: it never calls a value valid, registered or real. The technical detail (format, standard, check digit, how it is told apart) follows in later paragraphs. `crates/finetype-core/tests/description_openings.rs` holds every opening to the length, a closing full stop and the banned words.

**No priority field; nine leaves generate on request.** A definition carries no rank: every leaf is released, so a rank would distinguish nothing. Nine leaves carry `generate: on_request` instead: `container.object.s_expression`, `identity.person.password`, `representation.text.plain_text`, and the six produced from DuckDB's own types (`container.object.struct`, `.variant` and `.union`, `container.array.list`, `container.key_value.map`, `geography.format.geometry`). `finetype generate` leaves them out unless passed `--all`, which `scripts/prepare_multibranch_data.py` passes so the training set covers every label. Plain text and password are catch-all leaves whose synthetic values have no shape; the S-expression leaf is recovered at profile time by a rule, and the model does not predict it. Each leaf's `notes` gives its reason. `on_request` is the only value the field takes, and a taxonomy carrying any other fails to load.

### The four roles of a type's rule

A type's rule used to serve four roles at once, so a change made for one moved the other three. They are now separate:

| Role | What reads it | Where it lives |
|---|---|---|
| Model input | the multi-branch model's validation branch (per-type pass rates as features) | the model's frozen `validation_snapshot.json` |
| Published conformance | JSON Schema output, `finetype validate`, `finetype_validate_text`, the type's grade | the taxonomy's `validation` block, which follows the type's defining source |
| Discrimination | the validation veto, `schema_fail_demotion`, ceded-leaf recovery, the two text-attractor demotions, the `infer` fast path | the published rule, or the type's detector where one is registered |
| Transform | `validate` materialisation, `finetype_cast` | the taxonomy's `transform` |

**The model reads a frozen snapshot.** `finetype_core::validator_snapshot::ValidatorSnapshot` holds the `validation` block of every type in the model's `type_index_keys`, written beside `config.json` by `write_validation_snapshot` (the research-run training script runs it after it records the keys). The CLI embeds the default model's snapshot (`build.rs`, `MB_VALIDATION_SNAPSHOT`), `MultiBranchClassifier::load` reads it from a model directory, and the DuckDB extension fetches it from Hugging Face before the model files. A model directory without a snapshot reads the live taxonomy, as before. A snapshot whose keys disagree with the model's, that fails to parse, or that cannot be applied is a load error, never a silent fallback. A listed key with no rule is a frozen "no rule". So fixing a published rule does not move a shipped model; a retrain adopts new rules on purpose. The default model's snapshot is the rules as they stood when it was frozen (0.6.63), so landing it changed no output.

**Patterns use Unicode semantics.** Published patterns are JSON Schema 2020-12 `pattern` strings, and FineType compiles them with the `jsonschema` crate's `fancy-regex`, which matches code points. The patterns of ten types use Unicode property escapes: `\p{Sc}` in the five `finance.currency.amount*` types and `currency_symbol`, `\p{L}` in `first_name`, `last_name` and `full_name`, and `\p{So}`, `\p{Sk}`, `\p{Mn}` and `\p{Cf}` in `representation.text.emoji`. A consumer must compile these with Unicode semantics, which in ECMA-262 is the `u` flag. Without it ECMA-262 reads `\p{So}` as the literal characters `p{So}`, so the pattern accepts and rejects the wrong values. For emoji the two readings cannot be reconciled: most emoji are above U+FFFF, which FineType matches as one code point and ECMA-262 without `u` sees as two UTF-16 surrogates, and a range of them cannot be written to match under both. Where a pattern can be written to give the same answer under both readings, it is (the `xml` pattern leaves out supplementary-plane name characters for this reason). A character outside ASCII is written literally rather than with `fancy-regex`'s `\x{…}` escape, which ECMA-262 rejects with `u` and reads as literal text without it.

**Values get a grade.** `finetype_core::grade_value_for_label` returns `Skipped` (empty or null), `Conforms`, `Noted(Note)` or `Fails { constraint, message }`. Notes come from an optional `validation_notes` block beside `validation`:

```yaml
validation_notes:
  canonical: { kind: non_canonical, name: lowercase, pattern: "^…$" }   # accepted, but not the source's preferred form
  historic: [ { value: HRK, until: "2023-01" } ]                       # once valid, now withdrawn
```

The published rule is always the full accepting set; notes only classify accepted values. `kind` is `non_canonical` (a form the source allows but does not prefer) or `nonstandard` (a real-world form the source does not define, kept because no other type accepts it); a historic value is noted `withdrawn <until>`. One `NotesMatcher` implements the rule for the taxonomy, for `finetype validate` and for DuckDB. JSON Schema column properties carry it as `x-finetype-canonical` and `x-finetype-historic`. `finetype validate` reports noted values in an additive `column_notes` section; reject records, quarantine and the valid rows are unchanged, so a value with a note is never a failure. `finetype_validate_text`'s STRUCT gains `grade` and `note`. `taxonomy check` refuses a historic value the rule does not accept, a canonical pattern that does not compile, and a type whose own samples fail its rule.

**Detectors keep discrimination precise.** Where a source-conformant rule is too broad to tell a type from its neighbours, the type registers a detector in `finetype_core::discrimination::detector_for`, stricter than the published rule. The discrimination sites apply the published rule and the detector together through `passes_detector_or_rule`: the validation veto, schema-fail demotion, ceded-leaf recovery, the fast path and the value-sharpen guards. So a detector only narrows the rule there, and the rule's length bounds always hold. The per-value vote's candidate elimination reads the published rule alone; the demotion and the veto that follow it apply the detector. `username` keeps its 3–32 character shape (the published rule follows useradd(8), up to 256, so UUIDs and hashes would otherwise pass as usernames). `npi` requires the issued range (first digit 1 or 2) and the check digit. `tsid` requires the published rule and at least one letter (the rule accepts every 13-digit number, which covers every 13-digit Unix-millisecond timestamp). Most other detectors keep the type's previous shape while the published rule follows the source, so a newly accepted form conforms in grading but does not count toward choosing the type: `container.object.csv`, `yaml`, `xml` (which also keeps HTML documents out), `query_string` (`name=value` pairs only, and no raw C0 control, DEL, space, `"`, `#`, `<` or `>`, which the URL Standard percent-encodes in a query, so XML, code and log lines holding an `=` do not count, and no web address before the first `=`: a `://`, a leading `//`, or a `?` after the first character), `geography.format.wkt` (a keyword in any case with a coordinate pair or `EMPTY`), `plus_code`, `mgrs`, `geohash` (6–12 characters), `street_suffix` (the full words, not two- and three-letter abbreviations that collide with country, currency and airport codes), `state_code` (two letters or an Australian three-letter code), `smiles`, `protein_sequence` (the 20 standard letters, `X` and `*`), `calver` (a two-digit month or a third part, so `2024.1` does not count), `ticker` (alphabetic), `ein` (hyphenated), `ndc` and `gender_code` (the previous shapes), and `hs_code` (6 to 10 digits, excluding chapter `00`, so 2-digit chapters and 4-digit headings conform without counting toward inference). `icd10` keeps its previous shape and adds dotted `U` and `QA` codes (`U07.1`), so a code without its dot (`S0000XA`) conforms but does not count. Others narrow a specific case: `json` counts a single-line `{...}` only when it is empty or holds a colon, and a multi-line value only when it parses as a JSON object, `ip_v6` does not count a bare `::`, `hostname` counts a trailing full stop only after a real label, `jwt` counts the unsecured and JWE forms only when the header decodes to JSON with `alg`, `cusip` counts a private-placement character only with a valid check digit, `currency_code` does not count `XXX`, `XTS` or the historic codes withdrawn before 2010, and `abbreviated_month` counts a month token only when it is a CLDR abbreviation for one of the type's locales. A type's `samples` hold forms its detector counts, so its own examples profile as the type. A type with no detector can hold back a form in one step only: `ceded_leaf_recovery` recovers `geography.location.continent` from spelled-out names and not from its two-letter codes, because a column of `NA` or `SA` is seldom a continent, while a column the model already reads as a continent passes the veto on its codes. A detector never accepts what the published rule rejects. `crates/finetype-core/tests/random_confirm_rate.rs` measures every type's published and discrimination rates on seeded random printable text, digit strings and ID-shaped tokens (`tests/fixtures/random_confirm_rate.tsv`): no type may confirm more than half of random text except the recorded baseline exceptions, which may not rise, and no detector may be looser than its rule.

### How a type's values are shown

A definition says how to read a type's values; its `display` block says how to print them. A caller that charts or tabulates a typed column otherwise guesses, and the label usually answers the guess: a year printed `2,024`, an accounting amount printed `-1234.5`, a rate printed `0.045`. Frictionless's field `format` is a parsing pattern and carries no display format, so FineType states it itself.

```yaml
finance.currency.amount_lakh:
  display:
    number: ",.2f"
    money: true
    currency: INR
```

The fields are `number` (a d3-format specifier for the stored number), `time` (a d3-time-format specifier for the stored date, time or timestamp), `money`, `currency` (an ISO 4217 code), `fraction` and `bytes`. Booleans are written only when true; an absent flag means false. The block uses these snake_case keys everywhere it appears, so a caller copies it verbatim. `finetype check` validates every block in `finetype_core::display`:

- Exactly one of `number` and `time`; each must parse as a specifier, and `number` never contains `$`.
- `money`, `currency`, `fraction` and `bytes` need `number`. `currency` needs `money` and is three uppercase letters. `fraction` needs a `%` or `p` type. `bytes` and `money` exclude each other, and `fraction` excludes both.
- `fraction` also needs a transform that divides by 100 or 10,000, or appends `e-2` or `e-4` before a `DOUBLE` cast. The percentage cast uses the `e-2` form so `99.99%` is exactly `0.9999`.

**Which definitions take a block.** A definition takes one when its cast yields a number or a temporal value, decided from `broad_type`. Numeric means `broad_type` is `SMALLINT`, `INTEGER`, `BIGINT`, `HUGEINT`, `DECIMAL`, `DOUBLE`, `FLOAT` or `REAL`. Temporal means `DATE`, `TIME`, `TIMESTAMP`, `TIMESTAMPTZ` or `TIMESTAMP_NS`. Today that is 27 number blocks and 85 time blocks. A DuckDB test runs every transform on its first sample and checks that the returned base type matches `broad_type` (with `datetime.timestamp.syslog_bsd` as the sole documented exception, staying `VARCHAR` because its transform guesses the year). `BOOLEAN`, `UUID`, `JSON`, `STRUCT`, `INTERVAL` and `VARCHAR` definitions take none, and a block on one is a check failure. The rule is strict in both directions, so a later `broad_type` change cannot leave a stale block behind. `datetime.component.year` is `SMALLINT` and takes `number: "d"`. `technology.identifier.snowflake_id` declares `TIMESTAMP` (its cast stores the ID's creation timestamp), so it takes `time: "%Y-%m-%d %H:%M:%S.%L"` through the normal temporal rule. `datetime.duration.iso_8601` casts to `INTERVAL`, which neither specifier language can print, so it has no block.

**What the block leaves to the caller.** Anything that depends on the column's data: scale (bn, MiB), precision chosen from the spread (`.1%` against `.0%`), the currency symbol a file used, and locale. Specifiers are written for d3's default English locale.

**Export.** The YAML at a release tag is the primary surface. A caller that vendors `transform` writes the blocks the same way, into its own displays file beside `transforms.json`; FineType publishes none. `finetype taxonomy -o json` includes `display` on each label that has one, in the short and the `--full` forms. `finetype profile -o datapackage` writes `x-finetype-display` on each field whose label has a block, beside `x-finetype-label`. JSON Schema output carries none. The DuckDB extension is unchanged.

**Rulings.**

1. A block on each definition, validated by `check`, over a separate displays file or deriving it at runtime. The taxonomy is the one place FineType keeps facts about a type, and `frictionless` set the pattern. A separate file splits one type across two and loses a block silently on rename; derivation cannot express money, currency, fraction or bytes.
2. Absent flags mean false, and there is one snake_case shape everywhere. A caller reads a missing key and `false` the same way, the JSON stays small, and the YAML is what a vendoring caller reads.
3. No specifier carries `$`. d3's `$` prints the locale's symbol, so it would print dollars on a sterling column; the symbol a file used is data the caller reads from the column. `amount_accounting` is therefore `(,.2f`.
4. Only `amount_lakh` (INR) and `amount_apostrophe` (CHF) fix a currency. `amount_accounting` does not: its cast strips only `$`, which names a dozen currencies, and its values may carry no symbol.
5. A definition takes a block by the two-fact rule above, strict in both directions, so the gate and the cast cannot disagree.
6. The number specifiers follow the label's convention: grouped for quantities, ungrouped for identifiers and coordinates, `~` trimming zeros where precision is the caller's. `~%` rather than `%`, because d3 gives `%` a default precision of six and prints `45.000000%`. Basis points show as a percentage (125 bps as `1.25%`), since the cast already divides by 10,000 and d3 has no basis-point type. `increment` is ungrouped, since `1,234,567` reads as a quantity, not a row number. `finance.rate.yield` stays `~%` with no forced `+`; sign display is the caller's choice.
7. `snowflake_id` declares `TIMESTAMP` and takes a time block, because its cast stores the ID's creation timestamp. An ungrouped `d` would also be unfaithful, since a 17-to-20-digit ID exceeds the largest integer a JavaScript number holds exactly.
8. Time specifiers mirror the source's written form, translated from the strptime `format_string`: DuckDB `%g` becomes `%L` and `%z` becomes `%Z`. A literal `Z` suffix becomes `%Z`, because d3 formats in local time unless asked for UTC, so a literal `Z` would claim UTC for a value printed in another zone. Compact forms (`compact_ymd` and the like) show as ISO, since `20240115` on an axis reads as a number. Epochs show as timestamps. Forms d3 cannot write are shown plainly: the ordinal RFC 2822 form drops the suffix and the Japanese eras show as ISO dates. Labels with no `format_string` (`julian`, `chinese_ymd`, `korean_ymd`, `period.quarter`) are written by hand. The translated values are committed into the definitions, not computed at runtime.
9. `x-finetype-display` goes in datapackage output so any datapackage reader can format a column without the taxonomy, and stays out of JSON Schema, which describes validity.
10. FineType publishes no displays file. The caller already generates `transforms.json` from the YAML, and a second FineType-maintained artefact would be one more thing to keep in step with the definitions.
11. The time-specifier round-trip test (format a definition's sample with its specifier, parse it back with the definition's own format) exempts the four literal-`Z` labels, since `%Z` prints an offset, never the letter. The test carries no d3-time-format implementation: it translates each specifier to chrono's dialect (`%L` to `%3f`, `%f` to `%6f`, `%Z` to an offset), formats with chrono, and parses back with the definition's own format, assuming the other directives coincide.

### The taxonomy as an Apache Ossie ontology

`finetype taxonomy -o ossie` writes the taxonomy (or the filtered part of it) as one Apache Ossie ontology document. finetype describes each source as a Data Package; dovetail describes how sources fit together as an Ossie semantic model. Ossie's ontology specification has a concept kind, `ValueType` ("a datatype with additional semantics"), that is what a FineType type is, so an Ossie field can point at its FineType type through a standard ontology mapping rather than a vendor extension.

Each type becomes one concept:

| Ossie field | From | Why |
|---|---|---|
| `concept` | The label in PascalCase (`identity.person.email` → `IdentityPersonEmail`) | Ossie expressions follow relationships with a dot, so a dotted name would read as a path. |
| `type` | Always `ValueType` | A FineType type narrows a built-in data type; none is an entity. |
| `extends` | The built-in for `broad_type`: BIGINT/SMALLINT → `Integer`, DOUBLE → `Float`, DECIMAL → `Decimal`, DATE → `Date`, TIMESTAMP/TIMESTAMPTZ/TIMESTAMP_NS → `DateTime`, BOOLEAN → `Boolean`, anything else → `String` | Ossie has no built-in for TIME, INTERVAL, UUID, JSON or STRUCT, and the value is text in the source. |
| `iri` | `finetype:<label>`, prefix `https://meridian.online/schemas/` | The same identifier as the `$id` of the type's JSON Schema (`-o json-schema`). |
| `description` | Title, then description | |
| `requires` | Left out | Ossie writes constraints as ANSI SQL. FineType's rules are JSON Schema patterns, enums, check digits and code lists, and a partial translation would state a constraint FineType does not enforce. |
| `annotations` | `finetype:label`, `finetype:broad_type`, `finetype:designation`, `finetype:validation` (the rule as the taxonomy states it, numeric `minimum`/`maximum` included), `finetype:validation_by_locale`, `finetype:checksum`, `finetype:membership`, `finetype:transform` | What Ossie has no field for. The checksum and membership names say that a value must also pass a check digit or a code list the pattern alone does not express. |

`taxonomy -o ossie` with a filter that matches no type is an error, since Ossie requires at least one concept. The document's root carries `version: 0.3.0.dev0` (the schema pins it), `prefixes`, and `annotations.finetype:version`. Output is JSON, which Ossie tools that read YAML read as written. Ossie is a draft: when it publishes a new version, re-vendor `vendor/ossie/ontology.json`, re-check this mapping and bump `OSSIE_ONTOLOGY_VERSION`.

## Decision Register

Architectural decisions (MADR format) live in the team's private planning repo, not in this
repository — the `orbit`/`beads` PM tooling was retired. CLAUDE.md cites decisions inline by
number/name (e.g. "choice 0104", "decision 0041"); resolve them there.

Citations to that retired substrate used to appear throughout the comments, docs and one-off
scripts here as raw paths. They have been rewritten in place as plain prose — "spec
2026-04-24-amount-variant-generators", "choice 0065" — because the path resolved only inside
the private planning repo and never inside this one. The slug is the durable part: it still
names the record to look up.

Some path VALUES survive, in research scripts that pass them to the filesystem and in recorded measurement provenances. They are deliberate: rewriting a string a program opens changes what it reads, which is not the same act as rewriting a sentence that describes it.

---

## Sense Stage Implementation — Multi-Branch

The Sense→Sharpen architecture has two stages: **Sense** (broad classification) and **Sharpen** (rule-based post-processing on top of the Sense output). The Sense stage is implemented by the **multi-branch model**; the default is **`m2v8m-s43`** (potion-8M dual-encoder, 244-label, shipped v0.6.36 — `sherlock-v19-relu-s42` was retired as the default on 2026-06-24 and remains only as the prior baseline). Multi-branch is the only inference path at the CLI / DuckDB call sites; the legacy Sense→Sharpen / late-fusion / CharCNN value-level paths were removed (choice 0107). See CLAUDE.md for the current default and gating policy.

The Sharpen stage is unchanged across implementations: the rules, header hints, and disambiguation logic that follow Sense are shared infrastructure.

Decisions: 0041 (multi-branch implementing the Sense stage), 0042 (regex header hints deprecated in favour of learned approaches), 0048 (value-based rules only), 0038 (strength through simplification — prefer retraining over adding disambiguation rules).

### Column-level inference (multi-branch in the Sense stage)

Vector of strings + header → single column type:
1. Sample up to 100 values, extract the five branches' features (960 char + 1,024 embed + 27 stats + 128 header + 244 validation)
2. Multi-branch forward pass → type label + confidence (single pass per column)
3. Sharpen post-processing (no neural inference), in `run_sharpen()`:
   - `feature_sharpen()`: rules on label + `ColumnFeatures`
   - `value_sharpen()`: rules on label + values + confidence
   - `apply_header_sharpen()`: hardcoded header-hint table matching, then `apply_post_sharpen_guards()`; both need a header, except the country and state code guards on a location label
   - `specific_type_support()`: refuses eleven specific types the values do not support, header or not
4. Post-hoc locale detection via `validation_by_locale` patterns

Key implementation files: `column/mod.rs` (Sharpen rules + pipeline), `column/header_sharpen.rs` (the header-hint table).

### Current taxonomy

265 definitions across 7 domains (container: 17, datetime: 95, finance: 29, geography: 27, identity: 35, representation: 32, technology: 30). Labels: `domain.category.type`. Definitions in `labels/definitions_*.yaml`. (The shipped model predicts 244 labels; leaves added after the last retrain — e.g. `identity.industry.naics`, `identity.occupation.soc`, `container.object.s_expression`, and the six DuckDB-native container/geometry leaves — are taxonomy-live and recovered deterministically.)

## DuckDB Extension

Every row below is checked against `duckdb_functions()` of a loaded local build
by `scripts/check_duckdb_catalog.py` — name, kind and return type, and the
parameter names, description, example and category each function carries there. `finetype_profile`
appears twice because it is registered twice: an aggregate over a column, and a
table macro DuckDB routes to when the call sits in `FROM`.

This table is the whole preferred surface. Each function also answers to its
`ft_` name, the surface from 0.6.23 to 0.6.68, as a deprecated alias with the
same implementation; the gate checks that every `ft_` name has a
`finetype_` twin of the same kind, return type and parameters, and the aliases
are not rows here. `finetype_validate` and `finetype_detail` reuse the names of
scalars removed in 0.6.57, with other shapes; `CHANGELOG.md` carries the
mapping.

| Function | Kind | Returns | Purpose |
|---|---|---|---|
| `finetype_infer(value)` | scalar | VARCHAR | Single-value probe — profile with sample size 1 |
| `finetype_profile(col, header?)` | aggregate | STRUCT("type" VARCHAR, confidence DOUBLE, duckdb_type VARCHAR) | Column-level classification over a column |
| `finetype_profile(tbl)` | table macro | TABLE | One row per column of `tbl` — the everyday form |
| `finetype_validate(tbl, schema)` | table macro | TABLE | One row per column: totals, rejects, a sample message |
| `finetype_validate_text(value, schema)` | scalar | STRUCT("valid" BOOLEAN, "constraint" VARCHAR, message VARCHAR, grade VARCHAR, note VARCHAR) | Per-cell validation naming the failed constraint, and the value's grade (`conforms`, `noted` or `fails`) with its note; `valid` and `grade` follow the fragment's JSON Schema keywords, its case-folded enum, the check digit of the leaf named by `x-finetype-label` (constraint `checksum`) and its note extensions: the per-value check `finetype validate` applies, shared as `finetype_core::check_value_against_property` |
| `finetype_detail(col, header?)` | aggregate | VARCHAR | Why the column typed as it did, as a JSON string, from `finetype_profile`'s own sample |
| `finetype_cast(value)` | scalar | VARCHAR | Normalize value for TRY_CAST |
| `finetype_unpack(json)` | scalar | VARCHAR | Recursively classify JSON fields |
| `finetype_version()` | scalar | VARCHAR | Extension version and model identity (weights SHA-256, label count and source or pinned revision) |
| `finetype_package_labels(path)` | table macro | TABLE | One row per field of a `datapackage.json`: `resource`, `field`, its `x-finetype-label` and whether it was nominated |

**Registration.** The extension registers through DuckDB 2.0's v2 C API, the one that lets a function carry parameter names, a description, an example and a category into `duckdb_functions()`. DuckDB ships that API as unstable, so the artifact is stamped `C_STRUCT_UNSTABLE` and loads on exactly one DuckDB release, 2.0.1. The bindings are the crate's own (`finetype-duckdb-sys`); `crates/finetype-duckdb/src/capi.rs` is the safe layer over them, and the `DOCS` table in `lib.rs` is the one place the catalog's text is written. A failure or a panic inside a scalar function is reported to DuckDB as that query's error. The aggregates catch a classifier failure themselves, as they did before: `finetype_profile` returns `unknown` with confidence 0 and `finetype_detail` returns JSON with an `error` key.

Each aggregate has one signature, `(col ANY, header VARCHAR := NULL)`: the API refuses a second aggregate under a name it already holds. `finetype_profile(col)`, `finetype_profile(col, 'email')` and `finetype_profile(col, header := 'email')` all bind it. A v2 `bind` callback compiles argument 0's concrete logical type into an immutable `BoundSchema` (`crates/finetype-duckdb/src/type_tree.rs`, capped at nesting depth 16 and 256 leaf slots; subtrees past either limit emit `"truncated": true` in `finetype_detail`). Unambiguous physical types (`DATE`, `TIME*`, `TIMESTAMP*`, `INTERVAL`, `UUID`, `BOOLEAN`, `GEOMETRY`) map directly at confidence `1.0` (`SQLNULL`, `BLOB`, and `BIT` map to `unknown` at `0.0`); `VARCHAR`, `JSON`, `ENUM`, and numeric leaves (`TINYINT`..`BIGNUM`, `DECIMAL`, finite `FLOAT`/`DOUBLE`) decode natively in Rust (`native_format.rs`) and run through `ColumnClassifier`. Non-finite floats (`NaN`, `+/-Infinity`) are skipped on the native sampling path, so numeric parity between `finetype_profile(col, header)`, `finetype_profile(col::VARCHAR, header)`, and `FROM finetype_profile('tbl')` applies to finite values. `VARIANT` and `GEOMETRY` check row validity via `duckdb_v2_vector_get_value` + `value_is_null` (no committed view layout in DuckDB 2.0.1); `VARIANT` reports `container.object.variant` without child traversal in v1.

The three table macros are registered through the same API, which makes them built-in catalog entries: they are there on a database opened read-only, and `LOAD finetype` writes nothing into the database file. A database file that a build up to 0.6.68 was loaded into read-write still holds the copies that build stored, and DuckDB finds a stored macro before the built-in one of the same name; [DEVELOPMENT.md](DEVELOPMENT.md#duckdb-extension-build) says what to do about them. `scripts/check_extension_readonly.sh` (`make check-extension-readonly`, and a CI step) checks both halves.

Uses the default multi-branch model named by `models/default` (currently `m2v8m-s43`, 244 classes), downloaded at runtime via `hf_hub` at the commit pinned in `.github/model-revision` along with both encoders (the shared `model2vec/` header encoder and any `value_embed_model` encoder declared in `config.json`) and its optional `validation_snapshot.json` (cached after first download; `FINETYPE_MODEL_REVISION` overrides the commit). `FINETYPE_MODEL_DIR` env var overrides with a local path. The two aggregates share one state per group — an independent seeded Algorithm R reservoir (cap 100) per model-classified leaf plus a per-node non-null counter summed in `combine` — so `finetype_detail` explains the verdict `finetype_profile` gives over the same rows (and, on nested `STRUCT`/`TUPLE`/`LIST`/`ARRAY`/`MAP`/`UNION` columns and XML `#text` structs, returns the recursive tree through `detail_json.rs`). In `finetype_detail`, `samples` reports `samples_used` (up to 100) on model-classified leaves and the observed non-null count on direct-mapped leaves and containers.

**Checks around the surface.** Two checks sit outside the catalog gate. `.github/scripts/check-ci-model-drift.sh` runs on every pull request and fails when any of the five places that name the default model disagrees with `models/default` ([RELEASE.md](RELEASE.md) lists them). `scripts/check_readme_version_table.py` re-measures `docs/DEVELOPMENT.md`'s per-DuckDB-version table against the community registry every Monday (`.github/workflows/weekly-readme-version-table.yml`) and files an issue when a cell is stale, a DuckDB release has no row, or a row could not be measured. It is a signal, never a gate: no pull request or push triggers it, and it never edits the doc, because a cell is a dated measurement that a person commits.

## AI agents

finetype serves no MCP server and ships no agent skills. arcform's `arc mcp` is the MCP server for the family: it runs this binary's `infer`, `profile`, `taxonomy`, `validate` and `generate` subcommands as subprocesses, so those five commands and their flags and output shapes are the contract arc depends on. Removing or renaming one breaks `arc mcp`; removing anything else does not. The agent skills that teach those commands ship from arcform (`arc skills install`).

`finetype mcp` is a hidden stub kept for MCP clients still configured for the removed server: it exits non-zero with a message naming `arc mcp` and `arc skills install`, and `finetype --help` carries the same pointer.

## Training Infrastructure (Detail)

**Crate:** `finetype-train` — pure Rust ML training on Candle. Metal auto-detected on macOS.

**`TrainingRenderer` trait** (`crates/finetype-train/src/tui.rs`): Display-only interface for training progress. Two implementations:
- **`TuiRenderer`** — ratatui alternate-screen dashboard (live loss/accuracy charts, epoch table, progress bar). Feature-gated behind `tui` (default on). No `enable_raw_mode()` — safe for unattended research runs.
- **`LogRenderer`** — `tracing::info!` fallback. Used when TUI init fails or `--no-tui` is passed.

**`results.json`** is the canonical source of training metrics — written **incrementally** (atomic temp+rename after each epoch) to the model output directory (e.g., `models/m2v8m-s43/results.json`). Contains a JSON array of `EpochMetrics`.

**`epochs.jsonl`** — one compact JSON line per epoch, appended during training. Survives `tee` capture (unlike TUI escape codes). Use this for `tail -f` monitoring.

Read `results.json` or `epochs.jsonl` directly — research-run scripts, comparison queries, and post-hoc analysis should all use this structured output rather than parsing log files.

**`TrainingSummary`** is returned by `train_multi_branch()`: `best_epoch`, `best_val_accuracy`, `total_epochs`, `total_time_secs`, `epoch_metrics: Vec<EpochMetrics>`.

**The validation split is by table.** `split_by_table_group` (`crates/finetype-train/src/multi_branch.rs`) puts each FTMB table group wholly in training or wholly in validation, so columns from one table cannot sit on both sides. Until December 2026 the multi-branch trainer split by record, which let validation accuracy count near-copies of training columns. Distilled table groups are cut by row proximity in the source CSV (Sherlock carries no source file), so a group approximates a source table rather than naming one.

**The corpus build holds distilled columns twice.** `scripts/prepare_multibranch_data.py` keeps them per type (`distilled`, where the cap, decontamination and eval-leakage filter run) and in source order (`ordered_distilled`, which the table-grouped v3/v4 build groups and writes). Every step that changes one changes the other, and the build exits if the two disagree before augmentation. Augmentation of a v3/v4 build applies to the synthetic columns and the ordered list, the columns written. Until December 2026 the cap (unless `--validate-labels` ran), decontamination, the eval-leakage filter and augmentation changed only the per-type copy, so the written corpus skipped whichever of those steps its flags asked for. The `scripts/research_m2v_244.sh` flags ask for all four. `scripts/test_prepare_corpus_wiring.py` runs `main()` with the binary stubbed and checks what reaches the build.

## Evaluation Infrastructure

**Gold corpus — canonical headline eval (choice 0095).** `eval/gold/gold_corpus.tsv` (1,038 human-or-calibrated-verified columns, leakage-firewalled via `make leakage-guard`, per-row provenance) scored by `scripts/score_gold_anchor.py` (`build-gold` → `predict` → `score`; per-type precision/recall with Wilson CIs plus one headline number). The full promotion order (choice 0095): gold-anchor efficacy → destination-drift proxy precheck → **gold corpus + rare-type scoreboard** (headline) → representative band (`eval/repr/representative_corpus.tsv`, advisory) → paired-disagreement gate for a model retrain (`scripts/paired_disagreement_gate.py`, advisory; see `docs/PAIRED_DISAGREEMENT_GATE.md`) → **corpus-honest gate** (`scripts/corpus_honest_gate.py`, the blocking relocation detector, run fresh-vs-fresh via `--gate-baseline`) → swap. The legacy `eval/profile_eval.sh` + m-19 manifest (448 curated columns, 7-col schema) remains as a curated-breadth instrument, not the headline.

**Changing a `file_path` in the gold corpus.** That column is a join key: the corpus-pass parquets match on it, and rewriting it on one side only makes the join match fewer rows without an error. Before and after any edit that could touch those strings, run `scripts/gold_join_count.sh <gold_corpus.tsv>` on each version; every count must be the same. It needs the two gitignored parquets, so it runs where they live and not in CI.

**The standing gate baseline goes stale with every label-moving merge.** When `scripts/eval_rule.sh` gets no `--gate-baseline`, it gates against `output/corpus-honest-gate/standing/baseline_m2v8m-s43.parquet`, the shipped default's composed labels on the stratified sample. A Sharpen rule, taxonomy or model change merged after that file was built appears in every later gate run as a transition the gated change did not cause, so the gate returns a NO-GO that is not the candidate's (a 2026-12 SOC rule gated NO-GO on 15 unrelated labels this way). `scripts/build_standing_baseline.sh` writes `baseline_<tag>.provenance.json` beside the parquet naming the newest commit touching `crates/`, `labels/` or `models/default` at build time (a squash merge keeps that commit on main, where the build branch's own commit would vanish), and `scripts/standing_baseline_check.sh` (called by the gate runbooks) warns when main has gained commits on those paths since. The build stops if every profiling chunk fails, which is what an incomplete `models/` checkout (missing weight files) produces. Rebuild from a clean checkout of current main (about 20 minutes) when it warns; with no binary argument the script builds the release binary itself, so the recorded commit describes the binary that produced the labels. A binary passed by path is recorded as commit `unknown`, and the check warns on it.

The CLI uses `FINETYPE_MODEL` env var (default: `models/default`); the eval script respects it (passed as `--model`). Note: `FINETYPE_MODEL_DIR` is a separate env var for the DuckDB extension only — see `DEVELOPMENT.md`.

**Actionability eval** — 578903/578949 (100%) transform success rate. 2 below-target columns remaining (multilingual/date, tech_systems/version).

**External benchmarks:** GitTables 1M (47.1% label), SOTAB CTA (43.6% label) — format-detectable subset only.

**Dashboard:** `make eval-report` generates `eval/eval_output/report.md`.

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
