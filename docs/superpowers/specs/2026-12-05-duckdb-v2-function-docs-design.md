# The DuckDB extension describes its functions in `duckdb_functions()`

Date: 2026-12-05. Status: written with the project owner away; the calls made on his behalf are listed at the end.

## Goal

A person or an agent connected to a DuckDB 2.0.1 database with finetype loaded reads, from `duckdb_functions()` alone, every finetype function with its real parameter names, a one-sentence description, a runnable example and a category. Today each scalar and aggregate shows `col0`, `col1` and nothing else, because DuckDB's v1 C API has no setter for any of the four fields.

The extension therefore moves its whole registration from the v1 C API to DuckDB 2.0's v2 C API, which has the setters. This is the promise made on GitHub issue 141.

## What is fixed before this spec

- **DuckDB 2.0.1 exactly.** The v2 C API is still marked unstable in 2.0.1, so a v2 build carries the `C_STRUCT_UNSTABLE` ABI and DuckDB loads it on the one release it was built for. The function-pointer table grew between 2.0.0 and 2.0.1 (the statistics callbacks were inserted mid-table), so a 2.0.0 build cannot load on 2.0.1 or the reverse.
- **One header family per extension.** An extension includes the v1 or the v2 extension header, not both. Every function moves in this change.
- **Earlier DuckDB versions keep the build they have.** DuckDB 1.5 and 2.0.0 users keep what the community registry already serves them. Nothing is built for them from here on.
- **The `finetype_` names are the surface**, and each `ft_` name stays a deprecated alias until 0.6.70. This change fills in the docs under both.
- **Own bindings, not a wrapper crate.** The sibling `subtoken` extension shipped its v2 registration by vendoring DuckDB's two v2 headers and committing bindings generated from them. finetype follows the same route. The published `duckdb` and `libduckdb-sys` crates carry no v2 extension table.

## Measured on DuckDB 2.0.1 before writing this

A throwaway extension was built against the 2.0.1 headers and loaded into the 2.0.1 CLI. It settled four questions the design depends on.

| Question | Result |
|---|---|
| Can an aggregate be registered twice under one name, once per arity? | No. The second registration fails with `GetAlterInfo not implemented for this type`. The v2 API has no function-set call. |
| Can one aggregate signature carry an optional second parameter? | Yes. A `header VARCHAR` parameter with a NULL default accepts `f(col)`, `f(col, NULL)`, `f(col, 'h')` and `f(col, header := 'h')`. `update` receives both vectors every time. |
| Can a table macro share a name with an aggregate? | Yes. `FROM f('t')` binds the macro and `f(col)` in a projection binds the aggregate, as today. The macro body may call the aggregate of the same name. |
| Do macros registered through the API need a writable database? | No. They are built-in entries (`database_name = 'system'`), present on a read-only open, and nothing is written to the database file. They carry a description, examples, categories and parameter names. |

Also measured: an aggregate-level `ORDER BY` works through the v2 callbacks, NULL rows reach `update` with the special NULL-handling property set, and the destroy callback runs for every state.

One more observation matters for upgrades. A database file that an earlier build was loaded into read-write holds its own stored copy of the table macros, and a stored macro is found before the built-in one of the same name.

## Design

### A bindings crate: `crates/finetype-duckdb-sys`

- `vendor/duckdb_v2.h`, `vendor/duckdb_extension_v2.h` and `vendor/LICENSE`, copied byte for byte from DuckDB at tag `v2.0.1`, with `vendor/SOURCE.txt` recording the tag, commit and date.
- `src/bindings.rs`, generated from those headers by `scripts/regenerate_duckdb_v2_bindings.sh` and committed, so an ordinary build needs no libclang. The script pins the bindgen version and has a `--check` mode that fails when the committed file differs from a fresh generation. CI runs the check.
- `src/lib.rs`: `API_VERSION` (`v2.0.1`), `init`, which fetches the function-pointer table from the loading DuckDB once, and `api`, which hands it out. A unit test fails when `SOURCE.txt`'s tag and `API_VERSION` disagree.
- A workspace member outside `default-members`, `publish = false`, with no dependencies.

### The extension crate: `crates/finetype-duckdb`

It drops its `duckdb` and `libduckdb-sys` dependencies and depends on `finetype-duckdb-sys`.

