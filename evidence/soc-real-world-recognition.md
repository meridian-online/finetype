# Real-world SOC recognition measurement (2026-12-10)

Every real table carrying hyphenated 2018 US Standard Occupational Classification codes (`15-1252`) came out as `identity.occupation.soc` (10 of 10 columns across 5 tables, versus 0 of 10 with `soc_occupation_recovery` disabled). Official federal Department of Labor H-1B / LCA disclosure files did not come out as `identity.occupation.soc` because 87% to 99% of their `SOC_CODE` values use the O*NET-SOC `.00` form (`15-1252.00`), which was deliberately left out of this type as a candidate sibling.

Measured with the shipped `m2v8m-s43` model (`0.6.69`, taxonomy `tax-dda645ac6632`, 253 types) using `finetype profile` with `soc_occupation_recovery` on and off (`RHH_DISABLE_HINTS=soc_occupation_recovery`).

## Tables carrying hyphenated 2018 SOC codes

| Table | Source | Rows | Column | In 2018 SOC set | Rule off | Rule on |
|---|---|---:|---|---:|---|---|
| Connecticut OES 2022-Q1 (`ct_oes_2022.csv`) | `data.ct.gov` (`tids-7w95`, public domain) | 3,829 | `SOC Code` | 3,781 (98.75%, 742 distinct) | `unknown` | `identity.occupation.soc` (from `datetime.date.ordinal`) |
| New York State DOL OEWS | `data.ny.gov` (`gkgz-nw24`) | 7,036 | `Standard Occupational Code` | 6,970 (99.06%, 812 distinct) | `unknown` | `identity.occupation.soc` (from `datetime.date.ordinal`) |
| BLS 2018 SOC code list (definitions workbook) | `bls.gov/soc/2018/home.htm` | 1,447 | `code`, `code_display`, `parent_code`, `major_code`, `minor_code`, `broad_code` | 100% of non-null rows | `finance.banking.bsb` / `unknown` | `identity.occupation.soc` (6 of 6 columns) |
| BLS 2018 SOC direct match titles | `bls.gov/soc/2018/home.htm` | 6,520 | `code` | 100% | `unknown` | `identity.occupation.soc` (from `datetime.date.short_ymd`) |
| BLS 2010-to-2018 SOC crosswalk | `bls.gov/soc/2018/home.htm` | 900 | `to_code` (2018 SOC) | 100% | `unknown` | `identity.occupation.soc` (from `datetime.date.ordinal`) |

## Out-of-scope forms and negative controls

| Table | Source | Rows | Column | Observed value shapes | Rule on | Expected |
|---|---|---:|---|---|---|---|
| US DOL OFLC LCA Disclosure FY2026 Q1 | `dol.gov` (`LCA_Disclosure_Data_FY2026_Q1.xlsx`) | 82,477 | `SOC_CODE` | 81,943 (99.35%) `NN-NNNN.NN`, 533 (0.65%) `NN-NNNN`, 1 title-suffixed | `unknown` | `unknown` (O*NET form out of scope) |
| US DOL OFLC LCA Disclosure FY2024 Q1 | `dol.gov` (`LCA_Disclosure_Data_FY2024_Q1.xlsx`) | 99,692 | `SOC_CODE` | 98,834 (99.14%) `NN-NNNN.NN`, 857 (0.86%) `NN-NNNN`, 1 other | not profiled (same 99%+ O*NET distribution) | `unknown` |
| US DOL OFLC LCA Disclosure FY2020 Q1 | `dol.gov` (`LCA_Disclosure_Data_FY2020_Q1.xlsx`) | 112,017 | `SOC_CODE` | 97,866 (87.36%) `NN-NNNN.NN`, 13,857 (12.37%) `NN-NNNN`, 294 other | not profiled (87%+ O*NET distribution) | `unknown` |
| O*NET 31.0 Occupation Data | `onetcenter.org` (`db_31_0_csv.zip`) | 1,016 | `O*NET-SOC Code` | 867 `NN-NNNN.00`, 149 `NN-NNNN.XX` (100% O*NET) | `unknown` | `unknown` |
| Colorado Employment Wages | `data.colorado.gov` (`busm-qa5b`) | 198,567 | `occcode` | Unhyphenated 6-digit (`000000`, `111011`, ...) | `unknown` | `unknown` (collides with 6-digit NAICS) |
| BLS 2010-to-2018 SOC crosswalk | `bls.gov/soc/2018/home.htm` | 900 | `from_code` (2010 SOC) | 775 of 900 (86.11%) overlap with 2018 SOC | `unknown` | `unknown` (below 90% 2018 membership) |

