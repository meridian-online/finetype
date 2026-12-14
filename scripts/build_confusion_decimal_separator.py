#!/usr/bin/env python3
"""Build the decimal comma vs decimal point confusion fixture under eval/confusion/decimal_separator/.

The fixture is the input to the decimal-separator confusion measurement
(eval/confusion/run.sh decimal_separator). It writes one single-column CSV per
column, so no column has siblings to borrow context from, and a 7-column
manifest in the format eval/profile_eval.sh reads.

Members (30 columns each, 100 values per column):

- representation.numeric.decimal_number        point decimal, optional comma thousands
- representation.numeric.decimal_number_comma  comma decimal, optional period thousands
- representation.numeric.integer_number        plain integers without grouping or fraction

Every column is headed `value`, so the measurement shows what the values alone
separate.

Both decimal members are stratified symmetrically in strata.csv across four
regimes that expose where the two conventions are distinguishable and where a
single separator before three digits is genuinely ambiguous:

- plain_unambiguous (10 columns): ungrouped decimals with 1, 2, or 4 fractional
  digits (or >= 4 integer digits) so values pass only their own rule
  (e.g. 3.14 / 1234.56 vs 3,14 / 1234,56).
- grouped_with_fraction (10 columns): thousands-grouped whole part plus decimal
  fraction (e.g. 1,234.56 vs 1.234,56), with every column containing grouped
  fractional values that pass only their own rule.
- grouped_whole_numbers (5 columns): thousands-grouped whole numbers with no
  fractional part, mixing single-group (1,234 / 1.234) and multi-group
  (1,234,567 / 1.234.567) values; the multi-group rows make the column
  unambiguous because no number has two decimal marks.
- ambiguous_three_digit_fraction (5 columns): ungrouped decimals with 1 to 3
  non-zero-leading integer digits and exactly 3 fractional digits (1.234 vs
  1,234), where every value passes both validation rules (3-decimal-place float
  under its own convention, or thousands-grouped integer under the opposite).

Plain integers are stratified across small_counts, signed_integers, and
large_integers (6 to 8 digits, avoiding 4-digit years and 10+ digit epochs).

The generator is seeded, so re-running it rewrites identical files.

Usage:
    python3 scripts/build_confusion_decimal_separator.py
"""
import csv
import random
from pathlib import Path

SEED = 20261214
COLUMNS_PER_MEMBER = 30
ROWS = 100

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "eval" / "confusion" / "decimal_separator"

DECIMAL_STRATA = (
    ["plain_unambiguous"] * 10
    + ["grouped_with_fraction"] * 10
    + ["grouped_whole_numbers"] * 5
    + ["ambiguous_three_digit_fraction"] * 5
)

INTEGER_STRATA = (
    ["small_counts"] * 10
    + ["signed_integers"] * 10
    + ["large_integers"] * 10
)


def fmt_grouped_int(n: int, group_sep: str) -> str:
    sign = "-" if n < 0 else ""
    s = f"{abs(n):,}"
    if group_sep != ",":
        s = s.replace(",", group_sep)
    return sign + s


