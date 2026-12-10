#!/usr/bin/env python3
"""Round-trip test for the taxonomy `examples` arrays.

Every type definition in the taxonomy carries an `examples` array (surfaced by
`finetype taxonomy -o json-schema`). Those examples are meant to be *representative
values* of the type — so a column made of them should classify back as that type.

This test builds one isolated single-column CSV per type (the type's examples,
cycled to a fixed row count), runs the REAL product pipeline (`finetype profile`,
which applies Sense + the full Sharpen recovery layer — NOT `finetype infer`, which
is single-value-weak and skips the column-context recovery guards), and checks that
the inferred label round-trips to the type's own label.

Why `profile`, not `infer`:
  `finetype infer -i "#FF0000" --mode column` classifies a *1-row column* and
  returns `integer_number` — an artifact of the column-level model seeing one value
  with no distribution and no recovery context. The same value inside a real column
  (`profile`) round-trips to `color_hex`. `profile` is what analysts actually run,
  so it is the honest surface for an examples-integrity check.

Engine: `profile --files <list> --out-dir <dir> -o json-schema` loads the model +
taxonomy ONCE and profiles each file in turn (fast, and each column is isolated so
there is no cross-column sibling contamination).

Header policy: by default each column is headed with the type's own leaf name
(e.g. `color_hex`) — the most-favourable, realistic header. A failure *even with the
ideal header* is the strongest signal that an example does not represent its type.
`--neutral-header` heads every column `value` instead, isolating the pure
value-signal (many types legitimately lean on header context — that is a feature,
not a bug, so neutral failures are advisory only).

Regression contract (mirrors the gold/gate baseline pattern):
  A committed baseline (output/taxonomy-examples/baseline.json) records the current
  pass set and the acknowledged-gap set. The test FAILS (exit 1) when a type that
  used to round-trip regresses (or disappears / loses its examples), or a NEW type
  fails without being acknowledged in the baseline. Acknowledged gaps that still
  fail are green. Missing or unreadable baselines and broken binaries exit 2 rather
  than silently passing. Run with --update-baseline to re-lock after an intentional
  change; the report always lists gaps that have started passing (candidates to
  graduate out of the baseline).

Exit codes:
  0  no regressions and no new unacknowledged fails
  1  regression or new unacknowledged fail against the baseline
  2  the gate could not answer (missing binary, missing/malformed baseline,
     empty/failed taxonomy or profile output, or invalid arguments)

Usage:
  python3 scripts/test_taxonomy_examples.py                 # score vs baseline, exit 1 on regression
  python3 scripts/test_taxonomy_examples.py --update-baseline
  python3 scripts/test_taxonomy_examples.py --neutral-header --no-baseline   # ad-hoc, value-only
  python3 scripts/test_taxonomy_examples.py --self-test     # prove this gate can fail
  FINETYPE_BIN=target/release/finetype python3 scripts/test_taxonomy_examples.py
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT_DIR = os.path.join(REPO, "output", "taxonomy-examples")
BASELINE = os.path.join(OUT_DIR, "baseline.json")
REPORT = os.path.join(OUT_DIR, "report.md")


class Fatal(Exception):
    """The gate could not answer. Exit 2, never a verdict."""


def resolve_bin(binary_arg: str | None = None) -> str:
    """--binary > FINETYPE_BIN > repo release build > PATH `finetype`.

    Preferring the repo's target/release binary over a PATH install avoids the
    stale-binary footgun: a globally-installed `finetype` can lag the working
    tree by several versions, silently scoring examples against an old taxonomy
    (e.g. a leaf added this week would spuriously fail to round-trip)."""
    override = binary_arg or os.environ.get("FINETYPE_BIN")
    if override:
        if os.sep in override or os.path.exists(override):
            if not os.path.isfile(override):
                raise Fatal(
                    f"binary not found: {override}. Build it first: cargo build --release -p finetype-cli"
                )
        elif shutil.which(override) is None:
            raise Fatal(f"binary not found on PATH: {override}")
        return override
    release = os.path.join(REPO, "target", "release", "finetype")
    if os.path.isfile(release):
        return release
    if shutil.which("finetype") is None:
        raise Fatal(
            f"binary not found at {release} or on PATH. Build it first: cargo build --release -p finetype-cli"
        )
    return "finetype"


def bin_version(binary: str) -> str:
    try:
        out = subprocess.run(
            [binary, "--version"], capture_output=True, text=True
        ).stdout.strip()
        return out.splitlines()[0] if out else "?"
    except OSError:
        return "?"


def leaf(label: str) -> str:
    return label.split(".")[-1]


def load_taxonomy_examples(
    binary: str,
) -> tuple[list[tuple[str, list[str]]], list[str]]:
    """Return ([(label, examples)], labels_without_examples) from `taxonomy -o json-schema`."""
    try:
        p = subprocess.run(
            [binary, "taxonomy", "-o", "json-schema"],
            capture_output=True,
            text=True,
        )
    except OSError as exc:
        raise Fatal(f"could not invoke `{binary} taxonomy -o json-schema`: {exc}") from exc
    if p.returncode != 0:
        raise Fatal(f"`{binary} taxonomy -o json-schema` failed (exit {p.returncode}):\n{p.stderr}")
    try:
        schema = json.loads(p.stdout)
    except json.JSONDecodeError as exc:
        raise Fatal(f"`{binary} taxonomy -o json-schema` emitted invalid JSON: {exc}") from exc
    if not isinstance(schema, list):
        raise Fatal(f"`{binary} taxonomy -o json-schema` did not return a JSON array")

    out: list[tuple[str, list[str]]] = []
    empty_examples: list[str] = []
    for s in schema:
        if not isinstance(s, dict):
            continue
        label = s.get("x-finetype-label")
        if not isinstance(label, str) or not label:
            continue
        examples = s.get("examples") or []
        if isinstance(examples, list) and examples:
            out.append((label, [str(v) for v in examples]))
        else:
            empty_examples.append(label)
    if not out and not empty_examples:
        raise Fatal(f"`{binary} taxonomy -o json-schema` returned 0 types")
    return out, empty_examples


def load_baseline(path: str) -> dict[str, Any]:
    """Read and validate the baseline JSON file. Missing or malformed is Fatal (exit 2)."""
    if not os.path.isfile(path):
        raise Fatal(
            f"baseline not found: {path} (pass --no-baseline to score without gating, "
            "or --update-baseline to create it)"
        )
    try:
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
    except (OSError, json.JSONDecodeError) as exc:
        raise Fatal(f"could not read baseline {path}: {exc}") from exc
    if not isinstance(data, dict):
        raise Fatal(f"baseline {path} is not a JSON object")
    passing = data.get("passing")
    gaps = data.get("acknowledged_gaps")
    if not isinstance(passing, list) or not all(isinstance(x, str) for x in passing):
        raise Fatal(f"baseline {path}: `passing` must be a list of strings")
    if not isinstance(gaps, dict) or not all(
        isinstance(k, str) and isinstance(v, str) for k, v in gaps.items()
    ):
        raise Fatal(f"baseline {path}: `acknowledged_gaps` must be a string-to-string mapping")
    if not passing:
        raise Fatal(f"baseline {path}: `passing` is empty")
    return data


def build_columns(
    types: list[tuple[str, list[str]]],
    workdir: str,
    n_rows: int,
    neutral: bool,
) -> dict[str, str]:
    """Write one isolated single-column CSV per type. Return {filestem: label}."""
    stem_to_label: dict[str, str] = {}
    paths: list[str] = []
    for label, examples in types:
        stem = label.replace(".", "__")
        header = "value" if neutral else leaf(label)
        rows = [examples[i % len(examples)] for i in range(n_rows)]
        path = os.path.join(workdir, f"{stem}.csv")
        with open(path, "w", newline="", encoding="utf-8") as f:
            # QUOTE_ALL keeps comma/quote-bearing values (user_agent, csv, wkt…)
            # from confusing the CSV sniffer into splitting extra columns.
            w = csv.writer(f, quoting=csv.QUOTE_ALL)
            w.writerow([header])
            for v in rows:
                w.writerow([v])
        paths.append(path)
        stem_to_label[stem] = label
    with open(os.path.join(workdir, "filelist.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(paths) + "\n")
    return stem_to_label


def run_profile(binary: str, workdir: str) -> str:
    out = os.path.join(workdir, "out")
    os.makedirs(out, exist_ok=True)
    try:
        p = subprocess.run(
            [
                binary,
                "profile",
                "--files",
                os.path.join(workdir, "filelist.txt"),
                "--out-dir",
                out,
                "-o",
                "json-schema",
            ],
            capture_output=True,
            text=True,
        )
    except OSError as exc:
        raise Fatal(f"could not invoke `{binary} profile --files`: {exc}") from exc
    # non-zero exit can come from a single sniffer edge case; press on if outputs exist
    if not os.listdir(out):
        raise Fatal(f"`{binary} profile --files` produced no output:\n{p.stderr}")
    return out


def score(stem_to_label: dict[str, str], out: str) -> dict[str, str]:
    """Return {label: inferred_label}. Missing output -> '<no-output>'."""
    got: dict[str, str] = {}
    for stem, label in stem_to_label.items():
        op = os.path.join(out, f"{stem}.json")
        inferred = "<no-output>"
        if os.path.exists(op):
            with open(op, encoding="utf-8") as f:
                doc = json.load(f)
            props = doc.get("properties", {})
            if props:
                # the target column is the first (and only) property
                inferred = next(iter(props.values())).get("x-finetype-label", "unknown")
        got[label] = inferred
    return got


def write_report(
    report_path: str,
    binary: str,
    total_types: int,
    passed: list[str],
    failed: dict[str, str],
    header_mode: str,
    n_rows: int,
    baseline: dict[str, Any] | None,
    regressions: list[tuple[str, str]],
    new_fails: list[tuple[str, str]],
    recovered: list[str],
) -> None:
    os.makedirs(os.path.dirname(os.path.abspath(report_path)), exist_ok=True)
    lines: list[str] = []
    lines.append("# Taxonomy examples round-trip report\n")
    lines.append(
        f"Engine: `finetype profile` (isolated single-column, full Sense+Sharpen). "
        f"Header: {header_mode}. Rows/column: {n_rows}. "
        f"Binary: `{binary}` ({bin_version(binary)}).\n"
    )
    lines.append(
        f"**Round-trip: {len(passed)}/{total_types} "
        f"({100.0 * len(passed) / total_types:.1f}%).**\n"
    )
    lines.append(
        "A type *round-trips* when a column of its own taxonomy examples profiles "
        "back to that type. Failures are grouped below; not all are bugs — many are "
        "types the 244-dim model cannot predict and that the Sharpen recovery guards "
        "only fire for on real column context (membership thresholds, anchored "
        "patterns), which a small synthetic example column need not satisfy.\n"
    )
    if baseline is not None:
        lines.append("## Baseline diff\n")
        lines.append(f"- Regressions (were passing, now fail): **{len(regressions)}**")
        lines.append(f"- New unacknowledged fails: **{len(new_fails)}**")
        lines.append(f"- Graduated (acknowledged gap now passes): **{len(recovered)}**\n")
        for title, items in [
            ("Regressions", regressions),
            ("New unacknowledged fails", new_fails),
        ]:
            if items:
                lines.append(f"### {title}")
                for label_name, got_label in sorted(items):
                    lines.append(f"- `{label_name}` → `{got_label}`")
                lines.append("")
        if recovered:
            lines.append("### Graduated (rerun --update-baseline to lock)")
            for label_name in sorted(recovered):
                lines.append(f"- `{label_name}`")
            lines.append("")
    lines.append("## All non-round-tripping types\n")
    lines.append("| type | profiled as |")
    lines.append("| --- | --- |")
    for label_name, got_label in sorted(failed.items()):
        lines.append(f"| `{label_name}` | `{got_label}` |")
    lines.append("")
    with open(report_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


# ── self-test ───────────────────────────────────────────────────────────────


def _run_case(
    name: str,
    argv: list[str],
    expect_exit: int,
    expect_text: list[str],
    forbid: list[str] | None = None,
) -> bool:
    proc = subprocess.run(
        [sys.executable, os.path.abspath(__file__), *argv],
        capture_output=True,
        text=True,
    )
    combined = proc.stdout + "\n" + proc.stderr
    problems: list[str] = []
    if proc.returncode != expect_exit:
        problems.append(f"expected exit {expect_exit}, got {proc.returncode}")
    for needle in expect_text:
        if needle not in combined:
            problems.append(f"missing expected text: {needle!r}")
    for bad in forbid or []:
        if bad in combined:
            problems.append(f"unexpected text present: {bad!r}")
    if problems:
        print(f"  FAIL  {name}")
        for problem in problems:
            print(f"        {problem}")
        print(f"        output:\n{combined.strip()}")
        return False
    print(f"  ok    {name}")
    return True


def _write_stub_binary(
    path: Path,
    taxonomy_schema: list[dict[str, Any]],
    predictions: dict[str, str],
    *,
    write_outputs: bool = True,
    taxonomy_exit: int = 0,
) -> None:
    """Write a tiny Python executable standing in for `finetype`."""
    script = f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("finetype 0.0.0-stub")
    sys.exit(0)
if args[:1] == ["taxonomy"]:
    if {taxonomy_exit} != 0:
        print("taxonomy boom", file=sys.stderr)
        sys.exit({taxonomy_exit})
    print(json.dumps({taxonomy_schema!r}))
    sys.exit(0)
if args[:1] == ["profile"]:
    if not {write_outputs!r}:
        sys.exit(0)
    fl = args[args.index("--files") + 1]
    out = args[args.index("--out-dir") + 1]
    preds = {predictions!r}
    with open(fl, encoding="utf-8") as f:
        for line in f:
            p = line.strip()
            if not p:
                continue
            stem = os.path.splitext(os.path.basename(p))[0]
            label = stem.replace("__", ".")
            pred = preds.get(label, label)
            doc = {{"properties": {{"col": {{"x-finetype-label": pred}}}}}}
            with open(os.path.join(out, f"{{stem}}.json"), "w", encoding="utf-8") as of:
                json.dump(doc, of)
    sys.exit(0)
print(f"unexpected args: {{args}}", file=sys.stderr)
sys.exit(2)
"""
    path.write_text(script, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def _pick_live_failing_gap(
    binary: str,
    gaps: dict[str, str],
) -> str | None:
    """Profile the baseline's acknowledged gaps once and return the first that still fails."""
    if not gaps:
        return None
    all_types, empty_examples = load_taxonomy_examples(binary)
    gap_set = set(gaps)
    for label_name in sorted(empty_examples):
        if label_name in gap_set:
            return label_name
    gap_types = [(label_name, ex) for label_name, ex in all_types if label_name in gap_set]
    if not gap_types:
        return None
    with tempfile.TemporaryDirectory(prefix="ft-examples-probe-") as workdir:
        stem_to_label = build_columns(gap_types, workdir, n_rows=20, neutral=False)
        out = run_profile(binary, workdir)
        got = score(stem_to_label, out)
    for label_name in sorted(got):
        if got[label_name] != label_name:
            return label_name
    return None


def self_test(binary: str, baseline_path: str) -> int:
    print("taxonomy-examples self-test:")
    real_baseline = load_baseline(baseline_path)
    passing_list: list[str] = list(real_baseline["passing"])
    gaps_dict: dict[str, str] = dict(real_baseline["acknowledged_gaps"])

    sample_pass = "identity.person.email" if "identity.person.email" in passing_list else passing_list[0]
    sample_gap = _pick_live_failing_gap(binary, gaps_dict)
    if gaps_dict and sample_gap is None:
        raise Fatal(
            f"every acknowledged gap in {baseline_path} now passes; "
            "re-lock the baseline with --update-baseline"
        )
    pair = f"{sample_pass},{sample_gap}" if sample_gap is not None else sample_pass

    report_before = (
        Path(REPORT).read_bytes() if os.path.isfile(REPORT) else None
    )

    ok = True
    with tempfile.TemporaryDirectory(prefix="ft-examples-selftest-") as tmp:
        scratch = Path(tmp)

        # ── real-binary control ──────────────────────────────────────────
        ok &= _run_case(
            "real binary passes on a passing type + acknowledged gap"
            if sample_gap is not None
            else "real binary passes on a passing type",
            [
                "--binary",
                binary,
                "--baseline",
                baseline_path,
                "--only",
                pair,
                "--no-report",
            ],
            expect_exit=0,
            expect_text=["OK — no regressions vs baseline."],
            forbid=["REGRESSION", "NEW UNACKNOWLEDGED FAILS"],
        )

        # ── real-binary regression & new unacknowledged fail ─────────────
        if sample_gap is not None:
            regressed_baseline = scratch / "regressed.json"
            reg_data = json.loads(json.dumps(real_baseline))
            reg_data["acknowledged_gaps"].pop(sample_gap)
            reg_data["passing"].append(sample_gap)
            regressed_baseline.write_text(json.dumps(reg_data, indent=2), encoding="utf-8")
            ok &= _run_case(
                "a passing type that fails to round-trip exits 1 as REGRESSION",
                [
                    "--binary",
                    binary,
                    "--baseline",
                    str(regressed_baseline),
                    "--only",
                    pair,
                    "--no-report",
                ],
                expect_exit=1,
                expect_text=["REGRESSION (1)", sample_gap],
                forbid=["OK — no regressions vs baseline."],
            )

            unack_baseline = scratch / "unack.json"
            unack_data = json.loads(json.dumps(real_baseline))
            unack_data["acknowledged_gaps"].pop(sample_gap)
            unack_baseline.write_text(json.dumps(unack_data, indent=2), encoding="utf-8")
            ok &= _run_case(
                "a failing type absent from baseline exits 1 as NEW UNACKNOWLEDGED FAILS",
                [
                    "--binary",
                    binary,
                    "--baseline",
                    str(unack_baseline),
                    "--only",
                    pair,
                    "--no-report",
                ],
                expect_exit=1,
                expect_text=["NEW UNACKNOWLEDGED FAILS (1)", sample_gap],
                forbid=["OK — no regressions vs baseline."],
            )

        # ── stub: regression and new unacknowledged fail (always covered) ─
        stub_baseline = scratch / "stub_baseline.json"
        stub_baseline.write_text(
            json.dumps(
                {
                    "passing": ["a.b.one", "a.b.two"],
                    "acknowledged_gaps": {"a.b.gap": "representation.text.word"},
                }
            ),
            encoding="utf-8",
        )
        stub_reg_bin = scratch / "stub_regression"
        _write_stub_binary(
            stub_reg_bin,
            [
                {"x-finetype-label": "a.b.one", "examples": ["x"]},
                {"x-finetype-label": "a.b.two", "examples": ["y"]},
                {"x-finetype-label": "a.b.gap", "examples": ["z"]},
                {"x-finetype-label": "a.b.new", "examples": ["w"]},
            ],
            {
                "a.b.one": "a.b.one",
                "a.b.two": "representation.text.word",
                "a.b.gap": "representation.text.word",
                "a.b.new": "representation.text.plain_text",
            },
        )
        ok &= _run_case(
            "stub binary detects both a regression and a new unacknowledged fail",
            [
                "--binary",
                str(stub_reg_bin),
                "--baseline",
                str(stub_baseline),
                "--no-report",
            ],
            expect_exit=1,
            expect_text=[
                "REGRESSION (1)",
                "a.b.two -> representation.text.word",
                "NEW UNACKNOWLEDGED FAILS (1)",
                "a.b.new -> representation.text.plain_text",
            ],
        )

        # ── stub: passing type disappears from taxonomy ──────────────────
        missing_type_bin = scratch / "stub_missing_type"
        _write_stub_binary(
            missing_type_bin,
            [
                {"x-finetype-label": "a.b.one", "examples": ["x", "y"]},
                {"x-finetype-label": "a.b.gap", "examples": ["z"]},
            ],
            {"a.b.one": "a.b.one", "a.b.gap": "representation.text.word"},
        )
        ok &= _run_case(
            "a passing type absent from taxonomy output exits 1 as <missing>",
            [
                "--binary",
                str(missing_type_bin),
                "--baseline",
                str(stub_baseline),
                "--no-report",
            ],
            expect_exit=1,
            expect_text=["REGRESSION (1)", "a.b.two -> <missing>"],
        )

        # ── stub: passing type loses its examples ────────────────────────
        empty_examples_bin = scratch / "stub_empty_examples"
        _write_stub_binary(
            empty_examples_bin,
            [
                {"x-finetype-label": "a.b.one", "examples": ["x", "y"]},
                {"x-finetype-label": "a.b.two", "examples": []},
                {"x-finetype-label": "a.b.gap", "examples": ["z"]},
            ],
            {"a.b.one": "a.b.one", "a.b.gap": "representation.text.word"},
        )
        ok &= _run_case(
            "a passing type with empty examples exits 1 as <no-examples>",
            [
                "--binary",
                str(empty_examples_bin),
                "--baseline",
                str(stub_baseline),
                "--no-report",
            ],
            expect_exit=1,
            expect_text=["REGRESSION (1)", "a.b.two -> <no-examples>"],
        )

        # ── stub: acknowledged gap graduates ─────────────────────────────
        graduated_bin = scratch / "stub_graduated"
        _write_stub_binary(
            graduated_bin,
            [
                {"x-finetype-label": "a.b.one", "examples": ["x"]},
                {"x-finetype-label": "a.b.two", "examples": ["y"]},
                {"x-finetype-label": "a.b.gap", "examples": ["z"]},
            ],
            {"a.b.one": "a.b.one", "a.b.two": "a.b.two", "a.b.gap": "a.b.gap"},
        )
        ok &= _run_case(
            "an acknowledged gap that now passes stays exit 0 and prints GRADUATED",
            [
                "--binary",
                str(graduated_bin),
                "--baseline",
                str(stub_baseline),
                "--no-report",
            ],
            expect_exit=0,
            expect_text=["GRADUATED (1)", "a.b.gap"],
            forbid=["REGRESSION", "NEW UNACKNOWLEDGED FAILS"],
        )

        # ── silence is not a pass (exit 2) ───────────────────────────────
        ok &= _run_case(
            "a missing baseline file exits 2 rather than passing unguarded",
            [
                "--binary",
                str(graduated_bin),
                "--baseline",
                str(scratch / "does-not-exist.json"),
                "--no-report",
            ],
            expect_exit=2,
            expect_text=["baseline not found"],
        )

        silent_bin = scratch / "stub_silent"
        _write_stub_binary(
            silent_bin,
            [
                {"x-finetype-label": "a.b.one", "examples": ["x"]},
                {"x-finetype-label": "a.b.two", "examples": ["y"]},
            ],
            {},
            write_outputs=False,
        )
        ok &= _run_case(
            "a binary that writes no profile outputs exits 2",
            [
                "--binary",
                str(silent_bin),
                "--baseline",
                str(stub_baseline),
                "--no-report",
            ],
            expect_exit=2,
            expect_text=["produced no output"],
        )

        broken_tax_bin = scratch / "stub_broken_tax"
        _write_stub_binary(
            broken_tax_bin,
            [],
            {},
            taxonomy_exit=1,
        )
        ok &= _run_case(
            "a failing taxonomy command exits 2",
            [
                "--binary",
                str(broken_tax_bin),
                "--baseline",
                str(stub_baseline),
                "--no-report",
            ],
            expect_exit=2,
            expect_text=["taxonomy -o json-schema` failed"],
        )

    report_after = Path(REPORT).read_bytes() if os.path.isfile(REPORT) else None
    if report_before != report_after:
        print(f"  FAIL  self-test modified {REPORT}")
        ok = False
    else:
        print("  ok    self-test leaves committed report untouched")

    if ok:
        print("self-test: every case reddened or passed the gate as required")
        return 0
    print("self-test: the gate did not behave as required")
    return 1


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    ap.add_argument(
        "--binary",
        default=None,
        help="finetype binary (default: $FINETYPE_BIN, then target/release/finetype, then PATH)",
    )
    ap.add_argument(
        "--baseline",
        default=BASELINE,
        help=f"baseline JSON path (default: {BASELINE})",
    )
    ap.add_argument(
        "--report",
        default=REPORT,
        help=f"markdown report output path (default: {REPORT})",
    )
    ap.add_argument(
        "--no-report",
        action="store_true",
        help="do not write the markdown report file",
    )
    ap.add_argument(
        "--only",
        default="",
        help="comma-separated taxonomy labels to test (cannot be combined with --update-baseline)",
    )
    ap.add_argument(
        "--neutral-header",
        action="store_true",
        help="head every column 'value' (isolate value-signal; advisory)",
    )
    ap.add_argument(
        "--n-rows",
        type=int,
        default=20,
        help="rows per synthetic column (examples cycled); default 20",
    )
    ap.add_argument(
        "--update-baseline",
        action="store_true",
        help="rewrite the committed baseline from the current run",
    )
    ap.add_argument(
        "--no-baseline",
        action="store_true",
        help="score + report only; do not diff or gate on the baseline",
    )
    ap.add_argument(
        "--self-test",
        action="store_true",
        help="prove this gate detects regressions, new fails, missing types and broken baselines",
    )
    args = ap.parse_args(argv)

    try:
        binary = resolve_bin(args.binary)

        if args.self_test:
            return self_test(binary, args.baseline)

        if args.n_rows <= 0:
            raise Fatal("--n-rows must be positive")

        only_list = [label_name.strip() for label_name in args.only.split(",") if label_name.strip()]
        only_set = set(only_list)
        if only_set and args.update_baseline:
            raise Fatal("--only cannot be combined with --update-baseline")

        baseline: dict[str, Any] | None = None
        if not args.no_baseline and not args.update_baseline:
            baseline = load_baseline(args.baseline)
        elif args.update_baseline and os.path.isfile(args.baseline) and not args.no_baseline:
            baseline = load_baseline(args.baseline)

        all_types, empty_examples = load_taxonomy_examples(binary)

        if only_set:
            known = {label_name for label_name, _ in all_types} | set(empty_examples)
            unknown_only = sorted(only_set - known)
            if unknown_only:
                raise Fatal(f"--only named unknown taxonomy label(s): {', '.join(unknown_only)}")
            types = [(label_name, ex) for label_name, ex in all_types if label_name in only_set]
            empty_examples = [label_name for label_name in empty_examples if label_name in only_set]
        else:
            types = all_types

        got: dict[str, str] = {}
        if types:
            with tempfile.TemporaryDirectory(prefix="ft-examples-") as workdir:
                stem_to_label = build_columns(types, workdir, args.n_rows, args.neutral_header)
                out = run_profile(binary, workdir)
                got = score(stem_to_label, out)
        for label_name in empty_examples:
            got[label_name] = "<no-examples>"

        total_types = len(types) + len(empty_examples)
        if total_types == 0:
            raise Fatal("no taxonomy types selected to score")

        passed = sorted(label_name for label_name, g in got.items() if g == label_name)
        failed = {label_name: g for label_name, g in got.items() if g != label_name}
        header_mode = "neutral('value')" if args.neutral_header else "leaf-name"
        rate = 100.0 * len(passed) / total_types

        print(f"Binary: {binary} ({bin_version(binary)})")
        print(
            f"Round-trip: {len(passed)}/{total_types} ({rate:.1f}%)  "
            f"[profile, isolated, header={header_mode}, n_rows={args.n_rows}]"
        )

        # --- baseline diff / regression gate ---
        exit_code = 0
        regressions: list[tuple[str, str]] = []
        new_fails: list[tuple[str, str]] = []
        recovered: list[str] = []
        if baseline is not None:
            base_pass = set(baseline.get("passing", []))
            base_gaps = set(baseline.get("acknowledged_gaps", {}))
            if only_set:
                base_pass &= only_set
                base_gaps &= only_set
            for label_name in base_pass:
                if label_name not in got:
                    regressions.append((label_name, "<missing>"))
                elif label_name in failed:
                    regressions.append((label_name, failed[label_name]))
            for label_name, got_label in failed.items():
                if label_name not in base_pass and label_name not in base_gaps:
                    new_fails.append((label_name, got_label))
            for label_name in base_gaps:
                if label_name in got and label_name not in failed:
                    recovered.append(label_name)

        if not args.no_report:
            write_report(
                args.report,
                binary,
                total_types,
                passed,
                failed,
                header_mode,
                args.n_rows,
                baseline,
                regressions,
                new_fails,
                recovered,
            )

        if args.update_baseline:
            os.makedirs(os.path.dirname(os.path.abspath(args.baseline)), exist_ok=True)
            with open(args.baseline, "w", encoding="utf-8") as f:
                json.dump(
                    {
                        "engine": "profile --files -o json-schema, isolated single-column",
                        "header_mode": header_mode,
                        "n_rows": args.n_rows,
                        "round_trip": f"{len(passed)}/{total_types}",
                        "passing": passed,
                        "acknowledged_gaps": failed,
                    },
                    f,
                    indent=2,
                    sort_keys=True,
                )
            print(
                f"Baseline updated: {args.baseline} "
                f"({len(passed)} passing, {len(failed)} acknowledged gaps)"
            )
            return 0

        if baseline is not None:
            if regressions:
                print(
                    f"\nREGRESSION ({len(regressions)}): "
                    "types that used to round-trip now fail:"
                )
                for label_name, got_label in sorted(regressions):
                    print(f"  {label_name} -> {got_label}")
                exit_code = 1
            if new_fails:
                print(
                    f"\nNEW UNACKNOWLEDGED FAILS ({len(new_fails)}): "
                    "new/changed examples that don't round-trip:"
                )
                for label_name, got_label in sorted(new_fails):
                    print(f"  {label_name} -> {got_label}")
                exit_code = 1
            if recovered:
                print(
                    f"\nGRADUATED ({len(recovered)}): acknowledged gaps now pass — "
                    "rerun with --update-baseline to lock in:"
                )
                for label_name in sorted(recovered):
                    print(f"  {label_name}")
            if exit_code == 0 and not recovered:
                print("OK — no regressions vs baseline.")
        else:
            print(
                f"\n{len(failed)} type(s) do not round-trip (no baseline gate). "
                f"See {args.report}"
            )

        if not args.no_report:
            print(f"Report: {args.report}")
        return exit_code
    except Fatal as exc:
        print(f"taxonomy examples: cannot answer -- {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
