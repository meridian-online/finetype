#!/usr/bin/env python3
"""Map each CLDR date pattern onto the FineType date types that accept it.

Reads data/cldr/cldr_date_patterns.tsv and labels/definitions_datetime.yaml,
renders each row's ldml_pattern for two fixed dates, and rewrites the
`finetype_types` column with every `datetime.date.*` type whose rule accepts
both renderings. A type accepts a rendering when its `validation.pattern`
matches it and, when the type has a `format_string`, the rendering means the
date rendered. For a universal type that is parsing the rendering with the
format and getting the date back. A locale_specific type's `format_string` is
one English example of a family of layouts, so it is read only for the fields
it names: the rendering must hold exactly those month and weekday names, at
the widths named, plus the day and the year.

The mapping is by layout. Month and weekday names are rendered in English and
digits in Latin, because the names and digits a locale writes are recorded in
cldr_month_names.tsv, cldr_weekday_names.tsv and cldr_numbering_systems.tsv.
The two dates are 2024-01-05 (single-digit day and month, so padding shows)
and 2024-11-25 (day above 12, so day-first and month-first part). A row that
no type accepts gets an empty `finetype_types`.

Rerun after adding or changing a date type:

    python3 scripts/map_cldr_date_types.py

The output is byte-identical on a rerun. Needs PyYAML.
"""

import csv
import datetime as dt
import re
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
TABLE = ROOT / "data" / "cldr" / "cldr_date_patterns.tsv"
DEFINITIONS = ROOT / "labels" / "definitions_datetime.yaml"

DATES = (dt.date(2024, 1, 5), dt.date(2024, 11, 25))

# Pattern letters this table uses (LDML field symbols). Anything else is an
# error, so a refreshed table with a new field cannot be mapped silently.
FIELD_RE = re.compile(r"'(?:[^']|'')*'|([A-Za-z])\1*")


def render(pattern: str, date: dt.date) -> str:
    """Render an LDML date pattern for one date, in English with Latin digits."""

    def field(m: re.Match) -> str:
        token = m.group(0)
        if token.startswith("'"):
            body = token[1:-1]
            return "'" if body == "" else body.replace("''", "'")
        letter, n = token[0], len(token)
        if letter == "y":
            return f"{date.year % 100:02d}" if n == 2 else str(date.year).zfill(n)
        if letter in "ML":
            if n <= 2:
                return str(date.month).zfill(n)
            return date.strftime("%b" if n == 3 else "%B")
        if letter == "d":
            return str(date.day).zfill(n)
        if letter in "Ec":
            return date.strftime("%a" if n <= 3 else "%A")
        if letter == "G":
            return "AD" if n <= 3 else "Anno Domini"
        raise ValueError(f"unhandled LDML field {token!r} in {pattern!r}")

    return FIELD_RE.sub(field, pattern)


NAME_DIRECTIVE_RE = re.compile(r"%[aAbB]")
WORD_RE = re.compile(r"[^\W\d_]+")
NUMBER_RE = re.compile(r"\d+")


def fields_match(fmt: str, text: str, date: dt.date) -> bool:
    """Whether a rendering holds exactly the fields a locale_specific type names.

    The type's validation pattern takes any word for a month or weekday name,
    so it cannot tell `Jan` from `January`, or a month from a literal such as
    the Ewe ordinal `lia`. Its `format_string` names which fields it holds:
    the rendering must carry exactly those names (at the widths named), a day
    and a year, and nothing else, in whatever order the pattern allows.
    """
    names = sorted(date.strftime(d) for d in NAME_DIRECTIVE_RE.findall(fmt))
    if sorted(WORD_RE.findall(text)) != names:
        return False
    numbers = NUMBER_RE.findall(text)
    years = {str(date.year), f"{date.year % 100:02d}"}
    return len(numbers) == 2 and any(
        int(a) == date.day and b in years for a, b in (numbers, numbers[::-1])
    )


def accepts(rule: dict, text: str, date: dt.date) -> bool:
    pattern = (rule.get("validation") or {}).get("pattern")
    if not pattern or not re.search(pattern, text):
        return False
    fmt = rule.get("format_string")
    if not fmt:
        return True
    if rule.get("designation") == "locale_specific":
        return fields_match(fmt, text, date)
    try:
        parsed = dt.datetime.strptime(text, fmt).date()
    except ValueError:
        return False
    return parsed == date


def main() -> int:
    definitions = yaml.safe_load(DEFINITIONS.read_text())
    date_types = {k: v for k, v in definitions.items() if k.startswith("datetime.date.")}

    with TABLE.open(newline="") as f:
        reader = csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE)
        rows = list(reader)

    fieldnames = ["locale", "length", "ldml_pattern", "normalized", "finetype_types", "note"]
    for row in rows:
        renderings = [render(row["ldml_pattern"], d) for d in DATES]
        matched = [
            key
            for key, rule in date_types.items()
            if all(accepts(rule, text, d) for text, d in zip(renderings, DATES))
        ]
        row["finetype_types"] = ",".join(matched)
        row.pop("finetype_type", None)

    with TABLE.open("w", newline="") as f:
        writer = csv.DictWriter(
            f, fieldnames=fieldnames, delimiter="\t", lineterminator="\n", quoting=csv.QUOTE_NONE, escapechar=None
        )
        writer.writeheader()
        writer.writerows(rows)

    counts: dict[str, int] = {}
    unmapped = 0
    for row in rows:
        if not row["finetype_types"]:
            unmapped += 1
        for key in filter(None, row["finetype_types"].split(",")):
            counts[key] = counts.get(key, 0) + 1
    for key, n in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"{n:5d}  {key}")
    print(f"{len(counts)} date types written by some locale; {unmapped} of {len(rows)} rows accepted by none")
    return 0


if __name__ == "__main__":
    sys.exit(main())
