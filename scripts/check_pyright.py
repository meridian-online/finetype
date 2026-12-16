#!/usr/bin/env python3
"""Run pyright and fail if any file listed in pyrightconfig.json is dropped.

WHY THIS EXISTS
    pyright auto-excludes `**/.*` whenever `exclude` is omitted or empty in
    pyrightconfig.json, even when `include` names a file under a hidden
    directory such as `.github/scripts/gate-self-tests.py`. Bare `pyright` then
    exits 0 while silently skipping that file.

    This gate parses pyrightconfig.json's `include` list, verifies every entry
    is a distinct existing file, runs `pyright --outputjson`, surfaces any type
    diagnostics, and requires `summary.filesAnalyzed` to equal the number of
    included files.

USAGE
    python3 scripts/check_pyright.py
    python3 scripts/check_pyright.py --pyright "npx --yes pyright@1.1.411"
    python3 scripts/check_pyright.py --self-test

EXIT CODES
    0  every included file was analysed and pyright reported zero errors
    1  findings -- a dropped or extra file, a type error, or an invalid include
    2  the check could not run -- unreadable config, missing pyright, or bad JSON

Stdlib only.
"""

from __future__ import annotations

import argparse
import json
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_CONFIG = ROOT / "pyrightconfig.json"
GLOB_CHARS = frozenset("*?[")


class Fatal(Exception):
    """The check could not run. Exit 2, never a verdict."""


def strip_jsonc_comments(text: str) -> str:
    """Remove // and /* */ comments from JSONC while preserving strings and newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    in_string = False

    while i < n:
        ch = text[i]
        if in_string:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(text[i + 1])
                i += 2
                continue
            if ch == '"':
                in_string = False
            i += 1
            continue

        if ch == '"':
            in_string = True
            out.append(ch)
            i += 1
            continue

        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue

        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            i += 2
            closed = False
            while i + 1 < n:
                if text[i] == "*" and text[i + 1] == "/":
                    i += 2
                    closed = True
                    break
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            if not closed:
                raise ValueError("unterminated /* ... */ block comment")
            continue

        out.append(ch)
        i += 1

    return "".join(out)


def parse_config(config_path: Path) -> dict[str, object]:
    """Read and parse a JSONC pyrightconfig.json file."""
    try:
        raw_text = config_path.read_text(encoding="utf-8")
    except OSError as exc:
        raise Fatal(f"could not read {config_path}: {exc}") from exc

    try:
        stripped = strip_jsonc_comments(raw_text)
        data: object = json.loads(stripped)
    except (ValueError, json.JSONDecodeError) as exc:
        raise Fatal(f"invalid JSONC in {config_path}: {exc}") from exc

    if not isinstance(data, dict):
        raise Fatal(f"{config_path}: top-level JSON value must be an object, got {type(data).__name__}")

    return data


def validate_config(
    config: dict[str, object],
    config_dir: Path,
    config_label: str,
) -> tuple[list[str], list[str], bool]:
    """Validate `include` (and `ignore`) entries in pyrightconfig.json.

    Returns (include_entries, problems, can_compare_count).
    `can_compare_count` is False when `include` itself is missing, empty, or
    contains non-file / duplicate / glob entries so `len(include)` is not a
    valid expected file count.
    """
    problems: list[str] = []

    raw_ignore = config.get("ignore")
    if raw_ignore is not None:
        if not isinstance(raw_ignore, list):
            problems.append(f"{config_label}: `ignore` must be a list when present")
        elif raw_ignore:
            problems.append(
                f"{config_label}: `ignore` is non-empty ({len(raw_ignore)} entr"
                f"{'y' if len(raw_ignore) == 1 else 'ies'}); pyright still counts "
                "ignored files in filesAnalyzed while suppressing their diagnostics"
            )

    raw_include = config.get("include")
    if not isinstance(raw_include, list) or not raw_include:
        problems.append(f"{config_label}: `include` must be a non-empty list of file paths")
        return [], problems, False

    entries: list[str] = []
    seen: dict[Path, str] = {}
    include_valid = True

    for idx, item in enumerate(raw_include):
        if not isinstance(item, str) or not item.strip():
            problems.append(f"{config_label}: include[{idx}] must be a non-empty string")
            include_valid = False
            continue
        if any(ch in GLOB_CHARS for ch in item):
            problems.append(
                f"{config_label}: include entry {item!r} contains a glob character; "
                "list explicit file paths so filesAnalyzed matches len(include)"
            )
            include_valid = False
            continue
        target = (config_dir / item).resolve()
        if target.is_dir():
            problems.append(
                f"{config_label}: include entry {item!r} is a directory, not a file; "
                "list explicit file paths so filesAnalyzed matches len(include)"
            )
            include_valid = False
            continue
        if not target.is_file():
            problems.append(f"{config_label}: include entry {item!r} does not exist")
            include_valid = False
            continue
        if target in seen:
            problems.append(
                f"{config_label}: include entry {item!r} duplicates {seen[target]!r}"
            )
            include_valid = False
            continue
        seen[target] = item
        entries.append(item)

    return entries, problems, include_valid


def _is_strict_int(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def format_diagnostics(payload: dict[str, object], config_dir: Path) -> list[str]:
    """Render pyright's generalDiagnostics into readable lines."""
    raw_diags = payload.get("generalDiagnostics")
    if not isinstance(raw_diags, list):
        return []

    lines: list[str] = []
    root_resolved = config_dir.resolve()
    for diag in raw_diags:
        if not isinstance(diag, dict):
            continue
        file_raw = str(diag.get("file", "<unknown>"))
        try:
            file_display = str(Path(file_raw).resolve().relative_to(root_resolved))
        except (OSError, ValueError):
            file_display = file_raw
        severity = str(diag.get("severity", "error"))
        message = str(diag.get("message", "")).replace("\n", " | ")
        rule = diag.get("rule")
        rule_suffix = f" ({rule})" if isinstance(rule, str) and rule else ""

        loc = ""
        rng = diag.get("range")
        if isinstance(rng, dict):
            start = rng.get("start")
            if isinstance(start, dict):
                line_num = start.get("line")
                char_num = start.get("character")
                if _is_strict_int(line_num) and _is_strict_int(char_num):
                    assert isinstance(line_num, int) and isinstance(char_num, int)
                    loc = f":{line_num + 1}:{char_num + 1}"

        lines.append(f"{file_display}{loc} - {severity}: {message}{rule_suffix}")
    return lines


