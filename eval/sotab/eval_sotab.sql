-- SOTAB CTA Evaluation: FineType on Schema.org Table Annotation Benchmark
-- =============================================================================
-- Evaluates FineType accuracy against SOTAB's 91 Schema.org column type labels.
-- SOTAB provides 68.5% format-detectable labels (vs GitTables ~19%), making it
-- a stronger signal for format classification accuracy.
--
-- Pipeline:
--   1. prepare_values.py  — Extract column values from SOTAB JSON tables
--   2. This script        — Classify with FineType, compare to ground truth
--
-- Usage:
--   make eval-sotab                                 # Via Makefile (recommended)
--   make eval-sotab SOTAB_SPLIT=test                # Run on test split
--   source eval/config.env && envsubst '...' < eval/sotab/eval_sotab.sql | duckdb -unsigned
--
-- Path variables (substituted by envsubst via Makefile):
--   ${EXTENSION_PATH}  — DuckDB extension .duckdb_extension file
--   ${SOTAB_DIR}       — SOTAB CTA data directory
--   ${SOTAB_SPLIT}     — Dataset split (validation or test)
--
-- Prerequisites:
--   1. SOTAB data at $SOTAB_DIR/{validation,test}/
--   2. Column values extracted: make eval-sotab-values
--   3. DuckDB extension built: cargo build -p finetype_duckdb --release
--   4. Schema mapping: eval/sotab/sotab_schema_mapping.csv

SET threads = 8;
SET memory_limit = '4GB';

LOAD '${EXTENSION_PATH}';

.mode box
.timer on

-- ═══════════════════════════════════════════════════════════════════════════════
-- 1. LOAD COLUMN VALUES AND GROUND TRUTH
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          SOTAB CTA - LOADING DATA                               '
.print '═══════════════════════════════════════════════════════════════════'

-- Column values include embedded ground truth labels (from prepare_values.py)
CREATE OR REPLACE TABLE column_values AS
SELECT * FROM read_parquet('${SOTAB_DIR}/${SOTAB_SPLIT}/column_values.parquet');

.print ''
.print '--- Column values loaded ---'
SELECT
    count(*) AS total_values,
    count(DISTINCT table_name || '/' || col_index::VARCHAR) AS columns,
    count(DISTINCT table_name) AS tables,
    count(DISTINCT gt_label) AS unique_labels
FROM column_values;

.print ''
.print '--- Top 20 ground truth labels by column count ---'
SELECT
    gt_label,
    count(DISTINCT table_name || '/' || col_index::VARCHAR) AS columns
FROM column_values
GROUP BY gt_label
ORDER BY columns DESC
LIMIT 20;

-- ═══════════════════════════════════════════════════════════════════════════════
-- 2. CLASSIFY with FineType
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          RUNNING FINETYPE CLASSIFICATION                        '
.print '═══════════════════════════════════════════════════════════════════'

-- One row per column. finetype_detail is an aggregate over the column's values, so
-- its label, confidence and vote come from one classification.
CREATE OR REPLACE TABLE classified AS
WITH detailed AS (
    SELECT
        table_name,
        col_index,
        gt_label,
        count(*) AS values_read,
        finetype_detail(col_value) AS detail_json
    FROM column_values
    GROUP BY table_name, col_index, gt_label
)
SELECT *, json_extract_string(detail_json, '$.type') AS ft_label
FROM detailed;

SELECT count(*) AS columns_classified, sum(values_read) AS values_classified FROM classified;

-- Per-column prediction. The label is finetype_detail's, so there is no vote to take
-- here; vote_pct keeps its name for the reports below and is finetype_detail's
-- confidence for the column, as a percentage.
CREATE OR REPLACE TABLE column_predictions AS
SELECT
    table_name,
    col_index,
    gt_label,
    ft_label AS predicted_label,
    ROUND(100.0 * CAST(json_extract_string(detail_json, '$.confidence') AS DOUBLE), 1) AS vote_pct
FROM classified;

