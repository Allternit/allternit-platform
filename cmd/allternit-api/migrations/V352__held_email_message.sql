-- The whole message a held email would send (sender, every recipient, subject, both bodies,
-- attachment names and hashes), as `agent_email_routes::held_message` writes it, so the owner
-- reviews all of it before it can be approved. NULL on rows held before this migration (they
-- can only be denied) and cleared once the email is sent, rejected or failed. Additive only.
ALTER TABLE agent_email_outbound ADD COLUMN message_json TEXT;
