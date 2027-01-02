# Locale Support Guide

FineType recognises region-specific data formats alongside semantic types. A phone number valid in the US (`+1 202 555 0100`) differs from a UK number (`+44 20 7946 0958`), and a Canadian postal code (`M5V 3A8`) is invalid in the US (`90210`). When per-locale validation uniquely identifies a region, the CLI reports that locale beside the type label.

This guide covers which types ship with per-locale validation, how locale detection behaves in the CLI and DuckDB extension, practical pipeline patterns, and how to contribute a new locale.

## Current Locale Coverage (v0.6)

FineType ships per-locale validation patterns for 7 types. The widest is `postal_code`, at 65 locales.

### Types with per-locale validation

The locale count is the number of keys under that type's `validation_by_locale` block in `labels/definitions_*.yaml`. Each sample pairs a region with one valid value; `[+N more]` is the count of locales not shown, so the samples plus the remainder always add up to the total.

| Type | Locales | Example |
|---|---|---|
| **postal_code** | 65 locales | US (90210), GB (SW1A 1AA), CA (M5V 3A8), DE (10115), FR (75001), JP (100-0001), BR (01310-100), IN (110001), [+57 more] |
| **phone_number** | 46 locales | US (+1 202 555 0100), DE (+49 30 12345678), FR (+33 1 42 68 53 00), KR (+82 2 1234 5678), ZA (+27 11 960 2000), [+41 more] |
| **calling_code** | 47 locales | +1 (US/CA), +44 (GB), +49 (DE), +33 (FR), +39 (IT), +31 (NL), +34 (ES), +358 (FI), +46 (SE), +47 (NO), [+37 more] |
| **month_name** | 27 locales | January (EN), janvier (FR), Januar (DE), enero (ES), gennaio (IT), janeiro (PT), январь (RU), январь (UK), Январь (BG), [+18 more] |
| **day_of_week** | 27 locales | Monday (EN), lundi (FR), Montag (DE), lunes (ES), lunedì (IT), segunda-feira (PT), понедельник (RU), пн (UK), понеделник (BG), [+18 more] |
| **long_full_month** | 13 locales | EN (January 15, 2024), FR (15 janvier 2024), DE (15. Januar 2024), ES (15 de enero de 2024), PT (15 de março de 2024), [+8 more] |
| **state_code** | 3 locales | EN_US (CA), EN_CA (ON), EN_AU (NSW) |

### Locale-specific for generation only

`locales:` and `validation_by_locale:` are different fields with different counts. `locales:` is the list the synthetic-data generator varies over; `validation_by_locale:` is what a value is checked against.

28 types are `designation: locale_specific`; the 7 above also carry `validation_by_locale` patterns. The other 21 declare a `locales:` list for generation but validate against a single pattern:

- **address** (`full_address`, `street_name`) - 16 declared locales each, no per-locale validation patterns
- **names** (`full_name`, `first_name`, `last_name`) - 16 declared locales each, no per-locale validation patterns

## How Locale Detection Works

When you classify a column with the CLI, FineType runs its semantic classifier first and then checks the values against that type's `validation_by_locale` patterns. It emits `locale` only when a single locale uniquely wins with more than 50% of values matching.

### CLI JSON output

Classify French phone numbers:

```bash
printf '+33 1 42 68 53 00\n+33 4 72 10 30 30\n+33 6 12 34 56 78\n' \
  | finetype infer --mode column --header phone_number --output json
```

```json
{
  "confidence": 0.5106609463691711,
  "disambiguation_applied": true,
  "disambiguation_rule": "header_hint_cross_domain:phone_number",
  "label": "identity.person.phone_number",
  "locale": "FR",
  "samples_used": 3,
  "vote_distribution": [
    {
      "fraction": 0.5106609463691711,
      "label": "representation.text.plain_text"
    }
  ]
}
```

Classify Canadian postal codes:

```bash
printf 'M5V 3A8\nK1A 0B1\nV6B 4Y8\n' \
  | finetype infer --mode column --header postal_code --output json
```

