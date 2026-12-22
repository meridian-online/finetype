# Contributing to FineType

Thank you for helping. The most useful things you can send are a column FineType gets wrong, and a locale or pattern it does not know yet.

## What you can send

**Send these directly.** They need no discussion first:

- a bug report, with a few of the values that show the problem
- a bug fix, with a test
- a documentation fix, or a test
- a locale, or a correction to a pattern: see [Adding a locale or a pattern](#adding-a-locale-or-a-pattern)
- a request for a dataset, through the [open-analytics issue forms](https://github.com/meridian-online/open-analytics/issues/new/choose)

**Open an issue first for a new feature or a new type label.** Wait for a maintainer to agree before you write the code. A large feature that arrives without an issue may be closed without a review.

**Report a security problem privately.** Email [hello@meridian.online](mailto:hello@meridian.online) and do not open a public issue.

[Open an issue](https://github.com/meridian-online/finetype/issues/new/choose) to choose a form.

## Using AI tools

You may use AI tools. We do too. The change is still yours:

- Understand each line you send, and be ready to explain it.
- Run the tests yourself.
- Write the issue or pull request in your own words.

We close fully automated submissions, and changes their author cannot explain.

## Set up

You need:

- **Rust**, through [rustup](https://rustup.rs). `rust-toolchain.toml` picks the version.
- **The DuckDB command line tool**, version 2.0.1, on your `PATH`. `finetype profile` and `finetype validate` run it to read files. See [DuckDB's install page](https://duckdb.org/docs/installation).
- **Python 3 and Node.js**, for the checks in `make ci` that are not Rust.

Then, from the repository root:

```bash
git submodule update --init         # the Makefile needs it
make setup                          # adds rustfmt and clippy, turns on the git hooks
.github/scripts/download-model.sh   # fetches the model; the build fails without it
cargo build
```

[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) covers the DuckDB extension and training, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how a column gets its type.

## Before you open a pull request

Run the main checks:

```bash
make ci
```

It checks formatting, runs clippy and the tests, checks that each type's generated samples pass its own rule, and type-checks the Python scripts. If you changed documentation or a type definition, also run `make check-doc-counts`. If you changed the DuckDB extension, run `make workspace-clippy` and `make workspace-test`, which are slower. The pull request runs these and further checks, so a pass on your machine is a good sign and not a guarantee.

Then:

- Keep the pull request to one change.
- Read [REVIEW.md](REVIEW.md), the checklist we review against.
- Name the licence of each dependency you add. Permissive licences such as MIT, BSD and Apache-2.0 are fine. We do not accept GPL or AGPL dependencies.

## Adding a locale or a pattern

A phone number, a postal code or a month name looks different from country to country, and FineType keeps a rule for each. Adding a missing one is mostly a few lines of YAML and a test. [Adding a locale](docs/LOCALE_GUIDE.md#adding-a-locale) in the locale guide lists the steps.

What we look for in any pattern:

- **It has a source.** Link the standard or the published data it follows.
- **It tells values apart.** A pattern that also accepts most other text is not a check. Prefer a strict rule for one locale to a loose rule for all of them.
- **It has a test** with values it must accept and near misses it must reject.

## A new type label starts as an issue

A label such as `geography.address.postal_code` is part of what FineType promises to the people and programs that read its output, so we agree its name, its place and its rule before anyone writes it. Use the [new type form](https://github.com/meridian-online/finetype/issues/new?template=new-type.yml).

It is also more work than it looks. Defining a label does not make FineType give it to a column: the model only knows the labels it was trained on. A new label needs either a rule that recognises it from the values or a newly trained model, and we decide which on the issue.

## Licence

There is nothing to sign. You keep the copyright in your work, and you offer it under this repository's [MIT licence](LICENSE).
