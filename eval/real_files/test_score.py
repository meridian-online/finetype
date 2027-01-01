#!/usr/bin/env python3
"""Tests for eval/real_files/score.py.

    python3 eval/real_files/test_score.py

A stub stands in for finetype: it answers each CSV with the labels written in
the file's second line, so no model, corpus or held-out file is needed.
"""
from __future__ import annotations

import contextlib
import hashlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import score  # noqa: E402

WORD = "representation.text.word"
TEXT = "representation.text.plain_text"
CITY = "geography.location.city"
STATE = "geography.location.state_code"

STUB = f"""#!{sys.executable}
import json, os, pathlib, sys
a = sys.argv
listing, out = a[a.index("--files") + 1], pathlib.Path(a[a.index("--out-dir") + 1])
assert not os.listdir("."), "must run in an empty directory"
assert "FINETYPE_MODEL" not in os.environ
print("SECRET column named on stdout"); print("SECRET on stderr", file=sys.stderr)
bad = False
for name in open(listing).read().splitlines():
    p = pathlib.Path(name)
    head, labels = p.read_text().splitlines()[:2]
    if labels == "crash":
        bad = True
        continue
    props = {{c: {{"x-finetype-label": l}} for c, l in zip(head.split(","), labels.split(","))}}
    (out / (p.stem + ".json")).write_text(json.dumps({{"properties": props}}))
sys.exit(bad)
"""


class Outcome(unittest.TestCase):
    def test_the_four_outcomes(self):
        for label, answer, want in (
            (CITY, CITY, "right"), (WORD, WORD, "right"),
            (CITY, STATE, "wrong_specific"), (WORD, CITY, "wrong_specific"),
            (WORD, TEXT, "mixed_generic"), (WORD, "unknown", "mixed_generic"),
            (CITY, WORD, "missed_specific"), (CITY, "unknown", "missed_specific"),
        ):
            with self.subTest(label=label, answer=answer):
                self.assertEqual(score.outcome(label, answer), want)

    def test_agrees_with_every_row_of_the_pinned_baseline(self):
        rows = score.read_tsv(score.OPEN_BASELINE)
        self.assertEqual(len(rows), 642)
        for r in rows:
            self.assertEqual(score.outcome(r["gold_label"], r["shipped_label"]), r["outcome"])


