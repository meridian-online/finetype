#!/usr/bin/env python3
"""Re-measure the DuckDB version table in docs/DEVELOPMENT.md against the community registry.

docs/DEVELOPMENT.md carries a table: per DuckDB version, what the community build of
finetype answered to SELECT ft_version() on osx_arm64, on a dated run. Nothing
re-measured it after the registry republished, so a cell could go stale with
no one noticing. This does the measuring, on a schedule, and reports.

WHAT IT DOES
    1. Parse the table: one row per DuckDB version, each cell read into an
       outcome: a version string, "not published" (INSTALL fails with HTTP
       404), or "refused" (INSTALL serves a file the version refuses to load).
    2. For each row, download that DuckDB CLI release for this platform and
       run the README's two lines, INSTALL finetype FROM community; and
       LOAD finetype; then SELECT ft_version(), falling back to
       SELECT finetype_version() when the first name does not exist (the
       build that predates the ft_ names). Classify the result the same way
       and compare.
    3. List every stable DuckDB release at or above the table's lowest
       version that has no row.

A stale cell or a missing row is reported and the exit is 1. When the run
itself falls short, a row whose probe failed or a release list that could
not be fetched, the other cells are still compared, the report lists what
could not be measured apart from the stale cells, and the exit is 3 (2 is
argparse's usage error). `docs/DEVELOPMENT.md` is never edited: a cell is a measurement
with a date, and the fix is a new measurement a person commits.

It is a signal, not a gate. The workflow that runs it is scheduled and never
triggered by a pull request.

USAGE
    scripts/check_readme_version_table.py --self-test   # offline: parse, classify, compare
    scripts/check_readme_version_table.py --measure     # network: the real thing
    scripts/check_readme_version_table.py --measure --report report.md

Stdlib only.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import re
import subprocess
import tarfile
import sys
import tempfile
import urllib.request
import zipfile
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
README = ROOT / "docs/DEVELOPMENT.md"
RELEASES_URL = "https://api.github.com/repos/duckdb/duckdb/releases?per_page=100"

ROW_RE = re.compile(r"^> \| (\d+\.\d+\.\d+) \| (.*) \|\s*$")
VERSION_RE = re.compile(r"`finetype (\d+\.\d+\.\d+)`")
# DuckDB's refusal of a build made for another release, in the two wordings
# its releases print: "built specifically for DuckDB version 'vX'" (1.5) and
# "built for DuckDB version 'vX', but we can only load" (later). Matched
# this narrowly because every install error ends in a troubleshooting link
# carrying "?version=", so the bare word would call an outage a refusal.
REFUSED_RE = re.compile(r"built (?:specifically )?for duckdb version '", re.IGNORECASE)


@dataclass(frozen=True)
class Outcome:
    kind: str          # "version" | "not_published" | "refused" | "unreadable" | "error"
    detail: str = ""   # the version for "version", the message otherwise

    def __str__(self) -> str:
        return f"{self.kind}:{self.detail}" if self.detail else self.kind


@dataclass(frozen=True)
class Row:
    duckdb: str
    cell: str
    outcome: Outcome


def version_key(v: str) -> tuple[int, ...]:
    return tuple(int(p) for p in v.split("."))


def classify_cell(cell: str) -> Outcome:
    m = VERSION_RE.search(cell)
    if m:
        return Outcome("version", m.group(1))
    if "HTTP 404" in cell:
        return Outcome("not_published")
    if "refuses to load" in cell:
        return Outcome("refused")
    return Outcome("unreadable", cell)


def parse_table(text: str) -> list[Row]:
    rows = []
    for line in text.splitlines():
        m = ROW_RE.match(line)
        if m:
            rows.append(Row(m.group(1), m.group(2), classify_cell(m.group(2))))
    if not rows:
        raise SystemExit("no version-table rows found; the docs/DEVELOPMENT.md table shape changed")
    return rows


def classify_probe(install_out: str, load_out: str, version_out: str) -> Outcome:
    """Classify one DuckDB release's probe from the three statements' output.

    A refused build surfaces at INSTALL on some releases and at LOAD on others,
    so both outputs are read the same way: an HTTP 404 means no build is
    published, DuckDB's refusal of a build made for another release means the
    served build is for another DuckDB, and any other error is reported by
    its first line (the last is a troubleshooting link).
    """
    for out in (install_out, load_out):
        if "Error" not in out:
            continue
        if "HTTP 404" in out:
            return Outcome("not_published")
        if REFUSED_RE.search(out):
            return Outcome("refused")
        return Outcome("error", out.strip().splitlines()[0])
    m = re.search(r"finetype (\d+\.\d+\.\d+)", version_out)
    if m:
        return Outcome("version", m.group(1))
    return Outcome("error", version_out.strip().splitlines()[0] if version_out.strip() else "no output")


def missing_rows(rows: list[Row], releases: list[dict]) -> list[str]:
    """Stable releases at or above the table's lowest version with no row."""
    have = {r.duckdb for r in rows}
    floor = min(version_key(r.duckdb) for r in rows)
    out = []
    for rel in releases:
        if rel.get("prerelease") or rel.get("draft"):
            continue
        tag = rel.get("tag_name", "")
        if not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
            continue
        v = tag[1:]
        if version_key(v) >= floor and v not in have:
            out.append(v)
    return sorted(out, key=version_key)


