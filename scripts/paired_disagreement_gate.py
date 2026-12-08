#!/usr/bin/env python3
"""Paired-disagreement gate: judge a retrained model against the shipped one on
the columns where the two disagree.

WHY THIS EXISTS
    The corpus-honest gate scores a candidate's label moves against an oracle read
    from the shipped model's own pass. A rule change moves a few hundred columns
    and passes it; a retrain moves tens of thousands, most of them onto labels the
    oracle never confirmed, and fails it whatever its accuracy. That gate stays the
    relocation detector. This one answers the question a retrain actually raises:
    where the two models give the same column different labels, which one is right?

WHAT IT DOES
    sample  Joins the shipped model's predictions with the candidate's on
            (file_path, column_name), keeps the columns where the labels differ,
            groups them into strata by transition (shipped label -> candidate
            label; the largest transitions each get a stratum and the rest are
            pooled), and draws a seeded sample from every stratum. Each sampled
            column carries a weight (stratum size / stratum sample size) so the
            sample reads back as the whole disagreement population.
    panel   Shows each sampled column (header, sample values, the two labels with
            their taxonomy descriptions) to a panel of judges. The panel is blind:
            the labels appear as "1" and "2" in a seeded random order, and nothing
            says which model gave which. Each judge answers 1, 2, both or neither.
            A judge is any command that reads a prompt on stdin and writes JSON
            lines on stdout; the default panel is three Claude models run headless.
    report  Takes the panel's majority per column and reports the candidate's win
            rate (candidate wins / (candidate wins + shipped wins)), weighted to the
            disagreement population, with a stratified bootstrap 95% interval, plus
            the ties, neither and split counts it leaves out. It writes a spot-check
            sheet for the author.
    run     sample, panel and report in one go.

EVERY VERDICT IS ADVISORY
    The report never promotes or blocks a model. It says whether the interval
    separates from 0.5 and stamps the reading ADVISORY; a model is promoted only
    after the author has gone through the spot-check sheet themselves. A panel of
    language models can share a blind spot, and a sample of a few hundred columns
    out of hundreds of thousands cannot see a rare label's collapse, which is why
    the corpus-honest gate keeps its blocking role alongside this one.

INPUTS
    --baseline / --candidate   Parquet with file_path, column_name and a label
                               column (default sense_prediction): the composed,
                               post-veto label from a corpus pass. Compare like
                               with like: both passes on the same files, both
                               composed.
    --values                   Parquet with file_path, column_name and
                               sample_values_truncated (values joined by U+2502),
                               such as eval/gittables/corpus_pass/columns.parquet.
                               Sampled columns with no values are dropped and
                               counted in the report.

Needs the duckdb CLI on PATH. Standard library only otherwise (plus PyYAML for
label descriptions, which degrades to bare label names if absent).
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import io
import json
import math
import os
import random
import re
import shlex
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DEFAULT_VALUES = REPO / "eval/gittables/corpus_pass/columns.parquet"
VALUE_SEP = "│"
CHOICES = ("1", "2", "both", "neither")
OUTCOMES = ("candidate", "baseline", "tie", "neither", "split")
DEFAULT_PANEL = [
    "opus=claude -p --model opus --output-format text",
    "sonnet=claude -p --model sonnet --output-format text",
    "haiku=claude -p --model haiku --output-format text",
]
ADVISORY = ("ADVISORY: this reading never promotes or blocks a model on its own. "
            "Promotion needs the author's own pass over spot_check.tsv, and the "
            "corpus-honest gate keeps its blocking role.")


# ── duckdb ──────────────────────────────────────────────────────────────────

def duck_rows(sql: str) -> list[dict]:
    """Run SQL through the duckdb CLI and return rows as dicts (CSV with header)."""
    # Agent mode (set when AI_AGENT is in the environment) changes the CLI's
    # output; run without it so -csv means plain CSV.
    env = {k: v for k, v in os.environ.items() if k != "AI_AGENT"}
    r = subprocess.run(["duckdb", "-csv", "-c", sql], capture_output=True, text=True, env=env)
    if r.returncode != 0:
        sys.stderr.write(r.stderr)
        raise SystemExit(f"duckdb failed (exit {r.returncode})")
    return list(csv.DictReader(io.StringIO(r.stdout)))


def sq(s: str) -> str:
    return "'" + str(s).replace("'", "''") + "'"


# ── sampling ────────────────────────────────────────────────────────────────

def stable_key(seed: int, *parts: str) -> str:
    h = hashlib.sha256(str(seed).encode())
    for p in parts:
        h.update(b"\x00" + p.encode())
    return h.hexdigest()


def assign_strata(transition_counts: Counter, top: int) -> dict[str, str]:
    """Map each transition to a stratum: the `top` largest keep their own, the rest pool."""
    ranked = sorted(transition_counts.items(), key=lambda kv: (-kv[1], kv[0]))
    keep = {t for t, _ in ranked[:top]}
    return {t: (t if t in keep else "other") for t in transition_counts}


def allocate(sizes: dict[str, int], n: int, min_per: int) -> dict[str, int]:
    """Split a total sample of n across strata: min_per each (capped at the stratum's
    size), the rest in proportion to size by largest remainder, never above size."""
    alloc = {h: min(min_per, N) for h, N in sizes.items()}
    left = n - sum(alloc.values())
    while left > 0:
        room = {h: sizes[h] - alloc[h] for h in sizes if sizes[h] > alloc[h]}
        if not room:
            break
        total = sum(sizes[h] for h in room)
        quotas = {h: left * sizes[h] / total for h in room}
        give = {h: min(room[h], int(math.floor(q))) for h, q in quotas.items()}
        given = sum(give.values())
        if given < left:
            order = sorted(room, key=lambda h: (-(quotas[h] - math.floor(quotas[h])), h))
            for h in order:
                if given >= left:
                    break
                if give[h] < room[h]:
                    give[h] += 1
                    given += 1
        if given == 0:
            break
        for h, g in give.items():
            alloc[h] += g
        left -= given
    return alloc


def order_pools(rows: list[dict], strata: dict[str, str], seed: int) -> dict[str, list[dict]]:
    """Each stratum's rows in a seeded order: the draw takes from the front."""
    by_stratum: dict[str, list[dict]] = defaultdict(list)
    for r in rows:
        by_stratum[strata[r["transition"]]].append(r)
    return {h: sorted(v, key=lambda r: stable_key(seed, r["file_path"], r["column_name"]))
            for h, v in by_stratum.items()}


