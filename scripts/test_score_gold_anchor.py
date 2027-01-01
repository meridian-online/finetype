#!/usr/bin/env python3
"""Tests for single-column schema lookup in scripts/score_gold_anchor.py.

    python3 scripts/test_score_gold_anchor.py

Uses a lightweight stub executable in place of finetype so no model weights or
corpus files are needed.
"""
from __future__ import annotations

import csv
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "scripts"))

import compose_predictions  # noqa: E402
import score_gold_anchor  # noqa: E402


# Stub finetype CLI: inspects the one-column CSV written by _profile_column /
# compose_one and mimics DuckDB's CSV sniffer renaming a bare-numeric (or ISO
# timestamp) header to `column0`.
STUB = f"""#!{sys.executable}
import csv, json, os, pathlib, sys

args = sys.argv[1:]
if args[:1] != ["profile"] or "-f" not in args:
    print("unexpected argv", args, file=sys.stderr)
    sys.exit(2)

csv_path = pathlib.Path(args[args.index("-f") + 1])
with csv_path.open(newline="") as fh:
    rows = [r[0] for r in csv.reader(fh) if r]

header = rows[0] if rows else ""
values = rows[1:]
if header == "__FAIL__":
    print("stub profile failure", file=sys.stderr)
    sys.exit(1)
if header == "__MULTI__":
    props = {{
        "col_a": {{"x-finetype-label": "representation.numeric.integer_number"}},
        "col_b": {{"x-finetype-label": "representation.text.word"}},
    }}
    print(json.dumps({{"properties": props}}))
    sys.exit(0)

is_numeric = False
try:
    float(header)
    is_numeric = True
except ValueError:
    pass

emitted_name = "column0" if (is_numeric or header.endswith("Z")) else header
if "--raw-model" in args:
    label = "representation.numeric.raw_sense"
elif os.environ.get("FINETYPE_INJECT_LABEL"):
    label = os.environ["FINETYPE_INJECT_LABEL"] + ".sharpened"
elif is_numeric and "." in header:
    label = "representation.numeric.decimal_number"
elif is_numeric:
    label = "representation.numeric.integer_number"
elif header.endswith("Z"):
    label = "datetime.timestamp.iso_8601_milliseconds"
else:
    label = "representation.text.word"

print(json.dumps({{"properties": {{emitted_name: {{"x-finetype-label": label}}}}}}))
"""


class SinglePropertyLabelTests(unittest.TestCase):
    def test_reads_matching_column_name(self) -> None:
        schema = {
            "properties": {
                "city": {"type": "string", "x-finetype-label": "geography.location.city"}
            }
        }
        self.assertEqual(
            score_gold_anchor._single_property_label(schema),
            "geography.location.city",
        )

    def test_reads_sniffer_renamed_column0_by_position(self) -> None:
        schema = {
            "properties": {
                "column0": {
                    "type": "number",
                    "x-finetype-label": "representation.numeric.decimal_number",
                }
            }
        }
        self.assertEqual(
            score_gold_anchor._single_property_label(schema),
            "representation.numeric.decimal_number",
        )

    def test_empty_or_missing_properties_returns_blank(self) -> None:
        self.assertEqual(score_gold_anchor._single_property_label({}), "")
        self.assertEqual(score_gold_anchor._single_property_label({"properties": {}}), "")
        self.assertEqual(
            score_gold_anchor._single_property_label({"properties": {"column0": "bad"}}),
            "",
        )

    def test_multiple_properties_raises_instead_of_guessing(self) -> None:
        schema = {
            "properties": {
                "a": {"x-finetype-label": "representation.text.word"},
                "b": {"x-finetype-label": "representation.numeric.integer_number"},
            }
        }
        with self.assertRaisesRegex(RuntimeError, "expected 1 property"):
            score_gold_anchor._single_property_label(schema)

    def test_non_object_schema_raises(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "expected JSON object schema"):
            score_gold_anchor._single_property_label(["not", "an", "object"])


class ProfileColumnTests(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.stub = Path(tmp.name) / "finetype"
        self.stub.write_text(STUB)
        self.stub.chmod(0o755)

    def test_numeric_header_renamed_to_column0_returns_label(self) -> None:
        for header, vals, want in (
            ("145.07", ["134.11", "92.14"], "representation.numeric.decimal_number"),
            ("1001", ["1002", "1003"], "representation.numeric.integer_number"),
            ("1998", ["1999", "2000"], "representation.numeric.integer_number"),
            (
                "1980-02-29T14:45:47.000Z",
                ["1986-02-03T03:44:13.000Z"],
                "datetime.timestamp.iso_8601_milliseconds",
            ),
        ):
            with self.subTest(header=header):
                got = score_gold_anchor._profile_column(self.stub, header, vals)
                self.assertEqual(got, want)

    def test_ordinary_header_and_raw_model_flag(self) -> None:
        self.assertEqual(
            score_gold_anchor._profile_column(self.stub, "status", ["open", "closed"]),
            "representation.text.word",
        )
        self.assertEqual(
            score_gold_anchor._profile_column(
                self.stub, "145.07", ["134.11"], raw_model=True
            ),
            "representation.numeric.raw_sense",
        )

    def test_multi_property_output_and_nonzero_exit_raise(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "expected 1 property"):
            score_gold_anchor._profile_column(self.stub, "__MULTI__", ["1", "2"])
        with self.assertRaisesRegex(RuntimeError, "profile failed"):
            score_gold_anchor._profile_column(self.stub, "__FAIL__", ["1", "2"])

    def test_compose_one_reads_column0_for_numeric_header(self) -> None:
        with mock.patch.object(compose_predictions, "BIN", str(self.stub)):
            got = compose_predictions.compose_one(
                "145.07", ["134.11", "92.14"], "representation.numeric.decimal_number"
            )
        self.assertEqual(got, "representation.numeric.decimal_number.sharpened")


if __name__ == "__main__":
    unittest.main()
