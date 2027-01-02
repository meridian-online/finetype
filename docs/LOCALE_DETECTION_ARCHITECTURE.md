# Locale Detection Architecture

FineType detects semantic types with its neural classifier and determines locales afterwards using deterministic `validation_by_locale` rules. This document records the February 2026 experiment that established that split, why the separation still holds for the current 5-branch multi-branch model, and what would need to change to revisit it.

> **Historical context:** The training experiment below ran in February 2026 when FineType used a tiered CharCNN classifier. CharCNN has since been replaced by the 5-branch multi-branch model (`m2v8m-s43`), but the architectural split remains the same: the model predicts 3-level semantic types and post-hoc per-locale validation identifies the locale.

## The Experiment (February 2026)

We trained `tiered-v3` with 4-level locale labels (for example, `identity.person.phone_number.EN_US`) to test whether the CharCNN classifier could predict both type and locale in one pass.

### Training results

| T2 Model | v2 labels | v3 labels | v3 accuracy | Assessment |
|---|---|---|---|---|
| VARCHAR/person | 13 | 94 (7.2x) | 51% | Failed |
| VARCHAR/location | 5 | 65 (13x) | 55% | Failed |
| VARCHAR/address | 5 | 48 (9.6x) | 71% | Degraded |
| DATE/date | 17 | 53 (3.1x) | 65% | Degraded |
| VARCHAR/contact | N/A | 16 (new) | 88% | OK |
| VARCHAR/payment | 13 | 10 | 91% | Fine |
| Models with <= 10 labels | N/A | N/A | 95%+ | Fine |

**Profile evaluation regressed from 70/74 to 67/74.** All 3 regressions came from shifted vote distributions at T2 rather than code bugs: the expanded label space introduced confusion patterns that changed plurality votes and broke header-hint disambiguation on 3 columns.

### The capacity ceiling

The CharCNN architecture (character-level CNN with 64 filters and 128 hidden dimensions) handled up to 20 labels per T2 model reliably, degraded between 20 and 50 labels, and failed beyond 50. Adding locales as separate output classes pushed several sub-models past that architectural ceiling.

## CharCNN vs Transformer: Why Local Filters Struggled

An earlier FineType prototype used a Transformer classifier (via Burn) with 4-level locale-in-label classification and learned locale distinctions directly. Comparing the two architectures showed why:

| Aspect | CharCNN (February 2026 experiment) | Transformer (earlier prototype) |
|---|---|---|
| Architecture | Character-level CNN | Self-attention with positional encoding |
| Capacity | Low: fixed filter bank | High: attention routes sparse cues |
| Speed | ~1,500 val/sec (flat), ~580 (tiered) | Slower (unbenchmarked) |
| Label ceiling | ~20 labels per model | Hundreds of labels |
| What it sees | Local character n-grams | Global sequence patterns |

**CharCNN captured local character patterns well.** Sliding filters over character n-grams separated structural types cleanly:

- Phone numbers contain digits, parentheses, hyphens, and plus signs.
- Email addresses contain `@` symbols and domain dots.
- IP addresses contain dot-separated digit groups.
- UUIDs contain hex characters and hyphens in fixed positions.

**Locale features in text are sparse and overlapping:**

- `"John Smith"` (EN), `"Jean Dupont"` (FR), and `"Hans Müller"` (DE) share nearly identical character distributions.
- Distinguishing diacritics (`ü`, `ñ`, `ø`) appear rarely and inconsistently.
- Many personal names appear across multiple locales.

Self-attention can weight a single distinguishing character in context; fixed-width convolutional filters average across positions and dilute it. For structured types such as phone numbers (`+1 (202) 555-0100` vs `+44 20 7946 0958`), 46 locale variants of phone_number diluted the model's training signal, whereas explicit validation patterns separate country prefixes and digit groupings with high precision.

## Separation of Concerns

FineType splits type classification from locale detection so each mechanism handles the part it does best:

### Neural model -> semantic type classification

Answers *"Is this column a phone number or an email?"*:

- Keeps the classifier output space compact (3-level semantic types rather than thousands of type-locale pairs).
- Uses column-wide signals (character distributions, value embeddings, column statistics, headers, and validation pass rates in the current multi-branch model).

### Validation patterns -> locale detection

Answers *"Is this column a UK phone number or a US phone number?"*:

- Uses explicit structural rules (digit count, grouping, country code, or CLDR month/day vocabularies).
- Allows each locale pattern to be tested independently against valid inputs and near misses.
- Adds new locales incrementally in YAML without retraining the model.
- Follows the Precision Principle: a validation rule that confirms 90% of random input is not a validation, so locale rules are written to match specific regional formats and omit `locale` on ties.

Separating the two keeps the classifier and the locale validators independent: improving a locale regex never requires retraining weights, and retraining the model never drops locale rules.

## When to Revisit This Decision

Post-hoc locale detection remains the right default until one of three conditions changes:

1. **Locale detection is needed for unstructured text types.** Post-hoc detection requires `validation_by_locale` rules. Types such as `full_name` or `occupation` lack deterministic structural patterns per country and would require a text-level or cross-column statistical model.
2. **A single-pass model architecture makes joint prediction cheaper and more accurate.** A higher-capacity sequence or column model could predict type and locale jointly without degrading type accuracy.
3. **Pattern evaluation becomes a latency bottleneck.** At current column sampling rates, checking per-locale patterns after classification is negligible compared to feature extraction and inference.

## Current Locale Coverage

`validation_by_locale` patterns exist for 7 types:

The locale count is the number of keys under that type's `validation_by_locale` block; the parenthesised locales are the first few of them, not the whole list. `scripts/check_doc_taxonomy_counts.py` gates the counts in this table against `labels/definitions_*.yaml`.

| Type | Locales | Source |
|---|---|---|
| phone_number | 46 (EN_US, EN_CA, EN_GB, EN_AU, DE, ...) | libphonenumber (Apache 2.0) |
| postal_code | 65 (EN_US, EN_GB, EN_AU, EN_CA, EN_IE, ...) | Google libaddressinput (Apache 2.0) |
| calling_code | 47 (EN, EN_US, EN_CA, EN_GB, EN_AU, ...) | ITU-T E.164 (public domain) |
| month_name | 27 (EN, FR, DE, ES, IT, ...) | Unicode CLDR (Unicode License) |
| day_of_week | 27 (EN, FR, DE, ES, IT, ...) | Unicode CLDR (Unicode License) |
| long_full_month | 13 (EN, FR, DE, ES, IT, ...) | Unicode CLDR (Unicode License) |
| state_code | 3 (EN_US, EN_CA, EN_AU) | subdivision enums inline in `labels/definitions_geography.yaml` |

The old prototype supported 36 Mimesis locales, which serves as a reference list for expanding validation coverage.

### Expansion roadmap

28 types are designated `locale_specific` in the taxonomy. Of these, 7 now have `validation_by_locale` patterns. Priority candidates for future expansion:

- **Addresses** (`full_address`, `street_name`): region-specific street ordering and formatting.
- **Abbreviated date names** (`abbreviated_month`): CLDR abbreviated month forms.
- **Names** (`full_name`, `first_name`, `last_name`): requires locale-specific name gazetteers rather than character-pattern rules.

## Further Reading

- [LOCALE_GUIDE.md](LOCALE_GUIDE.md): user guide for locale coverage, CLI examples, and contributing new locales.
- [ARCHITECTURE.md](ARCHITECTURE.md): full Sense and Sharpen pipeline overview.
