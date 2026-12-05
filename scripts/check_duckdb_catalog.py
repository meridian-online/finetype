#!/usr/bin/env python3
"""Gate the documented DuckDB surface against the catalog of a LOADED local build.

The extension's surface — which functions exist, what kind each is, what each
returns — is asserted in prose in README.md, docs/ARCHITECTURE.md,
docs/DEVELOPMENT.md and the `finetype-duckdb` module doc, and prose is where it
has gone wrong: a return type was described as a STRUCT where the catalog says
VARCHAR.

DuckDB settles all of it mechanically. `duckdb_functions()` reports every
function a loaded extension registered, with its kind, its overloads and its
return type — including the STRUCT field names. This loads the local build and
compares.

WHAT IS DERIVED (the source of truth)
    `duckdb_functions()` after `LOAD <the local artifact>`, taken as:

        scalars ......... name → return type + the set of parameter-type tuples
        aggregates ...... name → return type + the set of parameter-type tuples
        table functions . name → parameter-type tuples
        table macros .... name → parameter names
        struct fields ... for a scalar or aggregate returning STRUCT, its field
                          names in order

    The load is hermetic and provably local: `extension_directory` is pointed at
    an empty temp dir, so an installed community build cannot be picked up, and
    the loaded `extension_version` must equal the workspace `Cargo.toml` version.
    A machine with community finetype installed is the normal case (this one had
    0.6.23 installed while the tree built 0.6.54), so this is not paranoia.

WHAT IS ASSERTED
    1. The ARCHITECTURE function table is the registry: every function in the
       catalog must have a row, and every row must name a function in the
       catalog. A renamed, removed or newly-added function reddens CI.
    2. That table's Returns column must equal the catalog's return type
       VERBATIM — the whole STRUCT signature, field names included.
    3. The `finetype-duckdb` module doc must list the same function names.
    4. Prose counts ("N scalar functions", "N table macros") must equal the
       derived counts.
    5. Documented STRUCT literals must have exactly the catalog's field names.
    6. Fail-closed: any `name(` call shape in a scanned doc whose name looks like
       part of this surface must be a function the catalog has — or be listed in
       NOT_FUNCTIONS with the reason it is not one.
    7. The deprecated `ft_` aliases. The documented surface is the `finetype_`
       names; each `ft_` name is registered beside its `finetype_` twin for one
       release (until ALIASES_REMOVED_IN). Every `ft_` name in the catalog must
       have a `finetype_` twin of the same kind, return type and overloads (or
       macro parameters), and the catalog's `ft_` names must be exactly ALIASES.
       Assertions 1 to 5 read the `finetype_` names only, so an alias is never
       a registry row and never counted.
    8. What `duckdb_functions()` says about each function. Every registration,
       alias or not, must have named parameters (none called `colN`, the name
       DuckDB gives a parameter the extension did not name), and a description,
       exactly one example and exactly one category equal to its entry in the
       DOCS table of the `finetype-duckdb` module. An alias carries its twin's
       entry: the description behind "Deprecated alias of <twin>, removed in
       <release>. ", the example with the `ft_` names, the same category. The
       table and the catalog must list the same registrations.

WHAT IS *NOT* ASSERTED
    Behaviour. This says a function exists and returns what the docs claim; it
    says nothing about the value coming back. Whether the documented EXAMPLES run
    and produce the documented shape is scripts/check_sql_examples.py.

    Nothing about the community build. This deliberately never touches it — the
    question here is whether the docs match the code in this tree.

USAGE
    scripts/check_duckdb_catalog.py                  # gate the working tree
    scripts/check_duckdb_catalog.py --catalog        # print the derived surface
    scripts/check_duckdb_catalog.py --self-test      # prove the gate detects
    scripts/check_duckdb_catalog.py --extension PATH # a build elsewhere

Needs the duckdb CLI on PATH and a built extension (`make build-extension`). It
does NOT need the model: LOAD populates the catalog on its own.

Stdlib only.
"""

from __future__ import annotations

import argparse
import copy
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path

DEFAULT_EXTENSION = "target/release/finetype.duckdb_extension"

# Every function name this surface uses starts with one of these.
SURFACE_PREFIXES = ("ft_", "finetype")

# The deprecated `ft_` aliases, each registered beside its `finetype_` twin.
ALIAS_PREFIX, SURFACE_PREFIX = "ft_", "finetype_"
ALIASES_REMOVED_IN = "0.6.70"
ALIASES = {
    "ft_cast",
    "ft_detail",
    "ft_infer",
    "ft_profile",
    "ft_unpack",
    "ft_validate",
    "ft_validate_text",
    "ft_version",
}


class Fatal(Exception):
    """The catalog could not be read — nothing downstream is meaningful."""


# ══════════════════════════════════════════════════════════════════════════════
# DERIVATION — load the local build, read duckdb_functions()
# ══════════════════════════════════════════════════════════════════════════════

CATALOG_SQL = """
SELECT function_name, function_type, return_type, parameters, parameter_types,
       description, examples, categories
FROM duckdb_functions()
WHERE function_name LIKE 'ft\\_%' ESCAPE '\\'
   OR function_name LIKE 'finetype%'
ORDER BY function_name, parameter_types;
"""

VERSION_SQL = """
SELECT extension_version, loaded, installed
FROM duckdb_extensions() WHERE extension_name = 'finetype';
"""


def workspace_version(root: Path) -> str:
    """The version the local build stamps — `[workspace.package] version`."""
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        raise Fatal("no `version = \"...\"` in Cargo.toml")
    return match.group(1)