def lookahead(pools: dict[str, list[dict]], alloc: dict[str, int]) -> dict[str, list[dict]]:
    """The front of each allocated stratum's seeded order that the draw may use: up to
    4x its allocation (at least 20 more), so empty columns can be passed over."""
    return {h: pools[h][:min(len(pools[h]), max(4 * alloc[h], alloc[h] + 20))]
            for h in pools if alloc.get(h, 0) > 0}


def pick(looked: dict[str, list[dict]], sizes: dict[str, int], alloc: dict[str, int],
         values: dict[tuple[str, str], list[str]], seed: int) -> tuple[list[dict], dict]:
    """Keep the first `alloc` columns with values in each stratum's seeded order.

    A column with no values cannot be judged; the share of looked-at columns that
    had none is taken out of the stratum's weight, so each kept column's weight
    reads the sample back as the stratum's judgeable columns. Slot order (which
    label shows as 1) is drawn from a seeded generator."""
    rng = random.Random(seed)
    kept, stats = [], {}
    for h in sorted(looked):
        valued = [(r, values[(r["file_path"], r["column_name"])]) for r in looked[h]
                  if values.get((r["file_path"], r["column_name"]))]
        share = len(valued) / len(looked[h])
        take = valued[:alloc[h]]
        stats[h] = {"population": sizes[h], "allocated": alloc[h], "kept": len(take),
                    "est_with_values": round(sizes[h] * share)}
        for r, v in take:
            swap = rng.random() < 0.5
            kept.append({
                "id": f"c{len(kept):05d}",
                "file_path": r["file_path"], "column_name": r["column_name"],
                "baseline_label": r["baseline_label"], "candidate_label": r["candidate_label"],
                "stratum": h, "weight": sizes[h] * share / len(take), "values": v,
                "label_1": r["candidate_label"] if swap else r["baseline_label"],
                "label_2": r["baseline_label"] if swap else r["candidate_label"],
            })
    for h in sizes:
        stats.setdefault(h, {"population": sizes[h], "allocated": 0, "kept": 0,
                             "est_with_values": None})
    return kept, stats


