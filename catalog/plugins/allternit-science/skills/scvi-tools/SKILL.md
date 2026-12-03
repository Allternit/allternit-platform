---
name: scvi-tools
description: "Deep learning for single-cell data with scvi-tools: scVI and scANVI integration and batch correction, totalVI for CITE-seq, PeakVI for ATAC, MultiVI for multiome, DestVI for spatial deconvolution, scArches reference mapping, veloVI for RNA velocity. Use when the user mentions these models, batch correction, label transfer, latent space or a VAE for single-cell data."
---

# scvi-tools

This is a draft for review, not advice. Results need checking by a qualified scientist before you rely on them. Never give clinical or diagnostic advice about a patient.

Pick the right scvi-tools model for the data, prepare the data correctly, train, and check the result before reporting it.

## Inputs

Required:
- The data file (usually `.h5ad`) and what assay it is: scRNA-seq, CITE-seq, ATAC, multiome, spatial.
- The goal: integrate batches, transfer labels, find differential expression, map a query to a reference, deconvolve spots, or estimate velocity.
- The batch column in `obs`, if there is more than one batch.

Ask once if missing:
- Whether cell type labels exist, and in which column.
- Whether a GPU is available. If not, say how long training is likely to take before starting.
- Whether the matrix holds raw integer counts.

## Steps

1. **Validate.** `python scripts/validate_adata.py data.h5ad --batch-key batch --suggest`. Fix what it reports.
2. **Choose the model** from the table below and read its reference file in `references/` before writing code.
3. **Prepare.** `python scripts/prepare_data.py raw.h5ad prepared.h5ad --batch-key batch --n-hvgs 2000`. Keep raw counts in `adata.layers["counts"]` before any normalisation. Select 2000 to 4000 highly variable genes (`flavor="seurat_v3"`, with `batch_key`).
4. **Train.** Tell the user the expected run time and get a yes before a long run. `python scripts/train_model.py prepared.h5ad results/ --model scvi --batch-key batch`. Set and report the random seed.
5. **Embed and cluster.** `python scripts/cluster_embed.py results/adata_trained.h5ad results/ --resolution 0.8`.
6. **Differential expression or transfer.** `differential_expression.py` for markers, `transfer_labels.py` for scANVI label transfer, `integrate_datasets.py` for several datasets.
7. **Check.** Inspect the training curves, the UMAP coloured by batch and by label, and the integration metrics from `evaluate_integration()` in `scripts/model_utils.py`. If batches stay separate or distinct cell types merge, go to `references/troubleshooting.md`.

## Model guide

| Data | Model | Reference |
| --- | --- | --- |
| scRNA-seq, no labels | scVI | references/scrna_integration.md |
| scRNA-seq with labels | scANVI | references/label_transfer.md |
| CITE-seq (RNA and protein) | totalVI | references/citeseq_totalvi.md |
| scATAC-seq | PeakVI | references/atac_peakvi.md |
| Multiome (RNA and ATAC) | MultiVI | references/multiome_multivi.md |
| Spatial with an scRNA reference | DestVI | references/spatial_deconvolution.md |
| Query onto a trained reference | scArches | references/scarches_mapping.md |
| Strong cross-technology batch effects | sysVI | references/batch_correction_sysvi.md |
| RNA velocity | veloVI | references/rna_velocity_velovi.md |

Other references: `environment_setup.md` (install, GPU, versions), `data_preparation.md`, `troubleshooting.md`.

## Output format

```
# scvi-tools run: [dataset]
Model, versions (scvi-tools, scanpy, torch), seed, GPU or CPU
## Data (cells, genes, batches, HVGs used)
## Training (epochs, final loss, early stopping)
## Result (plots and metrics, in plain words)
## Files written (model folder, h5ad, CSV)
## Limits and open questions
```

## Rules

- Models need raw integer counts. Never train on normalised or log data.
- Do not invent data, citations, accession numbers or p-values. Report only what the run produced.
- State software versions, parameters and random seeds.
- Ask before downloading large datasets or pretrained models (say the size) and before starting long training.
- Cite papers only when they come from a real search or the user. Mark anything unverified.
- Integration can hide real biology. Say what the correction may have removed.
- Do not use results to say anything about the care of a patient.
