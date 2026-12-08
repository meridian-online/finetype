# Taxonomy examples round-trip — gap analysis

**Scope.** Every taxonomy type carries an `examples` array (surfaced by `finetype
taxonomy -o json-schema`). Those examples are meant to be *representative values*
of the type, so a column of them should classify back as that type. The harness
`scripts/test_taxonomy_examples.py` builds one isolated pure column per type and
runs the real `finetype profile` pipeline (full Sense + Sharpen — **not** `infer`,
which classifies a single value with no distribution and is deliberately weak; that
is why `finetype infer -i "#FF0000"` returns `integer_number` while a *column* of
hex values round-trips to `color_hex`).

**Headline.** 236/253 round-trip (93.3%) on v0.6.69 with each column headed by its
own leaf name, 17 acknowledged gaps (see the 2026-12-08 update). The July reading below,
241/249 on v0.6.47 (was 229/249 at first audit), counted seven types that only passed
with a layer no release build loads. In July the 8 that remained were the by-design
residuals + the deferred `excel_format` guard. Bucket D — the model-blind certainty
guards — is now 8-of-9 shipped (see the 2026-07-12 batch update below).

Adjudicated per-type against the taxonomy + guard code (workflow `wf_62d19fcb-004`,
21 agents). `profiled_as` = what a column of the type's own examples classifies as.

**Update (2026-12-08): the baseline is re-locked at 236/253 on v0.6.69, 17 acknowledged gaps.**
The precision defect the 2026-12-04 update recorded is fixed. A date or time type that no
value in a column parses as is now hard-vetoed whether or not the false-veto sweep measured
it, and the short-date rule keeps a day-first or month-first reading only when it parses
every `NN-NN-NN` value. So `representation.text.word` (now `word`, from `short_dmy`) and
`short_ymd` (now `short_ymd`, from `short_dmy`) round-trip. Four other gaps changed target
without passing. `semicolon_separated` and `rfc_2822_ordinal` moved from a wrong date label
to `word`, and `weekday_full_month` from a wrong date label to `unknown`.
`datetime.date.ordinal` moved from `word` to `unknown`. The last two go to `unknown` because
their examples parse under another date format, so the veto keeps the column `unknown`
rather than call it a word.

**Update (2026-12-04): the baseline was re-locked at 233/252 on v0.6.68, 19 acknowledged gaps.**
The July baseline (241/249) reported ten regressions and one unacknowledged fail against
the shipped binary. None of the ten is a change in what a user runs, so all eleven are now
acknowledged gaps rather than fixes:

- **Seven measured a layer no released binary had.** `semicolon_separated`,
  `compact_dmy`, `compact_mdy`, `datetime.date.ordinal`, `short_ymd`, `calling_code` and
  `representation.text.word` passed in July because `profile`, run from the repository
  root, loaded the cross-column attention layer from `models/sibling-context` whenever it
  was on disk. The release build never embedded it. The change that stopped inference
  loading it (#80) is where these seven flip. Checked both ways: the binary just before
  that change passes them with the layer on disk and fails all seven with it moved aside.
- **Four never passed with today's model files.** `container.object.csv`, `calver`,
  `tsid` and `filename` already fail when the commit that locked the July baseline is
  rebuilt and run with the current `models/m2v8m-s43` files. The recorded pass could not
  be reproduced.
- **No example is wrong.** Each failing example matches its type's definition (a calling
  code "may include +, may not"; `2024.02.09` is a valid calver and a valid dotted date),
  so changing examples would hide the gap, not close it. `filename -> hostname` is by
  design: `filename_recovery` excludes `hostname` as a source because `gov.md` and
  `readme.md` share a shape.
- **One gap is a real precision defect, recorded for follow-up (fixed 2026-12-08, see above):** a column of
  `hello, world, hello-world, test_123` is typed `datetime.date.short_dmy` while 0% of
  its values parse as that date (shown as an advisory low pass, not demoted).
  `short_ymd -> short_dmy` is the same class: half its values fail the day-first format.
- **One existing gap changed target:** `representation.discrete.ordinal` now lands on
  `representation.text.word` instead of `entity_name`. It still fails; only the wrong
  label moved.

`make test-examples` is not part of CI, which is how the baseline drifted for five months
unnoticed.

**Update (2026-07-12).** Two lines of follow-up landed:
- **`infer` fast-path extended** — 24 value-self-sufficient certainty leaves (emoji,
  uuid, jwt, wkt, aws_arn, iban, …) added to `deterministic_fast_path`, so single-value
  `infer` now resolves them deterministically instead of guessing (`infer -i "❤️"` →
  emoji). Profile round-trip is unaffected (fast-path is infer-only).
