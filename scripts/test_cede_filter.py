#!/usr/bin/env python3
"""Fixture test for the cede-leaf training filter.

Proves filter_ceded_groups removes ceded leaves as TARGETS while preserving sibling
context, load_cede_labels parses comment/blank lines, and the committed
labels/ceded_leaves.txt is well-formed, matches its declared count, references
only shipped taxonomy leaves, and is guardrail-clean.
Run: python3 scripts/test_cede_filter.py
"""
from collections import Counter
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from prepare_multibranch_data import filter_ceded_groups, load_cede_labels  # noqa: E402

REPO = Path(__file__).resolve().parent.parent
INCLUDE_RE = re.compile(r'include_str!\("(?:\.\./)+labels/(definitions_[a-z_]+\.yaml)"\)')
KEY_RE = re.compile(r"^(?P<key>[a-z][a-z0-9_]*\.[a-z0-9_]+\.[a-z0-9_]+):\s*$")
COUNT_RE = re.compile(r"\bCount:\s*(\d+)\b")


def _rec(label, idx):
    return {"label": label, "column_index": idx, "char": [], "embed": [],
            "stats": [], "header": [], "validation": []}


def _shipped_taxonomy_keys():
    taxonomy_rs = (REPO / "crates" / "finetype-core" / "src" / "taxonomy.rs").read_text()
    domain_files = INCLUDE_RE.findall(taxonomy_rs)
    assert domain_files, "no definitions_*.yaml include_str! entries found in taxonomy.rs"
    keys = set()
    for name in domain_files:
        for line in (REPO / "labels" / name).read_text().splitlines():
            m = KEY_RE.match(line)
            if m:
                keys.add(m.group("key"))
    assert keys, "no taxonomy keys parsed from embedded definitions_*.yaml files"
    return keys


def test_filter_drops_targets_keeps_context():
    cede = {"technology.internet.uuid_CEDE", "datetime.date.iso_CEDE"}
    groups = [
        # mixed group: one keep + two cede → keep survives, siblings preserved
        {"sibling_headers": ["city", "id", "created"],
         "records": [_rec("geography.location.city", 0),
                     _rec("technology.internet.uuid_CEDE", 1),
                     _rec("datetime.date.iso_CEDE", 2)]},
        # all-cede group → dropped entirely
        {"sibling_headers": ["a", "b"],
         "records": [_rec("technology.internet.uuid_CEDE", 0),
                     _rec("datetime.date.iso_CEDE", 1)]},
        # no-cede group → untouched
        {"sibling_headers": ["x", "y"],
         "records": [_rec("representation.numeric.integer_number", 0),
                     _rec("representation.text.word", 1)]},
    ]
    out, stats = filter_ceded_groups(groups, cede)

    assert stats["ceded_records"] == 4, stats
    assert stats["dropped_groups"] == 1, stats          # the all-cede group
    assert stats["labels_hit"] == cede, stats
    assert len(out) == 2, "all-cede group must be dropped"

    # surviving group keeps the city target AND the full sibling_headers (ceded cols as context)
    g0 = out[0]
    assert [r["label"] for r in g0["records"]] == ["geography.location.city"]
    assert g0["sibling_headers"] == ["city", "id", "created"], "sibling context must survive"
    assert g0["records"][0]["column_index"] == 0, "column_index must be preserved"

    # round-trip: no ceded leaf survives anywhere
    surviving = {r["label"] for g in out for r in g["records"]} & cede
    assert not surviving, surviving


def test_empty_cede_is_noop():
    groups = [{"sibling_headers": ["a"], "records": [_rec("x", 0)]}]
    out, stats = filter_ceded_groups(groups, set())
    assert out is groups and stats["ceded_records"] == 0


def test_load_cede_labels_strips_comments_and_blanks():
    with tempfile.TemporaryDirectory() as tmp:
        cede_file = Path(tmp) / "ceded.txt"
        cede_file.write_text(
            "# header comment\n"
            "\n"
            "  datetime.date.iso  \n"
            "technology.internet.url  # inline comment\n"
            "   # indented comment\n"
        )
        got = load_cede_labels(cede_file)
    assert got == {"datetime.date.iso", "technology.internet.url"}, got


def _validate_cede_file(cede_path, taxonomy_keys):
    text = cede_path.read_text()
    cede = load_cede_labels(cede_path)

    raw_leaves = []
    declared_counts = []
    for line in text.splitlines():
        body, sep, comment = line.partition("#")
        if sep:
            declared_counts.extend(int(n) for n in COUNT_RE.findall(comment))
        leaf = body.strip()
        if leaf:
            raw_leaves.append(leaf)

    assert raw_leaves, f"{cede_path} is empty"
    dups = sorted(leaf for leaf, count in Counter(raw_leaves).items() if count > 1)
    assert not dups, f"duplicate entries in {cede_path}: {dups}"
    assert set(raw_leaves) == cede, "load_cede_labels output disagrees with file lines"

    assert len(declared_counts) == 1, (
        f"expected exactly one 'Count: N' header comment in {cede_path}, "
        f"found {declared_counts}"
    )
    declared = declared_counts[0]
    assert len(cede) == declared, (
        f"{cede_path} declares Count: {declared}, got {len(cede)} leaves"
    )

    unknown = sorted(cede - taxonomy_keys)
    assert not unknown, f"ceded leaves missing from shipped taxonomy: {unknown}"

    # guardrail 1: no open-vocab leaf may be ceded
    open_vocab = {"city", "entity_name", "username", "numeric_code", "full_name",
                  "first_name", "last_name", "region", "country", "street_name",
                  "password", "hostname", "measurement_unit"}
    leaked = sorted(leaf for leaf in cede if leaf.rsplit(".", 1)[-1] in open_vocab)
    assert not leaked, f"guardrail-1 breach - open-vocab leaves ceded: {leaked}"

    # the 4 thesis over-emitters MUST be ceded
    for leaf in ("identity.commerce.isbn", "finance.currency.currency_code",
                 "technology.internet.user_agent", "representation.numeric.si_number"):
        assert leaf in cede, f"over-emitter not ceded: {leaf}"


