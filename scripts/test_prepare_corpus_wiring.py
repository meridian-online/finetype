#!/usr/bin/env python3
"""The table-grouped training build writes the columns its filters chose.

prepare_multibranch_data.py holds distilled columns twice: per type, where the
cap, decontamination, eval-leakage filter and augmentation run, and in source
order, which is what the table-grouped (v3/v4) build groups and writes. Each of
those steps once changed only the per-type copy, so the written corpus carried
capped, contaminated, eval-leaked and unaugmented columns. These tests run
main() with the finetype binary stubbed out and inspect what reaches the build.

Run: python3 scripts/test_prepare_corpus_wiring.py
"""
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import prepare_multibranch_data as pmd  # noqa: E402
from eval_leakage import row_hash  # noqa: E402  # pyright: ignore[reportMissingImports]

LABEL = "representation.text.word"
URL = "technology.internet.url"
SYN = "representation.numeric.integer_number"


def _distilled(columns):
    """Fake load_distilled_columns: columns is a list of (label, values, header)."""
    def load(path, min_values, label_remap=None, include_column_level_types=False):
        by_type = {}
        for label, vals, hdr in columns:
            by_type.setdefault(label, []).append((list(vals), hdr))
        ordered = [(label, list(vals), hdr) for label, vals, hdr in columns]
        stats = dict.fromkeys(
            ["total_rows", "qualifying_rows", "sparse_rows", "parse_errors",
             "empty_label", "excluded_column_types", "remapped_labels",
             "total_values"], 0)
        return by_type, ordered, stats
    return load


def run_main(columns, extra_args, eval_hashes=()):
    """Run main() on the given distilled columns; return what the build got."""
    captured = {}

    def fake_pipeline(synthetic, ordered_distilled, finetype_bin, output_path, *a, **kw):
        captured["synthetic"] = synthetic
        captured["ordered"] = ordered_distilled
        Path(output_path).write_bytes(b"")
        return 0, 0, 0

    def fake_synthetic(finetype_bin, n, seed, min_values, **kw):
        return {SYN: [([str(i * 10 + j) for j in range(10)], "count") for i in range(4)]}

    saved = {name: getattr(pmd, name) for name in
             ("load_taxonomy_types", "load_distilled_columns",
              "generate_synthetic_columns", "_run_v3_pipeline")}
    saved_argv = sys.argv
    try:
        extra_labels = {label for label, _, _ in columns}
        pmd.load_taxonomy_types = lambda bin_: {LABEL, URL, SYN} | extra_labels
        pmd.load_distilled_columns = _distilled(columns)
        pmd.generate_synthetic_columns = fake_synthetic
        pmd._run_v3_pipeline = fake_pipeline
        with tempfile.TemporaryDirectory() as tmp:
            hashes = Path(tmp) / "row_hashes.tsv"
            hashes.write_text("".join(f"ds\tcol\trow\t{h}\n" for h in eval_hashes))
            sys.argv = ["prepare_multibranch_data.py",
                        "--distilled", str(Path(tmp) / "unused.csv.gz"),
                        "--distilled-v4-dir", str(Path(tmp) / "no-v4"),
                        "--label-remap", str(Path(tmp) / "no-remap.json"),
                        "--eval-row-hashes", str(hashes),
                        "--output", str(Path(tmp) / "out.ftmb"),
                        "--format", "v4", "--skip-preflight",
                        *extra_args]
            pmd.main()
            manifest_path = Path(tmp) / "out.manifest.json"
            if manifest_path.exists():
                import json
                captured["manifest"] = json.loads(manifest_path.read_text())
    finally:
        for name, fn in saved.items():
            setattr(pmd, name, fn)
        sys.argv = saved_argv
    return captured


def _words(n_cols, prefix="w"):
    return [(LABEL, [f"{prefix}{i}_{j}" for j in range(8)], f"h{i}") for i in range(n_cols)]


def test_cap_binds_without_label_validation():
    got = run_main(_words(10), ["--distilled-cap", "3"])
    n = sum(1 for label, _, _ in got["ordered"] if label == LABEL)
    assert n == 3, f"cap of 3 let {n} columns reach the build"


def test_geography_obeys_distilled_cap():
    geo_labels = (
        "geography.location.city",
        "geography.location.region",
        "geography.location.country",
    )
    cols = [
        (lbl, [f"{lbl.rsplit('.', 1)[-1]}_{i}_{j}" for j in range(8)], f"g{i}")
        for lbl in geo_labels
        for i in range(10)
    ]
    got = run_main(cols, ["--distilled-cap", "3"])
    for lbl in geo_labels:
        n = sum(1 for label, _, _ in got["ordered"] if label == lbl)
        assert n == 3, f"{lbl} should obey --distilled-cap 3, got {n}"