class EndToEnd(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.stub = self.tmp / "finetype"
        self.stub.write_text(STUB)
        self.stub.chmod(0o755)
        self.corpus = self.tmp / "gittables"
        self.held = self.tmp / "held"
        (self.held / "files").mkdir(parents=True)

    def write(self, root: Path, name: str, columns: dict[str, str] | None) -> str:
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("x\ncrash\n" if columns is None
                        else f"{','.join(columns)}\n{','.join(columns.values())}\n")
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def labels(self, path: Path, rows: list[tuple[str, ...]]) -> Path:
        head = ["file_path", "file_content_sha256", "column_name", "gold_label", "shipped_label"]
        path.write_text("".join("\t".join(r) + "\n" for r in [head[:len(rows[0])], *rows]))
        return path

    def run_main(self, *args: str, baseline: Path | None = None) -> tuple[int, str]:
        out = io.StringIO()
        argv = ["score.py", "--binary", str(self.stub), "--gittables-dir", str(self.corpus),
                "--held-out-dir", str(self.held), "--jobs", "2", *args]
        with mock.patch.object(sys, "argv", argv), contextlib.redirect_stdout(out), \
                contextlib.redirect_stderr(out), \
                mock.patch.object(score, "OPEN_BASELINE", baseline or score.OPEN_BASELINE), \
                mock.patch.dict("os.environ", {"FINETYPE_MODEL": "/elsewhere"}):
            code = score.main()
        return code, out.getvalue()

    def test_open_set_same_stem_missing_changed_and_lost(self):
        a = self.write(self.corpus, "one/t.csv", {"c": CITY, "w": CITY})
        b = self.write(self.corpus, "two/t.csv", {"c": WORD})
        self.write(self.corpus, "edited.csv", {"c": WORD})
        base = self.labels(self.tmp / "base.tsv", [
            ("gittables/one/t.csv", a, "c", CITY, CITY),
            ("gittables/one/t.csv", a, "w", WORD, WORD),
            ("gittables/two/t.csv", b, "c", WORD, TEXT),
            ("gittables/gone.csv", a, "c", CITY, CITY),
            ("gittables/edited.csv", a, "c", CITY, CITY),
        ])
        code, out = self.run_main("--set", "open", baseline=base)
        self.assertEqual(code, 1, "a partial measurement is not a pass")
        self.assertIn("3 of 5 columns measured", out)
        self.assertRegex(out, r"right +2\n")
        self.assertRegex(out, r"wrong_specific +1\n")
        self.assertIn("1 columns not measured, file missing", out)
        self.assertIn("1 columns not measured, file differs", out)
        self.assertIn("2 answers changed, 1 newly right, 1 right ones lost", out)
        self.assertIn(f"LOST  gittables/one/t.csv  w: {WORD} -> {CITY}", out)

    def test_a_file_finetype_fails_on_is_a_failure_not_a_wrong_answer(self):
        a = self.write(self.corpus, "bad.csv", None)
        base = self.labels(self.tmp / "base.tsv", [("gittables/bad.csv", a, "c", CITY, CITY)])
        code, out = self.run_main("--set", "open", baseline=base)
        self.assertEqual(code, 1)
        self.assertIn("1 columns FAILED", out)
        self.assertRegex(out, r"wrong_specific +0\n")

    def held_out(self, crash: bool = False) -> None:
        a = self.write(self.held / "files", "SECRET.csv", {"SECRETcol": CITY, "SECRETtwo": WORD})
        rows = [("SECRET.csv", a, "SECRETcol", CITY), ("SECRET.csv", a, "SECRETtwo", STATE)]
        if crash:
            rows.append(("SECRETbad.csv", self.write(self.held / "files", "SECRETbad.csv", None),
                         "SECRETx", CITY))
        self.labels(self.held / "labels.tsv", rows)

    def assert_counts_only(self, out: str) -> None:
        for hidden in ("SECRET", CITY, STATE, WORD):
            self.assertNotIn(hidden, out)

    def test_held_out_prints_counts_only_and_compares_with_shipped(self):
        self.held_out()
        code, out = self.run_main("--set", "held-out", "--errors", "--save-shipped")
        self.assertEqual(code, 0, out)
        self.assertRegex(out, r"right +1\n")
        self.assertRegex(out, r"missed_specific +1\n")
        self.assert_counts_only(out)
        code, out = self.run_main("--set", "held-out", "--errors")
        self.assertEqual(code, 0, out)
        self.assertIn("0 answers changed, 0 newly right, 0 right ones lost", out)
        self.assert_counts_only(out)

    def test_held_out_says_nothing_more_when_it_goes_wrong(self):
        self.held_out(crash=True)
        code, out = self.run_main("--set", "held-out", "--save-shipped")
        self.assertEqual(code, 1)
        self.assertIn("1 columns FAILED", out)
        self.assertFalse((self.held / score.SHIPPED).exists())
        self.assert_counts_only(out)
        with mock.patch.object(score, "measure", side_effect=ValueError("SECRET")):
            code, out = self.run_main("--set", "held-out")
        self.assertEqual(code, 1)
        self.assert_counts_only(out)

    def test_held_out_inside_the_checkout_is_refused(self):
        self.held_out()
        with mock.patch.object(score, "REPO", self.tmp.resolve()):
            code, out = self.run_main("--set", "held-out")
        self.assertEqual(code, 1)
        self.assertIn("refused", out)


if __name__ == "__main__":
    unittest.main()