def compare(rows: list[Row], measured: dict[str, Outcome]) -> list[str]:
    """The stale cells. A row whose probe failed is not compared: nothing in
    docs/DEVELOPMENT.md is known to be wrong, see `unmeasured`."""
    problems = []
    for r in rows:
        got = measured[r.duckdb]
        if got.kind == "error":
            continue
        if r.outcome.kind == "unreadable":
            problems.append(
                f"{r.duckdb}: cell is not readable as a version or a known failure: "
                f"{r.cell!r}; measured {got}"
            )
        elif got != r.outcome:
            problems.append(f"{r.duckdb}: docs/DEVELOPMENT.md says {r.outcome}, measured {got}")
    return problems


def unmeasured(rows: list[Row], measured: dict[str, Outcome]) -> list[str]:
    """The rows whose probe failed, with the failure."""
    return [f"{r.duckdb}: {measured[r.duckdb].detail}" for r in rows if measured[r.duckdb].kind == "error"]


# ── measurement ─────────────────────────────────────────────────────────────

def _major(version: str) -> int:
    return int(version.split(".")[0])


def cli_asset(version: str, system: str | None = None, machine: str | None = None) -> str:
    """The CLI release asset for this platform. DuckDB 2.0 renamed them and ships tarballs."""
    system = system or platform.system()
    machine = machine or platform.machine()
    arm = machine in ("arm64", "aarch64")
    if _major(version) >= 2:
        if system == "Darwin":
            return "duckdb-cli-osx-universal.tar.gz"
        if system == "Linux":
            return "duckdb-cli-linux-arm64.tar.gz" if arm else "duckdb-cli-linux-amd64.tar.gz"
    else:
        if system == "Darwin":
            return "duckdb_cli-osx-universal.zip"
        if system == "Linux":
            return "duckdb_cli-linux-aarch64.zip" if arm else "duckdb_cli-linux-amd64.zip"
    raise SystemExit(f"unsupported platform {system}/{machine}")


def extension_dir_setting(version: str, ext_dir: Path) -> str:
    """Point DuckDB at ext_dir. 2.0 deprecates the singular setting and prints the warning on stdout."""
    if _major(version) >= 2:
        return f"SET extension_directories=['{ext_dir}'];"
    return f"SET extension_directory='{ext_dir}';"


def fetch_cli(version: str, into: Path) -> Path:
    asset = cli_asset(version)
    url = f"https://github.com/duckdb/duckdb/releases/download/v{version}/{asset}"
    into.mkdir(parents=True, exist_ok=True)
    archive = into / asset
    with urllib.request.urlopen(url, timeout=120) as resp, open(archive, "wb") as fh:
        fh.write(resp.read())
    if asset.endswith(".tar.gz"):
        with tarfile.open(archive) as tf:
            tf.extract("duckdb", into, filter="data")
    else:
        with zipfile.ZipFile(archive) as zf:
            zf.extract("duckdb", into)
    exe = into / "duckdb"
    exe.chmod(0o755)
    return exe