def _duckdb(sql: str, extension: Path, tmp: Path) -> list:
    """Run one statement against a hermetic DuckDB with the local build loaded."""
    if shutil.which("duckdb") is None:
        raise Fatal("duckdb is not on PATH — this gate reads the extension catalog")
    prelude = (
        f"SET extension_directories=['{tmp}'];\n"
        f"LOAD '{extension}';\n"
    )
    proc = subprocess.run(
        ["duckdb", "-unsigned", "-no-init", "-json", "-c", prelude + sql],
        capture_output=True,
        text=True,
        # An empty HOME cannot resolve `~/.duckdb`; extension_directory above
        # already redirects it, this is belt and braces against a stray config.
        env={**os.environ, "DUCKDB_EXTENSION_DIRECTORY": str(tmp)},
    )
    if proc.returncode != 0:
        raise Fatal(f"duckdb exited {proc.returncode}:\n{proc.stderr.strip()}")
    out = proc.stdout.strip()
    if not out:
        return []
    try:
        return json.loads(out)
    except json.JSONDecodeError as exc:
        raise Fatal(f"duckdb did not return JSON ({exc}):\n{out[:400]}") from None


STRUCT_FIELD_RE = re.compile(r'(?:"(?P<quoted>[^"]+)"|(?P<bare>[A-Za-z_][A-Za-z0-9_]*))\s+')


def struct_fields(return_type: str) -> list[str] | None:
    """Field names of a `STRUCT(a INT, "b" VARCHAR)` return type, in order."""
    if not return_type.startswith("STRUCT("):
        return None
    inner = return_type[len("STRUCT(") : return_type.rindex(")")]
    fields = []
    depth = 0
    current = ""
    for char in inner:
        if char == "," and depth == 0:
            fields.append(current)
            current = ""
            continue
        if char in "(<":
            depth += 1
        elif char in ")>":
            depth -= 1
        current += char
    fields.append(current)
    names = []
    for field in fields:
        match = STRUCT_FIELD_RE.match(field.strip())
        if not match:
            raise Fatal(f"cannot read a field name out of {field.strip()!r}")
        names.append(match.group("quoted") or match.group("bare"))
    return names


def derive(root: Path, extension: Path) -> dict:
    """Load the local build and read its registered surface out of the catalog."""
    if not extension.is_file():
        raise Fatal(
            f"no extension at {extension}\n"
            f"    Build it first: make build-extension"
        )
    with tempfile.TemporaryDirectory(prefix="duckdb-catalog-") as tmp:
        tmp_path = Path(tmp)
        version_rows = _duckdb(VERSION_SQL, extension, tmp_path)
        rows = _duckdb(CATALOG_SQL, extension, tmp_path)

    if not version_rows:
        raise Fatal("duckdb_extensions() has no `finetype` row — the LOAD did nothing")
    info = version_rows[0]
    if not info["loaded"]:
        raise Fatal(f"the extension at {extension} did not load")
    if info["installed"]:
        raise Fatal(
            "DuckDB reports finetype as INSTALLED as well as loaded, so this run "
            "may be reading a community build rather than the local one"
        )
    expected = workspace_version(root)
    if info["extension_version"] != expected:
        raise Fatal(
            f"the loaded extension reports version {info['extension_version']}, "
            f"the tree is {expected} — this is not a build of this tree.\n"
            f"    Rebuild: make build-extension"
        )

    scalars: dict[str, dict] = {}
    aggregates: dict[str, dict] = {}
    table_functions: dict[str, list] = {}
    table_macros: dict[str, list] = {}
    described: dict[str, dict] = {}
    for row in rows:
        name = row["function_name"]
        params = tuple(row["parameter_types"] or [])
        kind = row["function_type"]
        key = docs_key(name, kind)
        if key in described:
            raise Fatal(
                f"{name} is registered as a {kind} more than once; the v2 C API "
                f"gives each name one signature per kind, and DOCS has one entry"
            )
        described[key] = {
            "parameters": list(row["parameters"] or []),
            "description": row["description"],
            "examples": list(row["examples"] or []),
            "categories": list(row["categories"] or []),
        }
        if kind in ("scalar", "aggregate"):
            bucket = scalars if kind == "scalar" else aggregates
            entry = bucket.setdefault(
                name, {"return_type": row["return_type"], "overloads": []}
            )
            if entry["return_type"] != row["return_type"]:
                raise Fatal(
                    f"{name} has overloads with different return types "
                    f"({entry['return_type']} and {row['return_type']}); this gate "
                    f"documents one return type per function"
                )
            entry["overloads"].append(params)
        elif kind == "table_macro":
            table_macros[name] = list(row["parameters"] or [])
        elif kind == "table":
            table_functions.setdefault(name, []).append(params)
        else:
            raise Fatal(f"{name}: unhandled function_type {kind!r}")

    if not scalars:
        raise Fatal("the catalog lists no finetype scalar functions at all")

    for entry in list(scalars.values()) + list(aggregates.values()):
        entry["overloads"].sort()
        entry["struct_fields"] = struct_fields(entry["return_type"])

    return split_aliases(
        {
            "version": info["extension_version"],
            "scalars": scalars,
            "aggregates": aggregates,
            "table_functions": table_functions,
            "table_macros": table_macros,
            "described": described,
        }
    )


def docs_key(name: str, kind: str) -> str:
    """One registration: a name and its `duckdb_functions().function_type`."""
    return f"{name} ({kind})"


BUCKETS = ("scalars", "aggregates", "table_functions", "table_macros")


