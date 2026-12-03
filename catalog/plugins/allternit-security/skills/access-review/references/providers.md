# Exporting who has access: read-only steps per provider

The user runs these or pastes the result. Ask for the minimum: a CSV or screenshot of the member list, roles, last sign-in, and MFA status. Never ask for passwords or live tokens. Each provider needs an admin role to see the lists; say so if the user lacks one.

## Google Workspace
- Admin console, Directory, Users: Download users (CSV). Add columns for last sign-in and 2-step verification status.
- Account, Admin roles: open each role and list assignees. Super admin first.
- Security, Authentication: 2-step verification enforcement; Security, API controls, App access control for third-party apps with granted scopes.
- Reports, Security, User report: last login and 2SV by user.
- Shared drives and groups: Directory, Groups; list owners of groups that grant access to other systems.

## Microsoft 365 and Entra ID
- Entra admin center, Users, All users, Download users.
- Roles and administrators: for each privileged role (Global Administrator, Privileged Role Administrator, Exchange, SharePoint), view assignments, including eligible ones.
- Protection, Authentication methods, User registration details: who has MFA registered.
- Monitoring, Sign-in logs: filter to last 90 days to find stale accounts (or `lastSignInDateTime` on the user).
- Enterprise applications and App registrations: owners, consented permissions, secrets and certificates with expiry dates.
- Guest users: filter User type = Guest.

## GitHub
- Organization, People: export members, with role (owner, member) and 2FA status ("2FA" filter).
- Settings, Member privileges and Teams: who holds admin on which repo; Outside collaborators list.
- Settings, Personal access tokens, Deploy keys, GitHub Apps and OAuth apps: owner, scopes, last used.
- Repository, Settings, Collaborators and teams: admin and write rights on critical repos.
- Audit log (Enterprise or Team): filter by `org.add_member`, `repo.add_member`, `deploy_key.create`.

## AWS IAM
- IAM, Credential report: Generate and download (CSV). It lists every user, password age, MFA, and access key age and last use.
- IAM, Users, Roles, Groups: attached policies; flag `AdministratorAccess` and `*:*`.
- Access Analyzer, findings: external and unused access.
- Root account: confirm MFA enabled and no access keys (the credential report shows this).
- IAM Identity Center: Users, Groups, and permission set assignments per account.
- CLI equivalents if the user prefers: `aws iam generate-credential-report`, `aws iam get-credential-report`, `aws iam list-users`, `aws iam list-attached-user-policies`. These only read.

## Cloudflare
- Manage Account, Members: role per member (Super Administrator first), 2FA status.
- Manage Account, Audit Log: recent changes and sign-ins.
- My Profile, API Tokens: tokens per user, scopes, expiry; Global API Keys should be none.
- Zero Trust, Access policies, if used: who is allowed to what.
- Per-zone access, and Pages or Workers project members.

## Slack
- Admin, Manage members: export member list (CSV) with account type (owner, admin, member, guest) and last active.
- Settings, Authentication: SSO and 2FA enforcement.
- Manage apps: installed apps and the scopes they hold; Custom integrations and bots owners.
- Guests and Slack Connect: external members of channels with sensitive data.
- Access logs (paid plans): sign-ins.

## After export
Merge by person, mark unmatched accounts, then run the checks in the skill. List every system you were not given an export for under "Systems not covered".