def evaluate_report(
    include_entries: list[str],
    returncode: int,
    payload: dict[str, object],
    config_dir: Path,
    config_label: str,
) -> tuple[list[str], list[str], int, str]:
    """Compare pyright --outputjson's summary against `include` and diagnostics.

    Returns (problems, diagnostics, files_analyzed, version).
    """
    summary = payload.get("summary")
    if not isinstance(summary, dict):
        raise Fatal("pyright JSON output is missing a `summary` object")

    files_analyzed = summary.get("filesAnalyzed")
    error_count = summary.get("errorCount")
    if not _is_strict_int(files_analyzed) or not _is_strict_int(error_count):
        raise Fatal(
            "pyright JSON summary must carry integer `filesAnalyzed` and `errorCount`"
        )
    assert isinstance(files_analyzed, int) and isinstance(error_count, int)

    raw_version = payload.get("version")
    version = raw_version if isinstance(raw_version, str) and raw_version else "unknown"

    diagnostics = format_diagnostics(payload, config_dir)
    problems: list[str] = []

    expected = len(include_entries)
    if files_analyzed < expected:
        dropped = expected - files_analyzed
        problems.append(
            f"pyright analysed {files_analyzed} of {expected} files listed in "
            f"{config_label}'s `include` ({dropped} silently dropped -- check "
            "`exclude` for patterns such as pyright's default `**/.*` auto-exclusion)"
        )
    elif files_analyzed > expected:
        extra = files_analyzed - expected
        problems.append(
            f"pyright analysed {files_analyzed} files, {extra} more than the "
            f"{expected} listed in {config_label}'s `include`"
        )

    if error_count > 0:
        problems.append(
            f"pyright reported {error_count} type error"
            f"{'' if error_count == 1 else 's'}"
        )
    elif returncode != 0:
        problems.append(f"pyright exited {returncode} with errorCount=0")

    return problems, diagnostics, files_analyzed, version


