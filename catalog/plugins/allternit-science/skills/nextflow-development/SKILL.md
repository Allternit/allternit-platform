---
name: nextflow-development
description: "Run nf-core pipelines (rnaseq, sarek, atacseq) with Nextflow on local FASTQ files or public GEO and SRA data. Use for RNA-seq expression, WGS or WES variant calling, ATAC-seq, samplesheet creation, GSE, GSM or SRR accessions, and reanalysis of public datasets."
---

# nf-core pipelines with Nextflow

This is a draft for review, not advice. Results need checking by a qualified scientist before you rely on them. Never give clinical or diagnostic advice about a patient.

Take sequencing data from files or a public accession to a verified pipeline run. The user may be a bench scientist with no bioinformatics training, so explain each decision in plain words.

## Inputs

Required:
- Local FASTQ, BAM or CRAM files, or a GEO or SRA accession the user supplies.
- The organism, so the right reference genome is used.
- The question: expression (rnaseq), variants (sarek) or chromatin accessibility (atacseq).

Ask once if missing: tumor and normal status for sarek, strandedness for rnaseq, read length for atacseq, and the machine limits (CPUs, memory, disk).

## Steps

0. **Acquire data (public datasets only).** `python scripts/sra_geo_fetch.py info GSE110004` shows the study. Report the total download size and get a yes before `download`. Confirm which sample subset to fetch. Details in `references/geo-sra-acquisition.md`.
1. **Check the environment.** `python scripts/check_environment.py`. Docker (or Singularity on HPC), Nextflow 23.04 or later and Java 11 or later must pass. Give fix steps from `references/installation.md` and stop until they pass.
2. **Select the pipeline and confirm it.** `python scripts/detect_data_type.py /path/to/data` helps. Pinned versions: rnaseq 3.22.2, sarek 3.7.1, atacseq 2.1.2. Pipeline notes are in `references/pipelines/`.
3. **Run the test profile.** `nextflow run nf-core/<pipeline> -r <version> -profile test,docker --outdir test_output`. It must finish, with `multiqc_report.html` present, before any real data runs.
4. **Make the samplesheet.** `python scripts/generate_samplesheet.py /path/to/data <pipeline> -o samplesheet.csv`. To check an existing one, use `--validate samplesheet.csv <pipeline>`. Show it to the user.
5. **Choose the genome and options, and confirm them.** `python scripts/manage_genomes.py check <genome>`; if absent, tell the user the download size first. Options: aligner for rnaseq (star_salmon, or hisat2 for low memory), calling tools for sarek (haplotypecaller germline, mutect2 somatic), read length for atacseq.
6. **Run.** State the estimated run time and get a yes. `nextflow run nf-core/<pipeline> -r <version> -profile docker --input samplesheet.csv --outdir results --genome <genome> -resume`. Add `--max_cpus`, `--max_memory`, `--max_time` if the machine is small.
7. **Verify.** Look for `Pipeline completed successfully` in `.nextflow.log` and open the MultiQC report. Key outputs: rnaseq gene counts and TPM in `results/star_salmon/`; sarek VCFs in `results/variant_calling/`; atacseq peaks in `results/macs2/narrowPeak/`.

## Output format

```
# Pipeline run: [dataset]
Pipeline and version, Nextflow version, genome, command, profile, seed or note that none applies
## Data (samples, source, size)
## Checks passed (environment, test profile, samplesheet)
## Result (completion status, MultiQC summary, key files)
## Problems and how they were handled
## Citation (point to CITATIONS.md of the pipeline version used)
```

## Rules

- Do not skip the environment check or the test profile.
- Pin pipeline versions with `-r`. Use `-resume` to continue a failed run; see `references/troubleshooting.md` for exit codes.
- Ask before any large download or long job. Say the size or expected time.
- Never invent accession numbers, sample metadata, p-values or citations. Variant calls and expression tables are pipeline outputs, not conclusions.
- Variant results from sarek must not be read as a clinical or diagnostic finding. Say so if the data is from patients.
- State versions, parameters and seeds. Cite the nf-core pipeline and Nextflow when results are published.
- Licences: nf-core pipelines are MIT, Nextflow is Apache-2.0, the NCBI SRA Toolkit is public domain. This integration is not endorsed by the nf-core community, and users must validate results for their own use.