def run_sql(exe: Path, version: str, ext_dir: Path, sql: str) -> str:
    proc = subprocess.run(
        [str(exe), "-noheader", "-csv", "-c", f"{extension_dir_setting(version, ext_dir)} {sql}"],
        capture_output=True, text=True, timeout=300,
    )
    return proc.stdout + proc.stderr


def probe(version: str, work: Path) -> Outcome:
    exe = fetch_cli(version, work / version)
    ext_dir = work / version / "ext"
    ext_dir.mkdir(parents=True, exist_ok=True)
    install_out = run_sql(exe, version, ext_dir, "INSTALL finetype FROM community;")
    if "Error" in install_out:
        return classify_probe(install_out, "", "")
    load_out = run_sql(exe, version, ext_dir, "LOAD finetype;")
    if "Error" in load_out:
        return classify_probe(install_out, load_out, "")
    version_out = run_sql(exe, version, ext_dir, "LOAD finetype; SELECT ft_version();")
    if "Catalog Error" in version_out:
        # The build predates the ft_ names (the 1.5.0 row); its old name answers.
        version_out = run_sql(exe, version, ext_dir, "LOAD finetype; SELECT finetype_version();")
    return classify_probe(install_out, load_out, version_out)


def fetch_releases() -> list[dict]:
    req = urllib.request.Request(RELEASES_URL, headers={"Accept": "application/vnd.github+json"})
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(req, timeout=60) as resp:
        return json.load(resp)


def measure_rows(rows: list[Row], prober) -> dict[str, Outcome]:
    """Probe every row. A row whose probe raises (a failed download, an
    unexpected archive, a timeout) is recorded as that row's error so the
    other rows still reach the report."""
    measured: dict[str, Outcome] = {}
    for r in rows:
        try:
            measured[r.duckdb] = prober(r.duckdb)
        except Exception as e:  # noqa: BLE001 - one row's failure must not lose the reading
            measured[r.duckdb] = Outcome("error", f"{type(e).__name__}: {e}")
        print(f"  {r.duckdb}: docs/DEVELOPMENT.md {r.outcome}, measured {measured[r.duckdb]}")
    return measured


