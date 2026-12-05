-- Confusion broken down by fixture stratum.
-- =============================================================================
-- Run after confusion.sql, in the same session. Reads the group's strata.csv
-- (dataset, stratum) from getenv('CONFUSION_STRATA') and builds:
--
--   by_stratum  one row per (stratum, true type, predicted type): how many of
--               the stratum's columns finetype gave that label.
--
-- A stratum is a property the fixture generator chose for a column, such as
-- epoch values that are whole seconds, so a claim about it is reproducible
-- from the committed run rather than from a one-off inspection.

CREATE OR REPLACE TABLE strata AS
SELECT * FROM read_csv(getenv('CONFUSION_STRATA'),
    columns={'dataset': 'VARCHAR', 'stratum': 'VARCHAR'}, header=true);

CREATE OR REPLACE TABLE by_stratum AS
SELECT
    coalesce(st.stratum, '(no stratum)') AS stratum,
    sc.gt_label AS true_type,
    sc.predicted_type,
    count(*) AS columns
FROM scored sc
LEFT JOIN strata st USING (dataset)
GROUP BY ALL
ORDER BY stratum, true_type, columns DESC, predicted_type;