def split_aliases(catalog: dict) -> dict:
    """Move every `ft_` registration out of the surface buckets into `aliases`.

    `aliases[name][bucket]` holds the alias's entry from that bucket, so a name
    registered as two kinds (`ft_profile`: aggregate and table macro) keeps both.
    """
    aliases: dict[str, dict] = {}
    for bucket in BUCKETS:
        for name in [n for n in catalog[bucket] if n.startswith(ALIAS_PREFIX)]:
            aliases.setdefault(name, {})[bucket] = catalog[bucket].pop(name)
    catalog["aliases"] = aliases
    return catalog


def alias_failures(catalog: dict) -> list[str]:
    """Each `ft_` alias must be its `finetype_` twin under another name."""
    failures: list[str] = []
    aliases = catalog.get("aliases", {})
    for name in sorted(aliases):
        twin = SURFACE_PREFIX + name[len(ALIAS_PREFIX) :]
        for bucket, entry in sorted(aliases[name].items()):
            kind = bucket.rstrip("s").replace("_", " ")
            if twin not in catalog[bucket]:
                failures.append(
                    f"`{name}` is registered as a {kind} with no `{twin}` twin — an "
                    f"`ft_` name is only a deprecated alias of a `finetype_` function"
                )
            elif catalog[bucket][twin] != entry:
                failures.append(
                    f"`{name}` and its twin `{twin}` differ as a {kind}: "
                    f"{entry} against {catalog[bucket][twin]}"
                )
        for bucket in BUCKETS:
            if twin in catalog[bucket] and bucket not in aliases[name]:
                kind = bucket.rstrip("s").replace("_", " ")
                failures.append(
                    f"`{twin}` is registered as a {kind}, and its alias `{name}` is not"
                )
    for name in sorted(set(aliases) - ALIASES):
        failures.append(
            f"`{name}` is registered but is not one of the deprecated aliases in "
            f"ALIASES — a new function takes a `finetype_` name only"
        )
    for name in sorted(ALIASES - set(aliases)):
        failures.append(
            f"the deprecated alias `{name}` is not registered; it stays until "
            f"{ALIASES_REMOVED_IN}"
        )
    return failures


# ══════════════════════════════════════════════════════════════════════════════
# WHAT duckdb_functions() SAYS — the DOCS table against the catalog
# ══════════════════════════════════════════════════════════════════════════════

DOCS_FILE = "crates/finetype-duckdb/src/lib.rs"
DOCS_TABLE_RE = re.compile(
    r"const DOCS: \[FunctionDocs; (?P<count>\d+)\] = \[(?P<body>.*?)\n\];", re.DOTALL
)
RUST_STRING = r'(?:r#"(?P<{0}_raw>.*?)"#|"(?P<{0}>(?:[^"\\]|\\.)*)")'
DOCS_ENTRY_RE = re.compile(
    r"FunctionDocs \{\s*"
    r'name: "(?P<name>[a-z_]+)",\s*'
    r'kind: "(?P<kind>[a-z_]+)",\s*'
    r'alias: (?:Some\("(?P<alias>[a-z_]+)"\)|None),\s*'
    r"description: " + RUST_STRING.format("description") + r",\s*"
    r"example: " + RUST_STRING.format("example") + r",\s*"
    r'category: "(?P<category>[a-z_]+)",\s*\}',
    re.DOTALL,
)
REMOVED_IN_RE = re.compile(r'const ALIASES_REMOVED_IN: &str = "(?P<version>[^"]+)";')
# The name DuckDB gives a parameter the extension did not name.
UNNAMED_PARAMETER_RE = re.compile(r"^col\d+$")


def _rust_string(match: re.Match, field: str) -> str:
    raw = match.group(f"{field}_raw")
    if raw is not None:
        return raw
    text = match.group(field)
    if "\\" in text:
        raise Fatal(
            f"the DOCS entry for {match.group('name')} has an escape in its {field}; "
            f"this gate reads plain and r#\"...\"# literals only"
        )
    return text


def read_docs_table(root: Path) -> dict[str, dict]:
    """The DOCS table, as what the catalog should say for every registration.

    Keyed like `catalog["described"]`. An alias gets an entry of its own, built
    by the rule the extension builds it with.
    """
    path = root / DOCS_FILE
    if not path.is_file():
        raise Fatal(f"{DOCS_FILE}: missing — the DOCS table cannot be read")
    text = path.read_text(encoding="utf-8")
    table = DOCS_TABLE_RE.search(text)
    if not table:
        raise Fatal(f"{DOCS_FILE}: no `const DOCS: [FunctionDocs; N] = [...]` table")
    entries = list(DOCS_ENTRY_RE.finditer(table.group("body")))
    if len(entries) != int(table.group("count")):
        raise Fatal(
            f"{DOCS_FILE}: DOCS declares {table.group('count')} entries and this gate "
            f"could read {len(entries)} — an entry is not plain literals in the "
            f"order name, kind, alias, description, example, category"
        )
    removed_in = REMOVED_IN_RE.search(text)
    if not removed_in:
        raise Fatal(f"{DOCS_FILE}: no `const ALIASES_REMOVED_IN`")
    if removed_in.group("version") != ALIASES_REMOVED_IN:
        raise Fatal(
            f"{DOCS_FILE} removes the aliases in {removed_in.group('version')}, "
            f"this gate says {ALIASES_REMOVED_IN}"
        )

    expected: dict[str, dict] = {}
    for entry in entries:
        name, kind = entry.group("name"), entry.group("kind")
        description = _rust_string(entry, "description")
        example = _rust_string(entry, "example")
        registered = [(name, description, example)]
        if entry.group("alias"):
            registered.append(
                (
                    entry.group("alias"),
                    f"Deprecated alias of {name}, removed in {ALIASES_REMOVED_IN}. "
                    f"{description}",
                    example.replace(SURFACE_PREFIX, ALIAS_PREFIX),
                )
            )
        for registered_name, registered_description, registered_example in registered:
            key = docs_key(registered_name, kind)
            if key in expected:
                raise Fatal(f"{DOCS_FILE}: DOCS has two entries for {key}")
            expected[key] = {
                "description": registered_description,
                "examples": [registered_example],
                "categories": [entry.group("category")],
            }
    return expected


