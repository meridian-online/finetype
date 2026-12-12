#!/usr/bin/env python3
"""Build the ISO 8601 vs RFC 3339 confusion fixture under eval/confusion/iso_rfc/.

The fixture is the input to the ISO 8601 vs RFC 3339 confusion measurement
(eval/confusion/run.sh iso_rfc). It writes one single-column CSV per column,
so no column has siblings to borrow context from, and a 7-column manifest in
the format eval/profile_eval.sh reads.

Members (30 columns each, 100 values per column), covering the full 2x3 grid
of date/time separator (T vs space) by timezone indicator (Z, numeric offset,
or none) at whole-second precision:

- datetime.timestamp.iso_8601         T and Z            (2024-01-15T10:30:00Z)
- datetime.timestamp.iso_8601_offset  T and offset       (2024-01-15T10:30:00+05:30)
- datetime.timestamp.iso_seconds      T, no zone         (2024-01-15T10:30:00)
- datetime.timestamp.iso_space_zulu   Space and Z        (2024-01-15 10:30:00Z)
- datetime.timestamp.rfc_3339         Space and offset   (2024-01-15 10:30:00+05:30)
- datetime.timestamp.sql_standard     Space, no zone     (2024-01-15 10:30:00)

Every column is headed `value`, so the measurement shows what the values alone
separate. Instants fall between 2001-09-09 and 2033-05-18; each column covers a
window drawn from a minute up to ten years, and half are sorted like a log.

Alongside the manifest it writes strata.csv, splitting iso_8601_offset across
four of the forms its validation pattern accepts (colon offset, compact
colonless offset, hour-only short offset, and lowercase t separator) and
rfc_3339 across four whole-second forms its pattern accepts (colon offset,
compact colonless offset, space before offset, and lowercase z). Other forms
accepted by those patterns, such as one-digit-hour offsets (+5:30), a space
before Z or z, and fractional-second rfc_3339 values, are not included.

The generator is seeded, so re-running it rewrites identical files.

Usage:
    python3 scripts/build_confusion_iso_rfc.py
"""
import csv
import datetime as dt
import random
from pathlib import Path

SEED = 20261212
COLUMNS_PER_MEMBER = 30
ROWS = 100

LO = 1_000_000_000  # 2001-09-09T01:46:40Z
HI = 2_000_000_000  # 2033-05-18T03:33:20Z

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "eval" / "confusion" / "iso_rfc"

WINDOWS = [60, 3_600, 86_400, 30 * 86_400, 365 * 86_400, 3_650 * 86_400]

# Real-world UTC offsets as (sign, hours, minutes). Includes +00:00 and -00:00
# (RFC 3339 unknown local offset) as well as half-hour and 45-minute zones.
OFFSETS = [
    ("+", 0, 0),
    ("-", 0, 0),
    ("-", 8, 0),
    ("-", 5, 0),
    ("-", 3, 30),
    ("+", 1, 0),
    ("+", 2, 0),
    ("+", 5, 30),
    ("+", 5, 45),
    ("+", 8, 0),
    ("+", 9, 0),
    ("+", 10, 0),
    ("+", 12, 0),
]

WHOLE_HOUR_OFFSETS = [(s, h, m) for (s, h, m) in OFFSETS if m == 0]


def sample_instants(rng: random.Random) -> list[dt.datetime]:
    window = rng.choice(WINDOWS)
    start = rng.randint(LO, HI - window - 1)
    secs = [rng.randint(start, start + window) for _ in range(ROWS)]
    if rng.random() < 0.5:
        secs.sort()
    return [dt.datetime.fromtimestamp(s, tz=dt.timezone.utc) for s in secs]


def pick_column_offsets(
    rng: random.Random, pool: list[tuple[str, int, int]]
) -> list[tuple[str, int, int]]:
    # Half of offset columns share one fixed offset (single server/region);
    # half mix offsets across rows (multi-region API or event stream).
    if rng.random() < 0.5:
        fixed = rng.choice(pool)
        return [fixed] * ROWS
    return [rng.choice(pool) for _ in range(ROWS)]


def fmt_offset_colon(off: tuple[str, int, int]) -> str:
    sign, hh, mm = off
    return f"{sign}{hh:02d}:{mm:02d}"


def fmt_offset_compact(off: tuple[str, int, int]) -> str:
    sign, hh, mm = off
    return f"{sign}{hh:02d}{mm:02d}"


def fmt_offset_short(off: tuple[str, int, int]) -> str:
    sign, hh, _ = off
    return f"{sign}{hh:02d}"


def iso_8601_column(rng: random.Random) -> tuple[list[str], str]:
    vals = [t.strftime("%Y-%m-%dT%H:%M:%SZ") for t in sample_instants(rng)]
    return vals, "canonical"


