# CLDR and Locale Data Sources

This directory documents the authoritative data sources used for
locale-specific type validation in FineType.

## Postal Code Patterns

**Source:** [Google libaddressinput](https://github.com/google/libaddressinput)
**License:** Apache License 2.0
**Used in:** `labels/definitions_geography.yaml` → `geography.address.postal_code` → `validation_by_locale`

Postal code regex patterns for 14 locales (EN_US, EN_GB, EN_AU, EN_CA, DE,
FR, ES, IT, NL, PL, RU, JA, ZH, KO) were sourced from Google's
libaddressinput project, which maintains authoritative address validation
data for 249 countries.

The patterns are embedded directly in the YAML taxonomy definitions rather
than downloaded at build time. This ensures deterministic builds and avoids
runtime network dependencies.

### Verification API

Patterns can be verified against the live API:

```
https://chromium-i18n.appspot.com/ssl-address/data/{country_code}
```

For example, US postal code data:
```
https://chromium-i18n.appspot.com/ssl-address/data/US
```

### Refreshing Patterns

If libaddressinput updates its postal code patterns:

1. Check the [libaddressinput repository](https://github.com/google/libaddressinput) for changes
2. Verify patterns against the API endpoint above
3. Update `validation_by_locale` entries in `labels/definitions_geography.yaml`
4. Run `cargo test` and `cargo run -- check` to verify alignment

## Phone Number Patterns

**Source:** [Google libphonenumber](https://github.com/google/libphonenumber)
**License:** Apache License 2.0
**Used in:** `labels/definitions_identity.yaml` → `identity.person.phone_number` → `validation_by_locale`

Phone number validation patterns for 14 locales (EN_US, EN_CA, EN_GB, EN_AU,
DE, FR, ES, IT, NL, PL, RU, JA, ZH, KO) were derived from Google's
libphonenumber project, which maintains authoritative phone number metadata
for 300+ regions.

Patterns validate the national number format including optional international
dialling prefix (country code). Each locale pattern enforces the correct digit
count and grouping structure for that country's phone numbers.

The patterns are embedded directly in the YAML taxonomy definitions rather
than downloaded at build time. This ensures deterministic builds and avoids
runtime network dependencies.

### Refreshing Patterns

If libphonenumber updates its phone number metadata:

1. Check the [libphonenumber repository](https://github.com/google/libphonenumber) for changes to `resources/PhoneNumberMetadata.xml`
2. Extract `nationalNumberPattern` for the relevant countries
3. Update `validation_by_locale` entries in `labels/definitions_identity.yaml`
4. Run `cargo test` and `cargo run -- check` to verify alignment

## Calling Code Patterns

**Source:** [ITU-T E.164](https://www.itu.int/rec/T-REC-E.164) country calling codes (public domain)
**Used in:** `labels/definitions_geography.yaml` → `geography.contact.calling_code` → `validation_by_locale`

Per-locale regex patterns for 17 locales (EN, EN_US, EN_CA, EN_GB, EN_AU, DE, FR,
ES, IT, NL, PL, RU, JA, ZH, KO, AR, ZA). Each pattern validates the exact calling
code for that country. Added.

## Month Name and Day of Week Enumerations

**Source:** [Unicode CLDR JSON](https://github.com/unicode-org/cldr-json) (`cldr-dates-full`, wide format)
**License:** Unicode License (permissive, attribution)
**Used in:**
- `labels/definitions_datetime.yaml` → `datetime.component.month_name` → `validation_by_locale`
- `labels/definitions_datetime.yaml` → `datetime.component.day_of_week` → `validation_by_locale`

Full month name enumerations (12 values per locale) and full weekday name
enumerations (7 values per locale) for 6 locales (EN, FR, DE, ES, IT, PT).
Sourced from `cldr-json/cldr-dates-full/main/{locale}/ca-gregorian.json`,
wide format sections. Added.

CS, EL, FI, HR, LT, PL, RU, SK and UK month names, and FI weekday names, also list
the wide `stand-alone` form where it differs from the `format` one (`январь` beside
`января`).

### Refreshing Enumerations

If CLDR updates month/day names:

1. Check the [cldr-json repository](https://github.com/unicode-org/cldr-json) for changes
2. Extract the wide `format` and `stand-alone` month/day names from `cldr-dates-full/main/{locale}/ca-gregorian.json`
3. Update `validation_by_locale` enum entries in `labels/definitions_datetime.yaml`
4. Run `cargo test` and `cargo run -- check` to verify alignment

## CLDR Date/Time Format Patterns

**Source:** [Unicode CLDR JSON](https://github.com/unicode-org/cldr-json) (`cldr-dates-full` v46.0.0)
**License:** Unicode License (permissive, attribution)
**Used for:** Training data enrichment — diversifying datetime format examples

CLDR provides standardised date/time format patterns (LDML) for 700+ locales across
4 format lengths (short, medium, long, full). These patterns are mapped to FineType
datetime types and used to enrich synthetic training data generators.

### Date patterns → FineType date types

`cldr_date_patterns.tsv` lists, in its `finetype_types` column, every `datetime.date.*`
type that accepts the row's layout, comma-separated. `scripts/map_cldr_date_types.py`
computes it from the live taxonomy: it renders each `ldml_pattern` for 2024-01-05 and
2024-11-25 and keeps a type when its `validation.pattern` matches both renderings and
each rendering means the date rendered. For a universal type with a `format_string`, that
is parsing the rendering with it and getting the date back. A locale_specific type's
`format_string` is one English example of a family of layouts, and its pattern takes any
word as a month or weekday name, so the rendering must hold exactly the names its format
names, at those widths (`Jan` for `%b`, `January` for `%B`), plus the day and the year. The mapping is by layout: names are rendered in English and
digits in Latin, since the names and digits a locale writes have their own tables below.

A row can map to more than one type: `d MMM y` (`5 Jan 2024`) is accepted by both
`abbreviated_month` and `dmy_space_abbrev`. A row can map to none: 1,104 of the 2,823 rows
have an empty `finetype_types`, mostly unpadded numeric layouts with a four-digit year (`d/M/y`
writes `5/1/2024`, and `dmy_slash` requires two-digit day and month) and year-first named layouts
(`y MMMM d`), and layouts with a word no type holds (`MMMM d 'lia' y`). 22 date types are written by some locale. Rerun the script after adding or
changing a date type; it prints the per-type counts.

The column was `finetype_type`, one type per row, and named three types the taxonomy has
since renamed (`eu_slash`, `eu_dot`, `us_slash`). It was renamed so a reader expecting the
old single key fails loudly rather than reading a list.

### Time patterns → FineType time types

| CLDR pattern shape | FineType type | Patterns | Example |
|---|---|---|---|
| `h:mm a` | `datetime.time.hm_12h` | 231 | en-US |
| `HH:mm` | `datetime.time.hm_24h` | 475 | de, fr, es |
| `h:mm:ss a` | `datetime.time.hms_12h` | 696 | en-US |
| `HH:mm:ss` | `datetime.time.hms_24h` | 1422 | de, fr, es |

Total: 2824 time patterns, all mapped.

### CJK Exclusion

CJK date formats (e.g., `y年M月d日` in Japanese/Chinese/Korean) are excluded because
they require new taxonomy types with CJK structural patterns. 19 CJK locales are
filtered out. This may be revisited when CJK datetime types are added to the taxonomy.

### Scripts

- `scripts/download_cldr.sh` — Downloads CLDR JSON packages to `data/cldr/json/`
- `scripts/extract_cldr_patterns.py` - Writes the date and time pattern tables, the month and weekday name tables and the coverage report
- `scripts/extract_cldr_numbering.py` — Writes each date-pattern locale's default numbering system
- `scripts/extract_cldr_datetime_formats.py` — Writes each date-pattern locale's date-time joining pattern
- `scripts/extract_cldr_calendars.py` — Writes each date-pattern locale's default calendar
- `scripts/map_cldr_date_types.py` - Maps each date pattern onto the FineType date types that accept it

### Extracted Data Files

- `data/cldr/cldr_date_patterns.tsv` - Date format patterns per locale, with the FineType date types that accept each
- `data/cldr/cldr_time_patterns.tsv` — Time format patterns per locale with FineType mapping
- `data/cldr/cldr_month_names.tsv` — Month names per locale (wide + abbreviated, 706 locales)
- `data/cldr/cldr_weekday_names.tsv` — Weekday names per locale (wide + abbreviated, 706 locales)
- `data/cldr/cldr_mapping_report.txt` - Time-pattern and month and weekday name coverage; the date-type mapping is in `cldr_date_patterns.tsv`
- `data/cldr/cldr_numbering_systems.tsv` — Each date-pattern locale's default numbering system (`cldr-numbers-full`, 706 locales). A pattern says where the fields go, not which digits write them: `ar-SA` writes `d/M/y` as `١٥/١/٢٠٢٤` because its default is `arab`. 82 locales default to digits other than `latn`.
- `data/cldr/cldr_datetime_formats.tsv` — The pattern each date-pattern locale joins a date and a time with, per length (`cldr-dates-full`, Gregorian `dateTimeFormats`, 706 locales × 4 lengths). `{1}` is the formatted date and `{0}` the formatted time: en writes `{1}, {0}`, fr's short form is `{1} {0}`, ee puts the time first with `{0} {1}`. CLDR picks the joining pattern by the date's length, so a timestamp is that length's date pattern, joined by this pattern, to a time pattern. Quoted text (`{1} 'kl'. {0}`) is a literal, as in LDML. The `-atTime` variants (`{1} 'at' {0}`), which phrase an event in prose rather than write a timestamp, are left out.
- `data/cldr/cldr_calendars.tsv` — Each date-pattern locale's region and that region's default calendar (`cldr-core` supplemental `calendarPreferenceData`, the first calendar in the region's list; 706 locales). A pattern says where the year goes, not which calendar counts it: `th` and `shn-TH` write 2024 as 2567 because Thailand's default is `buddhist`. A locale naming no region takes the one `likelySubtags` gives it (`th` → `TH`, `fa` → `IR`); a region the preference data does not list, macro-regions such as `419` included, takes the world (`001`) list, which is `gregorian`. 13 locales default to a calendar other than `gregorian` (2 `buddhist`, 11 `persian`).

### Refreshing

```bash
./scripts/download_cldr.sh          # Download CLDR v46.0.0
python3 scripts/extract_cldr_patterns.py    # Date and time patterns, month and weekday names, coverage report
python3 scripts/extract_cldr_numbering.py  # Default numbering system per locale
python3 scripts/extract_cldr_datetime_formats.py  # Date-time joining pattern per locale and length
python3 scripts/extract_cldr_calendars.py  # Default calendar per locale
python3 scripts/map_cldr_date_types.py     # Date types accepting each date pattern (needs PyYAML)
```

Run `extract_cldr_patterns.py` first: the other extractors read their locales from `cldr_date_patterns.tsv`. It does not map date patterns onto types. A date row whose locale, length and pattern are unchanged keeps its `finetype_types`; a new or changed row is left empty and the script says how many, so `map_cldr_date_types.py` must run after it. Every script here is byte-identical on a rerun.

## Future Data Sources

| Source | Purpose | Status |
|--------|---------|--------|
| [CLDR JSON](https://github.com/unicode-org/cldr-json) `cldr-numbers-full` | Number formatting rules | Default numbering system extracted; the rest not yet used |