def docs_failures(root: Path, catalog: dict) -> list[str]:
    """Each registration says in the catalog what DOCS says, and names its parameters."""
    try:
        expected = read_docs_table(root)
    except Fatal as exc:
        return [str(exc)]
    described = catalog["described"]
    failures: list[str] = []
    for key in sorted(described):
        got = described[key]
        unnamed = [p for p in got["parameters"] if UNNAMED_PARAMETER_RE.match(p)]
        if unnamed:
            failures.append(
                f"`{key}` has a parameter the extension did not name: "
                f"{', '.join(unnamed)}"
            )
        if key not in expected:
            failures.append(
                f"`{key}` is registered with no entry in DOCS ({DOCS_FILE})"
            )
            continue
        want = expected[key]
        if not got["description"]:
            failures.append(f"`{key}` has no description in duckdb_functions()")
        elif got["description"] != want["description"]:
            failures.append(
                f"`{key}` is described as {got['description']!r}, DOCS says "
                f"{want['description']!r}"
            )
        for field, noun in (("examples", "example"), ("categories", "category")):
            if not got[field]:
                failures.append(f"`{key}` has no {noun} in duckdb_functions()")
            elif got[field] != want[field]:
                failures.append(
                    f"`{key}` has the {field} {got[field]}, DOCS says {want[field]}"
                )
    for key in sorted(set(expected) - set(described)):
        failures.append(
            f"DOCS ({DOCS_FILE}) has an entry for `{key}`, which the loaded "
            f"extension does not register"
        )
    return failures


def all_names(catalog: dict) -> set[str]:
    return (
        set(catalog["scalars"])
        | set(catalog["aggregates"])
        | set(catalog["table_functions"])
        | set(catalog["table_macros"])
    )


def registrations(catalog: dict) -> set[tuple[str, str, str]]:
    """Every (name, kind, return type) the loaded extension registers.

    A name can appear twice: `ft_profile` is an aggregate over a column *and* a
    table macro, and the docs have to be able to say both.
    """
    out = {
        (name, SCALAR, entry["return_type"])
        for name, entry in catalog["scalars"].items()
    }
    out |= {
        (name, AGGREGATE, entry["return_type"])
        for name, entry in catalog["aggregates"].items()
    }
    out |= {(name, TABLE_MACRO, "TABLE") for name in catalog["table_macros"]}
    out |= {(name, TABLE_FUNCTION, "TABLE") for name in catalog["table_functions"]}
    return out


# ══════════════════════════════════════════════════════════════════════════════
# THE DOCUMENTED SURFACE
# ══════════════════════════════════════════════════════════════════════════════

# The registry table. Each row names a function, its kind and its return type;
# the (name, kind, returns) triples must be exactly the catalog's. Three columns
# rather than two because `ft_profile` is registered TWICE — as an aggregate over
# a column and as a table macro — and a one-row-per-name table cannot say that.
SURFACE_FILE = "docs/ARCHITECTURE.md"
SURFACE_HEADER_RE = re.compile(
    r"^\|\s*Function\s*\|\s*Kind\s*\|\s*Returns\s*\|", re.IGNORECASE
)
SURFACE_ROW_RE = re.compile(
    r"^\|\s*`(?P<name>[a-z_]+)\((?P<args>[^)]*)\)`[^|]*\|\s*(?P<kind>[^|]+?)\s*\|"
    r"\s*(?P<returns>[^|]+?)\s*\|"
)

SCALAR, AGGREGATE = "scalar", "aggregate"
TABLE_MACRO, TABLE_FUNCTION = "table macro", "table function"

# The module doc's bullet list of the surface.
MODULE_DOC_FILE = "crates/finetype-duckdb/src/lib.rs"
MODULE_DOC_RE = re.compile(r"^//! - `(?P<name>[a-z_]+)\(")

# Registered but deliberately untaught: a name here is skipped by the registry
# check, and a doc that teaches it fails. Empty since the spike table function
# went; kept so the next such function has somewhere to be declared.
UNDOCUMENTED: dict[str, str] = {}

# Prose counts of the surface.
COUNT_CLAIMS: list[tuple[str, str, dict[str, str]]] = [
    (
        "docs/ARCHITECTURE.md",
        r"DuckDB extension: (?P<s>\d+) scalar functions \+ (?P<a>\d+) aggregates?"
        r" \+ (?P<m>\d+) table macros",
        {"s": "scalars", "a": "aggregates", "m": "table_macros"},
    ),
    (
        "README.md",
        r"(?P<s>\d+) scalar functions, (?P<a>\d+) aggregates? and (?P<m>\d+) table macros",
        {"s": "scalars", "a": "aggregates", "m": "table_macros"},
    ),
]

# Documented STRUCT literals: the key set must be the catalog's field names.
# Values are never asserted — a confidence digit is not reproducible.
STRUCT_CLAIMS: list[tuple[str, str, str]] = [
    (
        "docs/DEVELOPMENT.md",
        r"-- \{(?P<fields>'valid'[^}]*)\}",
        "finetype_validate_text",
    ),
]
STRUCT_KEY_RE = re.compile(r"'(?P<key>[a-z_]+)'\s*:")

# Files whose prose is scanned for call shapes.
def scanned_files(root: Path) -> list[Path]:
    files = [root / "README.md", root / MODULE_DOC_FILE]
    files.extend(sorted((root / "docs").glob("*.md")))
    return [f for f in files if f.is_file()]


