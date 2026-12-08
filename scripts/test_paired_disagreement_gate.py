#!/usr/bin/env python3
"""Tests for scripts/paired_disagreement_gate.py.

    python3 scripts/test_paired_disagreement_gate.py

The end-to-end case builds two tiny prediction parquets and a values parquet with
the duckdb CLI and runs the whole gate with a stub judge that always picks the
label it is told is right, so the expected win rate is known in advance. It is
skipped when duckdb is not on PATH.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import paired_disagreement_gate as g  # noqa: E402


class Allocation(unittest.TestCase):
    def test_sums_to_n_and_respects_caps(self):
        sizes = {"a": 1000, "b": 100, "c": 3, "other": 50}
        a = g.allocate(sizes, 60, 5)
        self.assertEqual(sum(a.values()), 60)
        self.assertEqual(a["c"], 3)  # capped at its size
        self.assertGreaterEqual(a["b"], 5)
        self.assertGreater(a["a"], a["b"])  # proportional beyond the floor

    def test_n_above_population_takes_everything(self):
        sizes = {"a": 4, "b": 2}
        self.assertEqual(g.allocate(sizes, 100, 5), sizes)

    def test_strata_pool_the_tail(self):
        s = g.assign_strata(Counter({"x": 10, "y": 5, "z": 1, "w": 1}), top=2)
        self.assertEqual(s, {"x": "x", "y": "y", "z": "other", "w": "other"})


class Draw(unittest.TestCase):
    def setUp(self):
        self.rows = []
        for i in range(300):
            t = "a -> b" if i < 200 else "c -> d"
            self.rows.append({"file_path": f"f{i}", "column_name": "x", "transition": t,
                              "baseline_label": t[0], "candidate_label": t[-1]})
        self.strata = g.assign_strata(Counter(r["transition"] for r in self.rows), top=5)

    def draw(self, seed, values):
        pools = g.order_pools(self.rows, self.strata, seed)
        sizes = {h: len(v) for h, v in pools.items()}
        alloc = g.allocate(sizes, 30, 5)
        return g.pick(g.lookahead(pools, alloc), sizes, alloc, values, seed)

    def test_seeded_and_weighted(self):
        values = {(r["file_path"], "x"): ["v"] for r in self.rows}
        k1, stats = self.draw(7, values)
        k2, _ = self.draw(7, values)
        k3, _ = self.draw(8, values)
        self.assertEqual(k1, k2)
        self.assertNotEqual([r["file_path"] for r in k1], [r["file_path"] for r in k3])
        self.assertEqual(len(k1), 30)
        # Weights read the sample back as the population.
        self.assertAlmostEqual(sum(r["weight"] for r in k1), 300)
        self.assertEqual(g.excluded(stats), (0, 0))

    def test_empty_columns_are_passed_over_and_leave_the_weight(self):
        # Every other column of stratum "a -> b" has no values.
        values = {(r["file_path"], "x"): ["v"] for i, r in enumerate(self.rows)
                  if i >= 200 or i % 2 == 0}
        kept, stats = self.draw(7, values)
        a = [r for r in kept if r["stratum"] == "a -> b"]
        self.assertEqual(len(a), stats["a -> b"]["allocated"])  # refilled, not short
        self.assertTrue(all(int(r["file_path"][1:]) % 2 == 0 for r in a))
        # About half the stratum is judgeable, and the weights say so.
        self.assertAlmostEqual(sum(r["weight"] for r in a), stats["a -> b"]["est_with_values"],
                               delta=1)
        self.assertLess(stats["a -> b"]["est_with_values"], 140)

    def test_a_stratum_with_nothing_kept_is_counted_once(self):
        values = {(r["file_path"], "x"): ["v"] for r in self.rows[:200]}
        kept, stats = self.draw(7, values)
        self.assertFalse(any(r["stratum"] == "c -> d" for r in kept))
        self.assertEqual(g.excluded(stats), (0, 100))


class Verdicts(unittest.TestCase):
    def test_parse_ignores_noise_and_unknown_ids(self):
        text = ('Sure!\n{"id": "c1", "choice": "1"}\n{"id":"c2","choice":"Neither"}\n'
                '{"id":"c9","choice":"1"}\n{"id":"c3","choice":"maybe"}\n{"id":"c1","choice":"2"}')
        self.assertEqual(g.parse_verdicts(text, {"c1", "c2", "c3"}), {"c1": "1", "c2": "neither"})

    def test_majority_needs_more_than_half(self):
        self.assertEqual(g.majority(["1", "1", "2"]), "1")
        self.assertEqual(g.majority(["1", "2"]), "split")
        self.assertEqual(g.majority(["1", "2", "both"]), "split")
        self.assertEqual(g.majority([]), "split")

    def test_outcome_follows_the_label_not_the_slot(self):
        row = {"label_1": "cand", "label_2": "base", "candidate_label": "cand",
               "baseline_label": "base"}
        self.assertEqual(g.outcome(row, "1"), "candidate")
        self.assertEqual(g.outcome(row, "2"), "baseline")
        swapped = {**row, "label_1": "base", "label_2": "cand"}
        self.assertEqual(g.outcome(swapped, "1"), "baseline")
        self.assertEqual(g.outcome(row, "both"), "tie")
        self.assertEqual(g.outcome(row, "neither"), "neither")
        self.assertEqual(g.outcome(row, "split"), "split")
        # The author's sheet names the model, never the blind slot.
        self.assertEqual(g.unblind(swapped, "1"), "shipped")
        self.assertEqual(g.unblind(row, "1"), "candidate")
        self.assertEqual(g.unblind(row, "both"), "both")


class Estimator(unittest.TestCase):
    def test_weighted_win_rate(self):
        # Stratum A: 1 sampled column standing for 90, candidate wins.
        # Stratum B: 2 sampled columns standing for 5 each, shipped wins both.
        rows = [{"stratum": "A", "weight": 90, "outcome": "candidate"},
                {"stratum": "B", "weight": 5, "outcome": "baseline"},
                {"stratum": "B", "weight": 5, "outcome": "baseline"},
                {"stratum": "B", "weight": 5, "outcome": "tie"}]
        wr = g.win_rate(rows)
        assert wr is not None
        self.assertAlmostEqual(wr, 0.9)

    def test_no_decided_columns(self):
        self.assertIsNone(g.win_rate([{"stratum": "A", "weight": 1, "outcome": "tie"}]))
        self.assertEqual(g.reading(None), "no reading: too few decided columns")

    def test_bootstrap_brackets_the_estimate(self):
        rows = ([{"stratum": "A", "weight": 1.0, "outcome": "candidate"}] * 70
                + [{"stratum": "A", "weight": 1.0, "outcome": "baseline"}] * 30)
        ci = g.bootstrap_ci(rows, 500, seed=1)
        assert ci is not None
        lo, hi = ci
        self.assertLess(lo, 0.7)
        self.assertGreater(hi, 0.7)
        self.assertGreater(lo, 0.5)
        self.assertIn("candidate favoured", g.reading((lo, hi)))
        self.assertIn("no separation", g.reading((0.4, 0.6)))
        self.assertIn("shipped model favoured", g.reading((0.2, 0.4)))

    def test_wilson(self):
        ci = g.wilson(50, 100)
        assert ci is not None
        lo, hi = ci
        self.assertAlmostEqual((lo + hi) / 2, 0.5, places=6)
        self.assertIsNone(g.wilson(0, 0))


STUB_JUDGE = r'''
import json, re, sys
text = sys.stdin.read()
# Pick whichever slot holds a label whose name says it is right ("good_*").
for m in re.finditer(r"id: (\S+)\n.*?label 1: (\S+):.*?\nlabel 2: (\S+):", text, re.S):
    cid, l1, l2 = m.groups()
    if l1.startswith("good") and not l2.startswith("good"):
        ch = "1"
    elif l2.startswith("good") and not l1.startswith("good"):
        ch = "2"
    else:
        ch = "neither"
    print(json.dumps({"id": cid, "choice": ch}))
'''


REQUIRE_DUCKDB = os.environ.get("PAIRED_GATE_REQUIRE_DUCKDB") == "1"


@unittest.skipUnless(shutil.which("duckdb") or REQUIRE_DUCKDB, "duckdb CLI not on PATH")
class EndToEnd(unittest.TestCase):
    def setUp(self):
        self.td = tempfile.TemporaryDirectory()
        t = self.t = Path(self.td.name)
        # 40 columns: 10 agree; 30 disagree. In 24 the candidate holds the
        # "good" label, in 6 the shipped model does. Column c39 has no values.
        base, cand, vals = [], [], []
        for i in range(40):
            fp, col = f"t{i // 4}.csv", f"c{i}"
            if i < 10:
                b = c = "good_same"
            elif i < 34:
                b, c = "bad_x", "good_y"
            else:
                b, c = "good_z", "bad_w"
            base.append(f"('{fp}','{col}','{b}')")
            cand.append(f"('{fp}','{col}','{c}')")
            if i != 39:
                vals.append(f"('{fp}','{col}','v{i}a\u2502v{i}b')")
        sql = (
            f"COPY (SELECT * FROM (VALUES {','.join(base)}) t(file_path,column_name,sense_prediction))"
            f" TO '{t}/base.parquet' (FORMAT parquet);"
            f"COPY (SELECT * FROM (VALUES {','.join(cand)}) t(file_path,column_name,sense_prediction))"
            f" TO '{t}/cand.parquet' (FORMAT parquet);"
            f"COPY (SELECT * FROM (VALUES {','.join(vals)}) t(file_path,column_name,sample_values_truncated))"
            f" TO '{t}/vals.parquet' (FORMAT parquet);")
        env = {k: v for k, v in os.environ.items() if k != "AI_AGENT"}
        subprocess.run(["duckdb", "-c", sql], check=True, env=env, capture_output=True)
        (t / "judge.py").write_text(STUB_JUDGE)
        self.judge = f"{sys.executable} {t / 'judge.py'}"
        self.out = t / "out"

    def tearDown(self):
        self.td.cleanup()

    def gate(self, cmd, *extra):
        t = self.t
        sample_args = ["--baseline", str(t / "base.parquet"), "--candidate", str(t / "cand.parquet"),
                       "--values", str(t / "vals.parquet"), "--n", "100",
                       "--min-per-stratum", "2"]
        args = [cmd, "--out-dir", str(self.out)]
        if cmd in ("run", "sample"):
            args += sample_args
        if cmd in ("run", "report"):
            args += ["--bootstrap", "200", "--label", "e2e"]
        if cmd in ("run", "panel"):
            args += ["--batch-size", "7"]
        return g.main(args + list(extra))

    def test_run_produces_an_advisory_verdict(self):
        out = self.out
        rc = self.gate("run", "--panellist", f"a={self.judge}", "--panellist", f"b={self.judge}")
        self.assertEqual(rc, 0)
        pop = json.loads((out / "population.json").read_text())
        self.assertEqual(pop["joined_columns"], 40)
        self.assertEqual(pop["disagreeing_columns"], 30)
        self.assertEqual(pop["unrepresented"], 0)
        self.assertEqual(pop["est_no_values"], 1)
        v = json.loads((out / "verdict.json").read_text())
        self.assertTrue(v["advisory"])
        self.assertEqual(v["outcomes"]["candidate"], 24)
        self.assertEqual(v["outcomes"]["baseline"], 5)
        # The empty column leaves the weighting: 24 candidate wins of 29 judgeable.
        self.assertAlmostEqual(v["win_rate_weighted"], 24 / 29, places=6)
        self.assertEqual(v["answers_per_judge"], {"a": 29, "b": 29})
        self.assertIn("ADVISORY", (out / "report.md").read_text())
        spot = (out / "spot_check.tsv").read_text().splitlines()
        self.assertTrue(spot[0].endswith("author_verdict"))
        votes = {row.split("\t")[7] for row in spot[1:]}
        self.assertTrue(all(v.split(":")[1] in ("candidate", "shipped", "both", "neither")
                            for vs in votes for v in vs.split(";")))
        self.assertGreater(len(spot), 1)
        # The prompt never says which model gave which label.
        sample = [json.loads(l) for l in open(out / "sample.jsonl")]
        prompt = g.build_prompt(sample, {})
        self.assertNotIn("candidate", prompt.lower())
        self.assertNotIn("shipped", prompt.lower())
        # Both slot orders occur, so position cannot stand in for the model.
        self.assertEqual({r["label_1"] == r["candidate_label"] for r in sample}, {True, False})

    def test_a_new_sample_never_inherits_old_answers(self):
        self.assertEqual(self.gate("run", "--panellist", f"a={self.judge}"), 0)
        before = (self.out / "panel" / "a.jsonl").read_text()
        # Redrawing the same sample keeps the answers, so `run` can resume...
        self.assertEqual(self.gate("sample"), 0)
        self.assertEqual((self.out / "panel" / "a.jsonl").read_text(), before)
        # ...a different sample is refused while answers exist...
        self.assertEqual(self.gate("sample", "--seed", "9"), 2)
        self.assertEqual((self.out / "panel" / "a.jsonl").read_text(), before)
        # ...and --fresh discards them, so the next panel asks the judge again.
        self.assertEqual(self.gate("sample", "--seed", "9", "--fresh"), 0)
        self.assertFalse((self.out / "panel" / "a.jsonl").exists())

    def test_a_remapped_label_is_not_a_disagreement(self):
        # bad_w is the successor of good_z: those six columns stop disagreeing.
        self.assertEqual(self.gate("sample", "--label-remap", "good_z=bad_w"), 0)
        pop = json.loads((self.out / "population.json").read_text())
        self.assertEqual(pop["disagreeing_columns"], 24)
        self.assertEqual(pop["label_remap"], {"good_z": "bad_w"})
        with self.assertRaises(SystemExit):
            g.parse_remap(["nope"])
        # Chains resolve whatever the flag order; cycles are refused.
        self.assertEqual(g.parse_remap(["b=c", "a=b"]), {"b": "c", "a": "c"})
        with self.assertRaises(SystemExit):
            g.parse_remap(["a=b", "b=a"])
        self.assertEqual(g.remap_sql("x", {}), "x")
        self.assertEqual(g.remap_sql("x", {"a": "c", "b": "c"}),
                         "CASE x WHEN 'a' THEN 'c' WHEN 'b' THEN 'c' ELSE x END")

    def test_a_failing_judge_fails_the_panel_and_is_not_on_it(self):
        self.assertEqual(self.gate("sample"), 0)
        rc = self.gate("panel", "--panellist", f"a={self.judge}",
                       "--panellist", f"dead={sys.executable} -c 'import sys; sys.exit(3)'",
                       "--retries", "0")
        self.assertEqual(rc, 1)
        self.assertFalse((self.out / "panel" / "dead.jsonl").exists())
        self.assertEqual(self.gate("report", "--min-judges", "1"), 0)
        v = json.loads((self.out / "verdict.json").read_text())
        self.assertEqual(v["judges"], ["a"])


if __name__ == "__main__":
    unittest.main(verbosity=1)
