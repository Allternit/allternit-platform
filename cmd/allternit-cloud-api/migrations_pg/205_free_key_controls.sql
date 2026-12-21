-- Free key settings inherit account erasure and key deletion from their owner.
-- A suggestion preference is not permission to transfer a conversation.
ALTER TABLE user_inference_keys
  ADD COLUMN IF NOT EXISTS free_preferred_at timestamptz,
  ADD COLUMN IF NOT EXISTS free_retry_at timestamptz;
-- Only status codes, never upstream bodies or credentials.
ALTER TABLE zero_cost_reservations
  ADD COLUMN IF NOT EXISTS free_http_status integer;
CREATE INDEX IF NOT EXISTS zero_cost_recent_free_errors
  ON zero_cost_reservations (created_at, route_id)
  WHERE free_http_status >= 400;