CALL_SHAPE_RE = re.compile(r"(?<![\w.])(?P<name>ft_[a-z_]+|finetype[a-z_]*)\s*\(")

# Names that match the call shape but are not functions of this extension. Being
# listed asserts only that — not that the surrounding prose is right.
NOT_FUNCTIONS = {
    "finetype_core": "a crate",
    "finetype_duckdb": "a crate (and the cargo package name)",
    "finetype_model": "a crate",
    "finetype_init_c_api": "the C entrypoint symbol of builds up to 0.6.68",
    "finetype_init_c_api_v": "the C entrypoint symbol, finetype_init_c_api_v2",
    "finetype_reject_errors": "the sidecar TABLE the CLI writes, not a function",
}


# ══════════════════════════════════════════════════════════════════════════════
# THE GATE
# ══════════════════════════════════════════════════════════════════════════════


def check(root: Path, catalog: dict) -> list[str]:
    """Return a list of failures. Empty means the docs match the catalog."""
    failures: list[str] = alias_failures(catalog) + docs_failures(root, catalog)
    derived_rows = registrations(catalog)
    expected = {row for row in derived_rows if row[0] not in UNDOCUMENTED}

    # ── the registry table ───────────────────────────────────────────────────
    surface_path = root / SURFACE_FILE
    documented: list[tuple[str, str, str, int]] = []
    if not surface_path.is_file():
        failures.append(f"{SURFACE_FILE}: missing — the surface table cannot be checked")
    else:
        documented = _read_surface_table(surface_path)
        if not documented:
            failures.append(
                f"{SURFACE_FILE}: no `| Function | Kind | Returns |` table — restore "
                f"it or drop it from this gate deliberately"
            )

    documented_rows = {(name, kind, _normalise(ret)) for name, kind, ret, _ in documented}
    normalised_derived = {(name, kind, _normalise(ret)) for name, kind, ret in derived_rows}
    normalised_expected = {(name, kind, _normalise(ret)) for name, kind, ret in expected}

    for name, kind, ret in sorted(normalised_expected - documented_rows):
        also_named = [row for row in documented_rows if row[0] == name and row[1] == kind]
        if also_named:
            stated = also_named[0][2]
            lineno = next(ln for n, k, _, ln in documented if n == name and k == kind)
            failures.append(
                f"{SURFACE_FILE}:{lineno}: `{name}` ({kind}) is documented as "
                f"returning {stated}, the loaded extension returns {ret}"
            )
        else:
            failures.append(
                f"{SURFACE_FILE}: no row for `{name}` as a {kind} — the loaded "
                f"extension registers one, returning {ret}"
            )
    for name, kind, ret in sorted(documented_rows - normalised_derived):
        if any(row[0] == name and row[1] == kind for row in normalised_derived):
            continue  # already reported above as a return-type drift
        lineno = next(
            ln for n, k, r, ln in documented if (n, k, _normalise(r)) == (name, kind, ret)
        )
        if name in catalog.get("aliases", {}):
            twin = SURFACE_PREFIX + name[len(ALIAS_PREFIX) :]
            failures.append(
                f"{SURFACE_FILE}:{lineno}: a row for `{name}`, a deprecated alias of "
                f"`{twin}` until {ALIASES_REMOVED_IN}; the registry lists `{twin}` only"
            )
            continue
        failures.append(
            f"{SURFACE_FILE}:{lineno}: a row for `{name}` as a {kind}, which the "
            f"loaded extension does not register"
        )
    for name, _, _, lineno in documented:
        if name in UNDOCUMENTED:
            failures.append(
                f"{SURFACE_FILE}:{lineno}: a row for `{name}`, which is listed as "
                f"deliberately untaught ({UNDOCUMENTED[name]})"
            )

    # ── the module doc's list ────────────────────────────────────────────────
    module_path = root / MODULE_DOC_FILE
    if not module_path.is_file():
        failures.append(f"{MODULE_DOC_FILE}: missing")
    else:
        listed = set()
        for line in module_path.read_text(encoding="utf-8").splitlines():
            match = MODULE_DOC_RE.match(line.strip())
            if match:
                listed.add(match.group("name"))
        expected_names = {name for name, _, _ in expected}
        for name in sorted(expected_names - listed):
            failures.append(
                f"{MODULE_DOC_FILE}: the module doc does not list `{name}`, which "
                f"the extension registers"
            )
        for name in sorted(listed - all_names(catalog)):
            failures.append(
                f"{MODULE_DOC_FILE}: the module doc lists `{name}`, which the "
                f"extension does not register"
            )

    # ── prose counts ─────────────────────────────────────────────────────────
    for rel, pattern, expects in COUNT_CLAIMS:
        path = root / rel
        if not path.is_file():
            failures.append(f"{rel}: registered count claim file is missing")
            continue
        text = path.read_text(encoding="utf-8")
        matches = list(re.finditer(pattern, text))
        if not matches:
            failures.append(
                f"{rel}: registered count claim no longer matches — /{pattern}/\n"
                f"    The prose moved. Re-register it in {Path(__file__).name}."
            )
            continue
        for match in matches:
            lineno = text.count("\n", 0, match.start()) + 1
            for group, bucket in expects.items():
                stated = int(match.group(group))
                derived = len(catalog[bucket])
                if stated != derived:
                    failures.append(
                        f"{rel}:{lineno}: documented {stated} {bucket}, the loaded "
                        f"extension registers {derived}"
                    )

    # ── documented STRUCT field sets ─────────────────────────────────────────
    for rel, pattern, name in STRUCT_CLAIMS:
        path = root / rel
        if not path.is_file():
            failures.append(f"{rel}: registered struct claim file is missing")
            continue
        text = path.read_text(encoding="utf-8")
        matches = list(re.finditer(pattern, text))
        if not matches:
            failures.append(
                f"{rel}: registered struct claim no longer matches — /{pattern}/\n"
                f"    The prose moved. Re-register it in {Path(__file__).name}."
            )
            continue
        derived = catalog["scalars"].get(name, {}).get("struct_fields")
        if derived is None:
            failures.append(
                f"{rel}: `{name}` is documented as returning a STRUCT, the loaded "
                f"extension returns {_return_of(catalog, name)}"
            )
            continue
        for match in matches:
            lineno = text.count("\n", 0, match.start()) + 1
            keys = STRUCT_KEY_RE.findall(match.group("fields"))
            if keys != derived:
                failures.append(
                    f"{rel}:{lineno}: `{name}` is documented with STRUCT fields "
                    f"{keys}, the loaded extension returns {derived}"
                )

    # ── fail-closed: every documented call shape must exist ──────────────────
    known = all_names(catalog) | set(catalog.get("aliases", {}))
    for path in scanned_files(root):
        rel = path.relative_to(root).as_posix()
        for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            for match in CALL_SHAPE_RE.finditer(line):
                name = match.group("name")
                if name in known or name in NOT_FUNCTIONS:
                    continue
                failures.append(
                    f"{rel}:{lineno}: `{name}(` is called here, but the loaded "
                    f"extension registers no such function\n"
                    f"    {line.strip()[:140]}\n"
                    f"    If it is not a function of this extension, add it to "
                    f"NOT_FUNCTIONS in {Path(__file__).name} with the reason."
                )

    return failures


