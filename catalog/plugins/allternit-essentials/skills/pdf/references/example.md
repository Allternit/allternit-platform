# Example: pdf

Request: "Pull the line items from this supplier invoice PDF into a csv."

Gizzi opens invoice-4471.pdf with the file tools. Text layer found, 2 pages.
Extracted 14 rows to invoice-4471-items.csv (columns: item, qty, unit price, total).
Check: row totals sum to 2,418.60. The printed total is 2,418.60. Match.
Flag: page 2 row 11 reads "1O" for the quantity; entered as 10, please confirm.
Original untouched. Output: /files/invoice-4471-items.csv.

If it had been a scan with no OCR tool: "This is a scan and I cannot read it here, so I have not extracted anything."