.print ''
.print '--- Column predictions ---'
SELECT
    count(*) AS total_columns,
    count(DISTINCT predicted_label) AS unique_ft_predictions,
    count(DISTINCT gt_label) AS unique_gt_labels
FROM column_predictions;

-- ═══════════════════════════════════════════════════════════════════════════════
-- 3. APPLY SCHEMA MAPPING
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          SCHEMA MAPPING & ACCURACY                              '
.print '═══════════════════════════════════════════════════════════════════'

CREATE OR REPLACE TABLE schema_mapping AS
SELECT * FROM read_csv('eval/sotab/sotab_schema_mapping.csv', auto_detect=true);

.print ''
.print '--- Schema mapping loaded ---'
SELECT
    count(*) AS total_mappings,
    count(*) FILTER (match_quality = 'direct') AS direct,
    count(*) FILTER (match_quality = 'close') AS close,
    count(*) FILTER (match_quality = 'partial') AS partial,
    count(*) FILTER (match_quality = 'semantic_only') AS semantic_only
FROM schema_mapping;

CREATE OR REPLACE TABLE eval_results AS
SELECT
    cp.table_name,
    cp.col_index,
    cp.predicted_label,
    cp.vote_pct,
    cp.gt_label,
    split_part(cp.predicted_label, '.', 1) AS ft_domain,
    sm.finetype_label AS expected_ft_label,
    sm.finetype_domain AS expected_ft_domain,
    sm.match_quality,
    -- Label-level match
    CASE
        WHEN sm.finetype_label IS NOT NULL AND sm.finetype_label != ''
             AND cp.predicted_label = sm.finetype_label
        THEN true
        ELSE false
    END AS label_match,
    -- Domain-level match
    CASE
        WHEN sm.finetype_domain IS NOT NULL AND sm.finetype_domain != ''
             AND split_part(cp.predicted_label, '.', 1) = sm.finetype_domain
        THEN true
        ELSE false
    END AS domain_match,
    -- Detectability tier
    CASE
        WHEN sm.match_quality IN ('direct', 'close') THEN 'format_detectable'
        WHEN sm.match_quality = 'partial' THEN 'partially_detectable'
        WHEN sm.match_quality = 'semantic_only' THEN 'semantic_only'
        ELSE 'unmapped'
    END AS detectability
FROM column_predictions cp
LEFT JOIN schema_mapping sm ON cp.gt_label = sm.sotab_label;

SELECT
    count(*) AS total_columns,
    count(DISTINCT gt_label) AS unique_gt_labels,
    count(DISTINCT predicted_label) AS unique_ft_predictions,
    count(*) FILTER (match_quality IS NOT NULL) AS mapped,
    count(*) FILTER (match_quality IS NULL) AS unmapped
FROM eval_results;

-- ═══════════════════════════════════════════════════════════════════════════════
-- 4. HEADLINE ACCURACY
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          HEADLINE ACCURACY                                       '
.print '═══════════════════════════════════════════════════════════════════'

-- 4a. Accuracy by detectability tier
.print ''
.print '--- Accuracy by detectability tier ---'
SELECT
    detectability,
    count(*) AS columns,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_accuracy_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_accuracy_pct
FROM eval_results
WHERE match_quality IS NOT NULL
GROUP BY detectability
ORDER BY
    CASE detectability
        WHEN 'format_detectable' THEN 1
        WHEN 'partially_detectable' THEN 2
        WHEN 'semantic_only' THEN 3
        ELSE 4
    END;

-- 4b. Headline: format-detectable types (direct + close)
.print ''
.print '--- HEADLINE: Format-detectable accuracy (direct + close) ---'
SELECT
    'Format-detectable (direct + close)' AS metric,
    count(*) AS columns,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / NULLIF(count(*), 0), 1) AS label_accuracy_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / NULLIF(count(*), 0), 1) AS domain_accuracy_pct
FROM eval_results
WHERE detectability = 'format_detectable';

