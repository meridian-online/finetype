# The 80 gold columns where six models agree and gold disagrees

Six models scored on the gold corpus (three seeds of the shipped recipe, three of the paused retrain's last candidate) give the same answer on 80 of the 1,038 columns, and it is not gold's. This review asks who is right. **Mostly gold is: 38 are FineType's errors, 17 are the scoring harness's, 9 are gold's, and on 16 either label can be defended.**

One row per column, with its verdict and reason, is in `unanimous_against_gold_2027-01-01.tsv` beside this file. No gold label has been changed. 12 changes are proposed below and wait for the author.

| Verdict | Columns | What it means |
|---|---|---|
| `finetype_wrong` | 38 | gold's label stands |
| `harness` | 17 | finetype gives gold's answer once it is asked properly |
| `either` | 16 | a careful reader could choose gold's label or the models' |
| `gold_wrong` | 9 | gold's label should change; on 7 of them the models are wrong too, though on one (`record_status`) finetype is right on the whole file |

## How each column was judged

- Three judges (an Opus, a Sonnet and a Haiku model) each labelled every column alone against the whole taxonomy. They were not shown gold's label, the models' answer, or that the two differ.
- They saw the header, the sibling headers and statistics of the whole column for the 42 columns whose file is on disk. For the other 38 they saw the cached sample, usually eight values, so those verdicts are weaker.
- A label two judges chose was taken, except on 15 contested columns that the reviewing session settled from the data. On 8 of those it overrode two judges: `3187480517`, `3110054519`, `uniqueid`, `category`, `ipni_id`, `keywords`, `PA` and the StockSharp documentation column. Every answer was written down before gold was seen.
- Another label counted as acceptable if two judges named it. On the 15 columns the session settled, its own list replaces that test. Gold stands when its label is the answer or is acceptable and the models' is not. `conversation_no` stands that way: all three judges chose `numeric_code`, but two accepted gold's `integer_number`. None accepted it for `job__`, so that one is proposed. The table's `judges_also_accepted`, `settled_by` and `acceptable_labels` columns show what each verdict rests on.
- On 5 of those 15 the session's list leaves out a label that two or more judges accepted. The session's reasons:
  - `3187480517` and `3110054519`: two and three judges accepted gold's `integer_number`. The value matches the timestamp beside it to the second, so the exact type is known.
  - `house__`: two accepted `integer_number`, but house numbers name a building and do not count anything. Neither pattern accepts the 21% that are hyphenated.
  - `keywords`: two accepted `entity_name`, but many cells are airport codes or notes.
  - `href` (IT000003): two accepted `query_string`, but each value is a path followed by a query.
- It went the other way on two: `category` and `ipni_id` are `either` only because the session accepted a label that one judge named.
- With the judges' lists in place of the session's, `house__`, `keywords` and that `href` become `either`, and `category` and `ipni_id` become `finetype_wrong`. The totals would be 37 and 17 instead of 38 and 16. Gold's `integer_number` would also be acceptable on the two epoch columns, so those two proposals rest on the session's choice.
- After gold was seen, 9 verdicts were set by evidence other than the blind answer. 7 readable columns went to `harness` because the shipped build gives gold's label on the whole file. `PA` went to `finetype_wrong` because one repeated value is too thin to change gold. `uniqueid` went to `either` because the author had already ruled on the same evidence: neither identifier pattern accepts its values.

The judges and the reviewing session are models from one maker and can share a mistake. No person has checked these verdicts.

## How the harness misleads on 17 columns

The steps of `scripts/score_gold_anchor.py predict` were repeated on these 17 columns with the released 0.6.72, keeping every column name finetype returned.

- **A header that is a number (10 columns): a bug.** These tables have no header row, so the column "name" is a value such as `145.07`. finetype reads that row as data and names the column `column0`. The harness looks up the original name, finds nothing and records a blank. In all 10 the answer under `column0` is gold's label, so the gold score is 10 columns too low. This is why the models appeared to give no answer.
- **Eight cached values that misrepresent the column (1 column, `confirmed`): a known cost of the design.** The eight are all 0 or 1, and the whole column holds 28 distinct counts.
- **The first 100 rows of a vendored file (6 columns): an open question.** On the four New York date columns those rows are recent slash dates, while the whole column is 83% ISO. The first 100 values of `airport_id` and `PrevGlobalRank` look like a counter, and the whole columns have gaps. The same cap is behind the models' answer on `record_status`, whose first 100 rows all hold one value.

None of this is changed here:

- **The bug:** fixing it moves the published gold score.
- **The eight values:** deliberate. Gold was judged from them, and feeding whole columns lowered the score from 0.785 to 0.707 when it was measured on 2026-06-17 (see the top of `scripts/score_gold_anchor.py`).
- **The 100-row cap:** that reason does not cover it. The four date labels were corrected in July 2026 from the whole column, so the harness scores them on rows that do not show what the label was based on. Rows drawn from the whole file would be a fairer sample; the author has yet to decide.

## Proposed gold changes, for the author to ratify

| Column | Gold now | Proposed | Why |
|---|---|---|---|
| `street_name` (NYC permits) | `plain_text` | `street_name` | street names under a street header |
| `street` (UK price paid) | `plain_text` | `street_name` | the same |
| `continent` (OurAirports) | `word` | `continent` | all seven continent codes; gold was a default set without values |
| `symbol` (GNL) | `word` | `ticker` | labelled before the ticker type existed |
| `3187480517` | `integer_number` | `unix_seconds` | equals the sibling timestamp to the second; the session's choice, two judges said `numeric_code` |
| `3110054519` | `integer_number` | `unix_seconds` | the same |
| `transaction_id` (UK price paid) | `alphanumeric_id` | `uuid` | UUIDs in curly braces, which the `uuid` pattern refuses today |
| `job__` (NYC permits) | `integer_number` | `numeric_code` | **reopens an author ruling**: nine-digit numbers that name a filing |
| `1001` | `integer_number` | `numeric_code` | EDIFACT code-list entries |
| `neighborhoods_analysis_boundaries` (SF) | `plain_text` | `entity_name` | **reopens an author ruling**: neighbourhood names, not free text; the nearest type, not an exact one |
| `gis_nta_name` (NYC permits) | `plain_text` | `entity_name` | neighbourhood names, as above; not an author ruling |
| `record_status` (UK price paid) | `numeric_code` | `word` | **reopens an author ruling**: letters only, and `numeric_code` accepts digits only |

The first seven rest on the values. The other five turn on how the generic types are meant to divide. If all 12 are accepted, the harness answers on `street_name` and `continent` become right. The three headerless columns, blank today, would stay wrong after the lookup is fixed.

Two more `symbol` columns outside the 80 (`DDOG.parquet`, `FTS.parquet`) are also labelled `word` and have the same fault if `GNL` does.

Accepted changes do not count as progress on the real-file score, whose labels are pinned (`docs/REAL_FILE_LOOP.md`).

## What the 38 errors have in common

22 of them fall into five groups:

| Columns | What finetype does |
|---|---|
| 7 | calls a link `query_string` because it contains `?`; five are full https addresses |
| 5 | calls digits that name something `integer_number` |
| 4 | calls a count `binary` because the values seen are 0 and 1 |
| 3 | calls an object's `state` (static or dynamic) a `region` |
| 3 | calls Unix seconds stored with a trailing `.0` `decimal_number` |

The `numeric_code` against `integer_number` columns are one question, not many. Eight have the same kind of evidence; four are `finetype_wrong` and four `either` only because more judges named `integer_number` as acceptable on the second four. Read those eight together.
