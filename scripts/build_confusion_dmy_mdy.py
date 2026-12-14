#!/usr/bin/env python3
"""Build the day-first vs month-first date confusion fixture under eval/confusion/dmy_mdy/.

The fixture is the input to the day-first vs month-first confusion measurement
(eval/confusion/run.sh dmy_mdy). It writes one single-column CSV per column,
so no column has siblings to borrow context from, and a 7-column manifest in
the format eval/profile_eval.sh reads.

Members (30 columns each, 100 values per column):

- datetime.date.dmy_slash   DD/MM/YYYY  (15/01/2024)
- datetime.date.mdy_slash   MM/DD/YYYY  (01/15/2024)
- datetime.date.dmy_dash    DD-MM-YYYY  (15-01-2024)
- datetime.date.mdy_dash    MM-DD-YYYY  (01-15-2024)

Every column is headed `value`, so the measurement shows what the values alone
separate.

Values with day <= 12 are genuinely ambiguous between day-first and month-first
order (04/07/2024 is both 4 July and 7 April). Each member's 30 columns are
therefore stratified in strata.csv into three regimes:

- unambiguous_dense (15 columns): calendar dates across full months, with at
  least 20 of the 100 rows having day > 12.
- unambiguous_sparse (5 columns): mostly days 1 to 12, with only 1 to 3 rows
  having day > 12 (sparse decisive evidence).
- ambiguous_day_le_12 (10 columns): every row has day <= 12 and month <= 12,
  so the values carry no information about whether day or month comes first.

The generator is seeded, so re-running it rewrites identical files.

Usage:
    python3 scripts/build_confusion_dmy_mdy.py
"""
import calendar
import csv
import datetime as dt
import random
from pathlib import Path

SEED = 20261213
COLUMNS_PER_MEMBER = 30
ROWS = 100

START_DATE = dt.date(1995, 1, 1)
END_DATE = dt.date(2030, 12, 31)
WINDOWS_DAYS = [90, 365, 3 * 365, 10 * 365]

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "eval" / "confusion" / "dmy_mdy"

MEMBERS = [
    ("dmy_slash", "datetime.date.dmy_slash", "%d/%m/%Y"),
    ("mdy_slash", "datetime.date.mdy_slash", "%m/%d/%Y"),
    ("dmy_dash", "datetime.date.dmy_dash", "%d-%m-%Y"),
    ("mdy_dash", "datetime.date.mdy_dash", "%m-%d-%Y"),
]

STRATA = (
    ["unambiguous_dense"] * 15
    + ["unambiguous_sparse"] * 5
    + ["ambiguous_day_le_12"] * 10
)


def random_ambiguous_date(rng: random.Random, year_lo: int, year_hi: int) -> dt.date:
    year = rng.randint(year_lo, year_hi)
    month = rng.randint(1, 12)
    day = rng.randint(1, 12)
    return dt.date(year, month, day)


def random_decisive_date(rng: random.Random, year_lo: int, year_hi: int) -> dt.date:
    year = rng.randint(year_lo, year_hi)
    month = rng.randint(1, 12)
    max_day = calendar.monthrange(year, month)[1]
    day = rng.randint(13, max_day)
    return dt.date(year, month, day)


def sample_dates(rng: random.Random, stratum: str) -> list[dt.date]:
    sorted_col = rng.random() < 0.5
    if stratum == "unambiguous_dense":
        window = rng.choice(WINDOWS_DAYS)
        max_start = (END_DATE - START_DATE).days - window
        start = START_DATE + dt.timedelta(days=rng.randint(0, max_start))
        dates = [start + dt.timedelta(days=rng.randint(0, window)) for _ in range(ROWS)]
        # Guarantee plenty of decisive rows (day > 12).
        while sum(1 for d in dates if d.day > 12) < 20:
            idx = rng.randrange(ROWS)
            dates[idx] = random_decisive_date(rng, start.year, (start + dt.timedelta(days=window)).year)
    elif stratum == "unambiguous_sparse":
        year_lo = rng.randint(2000, 2024)
        year_hi = min(2030, year_lo + rng.choice([1, 3, 6]))
        n_decisive = rng.randint(1, 3)
        dates = [random_ambiguous_date(rng, year_lo, year_hi) for _ in range(ROWS - n_decisive)]
        dates.extend(random_decisive_date(rng, year_lo, year_hi) for _ in range(n_decisive))
        rng.shuffle(dates)
        assert 1 <= sum(1 for d in dates if d.day > 12) <= 3
    elif stratum == "ambiguous_day_le_12":
        year_lo = rng.randint(2000, 2024)
        year_hi = min(2030, year_lo + rng.choice([1, 3, 8]))
        # Half draw uniformly from days 1..12; half mimic billing/reporting
        # schedules pinned to a few early days of the month (e.g. 1st, 5th, 10th).
        if rng.random() < 0.5:
            dates = [random_ambiguous_date(rng, year_lo, year_hi) for _ in range(ROWS)]
        else:
            allowed_days = rng.sample(range(1, 13), k=rng.choice([1, 2, 3]))
            dates = [
                dt.date(rng.randint(year_lo, year_hi), rng.randint(1, 12), rng.choice(allowed_days))
                for _ in range(ROWS)
            ]
        assert all(d.day <= 12 and d.month <= 12 for d in dates)
    else:
        raise ValueError(f"unknown stratum: {stratum}")

    if sorted_col:
        dates.sort()
    return dates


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

    assert len(STRATA) == COLUMNS_PER_MEMBER
    for short, label, fmt in MEMBERS:
        for i, stratum in enumerate(STRATA):
            dates = sample_dates(rng, stratum)
            values = [d.strftime(fmt) for d in dates]
            add(f"dmy_mdy_{short}_{stratum}_{i:02d}", label, values, stratum)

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
