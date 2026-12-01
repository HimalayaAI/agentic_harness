-- Web console sessions and invite codes.

-- Only the SHA-256 of the session cookie is stored. Each session carries its
-- own CSRF token, sent back by htmx in a header on every state change.
CREATE TABLE console_sessions (
    id_hash    BYTEA PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    csrf       TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

-- Single-use invite codes: an admin creates one; the member's own machine
-- exchanges it for a long-lived token, so the admin never sees that token.
CREATE TABLE invites (
    code_hash  BYTEA PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    team_id    UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    created_by UUID NOT NULL REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    token_days INT NOT NULL DEFAULT 90,
    used_at    TIMESTAMPTZ,
    token_id   UUID REFERENCES tokens(id)
);

CREATE INDEX ledger_at ON ledger (at);
