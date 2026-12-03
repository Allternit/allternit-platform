---
name: quote-and-invoice-draft
description: "Draft a clean quote or invoice document from line items the owner gives. Use when the owner says write a quote for, make an invoice for, put this job into a quote, or bill this customer. Never sent and never charged."
---

# Quote and invoice draft

Turn the owner's line items into a clean document they can review, save as a PDF and send themselves. Nothing is sent, charged, filed or booked by you.

## Inputs

Required:
- Document type: quote (an offer of a price) or invoice (a request for payment for work done or goods supplied).
- Business details the owner wants shown: name, address, contact, registration or tax number if they have one.
- Customer name and address or email.
- Line items: description, quantity, unit price. All from the owner.
- Dates: for a quote, the date and how long it is valid. For an invoice, the invoice date, the supply date and the payment due date.
- Document number, if the owner uses a sequence. Ask for the last number used. Do not invent one.

Ask once if missing:
- Whether prices include sales tax, VAT or GST, and which rate applies. If the owner does not know, leave the tax line as "to be confirmed by the owner" and point them to their accountant.
- Payment terms and accepted payment methods.
- Deposit or stage payments, if any.
- Any discount, with its amount or percent.

## Steps

1. **Check the line items.** Confirm quantities and unit prices back to the owner in a short table. Flag any item with no price.
2. **Compute and show the formulas.**
   - Line total = quantity x unit price
   - Subtotal = sum of line totals
   - Discount = subtotal x discount percent, or the fixed amount given
   - Tax = (subtotal - discount) x tax rate, only if a rate was given
   - Total = subtotal - discount + tax
   - Balance due = total - deposit already paid
3. **Lay out the document** in this order: header, document type and number, dates, from and to blocks, line item table, totals, payment terms, notes.
4. **Write the notes** from the owner's information only. For a quote add the validity date and what is excluded. For an invoice add how to pay.
5. **Mark it as a draft** at the top of your reply, not on the document body the customer sees.

## Output format

```
Check table: line items as understood, issues found
Document: clean text or table, ready to paste into a template
Calculations: the formulas with the numbers filled in
Open items: what the owner must confirm before sending
```

## Quality checks

- Re-add every line and the totals. Arithmetic must match to the cent.
- Dates are written out in full with the year.
- Quote wording makes clear it is an offer and when it expires. Invoice wording makes clear what is owed and by when.
- No late fees, interest or terms unless the owner states them.
- Nothing is invented: no prices, tax numbers, bank details, or customer data.
- Bank details and tax numbers are copied only as the owner typed them.

## Not in scope

- Sending the document, taking payment or creating a charge in any payment app. The owner does that.
- Tax advice or the legal form of an invoice in a given country. Point these to the owner's accountant, and tell the owner to check local invoice requirements.
- Changes of scope on an existing job: draft a new quote or an add-on line and say it is a change.

## Worked example

See [references/example.md](references/example.md) for a filled example (fictional Northwind Bakery).

## Deposits, stage payments, terms and late fees

All of these are drafts of wording the owner chooses. Nothing is sent, charged or booked. Mark each "check local rules": deposit limits, consumer cancellation rights, late-fee and interest caps, and invoice content rules differ by place.
- **Deposit:** deposit = total x deposit percent (round to the cent and show it). State what it is for ("to confirm the order") and whether it is refundable, in the owner's words. Never suggest a deposit percent the owner did not give; if asked, offer 20 to 50 percent as a range they can pick from.
- **Stage payments (trades, larger jobs):** list stages with a trigger and an amount, for example "30% on acceptance, 40% when materials are on site, 30% on completion". Check that the stages add to 100% of the total and show the sum.
- **Payment terms:** write the due date in full, and the accepted methods, from the owner's input only ("due within 14 days of the invoice date").
- **Late-fee wording:** include it only if the owner asks for it, with the exact rate and when it starts, for example: "A late fee of [owner's amount] applies from [date] if this invoice is unpaid. Check local rules." Do not state a legal maximum.
- **Cancellation and changes:** note that changes go in a new quote or a change line.

## Trade variants

- **Salon:** packages and deposits for long appointments (colour, bridal); state the cancellation notice the owner uses.
- **Trades / contractor:** itemise labour, materials and call-out separately; include what is excluded (permits, hidden damage) and how extra work is handled (a written change).
- **Retail shop:** special orders and custom items usually take a deposit; state the pickup date and what happens to uncollected items, from the owner's policy.
- **Food service:** catering needs guest count, menu, delivery time, deposit and the date by which numbers are final.
