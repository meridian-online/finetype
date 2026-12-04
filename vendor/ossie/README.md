# Vendored Apache Ossie ontology schema

`ontology.json` is the JSON Schema for Apache Ossie ontology documents. `finetype taxonomy -o ossie` writes one such document, with each FineType type as an Ossie `ValueType` concept, and `crates/finetype-cli/tests/ossie_conformance.rs` validates the whole taxonomy's document against this schema.

## Provenance

- **Source:** `apache/ossie`, `ontology/ontology.json`.
- **Upstream commit:** `ef39b2f` (2026-11-19), specification version `0.3.0.dev0` (a draft).
- **Vendored:** 2026-12-04. Copied verbatim, with no edits.
- **Upstream licence:** Apache-2.0.

## Conformance notes

- The schema pins `version` to `0.3.0.dev0`. When Ossie publishes a new version, re-vendor this file, re-check the mapping in `crates/finetype-core/src/ossie.rs`, and bump `OSSIE_ONTOLOGY_VERSION` there.
- Two `$ref`s point at Ossie's core schema over the network (`ai_context` and the deprecated embedded `ontology_mappings`). FineType writes neither, so the conformance test replaces those two references with an empty schema rather than fetching the core schema, and asserts that the document leaves both keys out.
