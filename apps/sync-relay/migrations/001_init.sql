CREATE TABLE IF NOT EXISTS chains (
  chain_tag TEXT PRIMARY KEY,
  recovery_pub TEXT NOT NULL,
  key_epoch BIGINT NOT NULL DEFAULT 1,
  log_epoch BIGINT NOT NULL DEFAULT 1,
  wrapped_cdk TEXT,
  used_bytes BIGINT NOT NULL DEFAULT 0,
  quota_bytes BIGINT NOT NULL,
  created_at_ms BIGINT NOT NULL,
  last_active_ms BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS devices (
  chain_tag TEXT NOT NULL REFERENCES chains(chain_tag) ON DELETE CASCADE,
  device_id TEXT NOT NULL,
  ed25519_pub TEXT NOT NULL,
  enrolled_by TEXT,
  wrapped_cdk TEXT,
  created_at_ms BIGINT NOT NULL,
  last_seen_ms BIGINT NOT NULL,
  PRIMARY KEY (chain_tag, device_id)
);

CREATE TABLE IF NOT EXISTS scopes (
  chain_tag TEXT NOT NULL REFERENCES chains(chain_tag) ON DELETE CASCADE,
  scope_tag TEXT NOT NULL,
  head_seq BIGINT NOT NULL DEFAULT 0,
  floor_seq BIGINT NOT NULL DEFAULT 0,
  snapshot_id TEXT,
  snapshot_seq BIGINT NOT NULL DEFAULT 0,
  cutoff_hlc TEXT,
  PRIMARY KEY (chain_tag, scope_tag)
);

ALTER TABLE scopes ADD COLUMN IF NOT EXISTS snapshot_size_bytes BIGINT;

CREATE TABLE IF NOT EXISTS ops (
  chain_tag TEXT NOT NULL,
  scope_tag TEXT NOT NULL,
  server_seq BIGINT NOT NULL,
  file_id TEXT NOT NULL,
  device_id TEXT NOT NULL,
  client_seq BIGINT NOT NULL,
  sha256 TEXT NOT NULL,
  size_bytes BIGINT NOT NULL,
  key_epoch BIGINT NOT NULL,
  inline_bytes BYTEA,
  blob_key TEXT,
  created_at_ms BIGINT NOT NULL,
  PRIMARY KEY (chain_tag, scope_tag, server_seq),
  FOREIGN KEY (chain_tag, scope_tag) REFERENCES scopes(chain_tag, scope_tag) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS ops_file_lookup ON ops (chain_tag, scope_tag, file_id);

CREATE TABLE IF NOT EXISTS device_seqs (
  chain_tag TEXT NOT NULL,
  scope_tag TEXT NOT NULL,
  device_id TEXT NOT NULL,
  client_seq BIGINT NOT NULL,
  sha256 TEXT NOT NULL,
  server_seq BIGINT NOT NULL,
  file_id TEXT NOT NULL,
  PRIMARY KEY (chain_tag, scope_tag, device_id, client_seq)
);

CREATE TABLE IF NOT EXISTS pairing_slots (
  slot_id TEXT PRIMARY KEY,
  code_hash TEXT NOT NULL UNIQUE,
  chain_tag TEXT NOT NULL REFERENCES chains(chain_tag) ON DELETE CASCADE,
  opener_device_id TEXT NOT NULL,
  opener_payload TEXT NOT NULL,
  joiner_device_name TEXT,
  joiner_ed25519_pub TEXT,
  joiner_payload TEXT,
  confirm_bundle TEXT,
  attempts INT NOT NULL DEFAULT 0,
  max_attempts INT NOT NULL DEFAULT 3,
  expires_at_ms BIGINT NOT NULL,
  consumed BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE TABLE IF NOT EXISTS billing_subscriptions (
  chain_tag TEXT PRIMARY KEY,
  stripe_customer_id TEXT,
  stripe_subscription_id TEXT,
  status TEXT NOT NULL,
  tier TEXT NOT NULL DEFAULT 'pro',
  current_period_end_ms BIGINT NOT NULL,
  cancel_at_period_end BOOLEAN NOT NULL DEFAULT FALSE,
  quota_bytes BIGINT,
  max_devices INTEGER,
  last_event_created BIGINT NOT NULL DEFAULT 0,
  updated_at_ms BIGINT NOT NULL
);

CREATE TABLE IF NOT EXISTS deleted_chains (
  chain_tag TEXT PRIMARY KEY,
  deleted_at_ms BIGINT NOT NULL,
  blobs_purged BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE INDEX IF NOT EXISTS deleted_chains_unpurged_idx ON deleted_chains (deleted_at_ms) WHERE NOT blobs_purged;

CREATE INDEX IF NOT EXISTS billing_subscriptions_sub_idx ON billing_subscriptions (stripe_subscription_id);
CREATE INDEX IF NOT EXISTS billing_subscriptions_cus_idx ON billing_subscriptions (stripe_customer_id);
