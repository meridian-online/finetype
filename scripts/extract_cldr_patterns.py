#!/usr/bin/env python3
"""Write CLDR's date and time patterns and month and weekday names per locale.

Reads the Gregorian calendar of every locale in data/cldr/json/cldr-dates-full
(fetched by scripts/download_cldr.sh) and writes, to data/cldr/:

    cldr_date_patterns.tsv   date pattern per locale and length (short, medium,
                             long, full), its shape with quoted literals and
                             direction marks removed, and a note naming the layout
    cldr_time_patterns.tsv   time pattern per locale and length, the time type
                             it writes and a note naming the layout
    cldr_month_names.tsv     the twelve month names, wide and abbreviated
    cldr_weekday_names.tsv   the seven weekday names, Monday first, wide and
                             abbreviated
    cldr_mapping_report.txt  how many patterns and names each table holds

CJK locales (ja, ko, yue, zh and their variants) are left out: their
`y年M月d日` layouts have no type yet. The locales in TARGET_LOCALES come first,
then every other locale, each group sorted.

The date table's `finetype_types` column is not computed here: it names every
date type that accepts the row's layout, which scripts/map_cldr_date_types.py
works out from the live taxonomy. A row whose locale, length and pattern are
unchanged keeps the value the table already has; a new or changed row gets an
empty value, and the script says how many so map_cldr_date_types.py can be
rerun. The output is byte-identical on a rerun. Standard library only.

Usage: ./scripts/download_cldr.sh && python3 scripts/extract_cldr_patterns.py
"""

import csv
import json
import re
import sys
from collections import Counter
from pathlib import Path

CLDR = Path(__file__).resolve().parent.parent / "data" / "cldr"
DATES = CLDR / "json" / "cldr-dates-full" / "main"
LENGTHS = ("short", "medium", "long", "full")
DAYS = ("mon", "tue", "wed", "thu", "fri", "sat", "sun")

CJK_LOCALES = {
    "ja", "zh", "zh-Hans", "zh-Hant", "zh-Hans-HK", "zh-Hans-MO", "zh-Hans-SG",
    "zh-Hant-HK", "zh-Hant-MO", "ko", "yue", "yue-Hans",
}
CJK_PREFIXES = ("ja-", "zh-", "ko-", "yue-")

# Written first, so the locales the date types were built from head each table.
TARGET_LOCALES = {
    "en", "en-US", "en-GB", "en-AU", "en-CA", "en-NZ", "en-IE", "en-ZA",
    "de", "de-AT", "de-CH", "fr", "fr-CA", "fr-CH", "fr-BE",
    "es", "es-MX", "es-AR", "es-CO", "it", "it-CH",
    "nl", "nl-BE", "pt", "pt-BR",
    "sv", "da", "nb", "nn", "fi",
    "pl", "cs", "sk", "hu", "ro", "hr", "sl", "bg", "sr-Latn",
    "lt", "lv", "et",
    "tr", "el", "uk", "ru",
    "ar",
}

RULE = "─" * 40


def normalize_pattern(pattern: str) -> str:
    """The pattern's shape: quoted literals, direction marks and trailing punctuation removed."""
    stripped = re.sub(r"'[^']*'\.?", "", pattern)
    stripped = re.sub(r"[‏‎ ]", "", stripped)
    stripped = re.sub(r"\s+", " ", stripped).strip()
    return stripped.rstrip(".,،")


