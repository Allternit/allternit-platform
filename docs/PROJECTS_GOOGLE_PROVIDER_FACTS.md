# Google provider facts checked 2026-12-08

## Cost boundary
Google’s current Standard Tier needs no billing account or card and does not generate Cloud charges. Keep this project on Standard; no Scaled enrollment, billing link, quota upgrade or internal-use exception is authorized. Quotas may stop requests; do not auto-upgrade. This is separate from restricted-scope assessment requirements.
Source: https://developers.google.com/workspace/guides/quota-pricing

## Scopes and Picker
Use drive.file only; never drive.readonly, drive or metadata-wide scopes. A picked folder is not a promise of automatic access to every future child.
Source: https://developers.google.com/workspace/drive/api/guides/api-specific-auth

Desktop/mobile Picker runs in the system browser, not an embedded webview. Its authorization request uses drive.file alone, prompt=consent, trigger_onepick=true, and optionally allow_multiple=true. Callback includes picked_file_ids, code and scope; cancellation returns error. Exchange the authorization code before reading granted file IDs. Follow the official client-type/redirect requirements; do not combine openid/email with this native Picker flow.
Source: https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker

Web Picker uses the official client JavaScript library and an OAuth access token, with PickerBuilder setOAuthToken, setDeveloperKey, setAppId and setCallback.
Source: https://developers.google.com/workspace/drive/picker/guides/web-picker

OAuth server flow maintains state, handles the code callback and stores confidential credentials server-side. Use authenticated owner-bound one-use state, PKCE where applicable, allowlisted redirect URIs, encrypted refresh tokens, revocation/disconnect cleanup and bounded import/sync. Never put client secrets or refresh tokens in URLs/client state/logs. The precise native-vs-hosted-web callback design still needs implementation against these docs.
Source: https://developers.google.com/identity/protocols/oauth2/web-server
