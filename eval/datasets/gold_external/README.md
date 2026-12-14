# Gold External Datasets

This directory contains curated external datasets used for evaluation and validation.

## gleif_entities.csv

A registry slice of 200 entity records from GLEIF (Global Legal Entity Identifier Foundation), used as a regression fixture for LEI (Legal Entity Identifier) validation.

### Known Data Anomalies

Two LEI values in this file fail the ISO 7064 MOD 97-10 check digit validation while passing the ISO 17442 shape validation (20 uppercase alphanumeric characters). These are kept deliberately as test fixtures to distinguish pattern (shape) validation from checksum (substance) validation:

- `0292001629A3Q7XJ0D13` (line 115)
- `0292001684F9TE5J9417` (line 122)

These anomalies are asserted in `crates/finetype-core/tests/precision_widenings.rs` under the test `pvc_widening_lei_validates_the_committed_registry_slice()`. They remain in the fixture to ensure the precision principle is maintained: a valid LEI must pass both shape validation and checksum validation, not just one.

## ct_oes_2022.csv

Connecticut Department of Labor, Office of Research Occupational Employment and Wages (OES) 2022-Q1 (`data.ct.gov` `tids-7w95`, public domain; 3,829 rows, 22 columns), from the BLS federal-state cooperative OEWS survey. Vendored as the external-band fixture for `identity.occupation.soc` (`SOC Code`).

### Known Data Characteristics

- **All-occupations summary code (`00-0000`)**: Appears 8 times (once per geographic area). It is not a 2018 SOC code and is rejected by `identity.occupation.soc` pattern validation, while `SOC Code` clears the 90% membership threshold at 98.75% (3,781 of 3,829 rows, 742 distinct 2018 SOC codes).
- **BLS OEWS-specific combined codes**: Five OEWS-specific codes not in the 2018 SOC structure (`21-1018`, `25-2052`, `25-9045`, `51-2028`, `53-1047`) appear 40 times (1.04%). They match the `NN-NNNN` major-group shape and do not prevent `soc_occupation_recovery` from firing.