# (shape, note) for numeric date layouts, tried in order on the normalised pattern.
DATE_LAYOUTS = (
    (r"^y+-MM?-dd?$", "YMD dash"),
    (r"^M/d/y+$", "MDY slash"),
    (r"^MM?/dd?/y+$", "MDY slash padded"),
    (r"^d/M/y+$", "DMY slash"),
    (r"^dd?/MM?/y+$", "DMY slash padded"),
    (r"^dd?\.\s*MM?\.\s*y+\.?$", "DMY dot"),
    (r"^dd?\.\s+M\.\s+y+\.?$", "DMY space-dot"),
    (r"^dd?-MM?-y+$", "DMY dash"),
    (r"^y+\.\s*MM?\.\s*dd?\.?$", "YMD dot (Hungarian style)"),
    (r"^y+/MM?/dd?$", "YMD slash"),
    (r"^y{2}/M/d$", "short YMD slash"),
    (r"^dd?,MM?,y+$", "DMY comma"),
    (r"^dd?\s+MM\s+y+$", "DMY space"),
    (r"^dd?/MM\s+y+$", "DMY slash-space"),
    (r"^y{2}-MM-dd$", "short YMD dash"),
    (r"^MM-dd-y{2}$", "short MDY dash"),
    (r"^dd-MM-y{2}$", "short DMY dash"),
    (r"^y{4}MM?dd?$", "compact YMD"),
)


def date_note(pattern: str) -> str:
    """A short name for a date pattern's layout."""
    norm = normalize_pattern(pattern)
    for shape, note in DATE_LAYOUTS:
        if re.match(shape, norm):
            return note
    if "MMM" in norm and "MMMM" not in norm:
        return "abbreviated month"
    if "EEEE" in norm and "MMMM" in norm:
        return "weekday + full month"
    if ("EEE" in norm or "cccc" in norm) and "MMMM" in norm:
        return "weekday + full month (alt)"
    if "MMMM" in norm:
        return "full month"
    return f"unrecognized: {norm}"


def time_type_and_note(pattern: str) -> tuple[str, str]:
    """The time type a time pattern writes, by clock and whether it has seconds."""
    no_tz = re.sub(r"\s*z+\s*", "", normalize_pattern(pattern)).strip()
    has_12h = "h" in no_tz.lower().split(":")[0] if ":" in no_tz else False
    has_seconds = no_tz.count(":") >= 2 or "ss" in no_tz
    if "a" in no_tz or (has_12h and "H" not in no_tz):
        if has_seconds:
            return "datetime.time.hms_12h", "12h with seconds"
        return "datetime.time.hm_12h", "12h without seconds"
    if has_seconds:
        return "datetime.time.hms_24h", "24h with seconds"
    return "datetime.time.hm_24h", "24h without seconds"


def names(gregorian: dict, section: str, width: str) -> list[str]:
    """Month or weekday names at one width: format context, else stand-alone."""
    contexts = gregorian[section]
    container = contexts.get("format", {}).get(width) or contexts.get("stand-alone", {}).get(width)
    if not container:
        return []
    keys = [str(i) for i in range(1, 13)] if section == "months" else DAYS
    return [container[k] for k in keys if k in container]


def is_cjk(locale: str) -> bool:
    return locale in CJK_LOCALES or locale.startswith(CJK_PREFIXES)


def read_existing_types() -> dict[tuple[str, str, str], str]:
    """The date table's current finetype_types, keyed by locale, length and pattern."""
    path = CLDR / "cldr_date_patterns.tsv"
    if not path.exists():
        return {}
    with path.open(newline="") as f:
        reader = csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE)
        if "finetype_types" not in (reader.fieldnames or []):
            return {}
        return {(r["locale"], r["length"], r["ldml_pattern"]): r["finetype_types"] for r in reader}


def write_tsv(name: str, header: list[str], rows: list[list[str]]) -> None:
    with (CLDR / name).open("w", newline="") as f:
        for row in [header, *rows]:
            if any("\t" in cell or "\n" in cell for cell in row):
                raise ValueError(f"{name}: a cell holds a tab or newline: {row!r}")
            f.write("\t".join(row) + "\n")


