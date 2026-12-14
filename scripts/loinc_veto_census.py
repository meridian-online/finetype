#!/usr/bin/env python3
"""Census behind identity.medical.loinc's place on the hard-veto allowlist.

The both-lens sweep (scripts/false_veto_sweep.py) cannot rate loinc: ydf
never agrees with sense on it, so it has no agreement columns and its veto
stayed advisory. This census measures the two sides of a hard veto directly
on the corpus pass:

  false-veto side  columns whose HEADER names a LOINC code. A hard veto is
                   only unsafe if genuine LOINC codes fall below the
                   threshold under the published pattern.
  over-emission    columns sense types as loinc. Those below the threshold
                   are what the hard veto removes.

Pass rate per column = share of its sampled values (sample_values_truncated,
split on the U+2502 separator) that fully match the taxonomy pattern
^\\d{1,5}-\\d$. Output is counts and header names only, never raw values.

Run:
    uv run --with duckdb python3 scripts/loinc_veto_census.py \
        [--corpus eval/gittables/corpus_pass/columns.parquet] \
        [--out docs/loinc-veto-census.json]
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import duckdb

REPO = Path(__file__).resolve().parent.parent
LABEL = "identity.medical.loinc"
PATTERN = r"\d{1,5}-\d"  # regexp_full_match anchors it: ^\d{1,5}-\d$
THRESHOLD = 0.5  # VETO_THRESHOLD in crates/finetype-core/src/validation_veto.rs

# Headers that name a LOINC CODE column. Name/description columns
# (LOINC_LONG_COMMON_NAME, loinc_shortname) hold text, not codes, and are
# reported apart so the false-veto side is not diluted or inflated by them.
NAME_TOKENS = ("name", "desc", "component", "display")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", type=Path,
                    default=REPO / "eval/gittables/corpus_pass/columns.parquet")
    ap.add_argument("--out", type=Path,
                    default=REPO / "docs/loinc-veto-census.json")
    args = ap.parse_args()

    con = duckdb.connect()
    con.execute(f"""
        CREATE TEMP TABLE r AS
        WITH c AS (
            SELECT column_name, sense_prediction,
                   string_split(sample_values_truncated, '│') AS vs
            FROM read_parquet(?)
            WHERE sample_values_truncated <> ''
              AND (sense_prediction = '{LABEL}'
                   OR lower(column_name) LIKE '%loinc%')
        )
        SELECT column_name, sense_prediction,
               len(list_filter(vs, lambda x:
                   regexp_full_match(trim(x), '{PATTERN}'))) / len(vs) AS pr
        FROM c
    """, [str(args.corpus)])

    name_pred = " OR ".join(
        f"lower(column_name) LIKE '%{t}%'" for t in NAME_TOKENS)

    def one(sql: str):
        return con.execute(sql).fetchone()[0]

    def headers(where: str, limit: int = 12):
        return [list(r) for r in con.execute(f"""
            SELECT lower(column_name), count(*) n FROM r WHERE {where}
            GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT {limit}""").fetchall()]

    code_cols = f"lower(column_name) LIKE '%loinc%' AND NOT ({name_pred})"
    name_cols = f"lower(column_name) LIKE '%loinc%' AND ({name_pred})"
    sense = f"sense_prediction = '{LABEL}'"

    out = {
        "label": LABEL,
        "pattern": "^" + PATTERN + "$",
        "veto_threshold": THRESHOLD,
        # The last four parts name the corpus pass the same way from any
        # checkout (eval/gittables/corpus_pass/columns.parquet).
        "corpus": "/".join(args.corpus.resolve().parts[-4:]),
        "false_veto_side": {
            "loinc_code_headed_columns": one(f"SELECT count(*) FROM r WHERE {code_cols}"),
            "below_threshold": one(f"SELECT count(*) FROM r WHERE {code_cols} AND pr < {THRESHOLD}"),
            "headers_below_threshold": headers(f"{code_cols} AND pr < {THRESHOLD}"),
            "headers": headers(code_cols),
            "loinc_name_headed_columns_excluded": one(f"SELECT count(*) FROM r WHERE {name_cols}"),
            "excluded_headers": headers(name_cols),
        },
        "over_emission_side": {
            "sense_loinc_columns": one(f"SELECT count(*) FROM r WHERE {sense}"),
            "below_threshold": one(f"SELECT count(*) FROM r WHERE {sense} AND pr < {THRESHOLD}"),
            "zero_pass": one(f"SELECT count(*) FROM r WHERE {sense} AND pr = 0"),
            "top_headers_below_threshold": headers(f"{sense} AND pr < {THRESHOLD}"),
            "top_headers_at_or_above_threshold": headers(f"{sense} AND pr >= {THRESHOLD}"),
        },
    }
    args.out.write_text(json.dumps(out, indent=2) + "\n")
    print(json.dumps(out["false_veto_side"], indent=2))
    print(json.dumps({k: v for k, v in out["over_emission_side"].items()
                      if not k.startswith("top")}, indent=2))


if __name__ == "__main__":
    main()
