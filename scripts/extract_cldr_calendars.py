#!/usr/bin/env python3
"""Write each date-pattern locale's default calendar from CLDR.

A CLDR date pattern says where the day, month and year go, not which calendar
counts them: shn-TH writes the year 2024 as 2567, because Thailand's default
calendar is `buddhist`, not `gregorian`. This table says which calendar each
locale's region prefers, so a reader of cldr_date_patterns.tsv can tell which
locales write a Gregorian year by default.

The calendar is the first entry of the region's list in cldr-core's
supplemental calendarPreferenceData. A locale that names no region (`th`,
`zh-Hant`) takes the region likelySubtags gives it (`th` -> `th-Thai-TH`). A
region the preference data does not list, macro-regions such as `419`
included, takes the list for `001` (the world), as CLDR specifies.

Reads data/cldr/json/cldr-core (fetched by scripts/download_cldr.sh) and
writes data/cldr/cldr_calendars.tsv: one row per locale in
cldr_date_patterns.tsv, sorted by locale. Standard library only.

Usage: ./scripts/download_cldr.sh && python3 scripts/extract_cldr_calendars.py
"""

import csv
import json
import sys
from pathlib import Path

CLDR = Path(__file__).resolve().parent.parent / "data" / "cldr"
SUPPLEMENTAL = CLDR / "json" / "cldr-core" / "supplemental"
OUT = CLDR / "cldr_calendars.tsv"


def split_tag(locale: str) -> tuple[str, str | None, str | None]:
    """Split a BCP 47 tag into language, script and region; variants are dropped."""
    parts = locale.split("-")
    lang, script, region = parts[0], None, None
    rest = parts[1:]
    if rest and len(rest[0]) == 4 and rest[0].isalpha():
        script = rest.pop(0)
    if rest and (
        (len(rest[0]) == 2 and rest[0].isalpha()) or (len(rest[0]) == 3 and rest[0].isdigit())
    ):
        region = rest.pop(0)
    return lang, script, region


def likely_region(lang: str, script: str | None, likely: dict[str, str]) -> str | None:
    """The region likelySubtags adds to a tag that names none, or None."""
    candidates = [f"{lang}-{script}", lang, f"und-{script}"] if script else [lang]
    for key in candidates:
        if key in likely:
            return split_tag(likely[key])[2]
    return None


def main() -> int:
    if not SUPPLEMENTAL.is_dir():
        print(f"{SUPPLEMENTAL} is missing: run scripts/download_cldr.sh first", file=sys.stderr)
        return 1
    prefs = json.loads((SUPPLEMENTAL / "calendarPreferenceData.json").read_text())[
        "supplemental"
    ]["calendarPreferenceData"]
    likely = json.loads((SUPPLEMENTAL / "likelySubtags.json").read_text())["supplemental"][
        "likelySubtags"
    ]
    with (CLDR / "cldr_date_patterns.tsv").open(newline="") as f:
        locales = sorted({r["locale"] for r in csv.DictReader(f, delimiter="\t")})
    rows = []
    for locale in locales:
        lang, script, region = split_tag(locale)
        if region is None:
            region = likely_region(lang, script, likely)
        if region is None:
            print(f"{locale}: likelySubtags gives no region", file=sys.stderr)
            return 1
        calendar = prefs.get(region, prefs["001"])[0]
        rows.append((locale, region, calendar))
    with OUT.open("w", newline="") as f:
        w = csv.writer(f, delimiter="\t", lineterminator="\n")
        w.writerow(["locale", "region", "default_calendar"])
        w.writerows(rows)
    other = [loc for loc, _, cal in rows if cal != "gregorian"]
    print(
        f"wrote {len(rows)} locales to {OUT.relative_to(CLDR.parent.parent)}; "
        f"{len(other)} default to a calendar other than gregorian: {' '.join(other)}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
