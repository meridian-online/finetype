# The real-file loop

Read this before changing a rule or a value check to stop FineType giving a column a wrong type.

FineType's worst mistake on a real file is a wrong, specific type stated with confidence. Fixes for it are made in a loop: change one thing, score it, keep it or revert it. A list of known errors is easy to fix without helping any new file, so every change is scored twice: on an open set whose errors anyone may read, and on a held-out set whose errors nobody reads.

## Rules and value checks, not retraining

The project's general guidance prefers retraining to adding rules. The author ruled on 2027-01-01 that the fixes before launch go through rules and value checks instead, and that retraining is paused. A session working in this loop does not need to stop on that guidance or ask again. The reason is noise: three training seeds of the shipped recipe score 852, 887 and 889 of 1,038 on the gold corpus, a wider spread than the gains the loop is after, while two profiles by one binary give identical output. The retraining record is `docs/retrain-253-campaign.md`.

## Scoring

```bash
make eval-real-files                                         # the finetype on PATH
make eval-real-files FINETYPE=target/release/finetype        # a build under test
python3 eval/real_files/score.py --set open --errors         # list the open set's errors
```

It takes a few seconds and needs the GitTables files (`GITTABLES_DIR`, by default `~/datasets/gittables`). Any binary can be scored, a released one included: it runs in an empty directory with `FINETYPE_MODEL` unset, so it uses its own built-in model and types and not the checkout's.

An answer counts only if it is exactly the label. Each column lands in one of four outcomes:

| Outcome | Meaning |
|---|---|
| `right` | the answer is the label |
| `wrong_specific` | the answer is a specific type and is wrong |
| `mixed_generic` | label and answer are both generic, and differ |
| `missed_specific` | the label is specific and the answer is generic |

Generic means `word`, `plain_text`, `entity_name`, `categorical`, `alphanumeric_id`, `numeric_code`, `increment`, `integer_number`, `decimal_number` or `unknown`. Every other type is specific.

A column whose file is missing, or no longer has the bytes that were labelled, is reported as not measured and never as wrong. A file finetype fails on is reported as failed. Either way the command exits 1, since a partial run cannot show that no right answer was lost.

## The open set

`eval/real_files/open_baseline.tsv` pins 642 gold columns with their labels and the answers of the shipped 0.6.72 (model `m2v8m-s43`): 549 right, 37 wrong specific, 46 mixed generic, 10 missed specific. The command reproduces those counts and names every right answer a change loses.

These errors have been read, so this is the set fixes are learned from. It is a work list and a before-and-after count, not an accuracy figure: most gold labels were judged from about eight values, so a few of the 37 are the label's mistake. The labels are pinned on purpose. A gold label corrected later does not change this score, because a corrected label is not progress.

## The held-out set

358 labelled columns from 33 openly licensed files an ordinary person might open, on subjects such as transport, health, art, sport, food, retail and public spending, in English, French and German. Each file is cut to its first 20,000 rows and gives at most 12 columns, drawn at random. None of the sources is in the gold corpus or under `eval/datasets`.

The shipped 0.6.72 (model `m2v8m-s43`) scores 207 right, 43 wrong specific, 75 mixed generic and 33 missed specific. That is 58% right against 86% on the open set. The two are not directly comparable, since the labels were made differently, but the gap is why a gain on the open set alone is not enough.

The set lives outside every checkout, in `~/.local/share/finetype/held-out` (or `FINETYPE_HELD_OUT_DIR`), so that a session building a fix cannot come across its answers in a search. It exists only on the author's machine; elsewhere the command says it was not measured. The directory holds:

- `files/`, the CSVs, and `sources.json`, where each came from, its licence and where the licence is stated;
- `labels.tsv`, the labels;
- `shipped.tsv`, what the shipped version answered, for later runs to be compared with.

While the loop runs, do not open those files, do not profile them by hand, and do not write their columns, labels or answers anywhere. The scoring command prints counts only, even when it fails.

### How it was labelled

Three judges (an Opus, a Sonnet and a Haiku model) each labelled every column alone, from its header, its values and the file's other headers, before finetype was run on any of the files. They followed the conventions the gold corpus uses. Two matching votes make a label; a column with no majority is left out and counted.

