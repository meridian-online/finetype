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
    def rows(self):
        out = []
        for i in range(300):
            t = "a -> b" if i < 200 else "c -> d"
            out.append({"file_path": f"f{i}", "column_name": "x", "transition": t})
        return out

    def test_seeded_and_weighted(self):
        rows = self.rows()
        strata = g.assign_strata(Counter(r["transition"] for r in rows), top=5)
        s1, _, alloc = g.draw(rows, strata, 30, 5, seed=7)
        s2, _, _ = g.draw(rows, strata, 30, 5, seed=7)
        s3, _, _ = g.draw(rows, strata, 30, 5, seed=8)
        self.assertEqual(s1, s2)
        self.assertNotEqual([r["file_path"] for r in s1], [r["file_path"] for r in s3])
        # Weights read the sample back as the population.
        self.assertAlmostEqual(sum(r["weight"] for r in s1), 300)
        self.assertEqual(sum(alloc.values()), 30)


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


@unittest.skipUnless(shutil.which("duckdb"), "duckdb CLI not on PATH")
class EndToEnd(unittest.TestCase):
    def test_run_produces_an_advisory_verdict(self):
        with tempfile.TemporaryDirectory() as td:
            t = Path(td)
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
                    vals.append(f"('{fp}','{col}','v{i}a│v{i}b')")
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
            judge = f"{sys.executable} {t / 'judge.py'}"
            out = t / "out"
            rc = g.main(["run", "--out-dir", str(out), "--baseline", str(t / "base.parquet"),
                         "--candidate", str(t / "cand.parquet"), "--values", str(t / "vals.parquet"),
                         "--n", "100", "--min-per-stratum", "2", "--bootstrap", "200",
                         "--panellist", f"a={judge}", "--panellist", f"b={judge}",
                         "--batch-size", "7", "--label", "e2e"])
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
            self.assertIn("ADVISORY", (out / "report.md").read_text())
            spot = (out / "spot_check.tsv").read_text().splitlines()
            self.assertTrue(spot[0].endswith("author_verdict"))
            self.assertGreater(len(spot), 1)
            # The prompt never says which model gave which label.
            sample = [json.loads(l) for l in open(out / "sample.jsonl")]
            prompt = g.build_prompt(sample, {})
            self.assertNotIn("candidate", prompt.lower())
            self.assertNotIn("shipped", prompt.lower())
            # Both slot orders occur, so position cannot stand in for the model.
            self.assertEqual({r["label_1"] == r["candidate_label"] for r in sample}, {True, False})


if __name__ == "__main__":
    unittest.main(verbosity=1)