## Edge cases observed on real tables

- **BLS all-occupations total (`00-0000`)**: Present once per geographic area in both OEWS tables (8 of 3,829 rows = 0.21% in Connecticut; 11 of 7,036 rows = 0.16% in New York). Those `00-0000` rows come nowhere near pushing either column below the 90% recognition floor (membership stays at 98.75% and 99.06%), so both profile as `identity.occupation.soc`. Running `finetype validate` with the emitted schema rejects only those `00-0000` rows as `pattern` failures (8 rejects in Connecticut, 11 in New York), matching the ruling that `00-0000` is a summary sentinel rather than a 2018 SOC code.
- **BLS OEWS-specific combined codes**: Both OEWS tables carry five BLS OEWS-specific codes not in the 2018 SOC structure (`21-1018`, `25-2052`, `25-9045`, `51-2028`, `53-1047`), totalling 40 rows (1.04%) in Connecticut and 55 rows (0.78%) in New York. They do not threaten the 90% recognition threshold and they pass the `NN-NNNN` major-group validation pattern.
- **Federal DOL H-1B / LCA disclosure files use O*NET-SOC**: Across FY2020 Q1, FY2024 Q1, and FY2026 Q1, 87.36% to 99.35% of `SOC_CODE` rows carry the two-digit O*NET suffix (`15-1252.00`), while bare `15-1252` is under 1% in recent filings. Recognising DOL LCA `SOC_CODE` columns requires either a dedicated O*NET-SOC sibling type or a decision to accept `.00` inside `identity.occupation.soc`. In the same FY2026 Q1 LCA file, `NAICS_CODE` already profiles as `identity.industry.naics`.
- **2010 SOC vintage columns**: Retired 2010 SOC codes account for 13.89% of the 2010-to-2018 crosswalk's `from_code` column (86.11% in-set), which falls just below the 90% membership threshold and therefore profiles as `unknown`.

## External band and gold corpus addition

`eval/datasets/gold_external/ct_oes_2022.csv` (Connecticut OES 2022-Q1, public domain, 3,829 rows, 705 KB) is vendored into the external-data advisory band and registered in `eval/datasets/sources.yaml` (`gold-ct-oes-2022`). Its `SOC Code` column is adjudicated as `identity.occupation.soc` in `eval/gold/gold_corpus.tsv` (`gold-2026-12-10`, 1,038 rows) under the `agent-adjudicated` tier as a value-definitional closed-set exception (3,781 of 3,829 rows in the published 2018 SOC list; author-authorised for vendored SOC external-band tables rather than a panel-proposed triage-queue row).

- **External band (rule on)**: 142/195 (0.728) across 16 tables, up from 141/194 (0.727) across 15 tables; `identity.occupation.soc` recall is 1/1 (1.000).
- **External band on `ct_oes_2022.csv` (rule off)**: 0/1 (0.000), `SOC Code` drops to `unknown`.

## What we don't know yet

National BLS OEWS tables from `bls.gov/oes/tables.htm` were not fetched directly because `bls.gov` refuses scripted downloads; the two state-federal cooperative OEWS tables (Connecticut and New York) carry the same BLS OEWS code structure, including `00-0000` and the five OEWS-specific combined codes, while smaller industry-cut or single-metro summaries with fewer than ten rows beside a `00-0000` row have not been sampled.