def excluded(stats: dict) -> tuple[int, int]:
    """(estimated empty columns in sampled strata, columns in strata with nothing kept).
    The two never overlap: a stratum with nothing kept counts only in the second."""
    no_values = sum(s["population"] - s["est_with_values"] for s in stats.values()
                    if s["kept"] > 0)
    unrepresented = sum(s["population"] for s in stats.values() if s["kept"] == 0)
    return no_values, unrepresented


def parse_values(raw: str | None, max_values: int, max_chars: int) -> list[str]:
    if not raw:
        return []
    vals = [v.strip() for v in raw.split(VALUE_SEP)]
    vals = [v for v in vals if v]
    return [v if len(v) <= max_chars else v[:max_chars] + "…" for v in vals[:max_values]]


def parse_remap(pairs: list[str] | None) -> dict[str, str]:
    """OLD=NEW pairs, with chains resolved (a=b and b=c both read a as c) so the
    result does not depend on flag order. A cycle is refused."""
    raw = {}
    for pair in pairs or []:
        old, _, new = pair.partition("=")
        if not old or not new:
            raise SystemExit(f"--label-remap expects OLD=NEW, got {pair!r}")
        raw[old] = new
    out = {}
    for old in raw:
        seen, cur = {old}, raw[old]
        while cur in raw:
            if cur in seen:
                raise SystemExit(f"--label-remap has a cycle through {cur!r}")
            seen.add(cur)
            cur = raw[cur]
        out[old] = cur
    return out


def remap_sql(col: str, remap: dict[str, str]) -> str:
    """The label column with each retired label read as its successor, so a
    renamed label is not counted as a disagreement."""
    if not remap:
        return col
    whens = " ".join(f"WHEN {sq(o)} THEN {sq(n)}" for o, n in remap.items())
    return f"CASE {col} {whens} ELSE {col} END"