def _return_of(catalog: dict, name: str) -> str:
    if name in catalog["scalars"]:
        return catalog["scalars"][name]["return_type"]
    return "TABLE"


def _normalise(text: str) -> str:
    return re.sub(r"\s+", " ", text.replace("`", "").strip())


def _read_surface_table(path: Path) -> list[tuple[str, str, str, int]]:
    """(name, kind, documented return type, line number) for every row."""
    rows: list[tuple[str, str, str, int]] = []
    lines = path.read_text(encoding="utf-8").splitlines()
    for index, line in enumerate(lines):
        if not SURFACE_HEADER_RE.match(line):
            continue
        for offset, row in enumerate(lines[index + 1 :], index + 2):
            if not row.startswith("|"):
                break
            match = SURFACE_ROW_RE.match(row)
            if match:
                rows.append(
                    (
                        match.group("name"),
                        match.group("kind").strip().lower(),
                        match.group("returns"),
                        offset,
                    )
                )
    return rows


# ══════════════════════════════════════════════════════════════════════════════
# SELF-TEST — a gate that is only known to pass is not known to detect
# ══════════════════════════════════════════════════════════════════════════════


def _sub(path_rel: str, old: str, new: str):
    def apply(root: Path):
        path = root / path_rel
        text = path.read_text(encoding="utf-8")
        if old not in text:
            raise Fatal(f"self-test: mutation target not found in {path_rel}: {old!r}")
        path.write_text(text.replace(old, new, 1), encoding="utf-8")

    return apply


def _drop_line(path_rel: str, needle: str):
    def apply(root: Path):
        path = root / path_rel
        lines = path.read_text(encoding="utf-8").splitlines(keepends=True)
        kept = [line for line in lines if needle not in line]
        if len(kept) == len(lines):
            raise Fatal(f"self-test: no line containing {needle!r} in {path_rel}")
        path.write_text("".join(kept), encoding="utf-8")

    return apply


def _append(path_rel: str, extra: str):
    def apply(root: Path):
        path = root / path_rel
        path.write_text(path.read_text(encoding="utf-8") + extra, encoding="utf-8")

    return apply