```json
{
  "confidence": 0.6174901723861694,
  "disambiguation_applied": true,
  "disambiguation_rule": "header_hint_cross_domain:postal_code",
  "label": "geography.address.postal_code",
  "locale": "EN_CA",
  "samples_used": 3,
  "vote_distribution": [
    {
      "fraction": 0.6174901723861694,
      "label": "representation.identifier.alphanumeric_id"
    }
  ]
}
```

### Column mode (`finetype profile`)

When profiling a CSV file, FineType detects locale per column:

```bash
finetype profile -f data.csv
```

```text
FineType Column Profile — "data.csv" (5 rows, 2 columns)
════════════════════════════════════════════════════════════════════════════════

  COLUMN                    TYPE                                      BROAD   CONF
  ──────────────────────────────────────────────────────────────────────────────
  phone_numbers             identity.person.phone_number            VARCHAR  98.4% locale:EN_GB
  order_dates               datetime.date.iso                          DATE 100.0%

2/2 columns typed, 5 rows analyzed
```

A `locale:` suffix appears when one locale uniquely wins above 50% (for example, `+44 20 7946 0958` phone numbers resolve to `EN_GB`). Universal types such as ISO dates, nominated columns, and tied patterns (such as `+1` NANP numbers shared by `EN_US` and `EN_CA`) omit `locale:`.

### DuckDB extension

**The extension does not report a locale.** `finetype_detail`, an aggregate over a column, returns `type`, `confidence`, `duckdb_type`, `samples`, plus `votes` and (when a disambiguation rule fired) `disambiguation` on model-classified leaves, nested container fields (`container`, `fields`, `element`, `keys`/`values`, `members`) on nested columns, and `error` on failure. There is no `locale` key: the CLI's `--output json` has one, the extension does not (`crates/finetype-duckdb/src/detail_json.rs`, `DetailNode`).

```sql
LOAD './target/release/finetype.duckdb_extension';

-- Demo tables used in this section: customer phone numbers, French date names,
-- and a multi-region order table. Paste the whole block: none of the examples
-- below create these tables.
CREATE TABLE customers (customer_id INTEGER, phone_number VARCHAR);
INSERT INTO customers VALUES
  (1, '+1 202 555 0100'), (2, '+49 30 12345678'),
  (3, '+33 1 42 68 53 00'), (4, '+44 20 7946 0958');
CREATE TABLE french_dates (month_col VARCHAR);
INSERT INTO french_dates VALUES
  ('janvier'), ('février'), ('mars'), ('avril'), ('mai'), ('juin');
CREATE TABLE orders (region VARCHAR, postal_code VARCHAR);
INSERT INTO orders VALUES
  ('EN_US', '90210'), ('EN_US', '10001'),
  ('EN_CA', 'M5V 3A8'), ('EN_GB', 'SW1A 1AA');

SELECT finetype_detail(phone_number) FROM customers;
-- → {"type":"identity.person.phone_number","confidence":0.98,"duckdb_type":"VARCHAR","samples":4,"votes":{"identity.person.phone_number":0.98}}

-- Keep the rows only if the COLUMN typed as a phone number (the locale is not
-- in this payload). finetype_detail is an aggregate, so it runs once in a CTE and the
-- outer query filters on its verdict.
WITH detail AS (
  SELECT json_extract_string(finetype_detail(phone_number), '$.type') AS detected_type
  FROM customers
)
SELECT customer_id, phone_number
FROM customers, detail
WHERE detail.detected_type = 'identity.person.phone_number';
```

For a per-value or per-column locale, use the CLI: `finetype infer --output json` adds a `locale` field when one is uniquely detected.

## Locale-Specific Validation Examples

### Phone numbers

Each locale enforces region-specific formatting rules:

| Region | Format | Example | Invalid Example |
|---|---|---|---|
| **US** | (XXX) XXX-XXXX or +1 XXX XXX XXXX | (202) 555-0100 | +1 202-555-0100 (no parentheses) |
| **UK** | +44 20 XXXX XXXX or 020 XXXX XXXX | +44 20 7946 0958 | +44(0)207946 0958 (wrong parentheses format) |
| **DE** | +49 30 XXXXXXX or 030 XXXXXXX | +49 30 12345678 | 049 30 12345678 (no + sign) |
| **FR** | +33 1 XX XX XX XX or 01 XX XX XX XX | +33 1 42 68 53 00 | +33 142 685300 (wrong spacing) |
| **JP** | +81-XX-XXXX-XXXX or 09X-XXXX-XXXX | +81-90-1234-5678 | 090-1234-5678 (missing + for international) |

When you classify a column in plain output, FineType prints the 3-level label and, when one locale uniquely wins above 50%, an indented `locale:` line.

UK phone numbers:

```bash
printf '+44 20 7946 0958\n+44 20 7946 0123\n+44 121 496 0987\n' \
  | finetype infer --mode column --header phone_number
```

```text
identity.person.phone_number
  locale: EN_GB
  disambiguation: header_hint_cross_domain:phone_number
```

German phone numbers:

```bash
printf '+49 30 12345678\n+49 89 76543210\n+49 40 23456789\n' \
  | finetype infer --mode column --header phone_number
```

```text
identity.person.phone_number
  locale: DE
  disambiguation: header_hint_cross_domain:phone_number
```

French phone numbers:

```bash
printf '+33 1 42 68 53 00\n+33 4 72 10 30 30\n+33 6 12 34 56 78\n' \
  | finetype infer --mode column --header phone_number
```

```text
identity.person.phone_number
  locale: FR
  disambiguation: header_hint_cross_domain:phone_number
```

NANP (`+1`) numbers match `EN_US` and `EN_CA` identically, so no `locale:` line is printed:

```bash
printf '(202) 555-0100\n(415) 555-0199\n(312) 555-0142\n' \
  | finetype infer --mode column --header phone_number
```

```text
identity.person.phone_number
  disambiguation: header_hint_cross_domain:phone_number
```

### Postal codes

65 locales, each with region-specific rules:

| Region | Format | Example | Notes |
|---|---|---|---|
| **US** | 5 digits or 9 digits (ZIP+4) | 90210 or 90210-1234 | Strict digit-only |
| **UK** | Alphanumeric, outward/inward code | SW1A 1AA, M1 1AE | Outward and inward code rules |
| **CA** | Alphanumeric (ANA NAN) | M5V 3A8 | Alternating letters and digits |
| **DE** | 5 digits | 10115 | Numeric only |
| **JP** | 7 digits (XXX-XXXX) | 100-0001 | Hyphen-separated |
| **BR** | 8 digits (XXXXX-XXX) | 01310-100 | Hyphen-separated |
| **IN** | 6 digits | 110001 | Numeric only |
| **AU** | 4 digits | 2000 | Numeric only |

FineType validates against all 65 patterns and prints `locale:` when one locale uniquely wins.

Canadian postal codes:

```bash
printf 'M5V 3A8\nK1A 0B1\nV6B 4Y8\n' \
  | finetype infer --mode column --header postal_code
```

```text
geography.address.postal_code
  locale: EN_CA
  disambiguation: header_hint_cross_domain:postal_code
```

Brazilian postal codes:

```bash
printf '01310-100\n20040-020\n30130-010\n' \
  | finetype infer --mode column --header postal_code
```

```text
geography.address.postal_code
  locale: PT_BR
  disambiguation: header_hint_cross_domain:postal_code
```

Bare 5-digit postal codes tie across `DE`, `ES`, `IT`, `EN_US`, `FR`, and others, so no `locale:` line is printed:

```bash
printf '10115\n80331\n20095\n' \
  | finetype infer --mode column --header postal_code
```

```text
geography.address.postal_code
  disambiguation: numeric_postal_code_detection
```

### Month names

27 locales with full month names in that language.

German month names:

```bash
printf 'Januar\nFebruar\nMärz\n' \
  | finetype infer --mode column --header month
```