def iso_seconds_column(rng: random.Random) -> tuple[list[str], str]:
    vals = [t.strftime("%Y-%m-%dT%H:%M:%S") for t in sample_instants(rng)]
    return vals, "canonical"


def iso_space_zulu_column(rng: random.Random) -> tuple[list[str], str]:
    vals = [t.strftime("%Y-%m-%d %H:%M:%SZ") for t in sample_instants(rng)]
    return vals, "canonical"


def sql_standard_column(rng: random.Random) -> tuple[list[str], str]:
    vals = [t.strftime("%Y-%m-%d %H:%M:%S") for t in sample_instants(rng)]
    return vals, "canonical"


def iso_8601_offset_column(rng: random.Random, stratum: str) -> list[str]:
    instants = sample_instants(rng)
    if stratum == "colon_offset":
        offs = pick_column_offsets(rng, OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%dT%H:%M:%S')}{fmt_offset_colon(o)}"
            for t, o in zip(instants, offs)
        ]
    if stratum == "compact_offset":
        offs = pick_column_offsets(rng, OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%dT%H:%M:%S')}{fmt_offset_compact(o)}"
            for t, o in zip(instants, offs)
        ]
    if stratum == "short_offset":
        offs = pick_column_offsets(rng, WHOLE_HOUR_OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%dT%H:%M:%S')}{fmt_offset_short(o)}"
            for t, o in zip(instants, offs)
        ]
    if stratum == "lowercase_t":
        offs = pick_column_offsets(rng, OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%dt%H:%M:%S')}{fmt_offset_colon(o)}"
            for t, o in zip(instants, offs)
        ]
    raise ValueError(f"unknown iso_8601_offset stratum: {stratum}")


def rfc_3339_column(rng: random.Random, stratum: str) -> list[str]:
    instants = sample_instants(rng)
    if stratum == "colon_offset":
        offs = pick_column_offsets(rng, OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%d %H:%M:%S')}{fmt_offset_colon(o)}"
            for t, o in zip(instants, offs)
        ]
    if stratum == "compact_offset":
        offs = pick_column_offsets(rng, OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%d %H:%M:%S')}{fmt_offset_compact(o)}"
            for t, o in zip(instants, offs)
        ]
    if stratum == "spaced_offset":
        offs = pick_column_offsets(rng, OFFSETS)
        return [
            f"{t.strftime('%Y-%m-%d %H:%M:%S')} {fmt_offset_colon(o)}"
            for t, o in zip(instants, offs)
        ]
    if stratum == "lowercase_z":
        return [t.strftime("%Y-%m-%d %H:%M:%Sz") for t in instants]
    raise ValueError(f"unknown rfc_3339 stratum: {stratum}")


ISO_OFFSET_STRATA = (
    ["colon_offset"] * 15
    + ["compact_offset"] * 5
    + ["short_offset"] * 5
    + ["lowercase_t"] * 5
)

RFC_3339_STRATA = (
    ["colon_offset"] * 15
    + ["compact_offset"] * 5
    + ["spaced_offset"] * 5
    + ["lowercase_z"] * 5
)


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

    for i in range(COLUMNS_PER_MEMBER):
        vals, stratum = iso_8601_column(rng)
        add(f"iso_rfc_iso_8601_{i:02d}", "datetime.timestamp.iso_8601", vals, stratum)

    assert len(ISO_OFFSET_STRATA) == COLUMNS_PER_MEMBER
    for i, stratum in enumerate(ISO_OFFSET_STRATA):
        vals = iso_8601_offset_column(rng, stratum)
        add(
            f"iso_rfc_iso_8601_offset_{stratum}_{i:02d}",
            "datetime.timestamp.iso_8601_offset",
            vals,
            stratum,
        )

    for i in range(COLUMNS_PER_MEMBER):
        vals, stratum = iso_seconds_column(rng)
        add(f"iso_rfc_iso_seconds_{i:02d}", "datetime.timestamp.iso_seconds", vals, stratum)

    for i in range(COLUMNS_PER_MEMBER):
        vals, stratum = iso_space_zulu_column(rng)
        add(
            f"iso_rfc_iso_space_zulu_{i:02d}",
            "datetime.timestamp.iso_space_zulu",
            vals,
            stratum,
        )

    assert len(RFC_3339_STRATA) == COLUMNS_PER_MEMBER
    for i, stratum in enumerate(RFC_3339_STRATA):
        vals = rfc_3339_column(rng, stratum)
        add(
            f"iso_rfc_rfc_3339_{stratum}_{i:02d}",
            "datetime.timestamp.rfc_3339",
            vals,
            stratum,
        )

    for i in range(COLUMNS_PER_MEMBER):
        vals, stratum = sql_standard_column(rng)
        add(
            f"iso_rfc_sql_standard_{i:02d}",
            "datetime.timestamp.sql_standard",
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