def self_test(root: Path, catalog: dict) -> int:
    """Mutate a scratch copy of the docs and require each mutation to be caught."""
    scalars = len(catalog["scalars"])
    aggregates = len(catalog["aggregates"])
    macros = len(catalog["table_macros"])
    profile_returns = catalog["aggregates"]["finetype_profile"]["return_type"]
    # The prose says "1 aggregate" or "2 aggregates"; the mutations below have to
    # find the sentence the docs actually carry.
    aggregate_word = "aggregate" if aggregates == 1 else "aggregates"

    cases: list[tuple[str, Callable[[Path], None], str]] = [
        (
            "a function loses its row from the registry table",
            _drop_line("docs/ARCHITECTURE.md", "| `finetype_cast(value)`"),
            "no row for `finetype_cast`",
        ),
        (
            "the registry table names a function that does not exist",
            _sub("docs/ARCHITECTURE.md", "| `finetype_cast(value)`", "| `finetype_casts(value)`"),
            "which the loaded extension does not register",
        ),
        (
            "a documented return type drifts (the STRUCT-vs-VARCHAR defect)",
            _sub("docs/ARCHITECTURE.md", f"| {profile_returns} |", "| VARCHAR |"),
            "documented as returning VARCHAR",
        ),
        (
            "a documented STRUCT gains a field the extension does not return",
            _sub(
                "docs/ARCHITECTURE.md",
                'STRUCT("type" VARCHAR, confidence DOUBLE, duckdb_type VARCHAR)',
                'STRUCT("type" VARCHAR, confidence DOUBLE, duckdb_type VARCHAR, locale VARCHAR)',
            ),
            "documented as returning",
        ),
        (
            "the scalar count drifts",
            _sub(
                "docs/ARCHITECTURE.md",
                f"DuckDB extension: {scalars} scalar functions + {aggregates} {aggregate_word}"
                f" + {macros} table macros",
                f"DuckDB extension: {scalars + 1} scalar functions + {aggregates} {aggregate_word}"
                f" + {macros} table macros",
            ),
            f"documented {scalars + 1} scalars, the loaded extension registers {scalars}",
        ),
        (
            "the aggregate count drifts",
            _sub(
                "docs/ARCHITECTURE.md",
                f"DuckDB extension: {scalars} scalar functions + {aggregates} {aggregate_word}"
                f" + {macros} table macros",
                f"DuckDB extension: {scalars} scalar functions + 4 aggregates"
                f" + {macros} table macros",
            ),
            f"documented 4 aggregates, the loaded extension registers {aggregates}",
        ),
        (
            "the table-macro count drifts",
            _sub(
                "README.md",
                f"{scalars} scalar functions, {aggregates} {aggregate_word} and {macros} table macros",
                f"{scalars} scalar functions, {aggregates} {aggregate_word} and 9 table macros",
            ),
            f"documented 9 table_macros, the loaded extension registers {macros}",
        ),
        (
            "the aggregate is documented as a scalar",
            _sub(
                "docs/ARCHITECTURE.md",
                "| `finetype_profile(col, header?)` | aggregate |",
                "| `finetype_profile(col, header?)` | scalar |",
            ),
            "no row for `finetype_profile` as a aggregate",
        ),
        (
            "the module doc stops listing a function",
            _drop_line(MODULE_DOC_FILE, "//! - `finetype_cast("),
            "does not list `finetype_cast`",
        ),
        (
            "the module doc lists a function that does not exist",
            _sub(MODULE_DOC_FILE, "//! - `finetype_cast(", "//! - `finetype_casts("),
            "lists `finetype_casts`",
        ),
        (
            "a documented STRUCT literal drifts from the catalog's field names",
            _sub(
                "docs/DEVELOPMENT.md",
                "-- {'valid': false, 'constraint': pattern,",
                "-- {'valid': false, 'rule': pattern,",
            ),
            "documented with STRUCT fields",
        ),
        (
            "the docs call a function that was never registered",
            _append("docs/ARCHITECTURE.md", "\nUse `finetype_classify(col)` for this.\n"),
            "`finetype_classify(` is called here",
        ),
        (
            "a DOCS description changes and the build is not rebuilt",
            _sub(DOCS_FILE, "Returns the extension's name and version", "Gives the version"),
            "`finetype_version (scalar)` is described as",
        ),
        (
            "a DOCS entry is removed",
            _sub(DOCS_FILE, 'name: "finetype_unpack"', 'name: "finetype_unpacks"'),
            "`finetype_unpack (scalar)` is registered with no entry in DOCS",
        ),
        (
            "an alias is taught as a registry row",
            _sub(
                "docs/ARCHITECTURE.md",
                "| `finetype_cast(value)`",
                "| `ft_cast(value)` | scalar | VARCHAR |\n| `finetype_cast(value)`",
            ),
            "a row for `ft_cast`, a deprecated alias of `finetype_cast`",
        ),
    ]

    # Catalog mutations: what the build registers, not what the docs say.
    catalog_cases: list[tuple[str, Callable[[dict], None], str]] = [
        (
            "an ft_ name is registered with no finetype_ twin",
            lambda c: c["scalars"].pop("finetype_cast"),
            "`ft_cast` is registered as a scalar with no `finetype_cast` twin",
        ),
        (
            "an alias returns something its twin does not",
            lambda c: c["aliases"]["ft_cast"]["scalars"].update(return_type="INTEGER"),
            "`ft_cast` and its twin `finetype_cast` differ as a scalar",
        ),
        (
            "an alias loses an overload its twin has",
            lambda c: c["aliases"]["ft_detail"]["aggregates"]["overloads"].pop(),
            "`ft_detail` and its twin `finetype_detail` differ as a aggregate",
        ),
        (
            "the table-macro alias of a two-kind name is dropped",
            lambda c: c["aliases"]["ft_profile"].pop("table_macros"),
            "`finetype_profile` is registered as a table macro, and its alias `ft_profile` is not",
        ),
        (
            "a deprecated alias stops being registered",
            lambda c: c["aliases"].pop("ft_unpack"),
            "the deprecated alias `ft_unpack` is not registered",
        ),
        (
            "a new function arrives under an ft_ name",
            lambda c: c["aliases"].setdefault("ft_classify", {}).update(
                scalars={"return_type": "VARCHAR", "overloads": [], "struct_fields": None}
            ),
            "`ft_classify` is registered but is not one of the deprecated aliases",
        ),
        (
            "a function is registered without a description",
            lambda c: c["described"]["finetype_cast (scalar)"].update(description=None),
            "`finetype_cast (scalar)` has no description",
        ),
        (
            "a function's example is not the one DOCS gives",
            lambda c: c["described"]["finetype_infer (scalar)"].update(
                examples=["finetype_infer('x')"]
            ),
            "`finetype_infer (scalar)` has the examples",
        ),
        (
            "a function is registered without a category",
            lambda c: c["described"]["finetype_profile (table_macro)"].update(categories=[]),
            "`finetype_profile (table_macro)` has no category",
        ),
        (
            "a parameter is left for DuckDB to name",
            lambda c: c["described"]["finetype_detail (aggregate)"].update(
                parameters=["col0", "col1"]
            ),
            "`finetype_detail (aggregate)` has a parameter the extension did not name: col0, col1",
        ),
        (
            "an alias's description drifts from its twin's",
            lambda c: c["described"]["ft_cast (scalar)"].update(
                description=c["described"]["finetype_cast (scalar)"]["description"]
            ),
            "`ft_cast (scalar)` is described as",
        ),
        (
            "a function is registered that DOCS does not have",
            lambda c: c["described"].update(
                {
                    "finetype_classify (scalar)": {
                        "parameters": ["value"],
                        "description": "x",
                        "examples": ["x"],
                        "categories": ["x"],
                    }
                }
            ),
            "`finetype_classify (scalar)` is registered with no entry in DOCS",
        ),
    ]

    print(
        f"self-test: catalog v{catalog['version']} — {scalars} scalars, "
        f"{aggregates} aggregates, {len(catalog['table_functions'])} table "
        f"functions, {macros} table macros"
    )

    failed = 0
    with tempfile.TemporaryDirectory(prefix="duckdb-catalog-selftest-") as tmp:
        pristine = Path(tmp) / "pristine"
        _stage(root, pristine)

        control = check(pristine, catalog)
        if control:
            print("  CONTROL FAILED — the unmutated tree does not pass:")
            for failure in control:
                print(f"      {failure}")
            return 1
        print("  ok   control: unmutated tree passes")

        for name, mutate, expected in cases:
            work = Path(tmp) / "work"
            if work.exists():
                shutil.rmtree(work)
            shutil.copytree(pristine, work)
            try:
                mutate(work)
                found = check(work, catalog)
                text = "\n".join(found)
            except Fatal as exc:
                text = str(exc)
                found = [text]
            if not found:
                print(f"  MISS {name}: mutation survived")
                failed += 1
            elif expected not in text:
                print(f"  WRONG {name}: caught, but not for the stated reason")
                print(f"      expected to see: {expected}")
                for line in text.splitlines()[:6]:
                    print(f"      got: {line}")
                failed += 1
            else:
                print(f"  ok   {name}")

        for name, mutate, expected in catalog_cases:
            mutated = copy.deepcopy(catalog)
            mutate(mutated)
            found = check(pristine, mutated)
            text = "\n".join(found)
            if not found:
                print(f"  MISS {name}: mutation survived")
                failed += 1
            elif expected not in text:
                print(f"  WRONG {name}: caught, but not for the stated reason")
                print(f"      expected to see: {expected}")
                for line in text.splitlines()[:6]:
                    print(f"      got: {line}")
                failed += 1
            else:
                print(f"  ok   {name}")

    total = len(cases) + len(catalog_cases)
    if failed:
        print(f"\nself-test FAILED: {failed} of {total} mutations not detected")
        return 1
    print(f"\nself-test passed: {total} mutations detected, control clean")
    return 0