- **`src/capi.rs`**: a small safe layer over the v2 API, holding only what this extension uses.
  - A `v2!` call macro that passes its own error slot and turns a failure into `Err` with DuckDB's text.
  - `guard`, which turns a panic into an error, so nothing unwinds across the C boundary.
  - `Registrar`, built from the load input: the extension handle and a factory.
  - `ScalarFunction`, `AggregateFunction` and `TableMacro` builders. Each takes a name, named parameters, and a `Docs` (description, example, category). The scalar builder takes a return type and an exec function; the aggregate builder takes a return type, an optional-parameter default and the six callbacks; the macro builder takes a body.
  - `Call`, one invocation of a scalar: read a VARCHAR argument per row, write VARCHAR, BOOLEAN and STRUCT-field results per row.
  - Aggregate call views for `update`, `combine`, `finalize` and `destroy`: the state pointers, the argument vectors and the result vector.
- **`src/lib.rs`**: the five scalars as plain functions over `Call`, the three macro bodies as `SELECT` text, the `DOCS` table, `register_all`, and the entry point `finetype_init_c_api_v2`.
- **`src/profile_agg.rs`**: the same state, reservoir sampling, merge and finalize logic, with the callbacks reading the v2 info handles. The sampling code and its unit tests do not change.
- **`src/spike.rs` and the `spike` cargo feature are removed.** The file is a table function kept to show that the `duckdb` crate's `vtab` module compiles beside its scalars. Without that crate it shows nothing.

### The registered surface

Ten catalog entries under `finetype_`: five scalars, two aggregates and three table macros. Each also answers to its `ft_` alias, except `finetype_package_labels`, which never had one.

| Function | Kind | Parameters | Returns | Category |
|---|---|---|---|---|
| `finetype_version` | scalar | none | `VARCHAR` | `metadata` |
| `finetype_infer` | scalar | `value VARCHAR` | `VARCHAR` | `type_inference` |
| `finetype_cast` | scalar | `value VARCHAR` | `VARCHAR` | `casting` |
| `finetype_unpack` | scalar | `json VARCHAR` | `VARCHAR` | `type_inference` |
| `finetype_validate_text` | scalar | `value VARCHAR, schema VARCHAR` | `STRUCT(valid, constraint, message, grade, note)` | `validation` |
| `finetype_profile` | aggregate | `col VARCHAR, header VARCHAR` (optional) | `STRUCT(type, confidence, duckdb_type)` | `type_inference` |
| `finetype_detail` | aggregate | `col VARCHAR, header VARCHAR` (optional) | `VARCHAR` | `type_inference` |
| `finetype_profile` | table macro | `tbl` | one row per column | `type_inference` |
| `finetype_validate` | table macro | `tbl, schema` | one row per column | `validation` |
| `finetype_package_labels` | table macro | `path` | one row per field | `data_package` |

Return types, STRUCT field names and field order are unchanged. Each function's SQL result for a given input is unchanged; the comparison in "Verification" holds the port to that.

**The docs text lives in one place**, a `DOCS` table of plain literals in `lib.rs`. Registration reads it and the catalog gate parses it. An alias takes its twin's entry with the description prefixed "Deprecated alias of `finetype_x`, removed in 0.6.70." and its example written with the alias name.

**Examples follow DuckDB's convention**: a bare expression for a scalar or aggregate (`finetype_infer('2024-01-15')`, `finetype_profile(email)`), and a `FROM` clause for a table macro (`FROM finetype_profile('people')`). The examples gate supplies a `people(email)` table.

### What a user sees change

1. **The extension loads on DuckDB 2.0.1 only.** `LOAD` on any other version is refused by DuckDB with its own version message.
2. **`finetype_profile` and `finetype_detail` show one signature**, `(col, header)` with `header` optional, where they showed two overloads. Every existing call still binds. `header := 'email'` is new.
3. **The table macros are built in.** They exist on a read-only database, where they were skipped before, and a read-write load no longer writes them into the user's database file.
4. **A database an earlier build wrote macros into keeps those copies**, and they are found first. They keep working through 0.6.69 because they call the `ft_` names. From 0.6.70 they fail, and `DROP MACRO TABLE ft_validate; DROP MACRO TABLE ft_profile;` removes them. The changelog says so.
5. **A panic inside a function is a query error.** Before, a failed model load inside a scalar aborted the process.