def cmd_sample(args) -> int:
    out = args.out_dir
    out.mkdir(parents=True, exist_ok=True)
    lc = args.label_column
    files_filter = ""
    if args.files:
        files_filter = (f"WHERE file_path IN (SELECT column0 FROM "
                        f"read_csv({sq(args.files.as_posix())}, header=false))")
    remap = parse_remap(args.label_remap)
    base_sql = f"""
WITH b AS (SELECT file_path, column_name, {remap_sql(lc, remap)} AS lb
           FROM read_parquet({sq(args.baseline.as_posix())}) {files_filter}),
     c AS (SELECT file_path, column_name, {remap_sql(lc, remap)} AS lc
           FROM read_parquet({sq(args.candidate.as_posix())}) {files_filter}),
     j AS (SELECT * FROM b JOIN c USING (file_path, column_name))"""
    tot = duck_rows(base_sql + """
SELECT COUNT(*) AS joined,
       COUNT(*) FILTER (WHERE lb IS DISTINCT FROM lc) AS disagree FROM j;""")[0]
    rows = duck_rows(base_sql + """
SELECT file_path, column_name, coalesce(lb, 'NULL') AS baseline_label,
       coalesce(lc, 'NULL') AS candidate_label
FROM j WHERE lb IS DISTINCT FROM lc;""")
    for r in rows:
        r["transition"] = f"{r['baseline_label']} -> {r['candidate_label']}"
    trans = Counter(r["transition"] for r in rows)
    strata = assign_strata(trans, args.top_strata)

    pools = order_pools(rows, strata, args.seed)
    sizes = {h: len(v) for h, v in pools.items()}
    alloc = allocate(sizes, args.n, args.min_per_stratum)
    looked = lookahead(pools, alloc)
    raw = {}
    keys = [(r["file_path"], r["column_name"]) for v in looked.values() for r in v]
    for i in range(0, len(keys), 2000):
        chunk = ",".join(f"({sq(f)},{sq(c)})" for f, c in keys[i:i + 2000])
        for v in duck_rows(f"""
WITH k(file_path, column_name) AS (VALUES {chunk})
SELECT v.file_path, v.column_name, v.sample_values_truncated AS vals
FROM read_parquet({sq(args.values.as_posix())}) v JOIN k USING (file_path, column_name);"""):
            raw[(v["file_path"], v["column_name"])] = v["vals"]
    values = {k: parse_values(v, args.max_values, args.max_value_chars) for k, v in raw.items()}
    kept, stats = pick(looked, sizes, alloc, values, args.seed)
    no_values, unrepresented = excluded(stats)
    text = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in kept)
    # Panel answers are tied to sample ids, which are positions in sample.jsonl.
    # Redrawing the same sample keeps them (so `run` resumes); a different sample
    # under old answers would hand each vote to another column, so it is refused
    # unless told to start over.
    answered = [p for p in (out / "panel").glob("*.jsonl") if p.stat().st_size > 0]
    prev = (out / "sample.jsonl").read_text() if (out / "sample.jsonl").exists() else None
    if answered and prev != text:
        if not args.fresh:
            print(f"error: {out}/panel holds answers for a different sample "
                  f"({', '.join(p.stem for p in answered)}). Pass --fresh to discard them "
                  f"and use the new sample.", file=sys.stderr)
            return 2
        for p in answered:
            p.unlink()
    (out / "sample.jsonl").write_text(text)
    pop = {
        "baseline": str(args.baseline), "candidate": str(args.candidate),
        "values": str(args.values), "files": str(args.files) if args.files else None,
        "label_column": lc, "label_remap": remap, "seed": args.seed,
        "joined_columns": int(tot["joined"]), "disagreeing_columns": int(tot["disagree"]),
        "distinct_transitions": len(trans),
        "strata": {h: stats[h] for h in sorted(sizes, key=lambda h: -sizes[h])},
        "est_no_values": no_values, "unrepresented": unrepresented, "kept": len(kept),
    }
    (out / "population.json").write_text(json.dumps(pop, indent=1) + "\n")
    print(f"joined {pop['joined_columns']:,} columns, {pop['disagreeing_columns']:,} disagree "
          f"across {len(trans):,} transitions; sampled {len(kept)} "
          f"from {len(sizes)} strata (an estimated {no_values:,} disagreeing columns have no values; "
          f"{unrepresented:,} sit in strata with nothing sampled) -> {out}/sample.jsonl")
    return 0


# ── panel ───────────────────────────────────────────────────────────────────

def load_descriptions(labels_dir: Path) -> dict[str, str]:
    """First paragraph of each taxonomy type's description (its plain reader sentence)."""
    try:
        import yaml
    except ImportError:
        return {}
    out = {}
    for p in sorted(labels_dir.glob("definitions_*.yaml")):
        data = yaml.safe_load(p.read_text()) or {}
        for key, d in data.items():
            if isinstance(d, dict) and d.get("description"):
                para = str(d["description"]).strip().split("\n\n")[0]
                out[key] = " ".join(para.split())
    return out


def describe(label: str, desc: dict[str, str]) -> str:
    if label == "unknown":
        return "No type asserted: the engine abstains for this column."
    return desc.get(label, "(no description in the live taxonomy)")


PROMPT_HEAD = """You are checking how a data-typing tool labelled columns of real tables.
For each column below you get its header, some of its values, and two possible type
labels, 1 and 2, each with a description. Decide which label is right for the column
as a whole.

Answer for every column with exactly one of:
  "1"       label 1 is right and label 2 is not
  "2"       label 2 is right and label 1 is not
  "both"    both labels are right, or equally defensible
  "neither" neither label fits the column

Judge from the values first and the header second. Reply with JSON lines only, one per
column, nothing else: {"id": "<id>", "choice": "<1|2|both|neither>"}
"""


