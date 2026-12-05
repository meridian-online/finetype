-- Confusion breakdown for one confusable group.
-- =============================================================================
-- Reads the profile_results.csv and ground_truth.csv that eval/profile_eval.sh
-- writes (phases 1 and 2 of the profile eval) from getenv('EVAL_OUTPUT_DIR'),
-- and builds two tables:
--
--   confusion  one row per (true type, predicted type) pair that occurred:
--              how many of the true type's columns finetype gave that label.
--   summary    one row per true type: columns, columns labelled exactly
--              right, and that share with its 95% Wilson interval.
--
-- by_stratum.sql adds a third, for groups whose fixture names a stratum per
-- column (strata.csv).
--
-- Scoring is exact: a column counts as right only when the predicted label is
-- its true label. eval_profile.sql's leniency rules (for example, any
-- datetime.timestamp.* satisfies any other) are left out on purpose, since
-- they would count the very confusions this measures as correct.
--
-- Usage: eval/confusion/run.sh <group>, which writes both tables as CSV.

CREATE OR REPLACE TABLE predicted AS
SELECT * FROM read_csv(getenv('EVAL_OUTPUT_DIR') || '/profile_results.csv',
    columns={'dataset': 'VARCHAR', 'column_name': 'VARCHAR',
             'predicted_type': 'VARCHAR', 'confidence': 'DOUBLE'},
    header=true);

CREATE OR REPLACE TABLE truth AS
SELECT * FROM read_csv(getenv('EVAL_OUTPUT_DIR') || '/ground_truth.csv',
    columns={'dataset': 'VARCHAR', 'column_name': 'VARCHAR', 'gt_label': 'VARCHAR'},
    header=true);

-- Every annotated column must have a prediction: a column the profile run
-- lost would otherwise shrink the denominator without anyone noticing.
CREATE OR REPLACE TABLE scored AS
SELECT
    t.dataset,
    t.gt_label,
    coalesce(p.predicted_type, '(not profiled)') AS predicted_type
FROM truth t
LEFT JOIN predicted p USING (dataset, column_name);

CREATE OR REPLACE TABLE confusion AS
SELECT
    gt_label AS true_type,
    predicted_type,
    count(*) AS columns,
    round(count(*) / sum(count(*)) OVER (PARTITION BY gt_label), 4) AS share_of_true_type
FROM scored
GROUP BY gt_label, predicted_type
ORDER BY gt_label, columns DESC, predicted_type;

CREATE OR REPLACE TABLE summary AS
WITH counts AS (
    SELECT
        gt_label AS true_type,
        count(*) AS columns,
        count(*) FILTER (predicted_type = gt_label) AS correct
    FROM scored
    GROUP BY gt_label
), w AS (
    SELECT *, correct / columns AS p, 1.96 AS z FROM counts
)
SELECT
    true_type,
    columns,
    correct,
    round(p, 4) AS recall,
    round((p + z * z / (2 * columns)
           - z * sqrt(p * (1 - p) / columns + z * z / (4 * columns * columns)))
          / (1 + z * z / columns), 4) AS recall_ci95_low,
    round((p + z * z / (2 * columns)
           + z * sqrt(p * (1 - p) / columns + z * z / (4 * columns * columns)))
          / (1 + z * z / columns), 4) AS recall_ci95_high
FROM w
ORDER BY true_type;