-- 4c. Overall mapped accuracy
.print ''
.print '--- Overall mapped accuracy (all mapped types) ---'
SELECT
    'All mapped types' AS metric,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_accuracy_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_accuracy_pct
FROM eval_results
WHERE match_quality IS NOT NULL;

-- 4d. Direct match accuracy only (strongest signal)
.print ''
.print '--- Direct match accuracy only (exact type correspondence) ---'
SELECT
    'Direct matches only' AS metric,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_accuracy_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_accuracy_pct
FROM eval_results
WHERE match_quality = 'direct';

-- ═══════════════════════════════════════════════════════════════════════════════
-- 5. PER-LABEL METRICS
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          PER-LABEL METRICS                                       '
.print '═══════════════════════════════════════════════════════════════════'

-- 5a. Per GT label accuracy (format-detectable)
.print ''
.print '--- Per GT label accuracy (direct + close) ---'
SELECT
    gt_label,
    match_quality,
    expected_ft_label,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_recall_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_recall_pct,
    ROUND(avg(vote_pct), 1) AS avg_confidence
FROM eval_results
WHERE match_quality IN ('direct', 'close')
GROUP BY gt_label, match_quality, expected_ft_label
ORDER BY total DESC;

-- 5b. All labels including partial and semantic
.print ''
.print '--- All labels accuracy (all mapped) ---'
SELECT
    gt_label,
    match_quality,
    expected_ft_label,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_recall_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_recall_pct,
    ROUND(avg(vote_pct), 1) AS avg_confidence
FROM eval_results
WHERE match_quality IS NOT NULL
GROUP BY gt_label, match_quality, expected_ft_label
ORDER BY total DESC;

-- 5c. Domain-level accuracy breakdown
.print ''
.print '--- Domain-level accuracy by expected domain ---'
SELECT
    expected_ft_domain,
    count(*) AS total_columns,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS accuracy_pct
FROM eval_results
WHERE expected_ft_domain IS NOT NULL AND expected_ft_domain != ''
GROUP BY expected_ft_domain
ORDER BY total_columns DESC;

-- ═══════════════════════════════════════════════════════════════════════════════
-- 6. MISCLASSIFICATION ANALYSIS
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          MISCLASSIFICATION ANALYSIS                              '
.print '═══════════════════════════════════════════════════════════════════'

-- 6a. Top misclassification patterns (format-detectable)
.print ''
.print '--- Top misclassification patterns (format-detectable, wrong label) ---'
SELECT
    gt_label,
    expected_ft_label,
    predicted_label AS actual_prediction,
    match_quality,
    count(*) AS occurrences,
    ROUND(avg(vote_pct), 1) AS avg_conf
FROM eval_results
WHERE NOT label_match
  AND match_quality IN ('direct', 'close')
  AND expected_ft_label IS NOT NULL
  AND expected_ft_label != ''
GROUP BY gt_label, expected_ft_label, predicted_label, match_quality
ORDER BY occurrences DESC
LIMIT 25;

-- 6b. Wrong-domain errors (format-detectable)
.print ''
.print '--- Wrong domain errors (format-detectable) ---'
SELECT
    gt_label,
    expected_ft_domain,
    ft_domain AS predicted_domain,
    predicted_label,
    count(*) AS occurrences
FROM eval_results
WHERE NOT domain_match
  AND match_quality IN ('direct', 'close')
  AND expected_ft_domain IS NOT NULL AND expected_ft_domain != ''
GROUP BY gt_label, expected_ft_domain, ft_domain, predicted_label
ORDER BY occurrences DESC
LIMIT 20;

-- 6c. Semantic gap summary
.print ''
.print '--- Semantic gap summary (FineType cannot detect by design) ---'
SELECT
    gt_label,
    count(*) AS columns,
    list(DISTINCT predicted_label ORDER BY predicted_label)[:5] AS ft_predictions,
    ROUND(avg(vote_pct), 1) AS avg_confidence
FROM eval_results
WHERE detectability = 'semantic_only'
GROUP BY gt_label
HAVING count(*) >= 3
ORDER BY columns DESC
LIMIT 20;