def test_type_cap_overrides_single_label():
    city = "geography.location.city"
    cols = _words(10) + [
        (city, [f"city_{i}_{j}" for j in range(8)], f"c{i}") for i in range(10)
    ]
    saved_type_caps = dict(pmd.TYPE_CAP_OVERRIDES)
    try:
        got = run_main(cols, ["--distilled-cap", "3", "--type-cap", f"{LABEL}=5"])
    finally:
        pmd.TYPE_CAP_OVERRIDES.clear()
        pmd.TYPE_CAP_OVERRIDES.update(saved_type_caps)
    n_word = sum(1 for label, _, _ in got["ordered"] if label == LABEL)
    n_city = sum(1 for label, _, _ in got["ordered"] if label == city)
    assert n_word == 5, f"expected --type-cap {LABEL}=5, got {n_word}"
    assert n_city == 3, f"sibling/other label should stay at cap 3, got {n_city}"


def test_multiple_type_caps_with_higher_distilled_cap():
    entity = "representation.text.entity_name"
    plain = "representation.text.plain_text"
    city = "geography.location.city"
    cols = (
        [(entity, [f"ent_{i}_{j}" for j in range(8)], f"e{i}") for i in range(12)]
        + [(plain, [f"pln_{i}_{j}" for j in range(8)], f"p{i}") for i in range(12)]
        + [(city, [f"city_{i}_{j}" for j in range(8)], f"c{i}") for i in range(12)]
    )
    saved_type_caps = dict(pmd.TYPE_CAP_OVERRIDES)
    try:
        got = run_main(
            cols,
            [
                "--distilled-cap", "4",
                "--type-cap", f"{entity}=10",
                "--type-cap", f"{plain}=8",
            ],
        )
    finally:
        pmd.TYPE_CAP_OVERRIDES.clear()
        pmd.TYPE_CAP_OVERRIDES.update(saved_type_caps)
    counts = {
        lbl: sum(1 for label, _, _ in got["ordered"] if label == lbl)
        for lbl in (entity, plain, city)
    }
    assert counts[entity] == 10, f"expected {entity}=10, got {counts[entity]}"
    assert counts[plain] == 8, f"expected {plain}=8, got {counts[plain]}"
    assert counts[city] == 4, f"expected {city}=4, got {counts[city]}"
    manifest = got["manifest"]
    assert manifest["distilled_cap"] == 4, f"manifest distilled_cap mismatch: {manifest}"
    assert manifest["type_cap_overrides"] == {entity: 10, plain: 8}, (
        f"manifest type_cap_overrides mismatch: {manifest.get('type_cap_overrides')}"
    )


def test_prepare_rejects_type_cap_without_positive_distilled_cap():
    for extra in (
        ["--distilled-cap", "0", "--type-cap", f"{LABEL}=5"],
        ["--type-cap", f"{LABEL}=5"],
        ["--distilled-cap", "-1"],
        ["--distilled-cap", "4", "--type-cap", f"{LABEL}=0"],
        ["--distilled-cap", "4", "--type-cap", "=5"],
    ):
        saved_type_caps = dict(pmd.TYPE_CAP_OVERRIDES)
        try:
            try:
                run_main(_words(6), extra)
                raise AssertionError(f"expected SystemExit(2) for {extra}")
            except SystemExit as exc:
                assert exc.code == 2, f"expected exit code 2 for {extra}, got {exc.code}"
        finally:
            pmd.TYPE_CAP_OVERRIDES.clear()
            pmd.TYPE_CAP_OVERRIDES.update(saved_type_caps)