def run_pyright(pyright_cmd: list[str], config_path: Path) -> tuple[int, dict[str, object]]:
    """Invoke pyright --outputjson and return (returncode, parsed_json)."""
    cmd = [*pyright_cmd]
    if config_path.name != "pyrightconfig.json":
        cmd.extend(["--project", str(config_path)])
    cmd.append("--outputjson")

    try:
        proc = subprocess.run(
            cmd,
            cwd=config_path.parent,
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError as exc:
        raise Fatal(
            f"could not run {pyright_cmd[0]!r}: {exc} "
            '(install pyright, pass --pyright "npx --yes pyright@1.1.411", or run `make types`)'
        ) from exc

    if proc.returncode not in (0, 1):
        detail = (proc.stderr or proc.stdout).strip().splitlines()
        hint = detail[0] if detail else "<no output>"
        raise Fatal(f"pyright exited {proc.returncode} (tool/config error): {hint}")

    try:
        payload: object = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        snippet = proc.stdout.strip().splitlines()
        head = snippet[0] if snippet else "<empty stdout>"
        raise Fatal(f"could not parse pyright --outputjson output: {exc} ({head})") from exc

    if not isinstance(payload, dict):
        raise Fatal(
            f"pyright --outputjson output must be a JSON object, got {type(payload).__name__}"
        )

    return proc.returncode, payload


def check(config_path: Path, pyright_cmd: list[str]) -> int:
    """Run the full pyright check and print its verdict. Returns exit code 0/1/2."""
    config_label = config_path.name
    config = parse_config(config_path)
    include_entries, config_problems, can_compare = validate_config(
        config, config_path.parent, config_label
    )

    if not can_compare:
        print(f"pyright check FAILED ({config_path}):", file=sys.stderr)
        for problem in config_problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1

    returncode, payload = run_pyright(pyright_cmd, config_path)
    report_problems, diagnostics, files_analyzed, version = evaluate_report(
        include_entries, returncode, payload, config_path.parent, config_label
    )

    for line in diagnostics:
        print(line, file=sys.stderr if (report_problems or config_problems) else sys.stdout)

    all_problems = [*config_problems, *report_problems]
    if all_problems:
        print(f"pyright check FAILED ({config_path}):", file=sys.stderr)
        for problem in all_problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1

    print(
        f"pyright {version}: analysed {files_analyzed}/{len(include_entries)} "
        "included files, 0 errors"
    )
    return 0


# ══════════════════════════════════════════════════════════════════════════════
# SELF-TEST -- a gate that is only known to pass is not known to detect
# ══════════════════════════════════════════════════════════════════════════════


def _run_cli(argv: list[str]) -> tuple[int, str]:
    """Run THIS script as a subprocess and return (exit_code, combined_output)."""
    proc = subprocess.run(
        [sys.executable, str(Path(__file__).resolve()), *argv],
        capture_output=True,
        text=True,
        check=False,
    )
    return proc.returncode, proc.stdout + proc.stderr


def _unit_cases() -> int:
    failed = 0

    def expect(name: str, ok: bool, detail: str = "") -> None:
        nonlocal failed
        if ok:
            print(f"  ok   {name}")
        else:
            print(f"  MISS {name}" + (f": {detail}" if detail else ""))
            failed += 1

    # JSONC comment stripping
    sample = (
        '// leading comment\n'
        '{\n'
        '  /* block\n'
        '     comment */\n'
        '  "url": "https://example.com/a/*b*/", // trailing\n'
        '  "quote": "a \\" // b"\n'
        '}\n'
    )
    parsed = json.loads(strip_jsonc_comments(sample))
    expect(
        "JSONC strips // and /* */ comments without touching strings",
        parsed == {"url": "https://example.com/a/*b*/", "quote": 'a " // b'},
        f"got {parsed!r}",
    )

    unterminated_raised = False
    try:
        strip_jsonc_comments('{"a": 1} /* never closed')
    except ValueError:
        unterminated_raised = True
    expect("JSONC refuses unterminated block comment", unterminated_raised)

    # Config validation
    with tempfile.TemporaryDirectory() as tmpdir:
        root = Path(tmpdir)
        (root / "scripts").mkdir()
        (root / "scripts" / "a.py").write_text("x: int = 1\n", encoding="utf-8")
        (root / "scripts" / "b.py").write_text("y: int = 2\n", encoding="utf-8")

        entries, probs, can_cmp = validate_config(
            {"include": ["scripts/a.py", "scripts/b.py"]}, root, "pyrightconfig.json"
        )
        expect(
            "validate_config control: two real files pass",
            can_cmp and not probs and len(entries) == 2,
            f"can_cmp={can_cmp} probs={probs}",
        )

        for label, cfg, needle in [
            ("validate_config refuses missing include", {}, "non-empty list"),
            ("validate_config refuses empty include", {"include": []}, "non-empty list"),
            ("validate_config refuses missing file", {"include": ["scripts/missing.py"]}, "does not exist"),
            ("validate_config refuses directory", {"include": ["scripts"]}, "is a directory"),
            ("validate_config refuses glob", {"include": ["scripts/*.py"]}, "glob character"),
            (
                "validate_config refuses duplicate paths",
                {"include": ["scripts/a.py", "./scripts/a.py"]},
                "duplicates",
            ),
            (
                "validate_config refuses non-empty ignore",
                {"include": ["scripts/a.py"], "ignore": ["scripts/a.py"]},
                "`ignore` is non-empty",
            ),
        ]:
            _, probs, _ = validate_config(cfg, root, "pyrightconfig.json")
            joined = "\n".join(probs)
            expect(label, bool(probs) and needle in joined, f"got {probs!r}")

        # Report evaluation
        ok_payload: dict[str, object] = {
            "version": "1.1.411",
            "generalDiagnostics": [],
            "summary": {"filesAnalyzed": 2, "errorCount": 0},
        }
        probs, _, count, _ = evaluate_report(
            ["scripts/a.py", "scripts/b.py"], 0, ok_payload, root, "pyrightconfig.json"
        )
        expect("evaluate_report control passes", not probs and count == 2, f"probs={probs}")

        dropped_payload: dict[str, object] = {
            "version": "1.1.411",
            "generalDiagnostics": [],
            "summary": {"filesAnalyzed": 1, "errorCount": 0},
        }
        probs, _, _, _ = evaluate_report(
            ["scripts/a.py", "scripts/b.py"], 0, dropped_payload, root, "pyrightconfig.json"
        )
        expect(
            "evaluate_report catches dropped file (1 of 2)",
            any("1 of 2" in p and "1 silently dropped" in p for p in probs),
            f"got {probs!r}",
        )

        extra_payload: dict[str, object] = {
            "version": "1.1.411",
            "generalDiagnostics": [],
            "summary": {"filesAnalyzed": 3, "errorCount": 0},
        }
        probs, _, _, _ = evaluate_report(
            ["scripts/a.py", "scripts/b.py"], 0, extra_payload, root, "pyrightconfig.json"
        )
        expect(
            "evaluate_report catches extra analysed file (3 vs 2)",
            any("3 files, 1 more" in p for p in probs),
            f"got {probs!r}",
        )

        err_payload: dict[str, object] = {
            "version": "1.1.411",
            "generalDiagnostics": [
                {
                    "file": str(root / "scripts" / "a.py"),
                    "severity": "error",
                    "message": "bad type",
                    "rule": "reportAssignmentType",
                    "range": {"start": {"line": 0, "character": 0}},
                }
            ],
            "summary": {"filesAnalyzed": 2, "errorCount": 1},
        }
        probs, diags, _, _ = evaluate_report(
            ["scripts/a.py", "scripts/b.py"], 1, err_payload, root, "pyrightconfig.json"
        )
        expect(
            "evaluate_report catches type error and formats diagnostic",
            any("1 type error" in p for p in probs)
            and any("scripts/a.py:1:1 - error: bad type" in d for d in diags),
            f"probs={probs!r} diags={diags!r}",
        )

        nz_payload: dict[str, object] = {
            "version": "1.1.411",
            "generalDiagnostics": [],
            "summary": {"filesAnalyzed": 2, "errorCount": 0},
        }
        probs, _, _, _ = evaluate_report(
            ["scripts/a.py", "scripts/b.py"], 1, nz_payload, root, "pyrightconfig.json"
        )
        expect(
            "evaluate_report catches non-zero exit with errorCount=0",
            any("exited 1" in p for p in probs),
            f"got {probs!r}",
        )

        bad_summary_raised = False
        try:
            evaluate_report(
                ["scripts/a.py"],
                0,
                {"summary": {"filesAnalyzed": True, "errorCount": 0}},
                root,
                "pyrightconfig.json",
            )
        except Fatal:
            bad_summary_raised = True
        expect("evaluate_report rejects boolean filesAnalyzed as Fatal", bad_summary_raised)

    return failed


def _stub_cli_cases() -> int:
    """Exercise exit codes (0/1/2) through the real CLI with a deterministic pyright stub."""
    failed = 0
    with tempfile.TemporaryDirectory() as tmpdir:
        root = Path(tmpdir)
        (root / "scripts").mkdir()
        (root / "scripts" / "a.py").write_text("x: int = 1\n", encoding="utf-8")
        (root / "scripts" / "b.py").write_text("y: int = 2\n", encoding="utf-8")

        valid_cfg = root / "pyrightconfig.json"
        valid_cfg.write_text(
            '// JSONC header\n{"include": ["scripts/a.py", "scripts/b.py"]}\n',
            encoding="utf-8",
        )
        missing_entry_cfg = root / "missing_entry.json"
        missing_entry_cfg.write_text('{"include": ["scripts/nope.py"]}\n', encoding="utf-8")
        bad_json_cfg = root / "bad.json"
        bad_json_cfg.write_text("{not json", encoding="utf-8")

        def make_stub(name: str, exit_code: int, stdout: str, stderr: str = "") -> str:
            stub = root / f"stub_{name}.py"
            stub.write_text(
                "import sys\n"
                f"sys.stdout.write({stdout!r})\n"
                f"sys.stderr.write({stderr!r})\n"
                f"sys.exit({exit_code})\n",
                encoding="utf-8",
            )
            return f"{shlex.quote(sys.executable)} {shlex.quote(str(stub))}"

        stub_ok = make_stub(
            "ok",
            0,
            json.dumps(
                {
                    "version": "1.1.411",
                    "generalDiagnostics": [],
                    "summary": {"filesAnalyzed": 2, "errorCount": 0},
                }
            ),
        )
        stub_dropped = make_stub(
            "dropped",
            0,
            json.dumps(
                {
                    "version": "1.1.411",
                    "generalDiagnostics": [],
                    "summary": {"filesAnalyzed": 1, "errorCount": 0},
                }
            ),
        )
        stub_err = make_stub(
            "err",
            1,
            json.dumps(
                {
                    "version": "1.1.411",
                    "generalDiagnostics": [
                        {
                            "file": str(root / "scripts" / "a.py"),
                            "severity": "error",
                            "message": "bad assignment",
                            "rule": "reportAssignmentType",
                            "range": {"start": {"line": 0, "character": 0}},
                        }
                    ],
                    "summary": {"filesAnalyzed": 2, "errorCount": 1},
                }
            ),
        )
        stub_crash = make_stub("crash", 4, "", "invalid CLI option\n")
        stub_bad_json = make_stub("bad_json", 0, "not-json\n")

        cases: list[tuple[str, list[str], int, str]] = [
            ("CLI clean run exits 0", ["--config", str(valid_cfg), "--pyright", stub_ok], 0, "2/2"),
            (
                "CLI dropped file exits 1",
                ["--config", str(valid_cfg), "--pyright", stub_dropped],
                1,
                "1 of 2",
            ),
            (
                "CLI type error exits 1 and surfaces diagnostic",
                ["--config", str(valid_cfg), "--pyright", stub_err],
                1,
                "bad assignment",
            ),
            (
                "CLI missing included file exits 1",
                ["--config", str(missing_entry_cfg), "--pyright", stub_ok],
                1,
                "does not exist",
            ),
            (
                "CLI invalid JSONC config exits 2",
                ["--config", str(bad_json_cfg), "--pyright", stub_ok],
                2,
                "invalid JSONC",
            ),
            (
                "CLI missing config file exits 2",
                ["--config", str(root / "absent.json"), "--pyright", stub_ok],
                2,
                "could not read",
            ),
            (
                "CLI pyright exit 4 exits 2",
                ["--config", str(valid_cfg), "--pyright", stub_crash],
                2,
                "exited 4",
            ),
            (
                "CLI non-JSON pyright output exits 2",
                ["--config", str(valid_cfg), "--pyright", stub_bad_json],
                2,
                "could not parse",
            ),
        ]

        for name, argv, expected_code, needle in cases:
            code, output = _run_cli(argv)
            if code != expected_code or needle not in output:
                print(f"  MISS {name}: exited {code} (expected {expected_code})")
                print(f"      expected to see: {needle!r}")
                print(f"      output: {output.strip()!r}")
                failed += 1
            else:
                print(f"  ok   {name}")

    return failed


def _real_pyright_cases(pyright_arg: str) -> int:
    """Prove the gate against real pyright on hidden-directory trees."""
    failed = 0
    with tempfile.TemporaryDirectory() as tmpdir:
        root = Path(tmpdir)
        hidden_dir = root / ".github" / "scripts"
        scripts_dir = root / "scripts"
        hidden_dir.mkdir(parents=True)
        scripts_dir.mkdir(parents=True)

        hidden_file = hidden_dir / "router.py"
        visible_file = scripts_dir / "helper.py"
        hidden_file.write_text("x: int = 1\n", encoding="utf-8")
        visible_file.write_text("y: int = 2\n", encoding="utf-8")

        cfg_path = root / "pyrightconfig.json"

        # Case 1: no `exclude` -> real pyright auto-excludes **/.* and drops router.py.
        cfg_path.write_text(
            json.dumps(
                {
                    "include": [".github/scripts/router.py", "scripts/helper.py"],
                    "pythonVersion": "3.13",
                    "typeCheckingMode": "standard",
                }
            ),
            encoding="utf-8",
        )
        code, output = _run_cli(["--config", str(cfg_path), "--pyright", pyright_arg])
        if code == 2 and "could not run" in output:
            raise Fatal(output.strip())
        if code != 1 or "1 of 2" not in output:
            print(f"  MISS real pyright without exclude catches hidden-dir drop: exited {code}")
            print(f"      output: {output.strip()!r}")
            failed += 1
        else:
            print("  ok   real pyright without exclude catches hidden-dir drop (1 of 2)")

        # Case 2: explicit `exclude` without **/.* -> real pyright analyses both files.
        cfg_path.write_text(
            json.dumps(
                {
                    "include": [".github/scripts/router.py", "scripts/helper.py"],
                    "exclude": ["**/node_modules", "**/__pycache__"],
                    "pythonVersion": "3.13",
                    "typeCheckingMode": "standard",
                }
            ),
            encoding="utf-8",
        )
        code, output = _run_cli(["--config", str(cfg_path), "--pyright", pyright_arg])
        if code != 0 or "2/2" not in output:
            print(f"  MISS real pyright with explicit exclude checks hidden-dir file: exited {code}")
            print(f"      output: {output.strip()!r}")
            failed += 1
        else:
            print("  ok   real pyright with explicit exclude checks hidden-dir file (2/2)")

        # Case 3: type error planted inside the hidden-dir file is actually caught.
        hidden_file.write_text('x: int = "not-an-int"\n', encoding="utf-8")
        code, output = _run_cli(["--config", str(cfg_path), "--pyright", pyright_arg])
        if code != 1 or ".github/scripts/router.py" not in output or "1 type error" not in output:
            print(f"  MISS real pyright catches type error inside hidden-dir file: exited {code}")
            print(f"      output: {output.strip()!r}")
            failed += 1
        else:
            print("  ok   real pyright catches type error inside hidden-dir file")

    return failed


def self_test(pyright_arg: str) -> int:
    failed = 0
    failed += _unit_cases()
    failed += _stub_cli_cases()
    failed += _real_pyright_cases(pyright_arg)

    if failed:
        print(f"\nself-test FAILED: {failed} case(s) did not behave as stated")
        return 1
    print("\nself-test passed: unit, CLI exit-code, and real-pyright hidden-dir cases all green")
    return 0


# ══════════════════════════════════════════════════════════════════════════════


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument(
        "--config",
        type=Path,
        default=DEFAULT_CONFIG,
        help="path to pyrightconfig.json (default: repo root)",
    )
    parser.add_argument(
        "--pyright",
        default="pyright",
        help='command prefix used to run pyright (default: "pyright")',
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="prove the gate detects dropped files and hidden-dir type errors",
    )
    args = parser.parse_args(argv)

    pyright_cmd = shlex.split(args.pyright)
    if not pyright_cmd:
        print("error: --pyright command is empty", file=sys.stderr)
        return 2

    try:
        if args.self_test:
            return self_test(args.pyright)
        return check(args.config.resolve(), pyright_cmd)
    except Fatal as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