-- ═══════════════════════════════════════════════════════════════════════════════
-- 7. DISTRIBUTION & COVERAGE
-- ═══════════════════════════════════════════════════════════════════════════════

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '          DISTRIBUTION & COVERAGE                                 '
.print '═══════════════════════════════════════════════════════════════════'

-- 7a. FineType domain distribution
.print ''
.print '--- FineType domain distribution (all predicted columns) ---'
SELECT
    split_part(predicted_label, '.', 1) AS ft_domain,
    count(*) AS columns,
    ROUND(count(*) * 100.0 / sum(count(*)) OVER (), 1) AS pct
FROM column_predictions
GROUP BY ft_domain
ORDER BY columns DESC;

-- 7b. Top 30 FineType predictions
.print ''
.print '--- Top 30 FineType predictions ---'
SELECT
    predicted_label,
    count(*) AS columns,
    ROUND(count(*) * 100.0 / sum(count(*)) OVER (), 1) AS pct,
    ROUND(avg(vote_pct), 1) AS avg_confidence
FROM column_predictions
GROUP BY predicted_label
ORDER BY columns DESC
LIMIT 30;

-- 7c. Low confidence predictions
.print ''
.print '--- Low confidence predictions (vote_pct < 60%) ---'
SELECT
    cp.predicted_label,
    cp.gt_label,
    count(*) AS low_conf_columns,
    ROUND(avg(cp.vote_pct), 1) AS avg_vote_pct
FROM column_predictions cp
WHERE cp.vote_pct < 60
GROUP BY cp.predicted_label, cp.gt_label
ORDER BY low_conf_columns DESC
LIMIT 20;

-- 7d. Throughput summary
.print ''
.print '--- Throughput summary ---'
SELECT
    sum(values_read) AS total_values_classified,
    count(DISTINCT table_name || '/' || col_index::VARCHAR) AS total_columns,
    count(DISTINCT table_name) AS total_tables
FROM classified;

-- ═══════════════════════════════════════════════════════════════════════════════
-- 8. COLUMN-LEVEL CLASSIFICATION via the finetype_profile aggregate
-- ═══════════════════════════════════════════════════════════════════════════════
-- Uses finetype_profile(col) for integrated column-level classification
-- with built-in disambiguation rules (date formats, coordinates, boolean subtypes,
-- categorical detection, numeric range analysis, etc.)

.print ''
.print '═══════════════════════════════════════════════════════════════════'
.print '           finetype_profile(col) vs finetype_detail(col) (section 2)   '
.print '═══════════════════════════════════════════════════════════════════'

-- 8a. Run column-level classification
CREATE OR REPLACE TABLE column_predictions_v2 AS
SELECT
    cv.table_name,
    cv.col_index,
    cv.gt_label,
    finetype_profile(cv.col_value).type AS predicted_label,
    finetype_detail(cv.col_value) AS detail_json
FROM column_values cv
GROUP BY cv.table_name, cv.col_index, cv.gt_label;

.print ''
.print '--- Column-level predictions ---'
SELECT
    count(*) AS total_columns,
    count(DISTINCT predicted_label) AS unique_ft_predictions
FROM column_predictions_v2;

-- 8b. Join with schema mapping
CREATE OR REPLACE TABLE eval_results_v2 AS
SELECT
    cp.table_name,
    cp.col_index,
    cp.predicted_label,
    cp.detail_json,
    cp.gt_label,
    split_part(cp.predicted_label, '.', 1) AS ft_domain,
    sm.finetype_label AS expected_ft_label,
    sm.finetype_domain AS expected_ft_domain,
    sm.match_quality,
    CASE
        WHEN sm.finetype_label IS NOT NULL AND sm.finetype_label != ''
             AND cp.predicted_label = sm.finetype_label
        THEN true ELSE false
    END AS label_match,
    CASE
        WHEN sm.finetype_domain IS NOT NULL AND sm.finetype_domain != ''
             AND split_part(cp.predicted_label, '.', 1) = sm.finetype_domain
        THEN true ELSE false
    END AS domain_match,
    CASE
        WHEN sm.match_quality IN ('direct', 'close') THEN 'format_detectable'
        WHEN sm.match_quality = 'partial' THEN 'partially_detectable'
        WHEN sm.match_quality = 'semantic_only' THEN 'semantic_only'
        ELSE 'unmapped'
    END AS detectability
