---
name: pdf
description: "Read, extract from, fill in, combine, split or create PDF files. Use when a PDF is the input or the required output: pulling text or tables out of a PDF, filling a form, merging or splitting pages, or exporting a document to PDF. For summarizing the content use summarize afterward."
version: 0.1.0
---

# PDF

Work with PDF files accurately, without changing the original.

## Always

- Work on a copy. Save results under a new name and give the path. Never
  overwrite the original file.
- Check the page count and whether the PDF has a text layer (selectable
  text) or is a scan (images of pages). They need different handling.
- Report problems plainly: password-protected, damaged, scanned with poor
  quality, or form fields that are locked.

## Reading and extracting

1. Open the whole file. Note page count, title, and any outline or bookmarks.
2. Extract text page by page, keeping page numbers so you can cite them.
3. For tables, extract them into rows and columns and check against the page:
   column count, header row, and a few totals. Tables are the most common
   place for extraction errors.
4. For scans, use text recognition (OCR) and say that the text was
   machine-read. Flag unclear characters, especially numbers, dates and
   names, instead of guessing them.
5. Return what was asked for: the text, the table as a spreadsheet, or the
   specific values, each with its page number.

## Filling a form

1. List the fields you found and what you plan to put in each.
2. Fill only from information the person gave or files they pointed to. For
   anything missing, leave the field blank and list it.
3. Do not sign, date as a signature, or tick consent or declaration boxes
   for the person. Leave those for them.
4. Keep the field formatting (dates, numbers). Flatten the form only if asked.
5. Show the filled values back as a list for the person to check before they submit.

## Combining, splitting and creating

- Merge in the order given; confirm page order if it is not stated. Check the
  page count equals the sum of the parts.
- Split by page range or by bookmark; name the parts clearly.
- To create a PDF, build the document first (see docs, slides), export, then
  open the result and check: page breaks, fonts, images, links, and that no
  text is cut off.
- Set the title and, when it matters, add page numbers or a short outline.

## Quality checks

- Page count and order are as expected.
- Extracted numbers match the visible page.
- The output file opens and the text is selectable if it should be.
- Sensitive data (IDs, bank details) is not copied anywhere beyond what was asked.

## File types and tools

- Reads: text PDFs, scanned PDFs (needs OCR), PDF forms, and exports of .docx or .pptx. Makes: new PDFs, merged or split PDFs, filled forms, and extracted text, tables or images as .txt, .md, .csv or .png.
- Use the connected file tools to open, read and write files. Run code for extraction, merging and page edits when code can run.
- If no tool can open the file, or OCR is not available for a scan, say so. Do not describe the contents of a PDF you could not read.

## Edge cases

- Scanned pages with no text layer: say it is a scan, run OCR if you can, and flag that OCR can misread numbers, names and small print.
- Password-protected file: ask for the password. Do not try to break it.
- Large file (over about 100 pages): ask which pages or sections matter, or process in parts and say which parts you covered.
- Form with unclear fields: list the field names you found and ask for the values. Never guess a date of birth, ID number or signature.
- Tables that break across pages: check the totals after extraction against the printed ones.
- Mixed languages or right-to-left text: confirm the output encoding and spot check a few lines.
- Output must not overwrite the original: save a new file with a clear name and give its path.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not remove, hide or edit content in a PDF to alter its meaning.
- Do not claim a redaction unless the text is removed from the file, not just covered.
- Do not submit a filled form on the person's behalf without their say-so.