### Build and packaging

- `Makefile`: `TARGET_DUCKDB_VERSION := v2.0.1` and `USE_UNSTABLE_C_API := 1` for the community recipe; `build-extension` stamps `--duckdb-version v2.0.1 --abi-type C_STRUCT_UNSTABLE`.
- `.github/workflows/MainDistributionPipeline.yml` and `release.yml`: `duckdb_version: v2.0.1`, and the artefact names that embed it. The `extension-ci-tools` pin stays where it is unless the 2.0.1 build needs it moved.
- `ci.yml` and `release.yml`: the `duckdb` CLI they install moves to 2.0.1. `ci.yml` gains the bindings drift check and loses the `spike` compile step.
- `weekly-duckdb-compat.yml` changes meaning. A build pinned to one release cannot load on the next, so "build against the newest DuckDB and against main" would be red every week once 2.0.2 exists. It becomes a check that the newest DuckDB stable release is the one this repository pins, and it files the tracking issue when it is not.
- `scripts/check_extension_stamp.py` expects the new ABI and DuckDB version.
- `docs/RELEASE.md` gains the short checklist for moving to a new DuckDB release: re-vendor the headers, regenerate the bindings, and change each version pin.

## Verification

- **A SQL test, `test/sql/finetype_function_docs.test`**, run by the community build's own test step. It reads `duckdb_functions()` and fails when any function named `finetype_%` or `ft_%` has no description, no example, no category, or a parameter named like `col0`; it also asserts each function's exact parameter names. A function added later without docs fails it without the test being edited.
- **`scripts/check_duckdb_catalog.py`** derives parameters, description, examples and categories from the loaded build and requires them to equal the `DOCS` table in `lib.rs`. Its self-test proves each new assertion can fail.
- **`scripts/check_sql_examples.py`** runs every catalog example against the local build.
- **`scripts/check_extension_readonly.sh`** flips: a read-only open now has all three table macros.
- **Old against new.** A probe script of queries (every function, NULL and empty inputs, both aggregate arities, `GROUP BY`, `ORDER BY`, the macros, the aliases) runs against the v1 build from `main` and the v2 build. The outputs must be identical, apart from the catalog rows this change exists to alter.
- The existing gates stay green: `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test --workspace`, `cargo machete`, the stamp and catalog gates, and `make configure release test_release`, the community recipe.

## Non-goals

- Tagging or publishing a release. That waits on the project owner.
- The community registry entry, the reply on issue 141, and moving callers to the `finetype_` names. Each follows the release.
- Removing the `ft_` aliases (0.6.70).
- Any build for DuckDB 1.5 or 2.0.0.
- A self-hosted extension repository.
- Any change to classification, validation or the taxonomy.

## Risks

- **A new DuckDB patch release strands the registry build.** When DuckDB 2.0.2 ships, `INSTALL finetype FROM community` on 2.0.2 has no build until this repository re-vendors, re-pins and the registry rebuilds. This is the cost of the unstable API, accepted when the release was scheduled for 2.0.1. The weekly check exists to make the gap short.
- **Bindings generated for one target are used on all five.** The generation fixes `-target x86_64-unknown-linux-gnu`. The table is function pointers and the enums are 32-bit on every platform shipped, and the pull request's own distribution run builds and tests Linux and Windows.
- **The scalar NULL contract.** The v1 wrapper registered scalars with DuckDB's default NULL handling. The port keeps that property, and the old-against-new comparison is what proves it.

## Calls made on the owner's behalf

Each can be undone, and none changes what the extension computes.

1. The aggregates take an optional `header` parameter. The v2 API offers no other way to keep both call shapes under one name.
2. The table macros are registered through the API and so are built in. Keeping `CREATE MACRO` would leave them without descriptions.
3. The `spike` feature and file are removed.
4. The parameter names are `value`, `json`, `schema`, `col`, `header`, `tbl` and `path`, the names the documentation already uses.
5. The categories are `type_inference`, `validation`, `casting`, `metadata` and `data_package`.
6. The weekly compatibility workflow becomes a pin-freshness check.
7. The version number and the release date are left alone; the changelog entry goes under an unreleased heading.
