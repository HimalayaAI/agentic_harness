-- Device authorization grant (RFC 8628): `hal login <url>` shows a short
-- code; a signed-in person approves it in the console; the CLI polls and
-- receives a token that is minted at that moment and stored nowhere else.

CREATE TABLE device_codes (
    -- SHA-256 of the device_code (the CLI's secret); never stored in clear.
    device_hash  BYTEA PRIMARY KEY,
    -- What the person types, e.g. "WDJB-MJHT" (no vowels, no look-alikes).
    user_code    TEXT NOT NULL UNIQUE CHECK (user_code ~ '^[B-DF-HJ-NP-TV-Z]{4}-[B-DF-HJ-NP-TV-Z]{4}$'),
    client_name  TEXT NOT NULL DEFAULT '',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at   TIMESTAMPTZ NOT NULL,
    interval_s   INT NOT NULL DEFAULT 5 CHECK (interval_s BETWEEN 1 AND 60),
    last_poll_at TIMESTAMPTZ,
    -- Set on approval: who the token is for, and which team pays.
    user_id      UUID REFERENCES users(id) ON DELETE CASCADE,
    team_id      UUID REFERENCES teams(id) ON DELETE CASCADE,
    approved_by  UUID REFERENCES users(id),
    approved_at  TIMESTAMPTZ,
    denied_at    TIMESTAMPTZ,
    -- Set when the CLI collected its token: a code yields one token, once.
    consumed_at  TIMESTAMPTZ,
    token_id     UUID REFERENCES tokens(id),
    CHECK (approved_at IS NULL OR (user_id IS NOT NULL AND team_id IS NOT NULL)),
    CHECK (NOT (approved_at IS NOT NULL AND denied_at IS NOT NULL))
);
CREATE INDEX device_codes_expires ON device_codes (expires_at);
