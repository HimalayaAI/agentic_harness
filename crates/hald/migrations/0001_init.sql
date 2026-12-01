-- hald v0: accounts, teams, virtual tokens, budgets, usage ledger.
-- Money is integer micro-dollars (1 USD = 1_000_000) to avoid float drift.

CREATE TABLE users (
    id                 UUID PRIMARY KEY,
    email              TEXT NOT NULL UNIQUE,
    name               TEXT NOT NULL DEFAULT '',
    role               TEXT NOT NULL CHECK (role IN ('admin', 'member', 'guest')),
    monthly_cap_micros BIGINT CHECK (monthly_cap_micros IS NULL OR monthly_cap_micros >= 0),
    disabled           BOOLEAN NOT NULL DEFAULT FALSE,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE teams (
    id                 UUID PRIMARY KEY,
    name               TEXT NOT NULL UNIQUE,
    monthly_cap_micros BIGINT CHECK (monthly_cap_micros IS NULL OR monthly_cap_micros >= 0),
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    team_id UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    role    TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('lead', 'member')),
    PRIMARY KEY (user_id, team_id)
);

-- Virtual tokens: only the SHA-256 of the secret is stored. A token acts for
-- one user within one team (the team pays, and its workspace is used).
CREATE TABLE tokens (
    id          UUID PRIMARY KEY,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    team_id     UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    hash        BYTEA NOT NULL UNIQUE,
    prefix      TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at  TIMESTAMPTZ,
    revoked_at  TIMESTAMPTZ,
    last_used_at TIMESTAMPTZ
);

-- One row per gateway request. A row is 'reserved' while in flight (its
-- reserved_micros count against budgets), then 'settled' with the real cost,
-- or 'failed' (no charge). Reservations older than an hour no longer count.
CREATE TABLE ledger (
    id              BIGSERIAL PRIMARY KEY,
    at              TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id         UUID NOT NULL REFERENCES users(id),
    team_id         UUID NOT NULL REFERENCES teams(id),
    token_id        UUID NOT NULL REFERENCES tokens(id),
    model           TEXT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('reserved', 'settled', 'failed')),
    reserved_micros BIGINT NOT NULL DEFAULT 0,
    cost_micros     BIGINT NOT NULL DEFAULT 0,
    input_tokens    BIGINT NOT NULL DEFAULT 0,
    output_tokens   BIGINT NOT NULL DEFAULT 0,
    cache_read_tokens  BIGINT NOT NULL DEFAULT 0,
    cache_write_tokens BIGINT NOT NULL DEFAULT 0,
    upstream_status INT,
    upstream_request_id TEXT,
    settled_at      TIMESTAMPTZ
);
CREATE INDEX ledger_user_at ON ledger (user_id, at);
CREATE INDEX ledger_team_at ON ledger (team_id, at);
