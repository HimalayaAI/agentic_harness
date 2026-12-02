-- Session sync (findings/00 §9 telemetry, §12 week 3): each session's JSONL
-- log, line by line, for the session viewer. Team-scoped, 30-day retention.

CREATE TABLE sessions (
    id              UUID PRIMARY KEY,
    user_id         UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    team_id         UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    -- The client's own id (the log's file stem); unique per user.
    client_id       TEXT NOT NULL CHECK (client_id ~ '^[A-Za-z0-9._-]{1,128}$'),
    -- Directory name only: the full path stays on the member's machine.
    workspace       TEXT NOT NULL DEFAULT '',
    model           TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_event_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Lines stored so far: events 0..event_count-1, with no gaps.
    event_count     BIGINT NOT NULL DEFAULT 0 CHECK (event_count >= 0),
    UNIQUE (user_id, client_id)
);
CREATE INDEX sessions_team_recent ON sessions (team_id, last_event_at DESC);

CREATE TABLE session_events (
    session_id UUID NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    -- Line number in the client's log, from 0. Re-sending a line is a no-op.
    seq        BIGINT NOT NULL CHECK (seq >= 0),
    ts         TIMESTAMPTZ,
    kind       TEXT NOT NULL,
    body       JSONB NOT NULL,
    PRIMARY KEY (session_id, seq)
);
