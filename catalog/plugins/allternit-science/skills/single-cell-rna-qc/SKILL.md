---
name: single-cell-rna-qc
description: "Quality control for single-cell RNA-seq data (.h5ad or 10X .h5) using scverse practice: QC metrics, MAD-based outlier filtering and before/after plots. Use when the user asks for QC, to filter low-quality cells, to check data quality, or to follow scanpy or scverse best practice."
---

# Single-cell RNA-seq quality control

This is a draft for review, not advice. Results need checking by a qualified scientist before you rely on them. Never give clinical or diagnostic advice about a patient.

Run a standard QC pass on a single-cell RNA-seq dataset with the bundled scripts, and report what was removed and why.

## Inputs

Required:
- A `.h5ad` file (AnnData) or a 10X Genomics `.h5` file (Cell Ranger output).
- The species, because mitochondrial gene prefixes differ (human `MT-`, mouse `mt-`).

Ask once, then continue with defaults if the user has no answer:
- Tissue or cell type. Neurons and cardiomyocytes naturally carry higher mitochondrial content.
- Any thresholds the user or their lab already uses.
- Whether the data has several batches or samples.

## Steps

1. **Check the file.** Confirm it opens, report cells, genes, and whether `X` holds raw counts. If the file is large, tell the user its size before loading it fully.
2. **Pick the route.** For a standard run use `scripts/qc_analysis.py`. For custom logic (different thresholds per cell type, metrics only, no filtering) import the functions from `scripts/qc_core.py` and `scripts/qc_plotting.py`.
3. **Standard run.** `python3 scripts/qc_analysis.py input.h5ad`. Useful parameters: `--output-dir`, `--mad-counts`, `--mad-genes`, `--mad-mt`, `--mt-threshold`, `--min-cells`, `--mt-pattern`, `--ribo-pattern`, `--hb-pattern`. Run `--help` to read the current defaults and quote them in the report.
4. **What the script does.** It calculates counts, detected genes and mitochondrial, ribosomal and hemoglobin percentages. It flags outliers with median absolute deviation (MAD) thresholds, drops genes seen in too few cells, and writes before and after plots.
5. **Look at the plots.** Check the before plot, the threshold overlay, and the after plot. Say whether the thresholds look sensible for this tissue.
6. **Adjust if needed.** If rare populations may be lost or the tissue has high mitochondrial content, change the thresholds, rerun, and report both runs.
7. **Report.** Cells and genes before and after, per-metric thresholds, and the paths of the outputs.

## Custom route

Useful functions in `qc_core.py`: `calculate_qc_metrics`, `detect_outliers_mad`, `apply_hard_threshold`, `filter_cells`, `filter_genes`, `print_qc_summary`. In `qc_plotting.py`: `plot_qc_distributions`, `plot_filtering_thresholds`, `plot_qc_after_filtering`. Add the `scripts/` folder to `sys.path` before importing.

## Output format

```
# QC report: [dataset]
Software versions, parameters, random seed (if any step is random)
## Before and after (table: cells, genes, median counts, median genes, median MT%)
## Thresholds used (per metric, MAD multiple or hard cutoff, and why)
## What the plots show
## Files written
## Judgement calls (anything the user should confirm)
## Suggested next steps
```

Outputs go to `<input_basename>_qc_results/` unless `--output-dir` is set: three PNG plots, `<input_basename>_filtered.h5ad` and `<input_basename>_with_qc.h5ad`.

## Rules

- Do not invent data, metrics, citations or p-values. Every number comes from the run.
- Be permissive. The defaults keep most cells so rare populations are not lost. Say so when you tighten them.
- State software versions (python, scanpy, anndata), parameters and random seeds in the report.
- Ask before downloading a large dataset (say the size) or starting a long compute job.
- Cite papers or guidelines only when they come from a real search or from the user, and mark anything unverified.
- Read `references/scverse_qc_guidelines.md` when the user asks why a threshold was chosen or when QC looks wrong.
- Downstream steps to suggest, not to run unasked: ambient RNA correction (SoupX, CellBender), doublet detection (scDblFinder), normalisation, feature selection, clustering and annotation.
