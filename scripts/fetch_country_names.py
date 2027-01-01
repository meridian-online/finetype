#!/usr/bin/env python3
"""Build labels/sets/country_names.txt, which backs the country value-support check.

A `geography.location.country` label stands only when the values are names of
countries, so this list holds countries alone: `place_names.txt` also holds cities
and states. Sources: GeoNames countryInfo.txt (CC BY 4.0), the ISO 3166-1 short
names in eval/datasets/csv/countries.csv, and ALIASES below.

Usage:
  python3 scripts/fetch_country_names.py                     # fetch and write
  python3 scripts/fetch_country_names.py --countries FILE    # from a saved countryInfo.txt
"""
import argparse
import csv
import subprocess
from datetime import date
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "labels" / "sets" / "country_names.txt"
ISO = REPO / "eval" / "datasets" / "csv" / "countries.csv"
URL = "https://download.geonames.org/export/dump/countryInfo.txt"

# Short forms, former names, the United Kingdom's countries and common English
# variants that neither source lists.
ALIASES = [
    "us", "usa", "uk", "uae", "gb", "ussr", "drc",
    "great britain", "england", "scotland", "wales", "northern ireland",
    "burma", "cape verde", "congo", "czech republic", "czechoslovakia",
    "democratic republic of congo", "east germany", "east timor", "holland",
    "ivory coast", "korea", "macau", "macedonia", "micronesia", "palestine",
    "republic of korea", "republic of the congo", "serbia and montenegro",
    "south korea", "north korea", "soviet union", "swaziland", "turkey",
    "united states of america", "vatican city", "viet nam", "west germany",
    "yugoslavia", "zaire",
]

HEADER = """\
# Country names, lower-cased, for the country value-support check (column/support.rs).
# Names of countries and territories only, never cities or states.
# Source: GeoNames countryInfo.txt (https://www.geonames.org/, CC BY 4.0), the ISO
# 3166-1 short names, and the aliases in scripts/fetch_country_names.py, which
# writes this file. Snapshot: {date}.
"""


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--countries", help="a saved countryInfo.txt")
    args = ap.parse_args()
    if args.countries:
        saved = Path(args.countries)
        text = saved.read_text(encoding="utf-8")
        snapshot = date.fromtimestamp(saved.stat().st_mtime).isoformat()
    else:
        snapshot = date.today().isoformat()
        text = subprocess.run(["curl", "-fsS", "--max-time", "120", URL],
                              check=True, capture_output=True).stdout.decode("utf-8")
    names = {line.split("\t")[4] for line in text.splitlines()
             if line and not line.startswith("#")}
    if len(names) < 240:
        raise SystemExit(f"refusing to write a short list ({len(names)} countries)")
    with ISO.open(encoding="utf-8") as fh:
        names |= {row["name"] for row in csv.DictReader(fh)}
    names = {n.strip().lower() for n in names}
    # `The Netherlands` and `Netherlands, Kingdom of the` both hold the plain name.
    names |= {n.removeprefix("the ") for n in names}
    names |= {n.split(",")[0] for n in names}
    names = sorted(names | set(ALIASES))
    OUT.write_text(HEADER.format(date=snapshot) + "".join(f"{n}\n" for n in names), encoding="utf-8")
    print(f"wrote {len(names)} country names to {OUT.relative_to(REPO)}")


if __name__ == "__main__":
    main()
