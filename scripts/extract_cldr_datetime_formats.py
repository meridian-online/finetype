#!/usr/bin/env python3
"""Write each date-pattern locale's date-time joining pattern from CLDR.

CLDR keeps a locale's date and time patterns apart and joins them with a
third pattern, its dateTimeFormat: `{1}` stands for the formatted date and
`{0}` for the formatted time. en joins its short patterns with `{1}, {0}`
(`1/15/24, 3:04 PM`), fr with `{1} {0}` (`15/01/2024 15:04`), ee puts the
time first with `{0} {1}`. Without it, which locales write a given
timestamp shape cannot be worked out from cldr_date_patterns.tsv and
cldr_time_patterns.tsv alone.

Reads the Gregorian calendar's standard `dateTimeFormats` (full, long, medium,
short) from data/cldr/json/cldr-dates-full (fetched by
scripts/download_cldr.sh) and writes data/cldr/cldr_datetime_formats.tsv: one
row per locale in cldr_date_patterns.tsv and length, sorted by locale then
length (short, medium, long, full). The `-atTime` variants (`{1} 'at' {0}`)
are left out: they phrase an event in prose, not a timestamp. Standard library
only.

Usage: ./scripts/download_cldr.sh && python3 scripts/extract_cldr_datetime_formats.py
"""

import csv
import json
import sys
from pathlib import Path

CLDR = Path(__file__).resolve().parent.parent / "data" / "cldr"
DATES = CLDR / "json" / "cldr-dates-full" / "main"
OUT = CLDR / "cldr_datetime_formats.tsv"
LENGTHS = ("short", "medium", "long", "full")


def main() -> int:
    if not DATES.is_dir():
        print(f"{DATES} is missing: run scripts/download_cldr.sh first", file=sys.stderr)
        return 1
    with (CLDR / "cldr_date_patterns.tsv").open(newline="") as f:
        locales = sorted({r["locale"] for r in csv.DictReader(f, delimiter="\t")})
    rows = []
    for locale in locales:
        path = DATES / locale / "ca-gregorian.json"
        if not path.exists():
            print(f"{locale}: no ca-gregorian.json in cldr-dates-full", file=sys.stderr)
            return 1
        gregorian = json.loads(path.read_text())["main"][locale]["dates"]["calendars"]["gregorian"]
        joins = gregorian["dateTimeFormats"]
        for length in LENGTHS:
            pattern = joins[length]
            if "{0}" not in pattern or "{1}" not in pattern:
                print(f"{locale} {length}: {pattern!r} lacks {{0}} or {{1}}", file=sys.stderr)
                return 1
            rows.append((locale, length, pattern))
    with OUT.open("w", newline="") as f:
        w = csv.writer(f, delimiter="\t", lineterminator="\n", quoting=csv.QUOTE_NONE, escapechar="\\")
        w.writerow(["locale", "length", "ldml_pattern"])
        w.writerows(rows)
    distinct = len({p for _, _, p in rows})
    time_first = sum(1 for _, _, p in rows if p.index("{0}") < p.index("{1}"))
    print(
        f"wrote {len(rows)} rows ({len(locales)} locales) to {OUT.relative_to(CLDR.parent.parent)}; "
        f"{distinct} distinct patterns, {time_first} put the time first"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