A model from another maker, Gemini Decision 2, then labelled the 358 columns from the same input, without seeing the judges' labels or finetype's answers. It agreed on 332. A fresh Opus session settled the other 26 from the whole column in each file, without being told which label came from where or what finetype answers: 15 went to the judges, 10 to Gemini and 1 to neither, and it called 14 of the 26 close. That changed 11 labels, after the first score had been taken; the counts above use the settled labels.

Codex (GPT-6.3 Astra) and a Gemini 4 agent then each labelled all 358 blind from the same input. Both agree with the label on 329, one of the two on 25, and neither on 4. Counting all six sets of blind answers, no label outside the 26 is outvoted by another type. Three of the 26 are, and keep the label settled from the whole column, since the votes saw only a sample of it. This check changed no label.

No person has checked these labels. They rest on models agreeing, which can hide a mistake they share, and the session that settled the 26 is the same kind of model as one of the judges. Treat the counts as a before-and-after measure, not an accuracy figure.

Files added later follow the same order: check the licence, download, label blind, and only then score. Leave out any source already in the gold corpus or under `eval/datasets`.

## The rules of the loop

1. One change per round, aimed at a cause and not at a named column.
2. Read errors from the open set only.
3. Keep a change when all four hold, and otherwise revert it and record why:
   - the open set improves;
   - the held-out set improves;
   - none of the 549 right open columns is lost;
   - the corpus-honest gate that fits the change returns GO (see below).
4. If a change alters no held-out answer, that set says nothing about it. Read a sample of the columns it moves in the 33,000 files of the gate that fits it, and keep it only if most of those moves are right.
5. After three rounds with no held-out gain, stop and sort the remaining open errors by cause. Only then are the held-out misses opened, and from that day the set is no longer held out.
6. A corrected gold label is never counted as progress.

### Which corpus-honest gate fits

A GO counts only from a gate that can see the change. If a gate shows no column moving, find out whether it could have.

| Change | Gate |
|---|---|
| A Sharpen rule in code | `scripts/corpus_honest_gate_fast.sh`, with a binary built with the rule and one without |
| A validator in `labels/*.yaml` | A full `profile` pass for each side. `scripts/compact_ymd_gate.sh` does this, but as written it accepts only `labels/definitions_datetime.yaml`, so another file needs its check of the YAML changed first |
| The validation veto in code | A full `profile` pass for each side, with a binary built before the change and one after, scored by `scripts/corpus_honest_gate.py` |

The fast gate's GO means nothing for the last two. It never runs the veto, and both of its binaries read the same `labels/` directory from disk, so an edited validator gives two identical runs.

## Rounds so far

Right answers are cumulative over the rounds kept, from 549 open and 207 held out. "Moved" is how many of the 837,625 columns in the gate's sample changed type. The gate returned GO for every round except round 9.

| Round | Change | Open | Held out | Moved | Outcome |
|---|---|---|---|---|---|
| 1 | A web address carrying a query (`https://example.com/a?b=1`) no longer counts as a query string | 557 | 209 | 1,152 | Kept |
| 2 | Braces count as a JSON object only when empty or holding a colon, and a column of IDs in braces is `alphanumeric_id` | 558 | 209 | 216 | Kept: no held-out answer changed, and most of the moves are IDs in braces |
| 3 | A header naming a longitude decides a column whose values all fit a latitude | 559 | 209 | 46 | Kept: no held-out answer changed, and 43 of the 46 are longitudes (the other three are a spread or a rate of change, and were called latitudes before) |
| 4 | One number repeated down a column is not a year unless the header mentions time | +3 | -1 | 157 | Reverted: it lost a right held-out answer |
| 5 | A `street` header means a full address only when the values carry house numbers | 0 | 0 | 0 | Reverted: the open count did not improve |
| 6 | A header hint for words (`job`, `position`) does not rename a column of numbers | 560 | 209 | 47 | Kept: no held-out answer changed, and all 47 are columns of numbers |
| 7 | A column of web addresses the model calls a qualified name is `url` | 561 | 209 | 0 | Kept: no gate column moved, so it rests on the open set and on the address rule, which needs `scheme://` |
| 8 | A specific type stands only when the values support it: eleven checks, listed below | 572 | 211 | 4,143 | Kept: 9 wrong specific answers left on the open set, 39 on the held-out set |
| 9 | A number rounded to the thousand does not count as passing a check digit | +1 | 0 | 328 | Reverted: the gate returned NO-GO |
| 10 | A gender code needs more than one repeated digit, and a DNA sequence mostly A, C, G and T | 0 | 0 | 0 | Reverted: nothing moved |

