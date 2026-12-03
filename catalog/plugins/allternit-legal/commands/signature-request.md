---
description: "Prepare a pre-signature checklist and a draft message for signers. Nothing is sent."
argument-hint: "<document to be signed>"
---

Prepare this document for signature: $ARGUMENTS

This command only prepares a checklist and a draft message. It never sends a document for signature, never creates an envelope in a signing app, and never contacts a signer. The user sends it after an attorney has approved the final form.

This is a draft for your review, not legal advice. Have a licensed attorney review anything you rely on.

1. Ask once, if missing: the document, the signers (name, title, email), the signing order, and who must approve first.
2. Run the pre-signature checklist and mark each item pass, fail or unknown:
   - The document is the final agreed form, with no open redlines or comments.
   - All exhibits and schedules are attached.
   - Legal entity names match the parties' records and the signature blocks.
   - Dates are right, or left blank for execution.
   - Each signer is authorized to bind their organization.
   - Internal approvals are on file.
   - An attorney has reviewed this version.
3. Output: the checklist result, a signing table (order, signer, role), any issues to fix first, and a short draft message to the signers for the user to send themselves.
4. If any item fails or is unknown, say the document is not ready and list what to fix.

Do not cite a law about signature validity unless the user supplied it. Ask for the jurisdiction if signing rules matter.