```text
datetime.component.month_name
  locale: DE
```

English month names:

```bash
printf 'January\nFebruary\nMarch\n' \
  | finetype infer --mode column --header month
```

```text
datetime.component.month_name
  locale: EN
  disambiguation: month_name_detection
```

For datasets with non-English date text in DuckDB, map month names explicitly because DuckDB's `strptime('%B')` accepts English month names only:

```sql
LOAD './target/release/finetype.duckdb_extension';

-- Recreate the demo tables for this section (each code fence runs independently)
CREATE TABLE french_dates (month_col VARCHAR);
INSERT INTO french_dates VALUES
  ('janvier'), ('février'), ('mars'), ('avril'), ('mai'), ('juin');

-- Map the name to a month number. DuckDB's strptime('%B') is English-only, so
-- another language needs its own list, and you choose the list: the DuckDB functions
-- do not report which language a column is in.
SELECT
  month_col,
  list_position(
    ['janvier', 'février', 'mars', 'avril', 'mai', 'juin',
     'juillet', 'août', 'septembre', 'octobre', 'novembre', 'décembre'],
    lower(month_col)) AS month_number
FROM french_dates;
```

## Working with Locale Data

### Filter by locale

In DuckDB, filter rows by detected type (the extension reports no locale). Testing each row is a per-value question, so it uses `finetype_infer`, which reads a value without column context and is weaker than `finetype_profile`:

```sql
LOAD './target/release/finetype.duckdb_extension';

-- Recreate the demo tables for this section (each code fence runs independently)
CREATE TABLE customers (customer_id INTEGER, phone_number VARCHAR);
INSERT INTO customers VALUES
  (1, '+1 202 555 0100'), (2, '+49 30 12345678'),
  (3, '+33 1 42 68 53 00'), (4, '+44 20 7946 0958');

SELECT * FROM customers
WHERE finetype_infer(phone_number) = 'identity.person.phone_number';
```

To filter by locale, use the CLI. `infer` gives one answer per column, so send each value as a one-value column and pair the answers back with the input lines:

```bash
jq -Rc '{header: "phone_number", values: [.]}' <phones_file> \
  | finetype infer --mode column --batch \
  | jq -r '.locale // "none"' \
  | paste - <phones_file> \
  | awk -F '\t' '$1 == "DE" { print $2 }'
```

### Validate consistency

Inspect detected locales on postal code columns across a CSV file:

```bash
finetype profile -f <data_file> --output json \
  | jq '.columns[] | select(.type == "geography.address.postal_code")'
```

Output includes `"locale"` when one locale uniquely wins (such as `EN_CA`, `EN_GB`, or `EN_US` for ZIP+4). Bare 5-digit US ZIP codes tie across several countries, so an absent `locale` is expected there and is not a data quality defect.

### Check values against one locale

Generate synthetic sample values for one locale, then count values in your file that do not detect as that locale:

```bash
# generate writes every type; --localized adds the locale to each label
finetype generate --localized --samples 100 --output samples.ndjson

# Keep the Canadian postal codes: 100 synthetic values, one per line
jq -r 'select(.classification == "geography.address.postal_code.EN_CA") | .text' \
  samples.ndjson > ca_postal_codes.txt

# Count values in your file that do not detect as Canadian. infer gives one
# answer per column, so send each value as its own one-value column.
jq -Rc '{header: "postal_code", values: [.]}' <customer_postal_codes_file> \
  | finetype infer --mode column --batch \
  | jq -r 'select(.locale != "EN_CA") | .label' \
  | wc -l
```

Generated samples are synthetic test data. They match the shape of a Canadian postal code, but they are not a directory of real postcodes, so do not validate against the generated list itself.

### Internationalise datasets

Classify a multi-country customer table and extract detected locales:

```bash
finetype profile -f <customers_file> --output json > profile.json
jq '.columns[] | {column, detected_locale: .locale}' profile.json
```