def main() -> int:
    if not DATES.is_dir():
        print(f"{DATES} is missing: run scripts/download_cldr.sh first", file=sys.stderr)
        return 1
    available = sorted(p.name for p in DATES.iterdir() if p.is_dir())
    skipped = [loc for loc in available if is_cjk(loc)]
    kept = [loc for loc in available if not is_cjk(loc)]
    locales = [loc for loc in kept if loc in TARGET_LOCALES] + [
        loc for loc in kept if loc not in TARGET_LOCALES
    ]

    existing = read_existing_types()
    date_rows, time_rows, month_rows, weekday_rows = [], [], [], []
    time_types: Counter[str] = Counter()
    name_counts: Counter[str] = Counter()
    unmapped = 0
    for locale in locales:
        path = DATES / locale / "ca-gregorian.json"
        if not path.exists():
            continue
        gregorian = json.loads(path.read_text())["main"][locale]["dates"]["calendars"]["gregorian"]
        for length in LENGTHS:
            pattern = gregorian.get("dateFormats", {}).get(length)
            if isinstance(pattern, str) and pattern:
                types = existing.get((locale, length, pattern))
                if types is None:
                    types, unmapped = "", unmapped + 1
                date_rows.append(
                    [locale, length, pattern, normalize_pattern(pattern), types, date_note(pattern)]
                )
        for length in LENGTHS:
            pattern = gregorian.get("timeFormats", {}).get(length)
            if isinstance(pattern, str) and pattern:
                time_type, note = time_type_and_note(pattern)
                time_types[time_type] += 1
                time_rows.append([locale, length, pattern, time_type, note])
        for section, rows in (("months", month_rows), ("days", weekday_rows)):
            for width in ("wide", "abbreviated"):
                found = names(gregorian, section, width)
                if found:
                    rows.append([locale, width, *found])
                    name_counts[f"{section} {width}"] += 1

    write_tsv(
        "cldr_date_patterns.tsv",
        ["locale", "length", "ldml_pattern", "normalized", "finetype_types", "note"],
        date_rows,
    )
    write_tsv(
        "cldr_time_patterns.tsv",
        ["locale", "length", "ldml_pattern", "finetype_type", "note"],
        time_rows,
    )
    write_tsv(
        "cldr_month_names.tsv",
        ["locale", "width", *(f"month_{i}" for i in range(1, 13))],
        month_rows,
    )
    write_tsv("cldr_weekday_names.tsv", ["locale", "width", *DAYS], weekday_rows)

    report = [
        "=" * 72,
        "CLDR → FineType Pattern Mapping Report",
        "=" * 72,
        "",
        f"Locales processed:  {len(locales)}",
        f"CJK locales excluded: {len(skipped)} ({', '.join(skipped)})",
        "",
        RULE,
        "DATE FORMAT COVERAGE",
        RULE,
        "",
        "The date-type mapping is no longer kept here. cldr_date_patterns.tsv",
        "carries it in its finetype_types column, which",
        "scripts/map_cldr_date_types.py computes from the live taxonomy and",
        "prints a per-type count for. The per-type pattern lists that used to",
        "close this report were all for date types and were removed with it.",
        "",
        RULE,
        "TIME FORMAT COVERAGE",
        RULE,
        "",
        "FineType type distribution:",
        *(f"  {t:50s}  {n:4d}" for t, n in sorted(time_types.items(), key=lambda kv: -kv[1])),
        "",
        f"  Total patterns: {sum(time_types.values())}",
        "",
        RULE,
        "MONTH & WEEKDAY NAME COVERAGE",
        RULE,
        "",
        f"Locales with month names (wide):      {name_counts['months wide']}",
        f"Locales with month names (abbrev):     {name_counts['months abbreviated']}",
        f"Locales with weekday names (wide):     {name_counts['days wide']}",
        f"Locales with weekday names (abbrev):   {name_counts['days abbreviated']}",
        "",
    ]
    (CLDR / "cldr_mapping_report.txt").write_text("\n".join(report))

    print(
        f"wrote {len(date_rows)} date and {len(time_rows)} time patterns and "
        f"{len(month_rows)} month and {len(weekday_rows)} weekday name rows "
        f"({len(locales)} locales, {len(skipped)} CJK left out) to {CLDR.relative_to(CLDR.parent.parent)}"
    )
    if unmapped:
        print(
            f"{unmapped} date rows are new or changed and have no finetype_types: "
            "run python3 scripts/map_cldr_date_types.py"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