def decimal_column(
    rng: random.Random, stratum: str, dec_sep: str, group_sep: str
) -> list[str]:
    allow_negative = rng.random() < 0.4
    if stratum == "plain_unambiguous":
        # Fixed 1, 2, or 4 decimal places, or mixed 1..4 (never pure 3-digit
        # fraction on 1..999).
        precision_mode = rng.choice(["1", "2", "4", "mixed"])
        values = []
        for _ in range(ROWS):
            sign = "-" if (allow_negative and rng.random() < 0.25) else ""
            whole = rng.choice(
                [
                    rng.randint(0, 99),
                    rng.randint(100, 9_999),
                    rng.randint(10_000, 999_999),
                ]
            )
            if precision_mode == "mixed":
                places = rng.choice([1, 2, 4])
            else:
                places = int(precision_mode)
            frac = rng.randint(0, 10**places - 1)
            values.append(f"{sign}{whole}{dec_sep}{frac:0{places}d}")
        return values

    if stratum == "grouped_with_fraction":
        # Half of columns have all values >= 1,000 (every row carries a group
        # separator); half mix small (< 1,000) and grouped (>= 1,000) values.
        all_grouped = rng.random() < 0.5
        places = rng.choice([1, 2, 2, 3])
        values = []
        for _ in range(ROWS):
            sign = "-" if (allow_negative and rng.random() < 0.2) else ""
            if all_grouped or rng.random() < 0.65:
                whole = rng.choice(
                    [
                        rng.randint(1_000, 9_999),
                        rng.randint(10_000, 999_999),
                        rng.randint(1_000_000, 99_999_999),
                    ]
                )
            else:
                whole = rng.randint(0, 999)
            frac = rng.randint(0, 10**places - 1)
            values.append(f"{sign}{fmt_grouped_int(whole, group_sep)}{dec_sep}{frac:0{places}d}")
        # Guarantee at least one grouped value with a fraction in every column.
        assert any(group_sep in v and dec_sep in v for v in values)
        return values

    if stratum == "grouped_whole_numbers":
        # Grouped integers with no decimal part. Every column includes multiple
        # values >= 1,000,000 (two group separators), making the convention
        # unambiguous.
        values = []
        for _ in range(ROWS):
            sign = "-" if (allow_negative and rng.random() < 0.15) else ""
            whole = rng.choice(
                [
                    rng.randint(1_000, 999_999),
                    rng.randint(1_000_000, 99_999_999),
                ]
            )
            values.append(f"{sign}{fmt_grouped_int(whole, group_sep)}")
        assert sum(1 for v in values if v.count(group_sep) >= 2) >= 10
        return values

    if stratum == "ambiguous_three_digit_fraction":
        # Every value has 1..999 as the whole part and exactly 3 fractional
        # digits (e.g. 1.234 or 123,456), so every single row passes both
        # decimal_number and decimal_number_comma.
        values = []
        for _ in range(ROWS):
            sign = "-" if (allow_negative and rng.random() < 0.15) else ""
            whole = rng.randint(1, 999)
            frac = rng.randint(0, 999)
            values.append(f"{sign}{whole}{dec_sep}{frac:03d}")
        return values

    raise ValueError(f"unknown decimal stratum: {stratum}")


def integer_column(rng: random.Random, stratum: str) -> list[str]:
    if stratum == "small_counts":
        top = rng.choice([20, 100, 500])
        return [str(rng.randint(0, top)) for _ in range(ROWS)]
    if stratum == "signed_integers":
        bound = rng.choice([500, 5_000, 50_000])
        vals = [rng.randint(-bound, bound) for _ in range(ROWS)]
        # Guarantee negative values appear in every signed_integers column.
        if not any(v < 0 for v in vals):
            vals[0] = -abs(vals[0]) - 1
        return [str(v) for v in vals]
    if stratum == "large_integers":
        # 6 to 8 digits mixed, away from 4-digit years and 10+ digit epochs.
        return [
            str(rng.randint(10 ** (d - 1), 10**d - 1))
            for d in (rng.choice([6, 7, 8]) for _ in range(ROWS))
        ]
    raise ValueError(f"unknown integer stratum: {stratum}")


def write_column(path: Path, values: list[str]) -> None:
    with path.open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["value"])
        for v in values:
            w.writerow([v])


def main() -> None:
    rng = random.Random(SEED)
    data = OUT / "data"
    data.mkdir(parents=True, exist_ok=True)
    for old in data.glob("*.csv"):
        old.unlink()

    rows = []
    strata = []

    def add(dataset: str, label: str, values: list[str], stratum: str) -> None:
        path = data / f"{dataset}.csv"
        write_column(path, values)
        rel = path.relative_to(REPO).as_posix()
        rows.append([dataset, rel, "value", label, f"repo://{rel}", "internal", "2026-12-12"])
        strata.append([dataset, stratum])

    assert len(DECIMAL_STRATA) == COLUMNS_PER_MEMBER
    for i, stratum in enumerate(DECIMAL_STRATA):
        vals = decimal_column(rng, stratum, dec_sep=".", group_sep=",")
        add(
            f"decimal_sep_point_{stratum}_{i:02d}",
            "representation.numeric.decimal_number",
            vals,
            stratum,
        )

    for i, stratum in enumerate(DECIMAL_STRATA):
        vals = decimal_column(rng, stratum, dec_sep=",", group_sep=".")
        add(
            f"decimal_sep_comma_{stratum}_{i:02d}",
            "representation.numeric.decimal_number_comma",
            vals,
            stratum,
        )

    assert len(INTEGER_STRATA) == COLUMNS_PER_MEMBER
    for i, stratum in enumerate(INTEGER_STRATA):
        vals = integer_column(rng, stratum)
        add(
            f"decimal_sep_integer_{stratum}_{i:02d}",
            "representation.numeric.integer_number",
            vals,
            stratum,
        )

    with (OUT / "manifest.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["dataset", "file_path", "column_name", "gt_label", "source_url", "licence", "fetched_date"])
        w.writerows(rows)
    with (OUT / "strata.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["dataset", "stratum"])
        w.writerows(strata)
    print(f"wrote {len(rows)} columns to {OUT.relative_to(REPO)}")


if __name__ == "__main__":
    main()