def build_prompt(batch: list[dict], desc: dict[str, str]) -> str:
    parts = [PROMPT_HEAD]
    for r in batch:
        vals = "\n".join(f"    - {v}" for v in r["values"])
        parts.append(
            f"\nid: {r['id']}\nheader: {r['column_name']}\nvalues:\n{vals}\n"
            f"label 1: {r['label_1']}: {describe(r['label_1'], desc)}\n"
            f"label 2: {r['label_2']}: {describe(r['label_2'], desc)}\n")
    return "".join(parts)


JSON_OBJ = re.compile(r"\{[^{}]*\}")


def parse_verdicts(text: str, ids: set[str]) -> dict[str, str]:
    """Pull {"id","choice"} objects out of a judge's reply, ignoring anything else."""
    got = {}
    for m in JSON_OBJ.finditer(text):
        try:
            o = json.loads(m.group(0))
        except json.JSONDecodeError:
            continue
        cid, ch = str(o.get("id", "")), str(o.get("choice", "")).strip().lower()
        if cid in ids and ch in CHOICES and cid not in got:
            got[cid] = ch
    return got


def parse_panellist(spec: str) -> tuple[str, list[str]]:
    name, sep, cmd = spec.partition("=")
    if not sep or not name or not cmd.strip():
        raise SystemExit(f"--panellist expects NAME=COMMAND, got {spec!r}")
    return name.strip(), shlex.split(cmd)