- **Weak-example bucket A actioned.** `long_full_month`'s day-first sample fixed → now
  round-trips (baseline 229→230). `weekday_full_month`'s sample was likewise corrected to
  month-first (the example was genuinely wrong), but it still lands on sibling
  `weekday_dmy_full` — a model sibling-confusion, not example-fixable, so it stays a gap.
  `increment`'s samples extended to 6 contiguous integers; it round-trips on real
  monotonic data (`1..10` → increment, 0.979) but the harness *cycles* samples to fill
  rows, which breaks monotonicity — so it remains a harness false-negative, not a taxonomy
  gap. Net acknowledged gaps: 20 → 19.
- **Bucket B real bugs fixed (3 of 4).** `identity.credential.password` orphan → real key
  `identity.person.password` (header_sharpen.rs); `street_name`/`street_suffix` headers no
  longer swallowed into `street_address` (bare-arm split); valid ISINs no longer mislabelled
  `isrc` — new `isin_checksum_recovery` guard uses the ISIN check digit (which the regex-only
  `ceded_leaf_recovery` can't see) to correct the shape-overlap misassertion. All three now
  round-trip (baseline 230→233). Gold no-regression confirmed (847/988 = 0.857; the touched
  labels are ~absent from gold, so efficacy rides round-trip + unit tests). The 4th (`inchi`→
  `plain_text`) is now moot at `infer` via the fast-path; the profile-side query_string
  overlap remains. Net acknowledged gaps: 19 → 16.
- **Bucket D certainty guards — 8 of 9 shipped.** `cusip`/`sedol`/`dea_number` (value-only
  check-digit recovery, mirror `isin_checksum_recovery`), `imei` (header-gated Luhn — a
  15-digit Amex card is Luhn-valid by construction, so the `imei` header token is the sole
  discriminator), `cpt` (header-gated, distinctive `cpt`/`procedure` token only — a generic
  `code` token would admit a 5-digit ZIP), `hs_code` (header-gated + median-length≥6 floor to
  reject 4-digit years; promotes from ANY source since the multi-dot form reads as `word`, not
  the numeric family), `unlocode` (value-only membership promote, the twin of the demote-only
  `unlocode_format_veto`), `color_rgb` (value-only anchored `rgb(`/`rgba(` prefix — bare triples
  stay ambiguous by design). Guards + unit tests in `guards.rs`/`substance.rs`, header helpers
  in `header_sharpen.rs`. Weak-sample fixes rode along: `imei` (2 of 3 samples were Luhn-invalid)
  and `dea_number` (2 of 3 failed the check digit) and `color_rgb` (2 of 4 were bare triples) had
  their `samples` corrected to genuinely valid, self-classifying values. The 9th, `excel_format`,
  is DEFERRED — its taxonomy pattern is permissive (any format-token string) and the FP surface
  (a column literally describing a date format) is fuzzy; the adversarial design agent could not
  land a precise spec. Net acknowledged gaps: 16 → 8.

---

## A. Weak examples — the example VALUES are wrong (fix `labels/definitions_*.yaml`)

These are the direct answer to "our examples don't match inference": the example
strings themselves are wrong or insufficient. A clean real column of the type
*would* round-trip. Cheapest, highest-signal fixes.

| type | profiled as | root cause | fix |
| --- | --- | --- | --- |
| `datetime.date.long_full_month` | `datetime.date.dmy_space_full` | declares `%B %d, %Y` but sample `"15 January 2024"` is `%d %B %Y` — **byte-identical to sibling `dmy_space_full`'s own sample** | replace with a month-first value e.g. `"June 1, 2000"` |
| `datetime.date.weekday_full_month` | `datetime.date.weekday_dmy_full` | declares `%A, %B %d, %Y` but sample `"Tuesday, 31 December 2019"` is the sibling `weekday_dmy_full`'s `%A, %d %B %Y` — 50% of the column is literally the sibling format | replace with `"Tuesday, December 31, 2019"` |
| `representation.identifier.increment` | `representation.numeric.integer_number` | only 3 samples (`1,2,3`); the `values_form_increment` veto needs ≥5 contiguous to confirm the run, so the label is not held | extend samples to `1,2,3,4,5,6` |

## B. Real bugs — the pipeline emits a wrong or non-existent label

| type | profiled as | root cause | fix |
| --- | --- | --- | --- |
| `identity.person.password` | `identity.credential.password` | **orphan label**: `header_sharpen.rs:662` returns `"identity.credential.password"`, which is not a taxonomy key (`finetype taxonomy identity.credential.password` → "unknown type"). A stale deprecated header-hint (decision 0042). | change the string to `"identity.person.password"` |
| `geography.address.street_name` | `geography.address.street_address` | `header_sharpen.rs` bare `h.contains("street")` arm swallows the `street_name` header before a more specific arm can fire | add `street`+`name`→`street_name` / `street`+`suffix`→`street_suffix` arms first, or gate the bare arm with `!name && !suffix` |
| `finance.securities.isin` | `identity.commerce.isrc` | `ceded_leaf_recovery` re-asserts ISRC over a valid 12-char ISIN (both fixed-width alnum); the ISIN Luhn is never consulted | checksum-gate the ISRC re-assertion on the value FAILING `checksum::isin`, or add ISIN as a competing checksum-gated recovery leaf |
| `representation.scientific.inchi` | `representation.text.plain_text` | `query_string`'s loose `key=value` validator matches `InChI=…` and trips the exactly-one-match ambiguity gate | add an anchored InChI guard (`^InChI=1S?/`, any source label) ahead of `ceded_leaf_recovery`, mirroring `s_expression_recovery` |

## C. Near-miss sibling — header-hint blind spot

| type | profiled as | root cause | fix |
| --- | --- | --- | --- |
| `datetime.timestamp.rfc_2822_ordinal` | `datetime.timestamp.rfc_2822` | values only match the ordinal validator, but the `header_sharpen.rs:625` rfc_2822 arm is ordinal-blind and the header prior overrides value recovery | before returning rfc_2822, `if h.contains("ordinal") { return rfc_2822_ordinal }` |

## D. Model-blind, no recovery guard — certainty-roadmap guard candidates (NOT bugs)

The 244-dim model does not (reliably) predict these leaves; the model lands on a
value-identical attractor (`word` / `numeric_code` / `alphanumeric_id` / `integer`)
and no Sharpen guard promotes it back. Each is a future guard (checksum / membership
/ anchored substance), gate-shipped per decision 0096 — not a quick fix. This bucket
IS the harvest list for the certainty roadmap.

**STATUS (2026-07-12): 8 of these 9 SHIPPED** (all but `excel_format`; see the batch
update above). The table below is the as-designed record; the shipped `hs_code` guard
promotes from any source (not just numeric) because its multi-dot form reads as `word`.

| type | profiled as | proposed guard |
| --- | --- | --- |
| `finance.securities.cusip` | `word` | header `cusip` + ≥90% `checksum::cusip` (mirror `isbn_header_recovery`) |
| `finance.securities.sedol` | `numeric_code` | ≥90% `^[B-DF-HJ-NP-TV-Z0-9]{6}[0-9]$` + `checksum::sedol` |
| `identity.medical.cpt` | `word` | header `cpt`/`procedure_code` + ≥90% `^\d{5}$|^\d{4}[FTU]$` (header-gated — bare 5-digit is the ZIP/numeric attractor) |
| `identity.medical.dea_number` | `alphanumeric_id` | header `dea` + ≥90% `checksum::dea` (examples are valid-checksum DEAs; model picks the alnum attractor, no promote guard) |
| `technology.code.imei` | `integer_number` | header `imei` + 15 digits + ≥90% Luhn |
| `geography.transportation.unlocode` | `word` | ≥90% `membership::unlocode` promote (the existing unlocode guard is demote-only; add the promote twin of `geo_subdivision_membership_promote`) |
| `geography.transportation.hs_code` | `word` | header hs/tariff/harmonized + ≥90% `is_hs_code_format` (header-gated to avoid decimal/year over-emission) |
| `representation.file.excel_format` | `plain_text` | anchored format-token signature (`#`/`0` placeholders, `0.00E+00`, `mm/dd/yyyy`, `h:mm:ss AM/PM`), ≥90% |
| `representation.format.color_rgb` | `word` | anchored `rgb(...)` prefix ≥90% (bare `255,0,0` / `(128,128,128)` stay genuinely ambiguous — also weak examples) |

## E. Expected / by-design — no action

| type | profiled as | why it is fine |
| --- | --- | --- |
| `container.array.whitespace_separated` | `representation.text.plain_text` | validator `^[^\s]+(\s+[^\s]+)*$` matches nearly all prose — not structurally exclusive; deliberately excluded from `CEDED_RECOVERY_LEAVES` |
| `identity.person.username` | `representation.text.word` | residual; `john.smith`/`user_123` are genuinely indistinguishable from `word` without context |
| `representation.discrete.ordinal` | `representation.text.entity_name` | documented residual category — cannot be a flat-softmax class (memory `categorical-is-a-residual-category`) |

---

## Note: run against the CURRENT build

The `finetype` on `$PATH` can lag the working tree. This audit initially ran against
a v0.6.41 PATH install and spuriously failed `sql_minutes`/`iso_minutes` (leaves + guards
added in v0.6.46/47). The harness now defaults to `target/release/finetype` and prints
the binary version; always confirm it reads the version you intend.
