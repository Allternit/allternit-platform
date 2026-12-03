# Question map: areas, what customers mean, and the evidence to supply

Areas follow what common vendor questionnaires (SIG Lite and CAIQ style) ask. Match each incoming question to an area by meaning, not by wording. Never copy a questionnaire's text; write answers in the company's own words.

| Area | What they are really asking | Evidence the user supplies |
|---|---|---|
| Governance and policy | Is security owned by a named person, with written policies? | Policy documents with date, name of the security owner |
| Risk management | Do you assess risks and track them? | Latest risk list or assessment date |
| Asset inventory | Do you know what systems and data you hold? | System list, data flow or data inventory |
| Access control | Who gets access, how is it granted and removed? | Access review output, onboarding and offboarding steps, MFA setting screenshot |
| Authentication | MFA, password rules, SSO | Identity provider settings |
| Data protection | Encryption in transit and at rest, key handling, retention and deletion | Provider settings or docs, retention policy |
| Application security | Secure development, code review, testing, dependency checks | Review process, last review or scan date |
| Infrastructure and network | Hosting, segmentation, patching, logging | Hosting provider, patch process, log retention |
| Vulnerability management | How fast are known flaws fixed? | Dependency audit output, patch targets actually followed |
| Logging and monitoring | What is logged, who watches, how long kept? | Log sources, alert owner |
| Incident response | Plan, roles, notification timing | Incident runbook, last exercise date |
| Business continuity | Backups, restore tests, recovery targets | Backup settings, last restore test date |
| Vendors and subprocessors | Who else touches the data? | Subprocessor list, their certifications |
| Privacy | What personal data, where, lawful basis, requests | Privacy notice, data location, request process |
| People | Background checks, training, confidentiality | Onboarding checklist, training dates |
| Physical | Offices and devices | Device policy, disk encryption setting; "cloud only" if true |
| Certifications and audits | SOC 2, ISO 27001, pen tests | The report or certificate and its date, else "not held" |

## "Unknown" handling
1. If the user did not give evidence, the answer is **Unknown**, never a guess and never "yes" because it is common practice.
2. Write unknown answers as: "To confirm: [question]. Ask: [person or role]. Evidence needed: [document]."
3. Group all unknowns in "Needs the user" with a suggested owner.
4. Partial: state what is true now and what is not ("MFA is enforced for staff; not yet for contractors").
5. A control that exists but is undocumented is answered as in place, with "no written policy yet".
6. If a "yes/no" question has no honest yes, answer no and add one line on the plan only if the user has one with a date.
7. Do not answer from a previous questionnaire without checking it still holds; mark reused answers with their source and date.
8. If evidence conflicts with another answer, flag it and ask before writing either.
