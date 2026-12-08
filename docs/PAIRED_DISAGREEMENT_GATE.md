# Paired-disagreement gate

Read this before judging a retrained Sense model for promotion.

## Why it exists

The corpus-honest gate (`scripts/corpus_honest_gate.py`) scores a candidate's label moves against an oracle read from the shipped model's own corpus pass. A rule change moves a few hundred columns and that gate can judge it. A retrain moves tens of thousands of columns, most of them onto labels that oracle never confirmed, so a retrain fails it whatever its accuracy: in the record kept in July 2026, rule changes passed it 39 times of 43 and no retrain passed in four attempts. It stays the blocking relocation detector, but it cannot say whether a retrained model is better.

This gate asks the question a retrain raises: where the shipped model and the candidate give the same column different labels, which one is right?

## What it does

`scripts/paired_disagreement_gate.py` has four subcommands; `run` does the other three in order.

- **sample** joins the shipped model's predictions with the candidate's on `(file_path, column_name)` and keeps the columns where the labels differ. It groups them into strata by label move (shipped label to candidate label): the 12 largest moves get a stratum each and the rest share one. It allocates the sample (default 200 columns) with a floor of 5 per stratum and the rest in proportion to size, and draws each stratum in a seeded order. A column with no sample values cannot be judged, so the draw looks further down the stratum (up to four times its allocation, and at least 20 columns past it) to fill it, and the share of empty columns it saw is taken out of that stratum's weight. Each kept column carries a weight that reads the sample back as the population of judgeable disagreements. `--label-remap OLD=NEW` reads a retired label as its successor on both sides first, so a renamed label is not counted as a disagreement. Panel answers are tied to the sample's column ids: redrawing the same sample keeps them, so `run` resumes, and drawing a different one over them is refused unless `--fresh` discards them. Chained remaps resolve (`a=b` and `b=c` read `a` as `c`).
- **panel** shows each sampled column (header, up to 12 values, the two labels and the first paragraph of each label's taxonomy description) to a panel of judges. The panel is blind: the labels appear as 1 and 2 in a seeded random order and nothing says which model gave which. Each judge answers 1, 2, both or neither. A judge is any command that reads a prompt on stdin and writes JSON lines on stdout (`--panellist NAME=COMMAND`, repeatable); the default panel is three Claude models run headless (`claude -p --model opus|sonnet|haiku`). A judge's answers are appended to `panel/<name>.jsonl`, so an interrupted panel resumes where it stopped. A judge that times out or exits non-zero is reported with its error, and `panel` exits 1 while any column is unanswered; a judge that answered nothing is left off the report's panel.
- **report** takes the strict majority of the judges who answered each column (at least 2), and reports the candidate's win rate: candidate wins over candidate wins plus shipped wins, weighted to the population, with a 95% interval from a stratified bootstrap. Ties (both right), neither and split columns are counted and shown but left out of the rate. It writes `report.md`, `verdict.json` and `spot_check.tsv`.

## Every verdict is advisory

The report never promotes or blocks a model. It states whether the interval sits above 0.5 (candidate favoured), below it (shipped model favoured) or across it (no separation), and stamps the reading ADVISORY. A model is promoted only after the author has filled `author_verdict` in `spot_check.tsv` (20 columns by default, spread across outcomes); where the author disagrees with the panel, the panel's reading does not stand.

What it cannot see:

- columns where both models give the same wrong label, since it only looks at disagreements;
- a rare label's collapse, which a few hundred sampled columns cannot measure (the corpus-honest gate's job);
- a blind spot the judges share, which is what the author's spot-check is for.

## How to run it

Both prediction files must be composed (post-veto) corpus passes over the same files, with `file_path`, `column_name` and `sense_prediction`. The values file needs `file_path`, `column_name` and `sample_values_truncated`; the corpus pass's `eval/gittables/corpus_pass/columns.parquet` is the default.

```bash
python3 scripts/paired_disagreement_gate.py run \
  --out-dir output/paired-disagreement/<candidate> \
  --baseline <shipped model's corpus pass>.parquet \
  --candidate <candidate's corpus pass>.parquet \
  --files output/corpus-honest-gate/stratified_sample.files.txt \
  --label <candidate>
```

A run of 200 columns with the default panel is 30 headless calls (10 batches of 20 per judge). `make test-paired-gate` runs the unit tests and an end-to-end run on tiny inputs with a stub judge; it calls no model.

## Where it sits in the promotion order

For a model retrain, the gate runs after the external-data band and before the corpus-honest gate, alongside the gold-parity and relocation review a model swap already needs. It is advisory like the representative and external bands, and it adds one requirement of its own: the author's spot-check of its sheet before the swap.

## Dry run on a known pair

Taken on 2026-12-08 with the retired `sherlock-v19-relu-s42` as the shipped side and `m2v8m-s43`, the retrain that replaced it, as the candidate, both from their composed passes over the corpus-honest gate's stratified sample, 115 columns, the default three-judge panel, no label remap. It ran end to end: 345 answers, none missing, about 35 minutes of panel time.

- **Where the two disagree, the panel sided with m2v8m-s43 59.5% of the time (95% interval 47.9% to 70.4%): no separation.** Unweighted, 51 of 78 decided columns went to m2v8m-s43.
- The models disagree on 305,346 of 837,607 shared columns. That count mixes the model change with every rule shipped between the two passes, so it is not a clean model-only comparison; a real promotion run passes both models through the same engine.
- Outcomes: m2v8m-s43 51, v19 27, both right 22, neither 14, split 1. 77 of 115 columns were unanimous.
- Two strata show what the author's spot-check is for. `decimal_number -> year` went 9 to 0 for v19, but its columns are pandas index columns holding one or two values such as `1998.0`, where either label is defensible. `categorical -> word` went 5 to 2 for v19 because `categorical` was retired as a leaf in favour of `word`: the judges were scoring a vocabulary change, which is why `--label-remap` exists.

The output stays out of git because it names local dataset paths; rerun it with the command above.
