# Plan: the DuckDB extension describes its functions in `duckdb_functions()`

Spec: `docs/superpowers/specs/2026-12-05-duckdb-v2-function-docs-design.md`.

Six tasks, in order. Each ends in one commit with its checks green. Tasks 1 and 2 are the port; 3 to 5 hold it in place; 6 folds this plan and the spec into the docs and deletes both.

## Before the first task

- The `duckdb` CLI on PATH is v2.0.1 (`duckdb --version`).
- `bindgen --version` prints `bindgen 0.73.2`.
- `git submodule update --init --recursive` has been run, so the Makefile's include resolves.
- A v1 build of `main` is kept outside the tree as the baseline for the old-against-new comparison in task 2.

## Task 1: the bindings crate

Create `crates/finetype-duckdb-sys` as the spec describes.

- `vendor/duckdb_v2.h`, `vendor/duckdb_extension_v2.h`, `vendor/LICENSE` from DuckDB tag `v2.0.1` (commit `8d78114e90a53823803660bf821f6073ac87da8c`), and `vendor/SOURCE.txt`.
- `scripts/regenerate_duckdb_v2_bindings.sh [--check]`: bindgen 0.73.2, `--allowlist-type 'duckdb_.*|idx_t'`, `--allowlist-var 'DUCKDB_.*'`, `--use-core`, `--ctypes-prefix core::ffi`, `--no-doc-comments`, `--no-include-path-detection`, `--rust-target 1.74`, with `-DDUCKDB_V2_API_ALLOW_UNSTABLE=1 -target x86_64-unknown-linux-gnu`, then `rustfmt`.
- `src/bindings.rs` (generated, committed) and `src/lib.rs` (`API_VERSION`, `init`, `api`, and the two unit tests: the tag in `SOURCE.txt` equals `API_VERSION`; `init` reports a NULL table and stores a real one).
- Add the crate to the workspace `members` (not `default-members`) and to `[workspace.dependencies]`.

Verification:

| Command | Expected | Cost |
|---|---|---|
| `scripts/regenerate_duckdb_v2_bindings.sh --check` | `bindings.rs is up to date` | seconds |
| `cargo test -p finetype-duckdb-sys` | 2 tests pass, plus bindgen's layout tests | under a minute |
| `cargo clippy -p finetype-duckdb-sys --all-targets -- -D warnings` | clean | seconds |

## Task 2: the port

Depends on task 1. One commit, because an extension cannot mix the two header families.