def test_committed_cede_file():
    _validate_cede_file(REPO / "labels" / "ceded_leaves.txt", _shipped_taxonomy_keys())


def test_committed_duckdb_native_cede_file():
    cede_path = REPO / "labels" / "duckdb_native_ceded.txt"
    text = cede_path.read_text()
    cede = load_cede_labels(cede_path)
    taxonomy_keys = _shipped_taxonomy_keys()

    raw_leaves = []
    declared_counts = []
    for line in text.splitlines():
        body, sep, comment = line.partition("#")
        if sep:
            declared_counts.extend(int(n) for n in COUNT_RE.findall(comment))
        leaf = body.strip()
        if leaf:
            raw_leaves.append(leaf)

    assert raw_leaves, f"{cede_path} is empty"
    dups = sorted(leaf for leaf, count in Counter(raw_leaves).items() if count > 1)
    assert not dups, f"duplicate entries in {cede_path}: {dups}"
    assert set(raw_leaves) == cede
    assert len(declared_counts) == 1 and len(cede) == declared_counts[0], (
        f"{cede_path} count mismatch: declared {declared_counts}, got {len(cede)}"
    )
    unknown = sorted(cede - taxonomy_keys)
    assert not unknown, f"unknown taxonomy keys in {cede_path}: {unknown}"

    # Every entry must be a validation: null + generate: on_request DuckDB-native leaf.
    blocks = {}
    taxonomy_rs = (REPO / "crates" / "finetype-core" / "src" / "taxonomy.rs").read_text()
    for name in INCLUDE_RE.findall(taxonomy_rs):
        cur = None
        for line in (REPO / "labels" / name).read_text().splitlines():
            m = KEY_RE.match(line)
            if m:
                cur = m.group("key")
                blocks[cur] = []
            elif cur is not None:
                blocks[cur].append(line.strip())
    for leaf in sorted(cede):
        lines = blocks.get(leaf, [])
        assert "validation: null" in lines, f"{leaf} lacks validation: null"
        assert "generate: on_request" in lines, f"{leaf} lacks generate: on_request"


def test_validate_cede_file_catches_defects():
    base_leaves = [
        "identity.commerce.isbn",
        "finance.currency.currency_code",
        "technology.internet.user_agent",
        "representation.numeric.si_number",
    ]
    taxonomy_keys = set(base_leaves) | {"geography.location.city", "datetime.date.iso"}

    def _expect_fail(content, expected_substr):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "ceded.txt"
            p.write_text(content)
            try:
                _validate_cede_file(p, taxonomy_keys)
            except AssertionError as e:
                assert expected_substr in str(e), f"expected {expected_substr!r}, got: {e}"
                return
            raise AssertionError(f"expected failure containing {expected_substr!r}, but passed")

    valid = "# Count: 4.\n" + "\n".join(base_leaves) + "\n"
    with tempfile.TemporaryDirectory() as tmp:
        p = Path(tmp) / "ceded.txt"
        p.write_text(valid)
        _validate_cede_file(p, taxonomy_keys)

    _expect_fail("# Count: 5.\n" + "\n".join(base_leaves) + "\n", "declares Count: 5, got 4")
    _expect_fail("\n".join(base_leaves) + "\n", "expected exactly one 'Count: N'")
    _expect_fail("# Count: 4.\n" + "\n".join(base_leaves + [base_leaves[0]]) + "\n", "duplicate entries")
    _expect_fail("# Count: 5.\n" + "\n".join(base_leaves + ["bogus.cat.leaf"]) + "\n", "missing from shipped taxonomy")
    _expect_fail("# Count: 5.\n" + "\n".join(base_leaves + ["geography.location.city"]) + "\n", "guardrail-1 breach")
    _expect_fail("# Count: 3.\n" + "\n".join(base_leaves[:3]) + "\n", "over-emitter not ceded")


if __name__ == "__main__":
    tests = [
        ("test_filter_drops_targets_keeps_context", test_filter_drops_targets_keeps_context),
        ("test_empty_cede_is_noop", test_empty_cede_is_noop),
        ("test_load_cede_labels_strips_comments_and_blanks", test_load_cede_labels_strips_comments_and_blanks),
        ("test_committed_cede_file", test_committed_cede_file),
        ("test_committed_duckdb_native_cede_file", test_committed_duckdb_native_cede_file),
        ("test_validate_cede_file_catches_defects", test_validate_cede_file_catches_defects),
    ]
    failed = 0
    for name, fn in tests:
        try:
            fn()
            print(f"ok   {name}")
        except AssertionError as e:
            failed += 1
            print(f"FAIL {name}: {e}")
    print(f"{len(tests) - failed}/{len(tests)} passed")
    sys.exit(1 if failed else 0)