def _stage(root: Path, dest: Path) -> None:
    for src in scanned_files(root) + [root / SURFACE_FILE, root / MODULE_DOC_FILE]:
        rel = src.relative_to(root)
        target = dest / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.exists():
            shutil.copyfile(src, target)


# ══════════════════════════════════════════════════════════════════════════════


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument(
        "--extension",
        type=Path,
        default=None,
        help=f"the built extension (default: {DEFAULT_EXTENSION})",
    )
    parser.add_argument("--catalog", action="store_true", help="print the derived surface")
    parser.add_argument("--self-test", action="store_true", help="prove the gate detects")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    extension = (args.extension or (root / DEFAULT_EXTENSION)).resolve()

    try:
        catalog = derive(root, extension)
    except Fatal as exc:
        print(f"FATAL: {exc}", file=sys.stderr)
        return 2

    if args.catalog:
        print(f"extension version {catalog['version']}  ({extension})")
        for name in sorted(catalog["scalars"]):
            entry = catalog["scalars"][name]
            print(f"  scalar       {name} -> {entry['return_type']}")
            for overload in entry["overloads"]:
                print(f"                 ({', '.join(overload) or ''})")
        for name in sorted(catalog["aggregates"]):
            entry = catalog["aggregates"][name]
            print(f"  aggregate    {name} -> {entry['return_type']}")
            for overload in entry["overloads"]:
                print(f"                 ({', '.join(overload) or ''})")
        for name in sorted(catalog["table_functions"]):
            print(f"  table fn     {name}")
        for name in sorted(catalog["table_macros"]):
            print(f"  table macro  {name}({', '.join(catalog['table_macros'][name])})")
        for name in sorted(catalog["aliases"]):
            twin = SURFACE_PREFIX + name[len(ALIAS_PREFIX) :]
            kinds = ", ".join(b.rstrip("s").replace("_", " ") for b in sorted(catalog["aliases"][name]))
            print(f"  alias        {name} -> {twin}  ({kinds}; removed in {ALIASES_REMOVED_IN})")
        return 0

    if args.self_test:
        try:
            return self_test(root, catalog)
        except Fatal as exc:
            print(f"FATAL: {exc}", file=sys.stderr)
            return 2

    failures = check(root, catalog)
    if failures:
        print(
            f"The documented DuckDB surface disagrees with the loaded extension "
            f"(v{catalog['version']}: {len(catalog['scalars'])} scalars, "
            f"{len(catalog['aggregates'])} aggregates, "
            f"{len(catalog['table_functions'])} table functions, "
            f"{len(catalog['table_macros'])} table macros):\n",
            file=sys.stderr,
        )
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        print(
            f"\n{len(failures)} problem(s). Derived surface: "
            f"scripts/{Path(__file__).name} --catalog",
            file=sys.stderr,
        )
        return 1

    print(
        f"The documented DuckDB surface matches the loaded extension: v"
        f"{catalog['version']}, {len(catalog['scalars'])} scalar functions, "
        f"{len(catalog['aggregates'])} aggregate, "
        f"{len(catalog['table_macros'])} table macros, "
        f"{len(catalog['table_functions'])} table function."
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