- `crates/finetype-duckdb/src/capi.rs`: the `v2!` macro, `check`, `guard`, `report`, `Registrar`, `Docs`, and the `ScalarFunction`, `AggregateFunction` and `TableMacro` builders with their call views.
- `crates/finetype-duckdb/src/lib.rs`: the five scalars over `Call`; the three macro bodies as `SELECT` text; the `DOCS` table; `register_all`; the entry point `finetype_init_c_api_v2`; `MIN_DUCKDB_VERSION = "v2.0.1"` with a compile-time assertion that it equals `finetype_duckdb_sys::API_VERSION`.
- `crates/finetype-duckdb/src/profile_agg.rs`: callbacks over the v2 info handles; one signature with `header` optional and defaulting to NULL; the special NULL-handling property; the sampling code and its tests untouched.
- Remove `src/spike.rs`, the `spike` feature, and the crate's `duckdb` and `libduckdb-sys` dependencies. Remove the two workspace dependency entries if nothing else uses them.
- `Makefile`: `build-extension` stamps `--duckdb-version v2.0.1 --abi-type C_STRUCT_UNSTABLE`; the community recipe sets `TARGET_DUCKDB_VERSION := v2.0.1` and `USE_UNSTABLE_C_API := 1` and stops exporting the two `DUCKDB_EXTENSION_*` variables the old entry-point macro read.
- `test/sql/finetype.test`: change only what the port changes (the catalog rows for the aggregates' single signature, if any assertion reads them).

Verification:

| Command | Expected | Cost |
|---|---|---|
| `cargo test -p finetype_duckdb` | all unit tests pass | a few minutes (builds candle) |
| `make build-extension` | writes `target/release/finetype.duckdb_extension` | a few minutes |
| the probe script against the baseline and the new build, then `diff` | identical output apart from the catalog rows | under a minute; needs the model |
| `make configure release test_release` | the SQL tests in `test/sql` pass on DuckDB 2.0.1 | several minutes; creates a Python venv |
| `cargo clippy -p finetype_duckdb --all-targets -- -D warnings` | clean | a minute |

## Task 3: the gates on the docs

Depends on task 2.

- `test/sql/finetype_function_docs.test`: no `finetype_%` or `ft_%` function without a description, an example, a category; none with a `colN` parameter; each function's exact parameter names.
- `scripts/check_duckdb_catalog.py`: derive parameters, description, examples and categories; parse the `DOCS` table from `lib.rs`; require equality for every `finetype_` function and the alias rule for every `ft_` one; self-test cases for a missing description, a changed example, a missing category, a `colN` parameter and an alias whose docs drift from its twin's. Drop `finetype_spike` from `UNDOCUMENTED`.
- `scripts/check_sql_examples.py`: run every catalog example against the local build with a `people(email)` table; self-test case for an example that does not run.
- `scripts/check_extension_readonly.sh`: a read-only open has all three table macros, and a read-write open leaves no finetype macro stored in the database file.
- `scripts/check_extension_stamp.py`: the expected ABI type and DuckDB version, and the CLI download URL it names.

Verification:

| Command | Expected | Cost |
|---|---|---|
| `make check-duckdb-catalog` | pass, and the self-test passes | a minute after the build |
| `make check-sql-examples` | pass, and the self-test passes | a few minutes; needs the model |
| `make check-extension-readonly` | three `ok:` lines | seconds |
| `scripts/check_extension_stamp.py --artifact target/release/finetype.duckdb_extension --load` and `--self-test` | pass | a minute |
| `make test_release` | the new SQL test passes | a minute after task 2's venv |
| break one `DOCS` entry by hand, rebuild, run the SQL test | it fails; restore | a few minutes |

## Task 4: the workflows

Depends on tasks 1 to 3.

- `ci.yml`: every `duckdb` CLI install moves to v2.0.1; add the bindings drift check (install `bindgen-cli 0.73.2` and the pinned libclang, run the script with `--check`); remove the `spike` compile step; keep `.github/gate-self-tests.tsv` in step.
- `MainDistributionPipeline.yml` and `release.yml`: `duckdb_version: v2.0.1`, `EXTENSION_DUCKDB_VERSION`, the artefact name pattern, the comments that describe the stable ABI; add the new crate and script to the pull-request path filter.
- `weekly-duckdb-compat.yml`: resolve the newest DuckDB stable tag, compare it with `vendor/SOURCE.txt`'s tag, and file the tracking issue when they differ. Remove the two build jobs.

Verification:

| Command | Expected | Cost |
|---|---|---|
| `.github/scripts/gate-self-tests.py audit` and `--self-test` | pass | seconds |
| `python3 scripts/check_release_tag.py --wiring` and the stamp gate's `--release-wiring` | pass | seconds |
| `actionlint` if installed, else a YAML parse of each edited workflow | clean | seconds |
| the pull request's own CI and distribution runs | green on Linux and Windows | on the pull request |

## Task 5: the docs

Depends on tasks 2 and 3.

- `README.md`: the DuckDB section says the extension needs DuckDB 2.0.1, shows a `duckdb_functions()` query, and uses `header :=` once.
- `docs/ARCHITECTURE.md`: the function table (the aggregates' single signature), the registration paragraph, the bindings crate.
- `docs/DEVELOPMENT.md`: the build and stamp commands, the unstable-ABI paragraph that replaces "Stable C API is the whole point", the read-only behaviour, the stored-macro note.
- `docs/RELEASE.md`: the checklist for moving to a new DuckDB release.
- `CHANGELOG.md`: an unreleased entry with the five user-visible changes.
- `CLAUDE.md`: the distribution line, and one line for the new checklist.

Verification:

| Command | Expected | Cost |
|---|---|---|
| `make check-docs` | pass | a few minutes; needs the model |
| `git grep -n 'v1\.2\.0\|C_STRUCT\b' -- ':!CHANGELOG.md' ':!crates/finetype-build-tools'` | only historical mentions | seconds |

## Task 6: fold and finish

- Move what the spec records and the docs do not yet say into `docs/DEVELOPMENT.md` and the module docs: the four measurements and the calls made on the owner's behalf.
- Delete the spec and this plan.
- Run the full gate: `make ci`, `cargo test --workspace`, `cargo machete`, `make check-docs`, `make check-extension-readonly`, `make configure release test_release`.
- Open the pull request, with the gate totals and the calls made in its description.
