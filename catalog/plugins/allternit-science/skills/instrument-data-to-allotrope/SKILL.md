---
name: instrument-data-to-allotrope
description: "Convert lab instrument output files (PDF, CSV, Excel, TXT) to Allotrope Simple Model (ASM) JSON or a flattened 2D CSV, and export parser code for data engineers. Use when standardising instrument data for a LIMS, ELN or data lake, or when the user needs a parser for instrument files."
---

# Instrument data to Allotrope

This is a draft for review, not advice. Results need checking by a qualified scientist before you rely on them. Never give clinical or diagnostic advice about a patient.

Convert instrument files to Allotrope Simple Model (ASM) so they can go into a LIMS, a data lake or a handoff to data engineering.

## Inputs

Required:
- The instrument file (CSV, Excel, TXT or PDF).
- The instrument and vendor if known. Otherwise detect it from the contents and say how sure you are.
- The output wanted: ASM JSON (default), flattened CSV, or both. Parser code if the user wants to hand it to an engineer.

If you cannot tell whether a field is raw or calculated, or a device setting or an environmental condition, ask. Use `references/field_classification_guide.md` and do not guess.

## Steps

1. **Detect the instrument** from the file. Check `references/supported_instruments.md`.
2. **Install requirements** if they are missing: allotropy, pandas, openpyxl, pdfplumber (listed in `requirements.txt`). Name what you will install first.
3. **Parse, Tier 1.** Use the allotropy native parser first: `allotrope_from_file(path, Vendor.<NAME>)`. List `Vendor` to check support before falling back. `scripts/convert_to_asm.py` auto-detects only a subset.
4. **Parse, Tier 2.** If allotropy has no parser, use the flexible fallback in `scripts/convert_to_asm.py`. It does not produce a calculated data document or full traceability, so tell the user the metadata is reduced.
5. **Parse, Tier 3.** For PDFs, extract tables with pdfplumber, then apply Tier 2.
6. **Separate raw from calculated.** Raw readings go in `measurement-document`. Derived values (viability %, concentrations, 260/280, DIN or RIN, fold change) go in `calculated-data-aggregate-document`, each with a `data-source-aggregate-document` pointing at its source.
7. **Validate.** `python scripts/validate_asm.py output.json`. Use `--reference known_good.json` to compare, and `--strict` to treat warnings as errors. Unknown techniques, units or sample roles are warnings, not errors.
8. **Flatten if asked.** `python scripts/flatten_asm.py output.json`. See `references/flattening_guide.md`.
9. **Export code if asked.** `python scripts/export_parser.py --input data.csv --vendor VENDOR --output parser_script.py`.

## Common mistakes to avoid

- A manifest written as an object. Use the URL string.
- Lowercase detection types. Use "Absorbance".
- "emission wavelength setting". Use "detector wavelength setting" for emission.
- All measurements in one document. Group by well or sample location.
- Missing procedure metadata. Extract every device setting per measurement.

## Output format

```
# Conversion: [file]
Instrument, vendor enum, detection confidence, parser tier used
## Files written (ASM JSON, flat CSV, parser code)
## Validation (errors, warnings, what each means)
## Mapping decisions (fields you classified, and any you asked about)
## Gaps (metadata missing in the source file)
```

## Rules

- Never invent measurements, units, sample names, serial numbers or timestamps. A missing value stays missing and is listed under Gaps.
- Always validate before handing a file over. Say if validation was not run.
- If allotropy fails, log the error, fall back, and say what is lost. Suggest a different export from the instrument.
- The validation rules follow the Allotrope ASM specification as of December 2024. Say so, since the specification changes.
- State library versions in the report.
- Extend `references/` and `scripts/` for in-house formats or schemas. A connected LIMS or schema registry can supply them.