def test_build_ftmb_v5_potion_forwards_cap_flags():
    import types
    import build_ftmb_v5_potion as bfp

    base = types.SimpleNamespace(
        distilled=None,
        distilled_cap=None,
        type_cap=[],
        output="out.ftmb",
        workers=8,
        cede_labels=None,
    )
    argv_default = bfp.build_prepare_argv(base)
    assert argv_default[argv_default.index("--distilled-cap") + 1] == "600"
    assert "--type-cap" not in argv_default

    custom = types.SimpleNamespace(
        distilled=None,
        distilled_cap=2000,
        type_cap=[
            "representation.text.entity_name=5000",
            "representation.text.plain_text=4000",
        ],
        output="out.ftmb",
        workers=12,
        cede_labels="labels/duckdb_native_ceded.txt",
    )
    argv_custom = bfp.build_prepare_argv(custom)
    assert argv_custom[argv_custom.index("--distilled-cap") + 1] == "2000"
    type_caps = [
        argv_custom[i + 1]
        for i, tok in enumerate(argv_custom)
        if tok == "--type-cap"
    ]
    assert type_caps == [
        "representation.text.entity_name=5000",
        "representation.text.plain_text=4000",
    ]
    assert argv_custom[argv_custom.index("--cede-labels") + 1] == "labels/duckdb_native_ceded.txt"

    for bad in ("no_equals", "=5000", "representation.text.word=0", "representation.text.word=abc"):
        bad_args = types.SimpleNamespace(
            distilled=None, distilled_cap=None, type_cap=[bad],
            output="out.ftmb", workers=8, cede_labels=None,
        )
        try:
            bfp.build_prepare_argv(bad_args)
            raise AssertionError(f"expected ValueError for --type-cap {bad!r}")
        except ValueError:
            pass

    # --distilled-cap 0 alone disables capping, but combined with --type-cap it is rejected
    # because prepare_multibranch_data.py skips capping entirely when distilled_cap == 0.
    zero_only = types.SimpleNamespace(
        distilled=None, distilled_cap=0, type_cap=[],
        output="out.ftmb", workers=8, cede_labels=None,
    )
    argv_zero = bfp.build_prepare_argv(zero_only)
    assert argv_zero[argv_zero.index("--distilled-cap") + 1] == "0"
    zero_with_type = types.SimpleNamespace(
        distilled=None, distilled_cap=0, type_cap=["representation.text.entity_name=5000"],
        output="out.ftmb", workers=8, cede_labels=None,
    )
    try:
        bfp.build_prepare_argv(zero_with_type)
        raise AssertionError("expected ValueError for --distilled-cap 0 with --type-cap")
    except ValueError:
        pass


def test_augmentation_reaches_the_build():
    original = pmd.augment_column
    pmd.augment_column = lambda values, rng: ([v + "~aug" for v in values], "marker")
    try:
        got = run_main(_words(5), ["--augmentation-rate", "1.0"])
    finally:
        pmd.augment_column = original
    for label, vals, _ in got["ordered"]:
        assert all(v.endswith("~aug") for v in vals), f"distilled {label} column not augmented"
    for label, cols in got["synthetic"].items():
        for vals, _ in cols:
            assert all(v.endswith("~aug") for v in vals), f"synthetic {label} column not augmented"


def test_eval_leakage_filter_reaches_distilled():
    cols = _words(3)
    leaked_label, leaked_vals, leaked_hdr = cols[0]
    got = run_main(cols, [], eval_hashes=[row_hash(leaked_hdr, leaked_vals[0])])
    written = [v for _, vals, _ in got["ordered"] for v in vals]
    assert leaked_vals[0] not in written, "an eval value reached the build"
    assert len(written) == 3 * 8 - 1


def test_decontamination_reaches_distilled():
    vals = ["https://a.example/1", "data:text/plain,x", "https://a.example/2",
            "https://a.example/3", "https://a.example/4", "https://a.example/5"]
    got = run_main([(URL, vals, "link")] + _words(2), ["--decontaminate"])
    urls = [v for label, vs, _ in got["ordered"] if label == URL for v in vs]
    assert "data:text/plain,x" not in urls, "a data: URI stayed in a url column"
    assert len(urls) == 5


def test_shipped_recipe_flags_pass_the_consistency_guard():
    # The flags scripts/research_m2v_244.sh passes. main() exits non-zero when
    # the per-type and ordered views disagree, so reaching the build is the check.
    vals = ["https://a.example/1", "data:text/plain,x", "https://a.example/2",
            "https://a.example/3", "https://a.example/4", "https://a.example/5"]
    cols = [(URL, vals, "link")] + _words(12) + _words(3, prefix="v")
    got = run_main(cols, ["--ratio-distilled", "0.7", "--augmentation-rate", "0.35",
                          "--filter-distilled", "--decontaminate", "--distilled-cap", "4",
                          "--hard-negatives", "3", "--accounting-negatives", "2",
                          "--status-negatives", "1", "--seed", "42"])
    assert sum(1 for label, _, _ in got["ordered"] if label == LABEL) == 4


def test_sync_keeps_source_order_and_duplicates():
    a = (LABEL, ["x"], "h")
    b = (URL, ["y"], "h")
    ordered = [a, b, a, b, a]
    kept = pmd.sync_ordered_distilled(ordered, {LABEL: [(["x"], "h")] * 2, URL: [(["y"], "h")]})
    assert kept == [a, b, a]


def test_check_ordered_in_sync_reports_a_difference():
    ordered = [(LABEL, ["x"], "h"), (LABEL, ["z"], "h")]
    assert pmd.check_ordered_in_sync(ordered, {LABEL: [(["x"], "h"), (["z"], "h")]}) is None
    assert pmd.check_ordered_in_sync(ordered, {LABEL: [(["x"], "h")]}) is not None


if __name__ == "__main__":
    tests = [(n, f) for n, f in sorted(globals().items()) if n.startswith("test_")]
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