What the reverted rounds leave for a later one:

- **Repeated years.** The model itself calls most of these columns years, so changing `numeric_year_detection` alone does little. The round relied on a list of header words for time, and the held-out loss shows that a genuine year column can sit under a header the list misses. Extending the list until the held-out count recovers would be fitting to that set.
- **Streets.** The round did turn `EAGLE WAY` from a full address into `geography.address.street_name`, but the label for that column is `plain_text`, as it is for another column of street names whose header is `street_name`. Whether those labels should be `street_name` is a question for the gold corpus.
- **Rounded numbers.** Company accounts in whole thousands (`119313000`) pass a mod-10 check digit one time in ten, so a short column of them can read as bank routing numbers, NPIs or UPCs. The moves read right, but the gate's lens counts those labels by shape and cannot see a check digit, so it reported a collapse in all three. A NO-GO blocks, and overriding it is the author's decision.

After round 8 the gold corpus scores 908 of 1,038, from 897 before round 7, and no right gold answer is lost.

Before round 7, the open errors were sorted by cause, as rule 5 asks. The held-out misses were not opened.

## What counts as support

The model can state a specific type with high confidence on values that could not be that type, so a confidence cut-off does not help. The checks of round 8, in `crates/finetype-model/src/column/support.rs`, ask for evidence in the values. A column without it falls back to the generic type its values fit: a plain number, `numeric_code`, `alphanumeric_id`, `word` or `plain_text`. They only demote, and need at least three values. They run after the header hints and guards; only the compact-date and username rules follow, and neither restores a refused label. They also run on a column with no header, which the hints and most guards skip; such a column has no header to keep a city or country the lists miss.

| Type | The label stands when |
|---|---|
| `full_address` | half the values hold a letter, and with it a number that is not a distance (`31 km NW of`, `5km NE of`) or parts set apart by commas; text in non-Latin scripts is not judged |
| `postal_code` | half the values fit some country's format, in capitals or not |
| `city` | a third of the distinct values are listed places or end in `市`, `縣` or `县`; one repeated value holds no digit; or the header says city, town or similar |
| `country` | half the distinct values are names of countries or short forms (`USA`), from `labels/sets/country_names.txt`, or the header says country |
| `region` | half the distinct values are listed places or end as regions do (`青森県`, `四川省`, `Томская область`); of two-letter codes, four in five are state codes; one repeated value is such a place or holds a word such as County; or the header says region, state, county or similar as a word of its own. Joined (`RegionName`) or in another language (`regione`) it keeps only one repeated value, because `regionId` and `Name_ClimateRegion` head columns that are not regions |
| `geohash` | nine in ten values keep to the geohash alphabet |
| `eu_vat` | half the values start with a member state's prefix |
| `full_name` | fewer than half the values are shaped like a species (`Escherichia coli`) |
| `blood_type` | some value has a sign, or is `AB`, or `O` appears beside another group |
| `month_name` | half the values hold a letter |
| `boolean.terms` | at most one value, beyond marks for a missing answer, is not a boolean word |

For three of these no list or format settles the question, so what counts is a judgement:

- **Addresses** need a number or commas, because a name of a place or a street has neither. An address written as a building name alone loses its type.
- **People's names** are only refused for the species shape. A column mixing people and businesses still reads as people.
- **Cities** may be kept by the header. The place list stops at towns of 15,000 people, and right city columns on the open set have between 8% and 100% of their values on it.

The header can keep a city, country or region, whose lists cannot hold every name, and never supplies support for the other eight types. Those lists are mostly English. Names in German, French, Spanish, Italian, Dutch, Polish, Russian, Japanese, Chinese, Korean and Arabic, and Hindi city names, count when they are among the few FineType generates samples with. Leaving scripts other than Latin unchecked was tried: of the 437 columns it kept in the gate's files, nearly all those read were fur colours, people's names or chat lines. The country check alters no answer on either set. It was kept on rule 4: a sample of the 1,233 columns it moves in the gate's files read as mostly right (`reported`, `strict`, `PDV 25%`), and a reader that draws a map from the first country column makes this label costly to get wrong.
