#!/usr/bin/env python3
"""Score a finetype binary on real files: the open set and the held-out set.

  eval/real_files/score.py                       # both sets
  eval/real_files/score.py --set open --errors   # and list the open set's errors
  eval/real_files/score.py --binary target/release/finetype

Every column's answer is compared with its label by exact match and lands in
one of four outcomes, "generic" being the types in GENERIC below:

  right            the answer is the label
  wrong_specific   the answer is a specific type, and the label is not it
  mixed_generic    both are generic (or unknown), and they differ
  missed_specific  the label is specific, the answer is generic (or unknown)

A column whose file is missing, or whose bytes differ from the ones that were
labelled, is reported as not measured and is never counted as wrong. A file
that finetype fails on, or a labelled column absent from its answer, is a
failure: it is reported and the exit code is 1. So is a set that was only
partly measured, because its counts cannot show that no right answer was lost.

The held-out set's labels and answers live outside the checkout, and this
script prints counts only for it, on every path including errors. How the two
sets are used is in docs/REAL_FILE_LOOP.md.
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
OPEN_BASELINE = Path(__file__).resolve().parent / "open_baseline.tsv"
HELD_OUT_DIR = Path("~/.local/share/finetype/held-out")
SHIPPED = "shipped.tsv"
OUTCOMES = ("right", "wrong_specific", "mixed_generic", "missed_specific")
GENERIC = frozenset({
    "representation.text.word",
    "representation.text.plain_text",
    "representation.text.entity_name",
    "representation.discrete.categorical",
    "representation.identifier.alphanumeric_id",
    "representation.identifier.numeric_code",
    "representation.identifier.increment",
    "representation.numeric.integer_number",
    "representation.numeric.decimal_number",
    "unknown",
})

Key = tuple[str, str]  # file_path, column_name


def outcome(label: str, answer: str) -> str:
    if answer == label:
        return "right"
    if answer not in GENERIC:
        return "wrong_specific"
    return "mixed_generic" if label in GENERIC else "missed_specific"


@dataclass
class Column:
    file_path: str
    sha256: str
    name: str
    label: str
    # The answer to compare with, where there is one.
    before: str | None = None

    @property
    def key(self) -> Key:
        return self.file_path, self.name


@dataclass
class Result:
    answers: dict[Key, str] = field(default_factory=dict)
    missing: list[Column] = field(default_factory=list)
    changed: list[Column] = field(default_factory=list)
    failed: list[Column] = field(default_factory=list)

    def counts(self, columns: list[Column]) -> Counter[str]:
        return Counter(outcome(c.label, self.answers[c.key])
                       for c in columns if c.key in self.answers)


def read_tsv(path: Path) -> list[dict[str, str]]:
    with path.open(newline="", encoding="utf-8") as fh:
        return list(csv.DictReader(fh, delimiter="\t"))


def load_columns(path: Path) -> list[Column]:
    columns = [Column(r["file_path"], r["file_content_sha256"], r["column_name"],
                      r["gold_label"], r.get("shipped_label")) for r in read_tsv(path)]
    if len({c.key for c in columns}) != len(columns):
        raise ValueError("the label file names a column twice")
    return columns


def sha256(path: Path) -> str:
    with path.open("rb") as fh:
        return hashlib.file_digest(fh, "sha256").hexdigest()


def profile(binary: Path, files: list[Path], jobs: int) -> list[dict[str, str] | None]:
    """Each file's {column: label}, or None where finetype gave no answer.

    Runs in an empty directory with FINETYPE_MODEL unset, because finetype reads
    ./labels and ./models/default when they exist: from a checkout, a release
    binary would be scored on the checkout's taxonomy and model, not its own.
    Batch mode names its output after the input's stem, and stems repeat, so
    each file is given a numbered link.
    """
    env = {k: v for k, v in os.environ.items() if not k.startswith("FINETYPE_MODEL")}
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        for sub in ("cwd", "in", "out"):
            (work / sub).mkdir()
        links = []
        for i, path in enumerate(files):
            link = work / "in" / f"{i:05d}{path.suffix}"
            link.symlink_to(path.resolve())
            links.append(link)

        def run(shard: int) -> None:
            mine = links[shard::jobs]
            if not mine:
                return
            listing = work / f"files-{shard}.txt"
            listing.write_text("".join(f"{p}\n" for p in mine))
            # The exit code is not read: a batch can fail on one file and answer
            # the rest, and every file without an answer is reported.
            subprocess.run([str(binary), "profile", "--files", str(listing),
                            "--out-dir", str(work / "out"), "-o", "json-schema"],
                           cwd=work / "cwd", env=env, check=False,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

        with ThreadPoolExecutor(jobs) as pool:
            list(pool.map(run, range(jobs)))

        answers: list[dict[str, str] | None] = []
        for link in links:
            out = work / "out" / f"{link.stem}.json"
            try:
                props = json.loads(out.read_text())["properties"]
                answers.append({c: d["x-finetype-label"] for c, d in props.items()})
            except (OSError, ValueError, KeyError, TypeError):
                answers.append(None)
        return answers


def measure(binary: Path, columns: list[Column], locate: Callable[[str], Path],
            jobs: int) -> Result:
    result = Result()
    by_file: dict[str, list[Column]] = {}
    for c in columns:
        by_file.setdefault(c.file_path, []).append(c)
    present: list[str] = []
    for name, cols in by_file.items():
        path = locate(name)
        if not path.is_file():
            result.missing += cols
        else:
            digest = sha256(path)
            if any(c.sha256 != digest for c in cols):
                result.changed += cols
            else:
                present.append(name)
    for name, answer in zip(present, profile(binary, [locate(n) for n in present], jobs)):
        for c in by_file[name]:
            if answer is None or c.name not in answer:
                result.failed.append(c)
            else:
                result.answers[c.key] = answer[c.name]
    return result


def report(title: str, columns: list[Column], result: Result) -> None:
    counts = result.counts(columns)
    measured = sum(counts.values())
    print(f"{title}: {measured} of {len(columns)} columns measured, "
          f"{len({c.file_path for c in columns})} files")
    for name in OUTCOMES:
        print(f"  {name:<16}{counts[name]:>5}")
    for cols, why in ((result.missing, "not measured, file missing"),
                      (result.changed, "not measured, file differs from the labelled one"),
                      (result.failed, "FAILED, no answer from finetype")):
        if cols:
            print(f"  {len(cols)} columns {why}")
    compared = [c for c in columns if c.before is not None and c.key in result.answers]
    if compared:
        was = Counter(outcome(c.label, c.before or "") for c in compared)
        now_counts = result.counts(compared)
        lost = gained = altered = 0
        for c in compared:
            before, now = c.before == c.label, result.answers[c.key] == c.label
            lost += before and not now
            gained += now and not before
            altered += result.answers[c.key] != c.before
        print("  against shipped, same columns: "
              + ", ".join(f"{n} {was[n]} -> {now_counts[n]}" for n in OUTCOMES))
        print(f"  {altered} answers changed, {gained} newly right, {lost} right ones lost")


def score_open(binary: Path, args: argparse.Namespace) -> bool:
    columns = load_columns(OPEN_BASELINE)

    def locate(name: str) -> Path:
        # Corpus paths start gittables/; the rest are in the repository.
        if name.startswith("gittables/"):
            return args.gittables_dir / name.removeprefix("gittables/")
        return REPO / name

    result = measure(binary, columns, locate, args.jobs)
    report("Open set", columns, result)
    for c in columns:
        answer = result.answers.get(c.key)
        if answer is None:
            continue
        if c.before == c.label != answer:
            print(f"  LOST  {c.file_path}  {c.name}: {c.label} -> {answer}")
        elif args.errors and answer != c.label:
            print(f"  {outcome(c.label, answer)}  {c.file_path}  {c.name}: "
                  f"label {c.label}, answer {answer}")
    return not (result.missing or result.changed or result.failed)


def score_held_out(binary: Path, args: argparse.Namespace) -> bool:
    """Counts only. Nothing here may print a file, a column, a label or an answer."""
    root: Path = args.held_out_dir
    labels = root / "labels.tsv"
    if not labels.is_file():
        print("Held-out set: not measured, no labels.tsv in the held-out directory")
        return False
    if root.resolve().is_relative_to(REPO):
        print("Held-out set: refused, its directory is inside this checkout")
        return False
    columns = load_columns(labels)
    shipped = root / SHIPPED
    if shipped.is_file():
        before = {(r["file_path"], r["column_name"]): r["answer"] for r in read_tsv(shipped)}
        for c in columns:
            c.before = before.get(c.key)
    result = measure(binary, columns, lambda name: root / "files" / name, args.jobs)
    report("Held-out set", columns, result)
    if args.save_shipped:
        if result.missing or result.changed or result.failed:
            print("  not saved as shipped: some columns were not measured")
            return False
        with shipped.open("w", newline="", encoding="utf-8") as fh:
            out = csv.writer(fh, delimiter="\t", lineterminator="\n")
            out.writerow(["file_path", "column_name", "answer"])
            out.writerows([*c.key, result.answers[c.key]] for c in columns)
        print("  saved as the shipped version's answers")
    return not (result.missing or result.changed or result.failed)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--binary", default="finetype",
                    help="finetype binary to score (default: the one on PATH)")
    ap.add_argument("--set", choices=("open", "held-out", "both"), default="both")
    ap.add_argument("--errors", action="store_true",
                    help="list the open set's errors (the held-out set's are never listed)")
    ap.add_argument("--gittables-dir", type=Path,
                    default=Path(os.environ.get("GITTABLES_DIR", "~/datasets/gittables")))
    ap.add_argument("--held-out-dir", type=Path,
                    default=Path(os.environ.get("FINETYPE_HELD_OUT_DIR", HELD_OUT_DIR)))
    ap.add_argument("--save-shipped", action="store_true",
                    help="keep this run's held-out answers as the shipped version's, "
                         "for later runs to be compared with")
    ap.add_argument("--jobs", type=int, default=4, help="finetype processes at once")
    args = ap.parse_args()
    args.gittables_dir = args.gittables_dir.expanduser()
    args.held_out_dir = args.held_out_dir.expanduser()
    if args.jobs < 1:
        ap.error("--jobs must be at least 1")
    found = shutil.which(args.binary)
    if not found:
        ap.error(f"no executable at {args.binary}")
    binary = Path(found).resolve()

    ok = True
    if args.set in ("open", "both"):
        ok &= score_open(binary, args)
    if args.set in ("held-out", "both"):
        try:
            ok &= score_held_out(binary, args)
        except Exception as error:  # a traceback could carry a held-out name or label
            print(f"Held-out set: failed with {type(error).__name__}")
            ok = False
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
