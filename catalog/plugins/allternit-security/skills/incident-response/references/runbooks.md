# Runbook variants

Draft for review, not advice. Every step that changes a system waits for the user's approval. Keep a running timeline (time, event, source, who) from the first minute. Notification duties depend on the data, the places affected people live, contracts, and insurance: **check your legal notification duties** with counsel, and check deadlines in contracts and your insurer's policy. Write the clock start time down.

## 1. Leaked API key or secret
- **Contain:** revoke or rotate the key at the provider now (the leak is live until then). If a repo is public, rotating matters more than deleting the commit. Remove access of the key's identity if rotation takes time.
- **Preserve:** save the commit, URL, or message where it appeared and the time seen; export provider logs for the key (cloud audit log, API usage) before rotation changes them; note when the key was first exposed.
- **Eradicate:** check what the key could do and what it did (new users, new keys, spend, data reads). Remove the secret from code and history; move it to a secret store; add a secret scanner (pre-commit and CI). Rotate anything reachable with that key.
- **Recover:** deploy the new key; confirm services work; watch usage for a week.
- **Notify:** internal owner; the provider if abuse happened; customers and regulators only if their data was accessed. Check legal duties.

## 2. Suspected ransomware
- **Contain:** isolate affected machines from the network (unplug or disable network, do not power off: memory holds evidence). Disable shared drive access and the affected accounts; protect backups by disconnecting the backup system. Do not pay or contact the attacker before talking to counsel, insurer, and law enforcement guidance.
- **Preserve:** photos of ransom notes, note file extensions, save sample encrypted files and the note (not run), logs from firewall, email, and endpoint tools, disk images or snapshots if possible.
- **Scope:** which machines, shares, cloud storage; was data copied out (look for large outbound transfers); which account was used first.
- **Eradicate:** find the entry (phishing, exposed remote access, unpatched service); reset all credentials, starting with admins; rebuild affected machines from known-good images rather than cleaning.
- **Recover:** restore from a backup that predates the compromise, test it on an isolated machine first; bring systems back in stages with monitoring.
- **Notify:** insurer first (many policies require early notice), counsel, then customers and regulators as duties require. Check legal notification duties; stolen data changes them.

## 3. Account takeover via phishing
- **Contain:** reset the password and revoke all sessions and app tokens; require MFA re-enrolment; remove unknown MFA devices; disable the account if it cannot be secured at once.
- **Preserve:** the phishing message with full headers, the link (do not visit it), sign-in logs for the account, mailbox audit log.
- **Scope:** look for new mail forwarding rules, delegates, OAuth app grants, new devices, sent messages, files shared or downloaded, password resets of other services using this mailbox.
- **Eradicate:** delete malicious rules and grants; reset other credentials the user had stored in the mailbox; block the sender and link domain; search other mailboxes for the same message and remove it.
- **Recover:** return access to the user with phishing-resistant MFA (passkey or security key) if possible; short training for the person, without blame.
- **Notify:** internal team; contacts who got messages from the account; customers or regulators if their data was in the mailbox. Check legal duties.

## 4. Lost or stolen laptop
- **Contain:** lock or remotely wipe the device if management tools allow (confirm full-disk encryption status first, because it sets the risk); revoke sessions, tokens, and VPN certificates; reset the user's passwords; remove the device from SSO.
- **Preserve:** when and where it was lost, a police report number if stolen, the device's serial and management record, last check-in time, list of data and credentials it held.
- **Scope:** was the disk encrypted and the device locked; what files or synced data were local; which accounts were signed in.
- **Eradicate:** rotate any key, token, or secret stored on it (SSH keys, cloud credentials, browser-saved passwords).
- **Recover:** issue a replacement, restore from backup, re-enrol the user.
- **Notify:** internal owner; if unencrypted and holding personal or customer data, customers or regulators may need to be told. Check legal notification duties; an encrypted, locked device often changes the answer, and counsel should confirm.
