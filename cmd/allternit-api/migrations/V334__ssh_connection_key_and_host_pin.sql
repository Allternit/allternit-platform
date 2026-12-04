-- V334: SSH hosts made real (Shell IA 12-04, step B1; src/ssh_routes.rs).
--
-- `key_id`               the ssh_keys row a saved host signs in with
--                        (POST /ssh-connections stored nothing before).
-- `host_key_fingerprint` the host key seen on the first successful connect
--                        (trust on first use, OpenSSH "SHA256:..." form).
--                        A later connect that sees another key answers
--                        `host_key_changed` and does not sign in.
-- `host_key_pinned_at`   when that fingerprint was stored.
--
-- A saved host is also listed as a computer: a `computers` row with kind
-- `byo_vps`, provider `ssh` and native_id = ssh_connections.id, so no column
-- is added to `computers`.
--
-- Additive only: three nullable columns, no existing data changes.
ALTER TABLE ssh_connections ADD COLUMN key_id TEXT;
ALTER TABLE ssh_connections ADD COLUMN host_key_fingerprint TEXT;
ALTER TABLE ssh_connections ADD COLUMN host_key_pinned_at DATETIME;