FROM column_predictions_v2 cp
LEFT JOIN schema_mapping sm ON cp.gt_label = sm.sotab_label;

-- 8c. Side-by-side headline comparison. Section 2 is finetype_detail(col), the same
-- aggregate state as finetype_profile(col) here, so a difference between the two is
-- the sample each statement drew, not a different method.
.print ''
.print '--- COMPARISON: finetype_detail(col) (section 2) vs finetype_profile(col) ---'
SELECT
    'finetype_detail(col), section 2' AS method,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_pct
FROM eval_results WHERE match_quality IS NOT NULL
UNION ALL
SELECT
    'finetype_profile(col)' AS method,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_pct
FROM eval_results_v2 WHERE match_quality IS NOT NULL;

-- 8d. Format-detectable comparison
.print ''
.print '--- COMPARISON: Format-detectable only (direct + close) ---'
SELECT
    'finetype_detail(col), section 2' AS method,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_pct
FROM eval_results WHERE detectability = 'format_detectable'
UNION ALL
SELECT
    'finetype_profile(col)' AS method,
    count(*) AS total,
    sum(CASE WHEN label_match THEN 1 ELSE 0 END) AS label_correct,
    ROUND(sum(CASE WHEN label_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS label_pct,
    sum(CASE WHEN domain_match THEN 1 ELSE 0 END) AS domain_correct,
    ROUND(sum(CASE WHEN domain_match THEN 1 ELSE 0 END) * 100.0 / count(*), 1) AS domain_pct
FROM eval_results_v2 WHERE detectability = 'format_detectable';

-- 8e. Where finetype_profile(col) differs from section 2's finetype_detail(col)
.print ''
.print '--- Columns where finetype_profile(col) CHANGED the prediction ---'
SELECT
    v1.predicted_label AS section_2_label,
    v2.predicted_label AS column_fn,
    v1.gt_label,
    v1.match_quality,
    count(*) AS columns,
    sum(CASE WHEN v2.label_match AND NOT v1.label_match THEN 1 ELSE 0 END) AS fixed,
    sum(CASE WHEN v1.label_match AND NOT v2.label_match THEN 1 ELSE 0 END) AS broken
FROM eval_results v1
JOIN eval_results_v2 v2 ON v1.table_name = v2.table_name
    AND v1.col_index = v2.col_index
WHERE v1.predicted_label != v2.predicted_label
  AND v1.match_quality IS NOT NULL
GROUP BY v1.predicted_label, v2.predicted_label, v1.gt_label, v1.match_quality
ORDER BY columns DESC
LIMIT 30;

-- 8f. Net improvement summary
.print ''
.print '--- Net improvement: finetype_profile(col) vs finetype_detail(col) (section 2) ---'
WITH diff AS (
    SELECT
        CASE
            WHEN v2.label_match AND NOT v1.label_match THEN 'fixed'
            WHEN v1.label_match AND NOT v2.label_match THEN 'broken'
            WHEN v1.label_match AND v2.label_match THEN 'both_correct'
            ELSE 'both_wrong'
        END AS outcome
    FROM eval_results v1
    JOIN eval_results_v2 v2 ON v1.table_name = v2.table_name
        AND v1.col_index = v2.col_index
    WHERE v1.match_quality IS NOT NULL
)
SELECT
    outcome,
    count(*) AS columns,
    ROUND(count(*) * 100.0 / sum(count(*)) OVER (), 1) AS pct
FROM diff
GROUP BY outcome
ORDER BY columns DESC;

.print ''
.print '--- Evaluation complete ---'
