-- Passkeys for console sign-in (findings/00 §9: passkeys instead of tokens
-- in the browser). The credential is stored as webauthn-rs serializes it;
-- its id is unique, and challenges are single-use and expire in 5 minutes.

CREATE TABLE passkeys (
    id           UUID PRIMARY KEY,
    user_id      UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    cred_id      TEXT NOT NULL UNIQUE,
    passkey      JSONB NOT NULL,
    name         TEXT NOT NULL DEFAULT '' CHECK (length(name) <= 64),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ
);
CREATE INDEX passkeys_user ON passkeys (user_id);

CREATE TABLE webauthn_challenges (
    id         UUID PRIMARY KEY,
    kind       TEXT NOT NULL CHECK (kind IN ('register', 'login')),
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    state      JSONB NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);