def measure(readme: Path, report: Path | None) -> int:
    rows = parse_table(readme.read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        measured = measure_rows(rows, lambda v: probe(v, work))
    problems = compare(rows, measured)
    try:
        missing, releases_error = missing_rows(rows, fetch_releases()), None
    except Exception as e:  # noqa: BLE001 - the stale-cell half of the report still goes out
        missing, releases_error = [], f"{type(e).__name__}: {e}"
    text, code = render(
        len(rows),
        f"{platform.system()}/{platform.machine()}",
        problems,
        missing,
        releases_error,
        unmeasured(rows, measured),
    )
    print(text)
    if report:
        report.write_text(text + "\n", encoding="utf-8")
    return code


def render(
    n_rows: int,
    where: str,
    problems: list[str],
    missing: list[str],
    releases_error: str | None,
    failed: list[str] | None = None,
) -> tuple[str, int]:
    """The report text and the exit code: 0 when every cell matches and every
    release has a row, 1 when a cell is stale or a release has no row, 3 when
    the run itself fell short: a row that could not be measured, or a release
    list that could not be fetched (the other cells were still compared)."""
    failed = failed or []
    lines = [f"Re-measured {n_rows} rows on {where}.", ""]
    if problems:
        lines += ["Stale cells:"] + [f"- {p}" for p in problems] + [""]
    if missing:
        lines += ["DuckDB releases with no row:"] + [f"- {v}" for v in missing] + [""]
    if failed:
        lines += ["Rows that could not be measured (docs/DEVELOPMENT.md is not known to be wrong):"] + [f"- {f}" for f in failed] + [""]
    if releases_error:
        lines += [f"DuckDB release list unavailable ({releases_error}); releases with no row not checked.", ""]
    if not problems and not missing and not failed and not releases_error:
        lines.append("Every cell matches and every release has a row.")
    text = "\n".join(lines).rstrip("\n")
    if failed or releases_error:
        return text, 3
    return text, 1 if problems or missing else 0


# ── self-test ───────────────────────────────────────────────────────────────

FIXTURE = """\
> | DuckDB | `SELECT ft_version()` |
> |---|---|
> | 1.5.6 | `finetype 0.6.57` |
> | 1.5.2 | no build published — `INSTALL` fails with HTTP 404 |
> | 1.5.1 | `INSTALL` fails — the file served is the 1.5.0 build, which 1.5.1 refuses to load |
> | 1.5.0 | `ft_version()` does not exist — the build is `finetype 0.2.0`; `SELECT finetype_version()` answers |
"""


def self_test() -> int:
    passed = failed = 0

    def case(name: str, ok: bool, detail: str = "") -> None:
        nonlocal passed, failed
        if ok:
            passed += 1
            print(f"  [PASS] {name}")
        else:
            failed += 1
            print(f"  [FAIL] {name} {detail}")

    rows = parse_table(FIXTURE)
    case("parse_four_rows", [r.duckdb for r in rows] == ["1.5.6", "1.5.2", "1.5.1", "1.5.0"], str(rows))
    case("cell_version", rows[0].outcome == Outcome("version", "0.6.57"))
    case("cell_not_published", rows[1].outcome == Outcome("not_published"))
    case("cell_refused", rows[2].outcome == Outcome("refused"))
    case("cell_old_build_reads_its_version", rows[3].outcome == Outcome("version", "0.2.0"))
    case("cell_unreadable", classify_cell("something else entirely").kind == "unreadable")
    committed = parse_table(README.read_text(encoding="utf-8"))
    case("committed_readme_rows_all_readable", committed and all(r.outcome.kind != "unreadable" for r in committed), str([(r.duckdb, r.cell) for r in committed if r.outcome.kind == "unreadable"]))

    case("probe_version", classify_probe("", "", "finetype 0.6.57\n") == Outcome("version", "0.6.57"))
    # The messages below are the real ones, captured from the 1.5.1 and 1.5.2
    # CLIs on osx_arm64 on 2026-10-12; the load-time refusal is the shape
    # newer DuckDB releases print.
    link = "For more info, visit https://duckdb.org/docs/stable/extensions/troubleshooting?version=v1.5.2&platform=osx_arm64&extension=finetype"
    missing_build = 'HTTP Error: Failed to download extension "finetype" at URL "http://community-extensions.duckdb.org/v1.5.2/osx_arm64/finetype.duckdb_extension.gz" (HTTP 404)\n\nCandidate extensions: "inet", "fts"\n' + link
    case("probe_404", classify_probe(missing_build, "", "").kind == "not_published")
    case("probe_refused_at_install", classify_probe("IO Error: Failed to install 'finetype'\nThe file was built specifically for DuckDB version 'v1.5.0' and can only be loaded with that version of DuckDB. (this version of DuckDB is 'v1.5.1')", "", "").kind == "refused")
    case("probe_refused_at_load", classify_probe("", "Invalid Input Error: Failed to load 'finetype': The file was built for DuckDB version 'v1.5.0', but we can only load extensions built for DuckDB version 'v1.5.1'.", "").kind == "refused")
    outage = missing_build.replace("(HTTP 404)", "(HTTP 503)")
    case("probe_registry_outage_is_error_not_refused", classify_probe(outage, "", "").kind == "error", str(classify_probe(outage, "", "")))
    case("probe_other_error", classify_probe("", "", "Catalog Error: ft_version does not exist").kind == "error")

    measured = {
        "1.5.6": Outcome("version", "0.6.57"),
        "1.5.2": Outcome("not_published"),
        "1.5.1": Outcome("refused"),
        "1.5.0": Outcome("version", "0.2.0"),
    }
    case("compare_all_match", compare(rows, measured) == [])
    stale = dict(measured, **{"1.5.6": Outcome("version", "0.6.61")})
    case("compare_stale_version", any("1.5.6" in p and "0.6.61" in p for p in compare(rows, stale)))
    unreadable = parse_table(FIXTURE + "> | 1.4.4 | served, probably |\n")
    unreadable_problems = compare(unreadable, dict(measured, **{"1.4.4": Outcome("version", "0.6.0")}))
    case("compare_reports_unreadable", any("1.4.4" in p and "not readable" in p for p in unreadable_problems))
    case("compare_unreadable_carries_measured", any("1.4.4" in p and "measured version:0.6.0" in p for p in unreadable_problems), str(unreadable_problems))

    def prober(version: str) -> Outcome:
        if version == "1.5.2":
            raise OSError("download failed")
        return measured[version]

    got = measure_rows(rows, prober)
    case("probe_failure_does_not_abort", got["1.5.6"] == measured["1.5.6"] and got["1.5.0"] == measured["1.5.0"], str(got))
    case("probe_failure_is_that_row_s_error", got["1.5.2"].kind == "error" and "download failed" in got["1.5.2"].detail, str(got))

    releases = [
        {"tag_name": "v1.5.7", "prerelease": False},
        {"tag_name": "v1.5.6", "prerelease": False},
        {"tag_name": "v2.0.0", "prerelease": False},
        {"tag_name": "v2.0.0-dev", "prerelease": True},
        {"tag_name": "v1.4.4", "prerelease": False},
    ]
    case("missing_rows_above_floor", missing_rows(rows, releases) == ["1.5.7", "2.0.0"])
    case("prerelease_is_not_missing", "2.0.0-dev" not in missing_rows(rows, releases))

    errored = dict(measured, **{"1.5.1": Outcome("error", "URLError: timed out")})
    case("compare_skips_unmeasured_rows", compare(rows, errored) == [], str(compare(rows, errored)))
    case("unmeasured_lists_the_failed_row", unmeasured(rows, errored) == ["1.5.1: URLError: timed out"], str(unmeasured(rows, errored)))
    text, code = render(4, "Darwin/arm64", [], [], None, ["1.5.1: URLError: timed out"])
    case("render_unmeasured_exits_3", code == 3 and "could not be measured" in text and "Stale cells" not in text, text)

    text, code = render(4, "Darwin/arm64", [], [], None)
    case("render_clean_exits_0", code == 0 and "Every cell matches" in text, text)
    text, code = render(4, "Darwin/arm64", ["1.5.6: docs/DEVELOPMENT.md says version:0.6.57, measured version:0.6.61"], [], None)
    case("render_stale_exits_1", code == 1 and "Stale cells:" in text, text)
    text, code = render(4, "Darwin/arm64", [], ["2.0.0"], None)
    case("render_missing_exits_1", code == 1 and "- 2.0.0" in text, text)
    text, code = render(4, "Darwin/arm64", [], [], "HTTPError: 403")
    case("render_release_list_failure_exits_3", code == 3 and "HTTPError: 403" in text and "not checked" in text, text)

    # DuckDB 2.0 renamed its CLI assets and ships them as tarballs, and
    # deprecates `extension_directory`, printing the warning into the output
    # classify_probe reads. Asset names checked against the v1.5.6 and v2.0.0
    # release listings on 2026-10-22.
    case("asset_2x_darwin", cli_asset("2.0.0", "Darwin", "arm64") == "duckdb-cli-osx-universal.tar.gz")
    case("asset_2x_linux_arm", cli_asset("2.0.0", "Linux", "aarch64") == "duckdb-cli-linux-arm64.tar.gz")
    case("asset_2x_linux_x86", cli_asset("2.0.0", "Linux", "x86_64") == "duckdb-cli-linux-amd64.tar.gz")
    case("asset_1x_darwin", cli_asset("1.5.6", "Darwin", "arm64") == "duckdb_cli-osx-universal.zip")
    case("asset_1x_linux_arm", cli_asset("1.5.6", "Linux", "aarch64") == "duckdb_cli-linux-aarch64.zip")
    case("dir_setting_2x_is_the_list", extension_dir_setting("2.0.0", Path("/x")) == "SET extension_directories=['/x'];")
    case("dir_setting_1x_is_the_string", extension_dir_setting("1.5.6", Path("/x")) == "SET extension_directory='/x';")
    row_2x = parse_table(FIXTURE + "> | 2.0.0 | `finetype 0.6.62` |\n")
    case("cell_2x_row_reads", any(r.duckdb == "2.0.0" and r.outcome == Outcome("version", "0.6.62") for r in row_2x), str(row_2x))

    print(f"\nResults: {passed} passed, {failed} failed")
    return 0 if failed == 0 else 1


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--measure", action="store_true")
    parser.add_argument("--readme", type=Path, default=README)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if args.measure:
        return measure(args.readme, args.report)
    parser.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
