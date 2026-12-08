# Taxonomy examples round-trip report

Engine: `finetype profile` (isolated single-column, full Sense+Sharpen). Header: leaf-name. Rows/column: 20. Binary: `target/release/finetype` (finetype 0.6.69).

**Round-trip: 236/253 (93.3%).**

A type *round-trips* when a column of its own taxonomy examples profiles back to that type. Failures are grouped below; not all are bugs — many are types the 244-dim model cannot predict and that the Sharpen recovery guards only fire for on real column context (membership thresholds, anchored patterns), which a small synthetic example column need not satisfy.

## Baseline diff

- Regressions (were passing, now fail): **0**
- New unacknowledged fails: **0**
- Graduated (acknowledged gap now passes): **2**

### Graduated (rerun --update-baseline to lock)
- `datetime.date.short_ymd`
- `representation.text.word`

## All non-round-tripping types

| type | profiled as |
| --- | --- |
| `container.array.semicolon_separated` | `representation.text.word` |
| `container.array.whitespace_separated` | `representation.text.plain_text` |
| `container.object.csv` | `representation.text.word` |
| `datetime.date.compact_dmy` | `representation.numeric.integer_number` |
| `datetime.date.compact_mdy` | `representation.identifier.numeric_code` |
| `datetime.date.ordinal` | `representation.text.word` |
| `datetime.date.weekday_full_month` | `representation.text.word` |
| `datetime.timestamp.rfc_2822_ordinal` | `representation.text.word` |
| `geography.contact.calling_code` | `representation.text.plain_text` |
| `identity.person.username` | `representation.text.word` |
| `representation.discrete.ordinal` | `representation.text.word` |
| `representation.file.excel_format` | `representation.text.plain_text` |
| `representation.identifier.increment` | `representation.numeric.integer_number` |
| `representation.scientific.inchi` | `representation.text.plain_text` |
| `technology.development.calver` | `datetime.date.ymd_dot` |
| `technology.filesystem.filename` | `technology.internet.hostname` |
| `technology.identifier.tsid` | `technology.identifier.ulid` |