def run_judge(cmd: list[str], prompt: str, timeout: int) -> tuple[str, str | None]:
    """(stdout, error). A judge that times out, cannot start or exits non-zero
    returns an error naming why, never an empty answer that looks like silence."""
    try:
        r = subprocess.run(cmd, input=prompt, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return "", f"timed out after {timeout}s"
    except OSError as e:
        return "", f"could not start: {e}"
    if r.returncode != 0:
        return "", f"exit {r.returncode}: {r.stderr.strip()[-500:]}"
    return r.stdout, None


def cmd_panel(args) -> int:
    out = args.out_dir
    sample = [json.loads(l) for l in open(out / "sample.jsonl")]
    desc = load_descriptions(args.labels_dir)
    specs = args.panellist or DEFAULT_PANEL
    (out / "panel").mkdir(exist_ok=True)
    short = {}
    for spec in specs:
        name, cmd = parse_panellist(spec)
        path = out / "panel" / f"{name}.jsonl"
        done = {}
        if path.exists():  # resume: keep what this judge already answered
            done = {o["id"]: o["choice"] for o in map(json.loads, open(path))}
        todo = [r for r in sample if r["id"] not in done]
        for i in range(0, len(todo), args.batch_size):
            batch = todo[i:i + args.batch_size]
            got = {}
            for _ in range(1 + args.retries):
                want = [r for r in batch if r["id"] not in got]
                if not want:
                    break
                text, err = run_judge(cmd, build_prompt(want, desc), args.timeout)
                if err:
                    print(f"  {name}: judge failed: {err}", file=sys.stderr)
                got.update(parse_verdicts(text, {r["id"] for r in want}))
            if got:
                with open(path, "a") as f:
                    for cid in sorted(got):
                        f.write(json.dumps({"id": cid, "choice": got[cid]}) + "\n")
            print(f"  {name}: batch {i // args.batch_size + 1}: {len(got)}/{len(batch)} answered",
                  file=sys.stderr)
            done.update(got)
        if len(done) < len(sample):
            short[name] = len(sample) - len(done)
    if short:
        print("error: judges left columns unanswered: "
              + ", ".join(f"{n} {k}" for n, k in short.items())
              + ". Re-run `panel` to retry them; `report` counts only the answers given.",
              file=sys.stderr)
        return 1
    return 0


# ── report ──────────────────────────────────────────────────────────────────

def majority(choices: list[str]) -> str:
    """Strict majority of the judges who answered; anything less is a split."""
    if not choices:
        return "split"
    top, k = Counter(choices).most_common(1)[0]
    return top if k * 2 > len(choices) else "split"


def outcome(row: dict, choice: str) -> str:
    if choice in ("1", "2"):
        picked = row["label_1"] if choice == "1" else row["label_2"]
        return "candidate" if picked == row["candidate_label"] else "baseline"
    return {"both": "tie", "neither": "neither"}.get(choice, "split")


def unblind(row: dict, choice: str) -> str:
    """A judge's slot answer as the model it sided with, for the author's sheet."""
    o = outcome(row, choice)
    return {"baseline": "shipped", "tie": "both"}.get(o, o)


def win_rate(rows: list[dict]) -> float | None:
    """Weighted candidate wins / (candidate wins + baseline wins)."""
    c = sum(r["weight"] for r in rows if r["outcome"] == "candidate")
    b = sum(r["weight"] for r in rows if r["outcome"] == "baseline")
    return c / (c + b) if c + b > 0 else None


def bootstrap_ci(rows: list[dict], reps: int, seed: int) -> tuple[float, float] | None:
    """Stratified bootstrap: resample columns within each stratum, keep their weights."""
    by = defaultdict(list)
    for r in rows:
        by[r["stratum"]].append(r)
    rng = random.Random(seed)
    est = []
    for _ in range(reps):
        res = []
        for grp in by.values():
            res.extend(rng.choice(grp) for _ in grp)
        w = win_rate(res)
        if w is not None:
            est.append(w)
    if len(est) < reps * 0.5:
        return None
    est.sort()
    return est[int(0.025 * (len(est) - 1))], est[int(0.975 * (len(est) - 1))]


def wilson(k: int, n: int, z: float = 1.96) -> tuple[float, float] | None:
    if n == 0:
        return None
    p = k / n
    d = 1 + z * z / n
    c = (p + z * z / (2 * n)) / d
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return c - h, c + h


def reading(ci) -> str:
    if ci is None:
        return "no reading: too few decided columns"
    lo, hi = ci
    if lo > 0.5:
        return "candidate favoured on the disagreements (interval above 0.5)"
    if hi < 0.5:
        return "shipped model favoured on the disagreements (interval below 0.5)"
    return "no separation (interval spans 0.5)"


def spot_pick(rows: list[dict], k: int, seed: int) -> list[dict]:
    """Up to k columns for the author, spread across outcomes then strata."""
    rng = random.Random(seed)
    by = defaultdict(list)
    for r in rows:
        by[r["outcome"]].append(r)
    for v in by.values():
        rng.shuffle(v)
    picked, i = [], 0
    while len(picked) < k and any(i < len(v) for v in by.values()):
        for o in OUTCOMES:
            if i < len(by[o]) and len(picked) < k:
                picked.append(by[o][i])
        i += 1
    return picked


def fmt(x, pct=True):
    if x is None:
        return "n/a"
    return f"{x:.1%}" if pct else f"{x:.3f}"


def cmd_report(args) -> int:
    out = args.out_dir
    pop = json.loads((out / "population.json").read_text())
    sample = [json.loads(l) for l in open(out / "sample.jsonl")]
    votes: dict[str, dict[str, str]] = defaultdict(dict)
    ids = {r["id"] for r in sample}
    answers = Counter()
    for p in sorted((out / "panel").glob("*.jsonl")):
        for o in map(json.loads, open(p)):
            if o["id"] in ids:
                votes[o["id"]][p.stem] = o["choice"]
                answers[p.stem] += 1
    judges = sorted(answers)  # a judge that answered nothing is not on the panel
    rows = []
    for r in sample:
        v = votes.get(r["id"], {})
        ch = majority(list(v.values())) if len(v) >= args.min_judges else "split"
        rows.append({**r, "votes": v, "choice": ch, "outcome": outcome(r, ch)})
    counts = Counter(r["outcome"] for r in rows)
    wr = win_rate(rows)
    ci = bootstrap_ci(rows, args.bootstrap, args.seed)
    k, n = counts["candidate"], counts["candidate"] + counts["baseline"]
    raw_ci = wilson(k, n)
    unanimous = sum(1 for r in rows if len(r["votes"]) == len(judges) and len(set(r["votes"].values())) == 1)

    per = defaultdict(Counter)
    for r in rows:
        per[r["stratum"]][r["outcome"]] += 1
    verdict = {
        "label": args.label, "advisory": True, "advisory_text": ADVISORY,
        "author_spot_check": "required, not recorded by this tool",
        "win_rate_weighted": wr, "win_rate_ci95": ci, "reading": reading(ci),
        "raw_decided": n, "raw_candidate_wins": k, "raw_win_rate_wilson95": raw_ci,
        "outcomes": {o: counts[o] for o in OUTCOMES}, "judges": judges,
        "answers_per_judge": dict(answers),
        "unanimous": unanimous, "sampled": len(rows),
        "population": {key: pop[key] for key in ("joined_columns", "disagreeing_columns",
                                                 "distinct_transitions", "est_no_values",
                                                 "unrepresented")},
    }
    (out / "verdict.json").write_text(json.dumps(verdict, indent=1) + "\n")

    sp = spot_pick(rows, args.spot_check, args.seed)
    with open(out / "spot_check.tsv", "w", newline="") as f:
        w = csv.writer(f, delimiter="\t")
        w.writerow(["id", "file_path", "column_name", "values", "shipped_label", "candidate_label",
                    "panel_outcome", "panel_votes", "author_verdict"])
        for r in sp:
            w.writerow([r["id"], r["file_path"], r["column_name"], " | ".join(r["values"]),
                        r["baseline_label"], r["candidate_label"], r["outcome"],
                        ";".join(f"{j}:{unblind(r, c)}" for j, c in sorted(r["votes"].items())), ""])

    L = [f"# Paired-disagreement gate: {args.label}", "",
         f"**{ADVISORY}**", "",
         "## Reading", "",
         f"- **Where the two models disagree, the panel sides with the candidate "
         f"{fmt(wr)} of the time** (weighted to the disagreement population; 95% interval "
         f"{fmt(ci[0]) if ci else 'n/a'} to {fmt(ci[1]) if ci else 'n/a'}): {reading(ci)}.",
         f"- The models disagree on {pop['disagreeing_columns']:,} of "
         f"{pop['joined_columns']:,} shared columns ({pop['distinct_transitions']:,} distinct "
         f"label moves).",
         f"- Sampled {len(rows)} columns. An estimated {pop['est_no_values']:,} disagreeing "
         f"columns have no values and are left out of the weighting, and "
         f"{pop['unrepresented']:,} sit in strata where nothing could be sampled. "
         f"Panel (columns answered): "
         f"{', '.join(f'{j} {answers[j]}' for j in judges) or 'none'}; "
         f"{unanimous} of {len(rows)} columns unanimous.",
         f"- Outcomes: candidate {counts['candidate']}, shipped {counts['baseline']}, "
         f"both right {counts['tie']}, neither {counts['neither']}, split or unanswered "
         f"{counts['split']}. The win rate counts only the first two.",
         f"- Unweighted on the sample: {k} of {n} decided columns go to the candidate "
         f"({fmt(k / n if n else None)}; Wilson 95% {fmt(raw_ci[0]) if raw_ci else 'n/a'} to "
         f"{fmt(raw_ci[1]) if raw_ci else 'n/a'}).",
         "",
         "## What this cannot see", "",
         "- Columns where both models give the same wrong label: the gate only looks at disagreements.",
         "- A rare label's collapse: a few hundred sampled columns cannot measure it. That is the "
         "corpus-honest gate's job.",
         "- A blind spot the panel's judges share. The author's spot-check is the check on it.",
         "",
         "## Per stratum", "",
         "| stratum (shipped -> candidate) | population | sampled | candidate | shipped | both | neither | split |",
         "|---|---:|---:|---:|---:|---:|---:|---:|"]
    for h, s in sorted(pop["strata"].items(), key=lambda kv: -kv[1]["population"]):
        c = per.get(h, Counter())
        L.append(f"| `{h}` | {s['population']:,} | {s['kept']} | {c['candidate']} | "
                 f"{c['baseline']} | {c['tie']} | {c['neither']} | {c['split']} |")
    L += ["", "## Before promotion", "",
          f"Go through `spot_check.tsv` ({len(sp)} columns spread across outcomes) and fill "
          "`author_verdict` for each. Where the author disagrees with the panel, the panel's "
          "reading does not stand.", "",
          "## Inputs", "",
          f"- shipped: `{pop['baseline']}`", f"- candidate: `{pop['candidate']}`",
          f"- values: `{pop['values']}`", f"- files: `{pop['files']}`",
          f"- label remap: {pop.get('label_remap') or 'none'}",
          f"- label column `{pop['label_column']}`, seed {pop['seed']}, "
          f"bootstrap {args.bootstrap} reps", ""]
    (out / "report.md").write_text("\n".join(L))
    print("\n".join(L[:14]))
    return 0


# ── cli ─────────────────────────────────────────────────────────────────────

def add_sample_args(p):
    p.add_argument("--baseline", type=Path, required=True, help="shipped model's predictions")
    p.add_argument("--candidate", type=Path, required=True, help="candidate model's predictions")
    p.add_argument("--values", type=Path, default=DEFAULT_VALUES)
    p.add_argument("--files", type=Path, help="optional file list (one path per line) to restrict to")
    p.add_argument("--label-column", default="sense_prediction")
    p.add_argument("--label-remap", action="append", metavar="OLD=NEW",
                   help="read a retired label as its successor on both sides before "
                        "comparing (e.g. representation.discrete.categorical="
                        "representation.text.word). Repeatable; chains resolve.")
    p.add_argument("--n", type=int, default=200, help="columns to sample")
    p.add_argument("--top-strata", type=int, default=12,
                   help="largest transitions that get a stratum of their own")
    p.add_argument("--min-per-stratum", type=int, default=5)
    p.add_argument("--max-values", type=int, default=12)
    p.add_argument("--max-value-chars", type=int, default=80)
    p.add_argument("--fresh", action="store_true",
                   help="discard panel answers in --out-dir when the new sample differs from theirs")


def add_panel_args(p):
    p.add_argument("--panellist", action="append", metavar="NAME=COMMAND",
                   help="a judge: a command reading the prompt on stdin. Repeatable. "
                        "Default: three Claude models run headless (opus, sonnet, haiku).")
    p.add_argument("--batch-size", type=int, default=20)
    p.add_argument("--retries", type=int, default=1)
    p.add_argument("--timeout", type=int, default=600)
    p.add_argument("--labels-dir", type=Path, default=REPO / "labels")


def add_report_args(p):
    p.add_argument("--label", default="candidate", help="name for the report")
    p.add_argument("--min-judges", type=int, default=2,
                   help="judges who must answer a column for it to count")
    p.add_argument("--bootstrap", type=int, default=2000)
    p.add_argument("--spot-check", type=int, default=20)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0],
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    parsers = {}
    for name in ("sample", "panel", "report", "run"):
        p = sub.add_parser(name)
        p.add_argument("--out-dir", type=Path, required=True)
        p.add_argument("--seed", type=int, default=42)
        parsers[name] = p
    add_sample_args(parsers["sample"])
    add_panel_args(parsers["panel"])
    add_report_args(parsers["report"])
    for f in (add_sample_args, add_panel_args, add_report_args):
        f(parsers["run"])
    args = ap.parse_args(argv)
    if args.cmd == "sample":
        return cmd_sample(args)
    if args.cmd == "panel":
        return cmd_panel(args)
    if args.cmd == "report":
        return cmd_report(args)
    return cmd_sample(args) or cmd_panel(args) or cmd_report(args)


if __name__ == "__main__":
    sys.exit(main())