```json
{"column":"phone_number","detected_locale":"EN_GB"}
{"column":"state_code","detected_locale":"EN_US"}
{"column":"postal_code","detected_locale":null}
```

Values that match several locale patterns equally (such as bare 5-digit postal codes) omit `locale` rather than picking one arbitrarily. Columns whose type was declared via `--nominations` also carry no inferred `locale` or `x-finetype-locale`.

## Adding a Locale

You can submit a new locale for any of the types in [Current Locale Coverage](#current-locale-coverage-v06) as a pull request without opening an issue first. This example adds Uruguayan postal codes.

1. **Find a source.** Use the authority the type already follows, listed in [LOCALE_DETECTION_ARCHITECTURE.md](LOCALE_DETECTION_ARCHITECTURE.md#current-locale-coverage): libaddressinput for postal codes, libphonenumber for phone numbers, ITU-T E.164 for calling codes, and Unicode CLDR for month and day names. [data/cldr/README.md](../data/cldr/README.md) explains how to look up CLDR values. Link the source in your pull request.

2. **Add the rule.** Find the type in `labels/definitions_*.yaml` and add an entry under `validation_by_locale`. Name the locale the way its neighbours do: a language (`FR`), or a language and a country (`ES_MX`). In phone number and calling code rules, a bare language code stands for one country (`AR` is Saudi Arabia, `+966`). For month and day names, list both CLDR forms where they differ: the form used inside a date (`января`, under `format`) and the form used alone (`январь`, under `stand-alone`).

   ```yaml
       ES_UY:
         type: string
         pattern: "^\\d{5}$"
         minLength: 5
         maxLength: 5
   ```

   Leave the type's main `validation` block alone. It applies to all locales, so loosening it for one locale weakens validation for the rest.

3. **Teach the generator.** Add the locale to the type's `locales:` list, then add its format where sample values are built under `crates/finetype-core/src/`:

   | Type | Where its values come from |
   |---|---|
   | `postal_code` | `postal_format` in `locale_data/address.rs`. A shape none of its formats covers also needs an arm in `gen_postal_code` in `generator/helpers.rs` |
   | `phone_number` | `gen_phone_number` in `generator/helpers.rs` |
   | `calling_code` | `calling_codes` in `locale_data/address.rs` |
   | `month_name` | `month_names` in `locale_data/datetime.rs` |
   | `day_of_week` | `weekday_names` in `locale_data/datetime.rs` |
   | `long_full_month` | `month_names` and `date_format_pattern` in `locale_data/datetime.rs` |
   | `state_code` | the `("location", "state_code")` arm in `generator/geography.rs` |

   A locale that is listed in `locales:` without a generator format falls back to another locale or a generic form without raising an error at build time. `cargo test -p finetype-core` catches this for every type with per-locale rules by checking each locale's samples against its own rule. Because `finetype check` generates samples in the default English locale only, inspect your new locale's samples directly:

   ```bash
   cargo run -- generate --localized -s 5 -o /tmp/samples.ndjson
   grep 'postal_code.ES_UY' /tmp/samples.ndjson
   ```

4. **Add a test** in `crates/finetype-core/tests/precision_widenings.rs`, with valid values the rule must accept and near misses it must reject:

   ```rust
   #[test]
   fn postal_code_uruguay_accepts_five_digits_only() {
       let mut tax = load_taxonomy();
       tax.compile_locale_validators();
       let rules = tax
           .get_locale_validators("geography.address.postal_code")
           .expect("postal_code locale rules");
       for ok in ["11000", "20000"] {
           assert!(rules["ES_UY"].is_valid(ok), "{ok}");
       }
       for bad in ["1100", "110000", "1100A"] {
           assert!(!rules["ES_UY"].is_valid(bad), "{bad}");
       }
   }
   ```

5. **Update the counts.** The README and these guides state how many locales each type supports. Run `make check-doc-counts` to see every line that needs updating.

6. **Run the checks:**

   ```bash
   cargo run -- check
   cargo test -p finetype-core -p finetype-model
   make check-doc-counts
   ```

A new locale does not always appear in CLI output. FineType names a locale only when one fits a column better than all others, and five-digit postal codes match many countries. The rule is still worth having; note that in the pull request.

To correct an existing rule that is wrong, follow steps 1, 2, 4, and 6.

## Locale Coverage Expansion

### Phase 1: Core Types (Complete)

- Phone numbers (46 locales)
- Postal codes (65 locales)
- Month names (27 locales), day names (27 locales)

### Phase 2: Address Types (Planned)

- Full addresses (street ordering, region-specific rules)
- Street names (local naming conventions)
- City names (region validation)

### Phase 3: Extended Types (Future)

- Person names (Unicode patterns per locale)
- Currency formats (symbol position, thousand separators)
- Date formats (CLDR expansion to 50+ locales)

## Locales by Region

### Western Europe (14 locales)

- **GB** (United Kingdom: phone, postal, month, day)
- **FR** (France: phone, postal, month, day)
- **DE** (Germany: phone, postal, month, day)
- **ES** (Spain: phone, month, day)
- **IT** (Italy: phone, month, day)
- **NL** (Netherlands: phone, postal)
- **PL** (Poland: phone, postal, month, day)
- **PT** (Portugal: month, day)
- **BE** (Belgium: postal)
- **AT** (Austria: postal)
- **CH** (Switzerland: postal)
- **SE** (Sweden: postal, month, day)
- **NO** (Norway: postal, month, day)
- **FI** (Finland: postal, month, day)

### Eastern Europe (12 locales)

- **RU** (Russia: phone, postal, month, day)
- **RO** (Romania: postal, month, day)
- **HU** (Hungary: postal, month, day)
- **CZ** (Czech Republic: postal, month, day)
- **SK** (Slovakia: postal, month, day)
- **BG** (Bulgaria: postal, month, day)
- **HR** (Croatia: postal, month, day)
- **SI** (Slovenia: postal, month, day)
- **UA** (Ukraine: month, day)
- **LT** (Lithuania: postal, month, day)
- **LV** (Latvia: postal, month, day)
- **EE** (Estonia: postal, month, day)

### Asia-Pacific (12 locales)

- **JA** (Japan: phone, postal, calling code)
- **KO** (South Korea: phone, calling code)
- **ZH** (China: phone, calling code)
- **AU** (Australia: phone, postal, calling code)
- **ID** (Indonesia: postal)
- **PH** (Philippines: postal)
- **TH** (Thailand: postal)
- **MY** (Malaysia: postal)
- **SG** (Singapore: postal)
- **NZ** (New Zealand)
- **TW** (Taiwan: postal)
- **HK** (Hong Kong: postal)

### Americas (8 locales)

- **US** (United States: phone, postal, calling code)
- **CA** (Canada: phone, postal, calling code)
- **MX** (Mexico: postal)
- **BR** (Brazil: postal)
- **AR** (Argentina: postal, month, day)
- **CL** (Chile: postal)
- **PE** (Peru: postal)
- **CO** (Colombia: postal)

### Africa & Middle East (8 locales)

- **ZA** (South Africa: phone, postal, calling code)
- **NG** (Nigeria: postal)
- **EG** (Egypt: postal, month, day)
- **IN** (India: postal)
- **IL** (Israel: postal, calling code)
- **GR** (Greece: postal, month, day)
- **TR** (Turkey: postal, month, day)
- **SA** (Saudi Arabia: postal, month, day)

## Troubleshooting Locale Detection

### FineType omits `locale` or returns an unexpected locale

When two or more locale patterns tie for the top validation pass count, FineType omits `locale` (and `x-finetype-locale`) rather than picking an arbitrary winner:

- Bare 5-digit postal codes match `DE`, `ES`, `IT`, `EN_US`, `FR`, and other locales equally, so profiling them emits no locale.
- Distinct formats such as UK postcodes (`SW1A 1AA` -> `EN_GB`) or US ZIP+4 (`10001-1234` -> `EN_US`) have a unique winner and emit that locale.
- Phone numbers with a country prefix disambiguate their locale (`+44 20 7946 0958` -> `EN_GB`, `+49 30 1234567` -> `DE`).

Columns whose type was declared with `--nominations` also omit `locale` and `x-finetype-locale`, because any locale detected against the discarded classifier prediction does not describe the declared type.

**How to resolve:**

1. Include disambiguating formatting where available (for example, `+44` or `+49` prefixes on phone numbers, or ZIP+4 on US postal codes).
2. Expect `locale` to be absent when column values cannot distinguish between locales (such as bare 5-digit postal codes or `+1` NANP numbers shared by `EN_US` and `EN_CA`) or when the column is nominated.

### Multi-region postal codes have no detected locale

`finetype profile` emits at most one `locale` per column, and only when a single locale uniquely wins with more than a 50% pass rate. In a global table mixing postal codes from 15 countries, no single locale clears 50% uniquely, so `postal_code` prints no `locale:` suffix and `-o json` omits `"locale"`.

**What to do:**

- Expect no single column-level locale when a column mixes multiple regions or ties across locales.
- Use `finetype_detail(col)` with a `GROUP BY` in DuckDB to check each partition's type; the extension reports no locale, so separating by locale is the CLI's job.
- Partition by country or region before running `finetype profile -f` if you need a per-region locale.

## Using Locale in ETL Pipelines

### Normalise international phone numbers

```bash
#!/bin/bash
# Input: customers.csv with a phone_number column (mixed formats)

# Step 1: Detect locales
finetype profile -f customers.csv --output json > profile.json

# Step 2: Extract phone locale
phone_locale=$(jq -r '.columns[] | select(.column == "phone_number") | .locale // empty' profile.json)

# Step 3: Transform based on uniquely detected locale
case $phone_locale in
  EN_GB) sed 's/^0/+44/' customers.csv > normalised.csv ;;
  DE) sed 's/^0/+49/' customers.csv > normalised.csv ;;
  FR) sed 's/^0/+33/' customers.csv > normalised.csv ;;
  "") cp customers.csv normalised.csv ;; # Tied (e.g. +1 NANP) or no locale >50%
  *) cp customers.csv normalised.csv ;;
esac

echo "Normalised to locale: $phone_locale"
```

### Validate a multi-region dataset in DuckDB

```sql
LOAD './target/release/finetype.duckdb_extension';

-- Recreate the demo tables for this section (each code fence runs independently)
CREATE TABLE orders (region VARCHAR, postal_code VARCHAR);
INSERT INTO orders VALUES
  ('EN_US', '90210'), ('EN_US', '10001'),
  ('EN_CA', 'M5V 3A8'), ('EN_GB', 'SW1A 1AA');

-- DuckDB: are the postal codes in each region's partition actually postal codes?
-- The extension reports a TYPE, not a locale, so this checks the type per group.
-- finetype_detail is an aggregate: the CTE types each region's partition once, and
-- the outer query counts on that verdict.
WITH typed AS (
  SELECT
    region,
    COUNT(*) AS postal_codes,
    json_extract_string(finetype_detail(postal_code), '$.type') AS detected_type
  FROM orders
  GROUP BY region
)
SELECT
  region,
  postal_codes,
  CASE WHEN detected_type = 'geography.address.postal_code'
       THEN postal_codes ELSE 0 END AS validated
FROM typed
ORDER BY validated DESC;

-- One row per region. `validated` is all of a partition's rows or none of them,
-- because the type is decided for the partition, not for each row.
```

## Further Reading

- [LOCALE_DETECTION_ARCHITECTURE.md](LOCALE_DETECTION_ARCHITECTURE.md): why FineType uses post-hoc validation instead of model-based locale classification.
- [TAXONOMY_COMPARISON.md](TAXONOMY_COMPARISON.md): how FineType's format taxonomy compares to semantic type systems.
- [meridian.online/docs/finetype](https://meridian.online/docs/finetype): full FineType user documentation and type reference.
