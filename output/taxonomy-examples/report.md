# Taxonomy examples round-trip report

Engine: `finetype profile` (isolated single-column, full Sense+Sharpen). Header: leaf-name. Rows/column: 20. Binary: `target/release/finetype` (finetype 0.6.70).

**Round-trip: 242/265 (91.3%).**

A type *round-trips* when a column of its own taxonomy examples profiles back to that type. Failures are grouped below; not all are bugs — many are types the 244-dim model cannot predict and that the Sharpen recovery guards only fire for on real column context (membership thresholds, anchored patterns), which a small synthetic example column need not satisfy.

## Baseline diff

- Regressions (were passing, now fail): **0**
- New unacknowledged fails: **0**
- Graduated (acknowledged gap now passes): **0**

## All non-round-tripping types

| type | profiled as |
| --- | --- |
| `container.array.list` | `representation.text.plain_text` |
| `container.array.semicolon_separated` | `representation.text.word` |
| `container.array.whitespace_separated` | `representation.text.plain_text` |
| `container.key_value.map` | `representation.text.word` |
| `container.object.csv` | `representation.text.word` |
| `container.object.struct` | `representation.text.word` |
| `container.object.union` | `geography.coordinate.latitude` |
| `container.object.variant` | `representation.text.plain_text` |
| `datetime.date.compact_dmy` | `representation.numeric.integer_number` |
| `datetime.date.compact_mdy` | `representation.identifier.numeric_code` |
| `datetime.date.ordinal` | `unknown` |
| `datetime.date.weekday_full_month` | `unknown` |
| `datetime.timestamp.rfc_2822_ordinal` | `unknown` |
| `geography.contact.calling_code` | `representation.text.plain_text` |
| `geography.format.geometry` | `representation.text.word` |
| `identity.person.username` | `representation.text.word` |
| `representation.discrete.ordinal` | `representation.text.word` |
| `representation.file.excel_format` | `representation.text.plain_text` |
| `representation.identifier.increment` | `representation.numeric.integer_number` |
| `representation.scientific.inchi` | `representation.text.plain_text` |
| `technology.development.calver` | `datetime.date.ymd_dot` |
| `technology.filesystem.filename` | `technology.internet.hostname` |
| `technology.identifier.tsid` | `technology.identifier.ulid` |
