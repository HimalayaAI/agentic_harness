-- Jobs and schedules (findings/00 §12 week 6): unattended HAL runs on lab
-- runners. A job is a definition (prompt, repo, budget, optional cron); each
-- execution is a run in a SKIP LOCKED queue. Runs stream their events here
-- for `hal attach`, and results land in the owner's outbox.

-- Runner machines authenticate as users with the 'runner' role.
ALTER TABLE users DROP CONSTRAINT users_role_check;
ALTER TABLE users ADD CONSTRAINT users_role_check
    CHECK (role IN ('admin', 'member', 'guest', 'runner'));

CREATE TABLE jobs (
    id            UUID PRIMARY KEY,                -- UUIDv7
    team_id       UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    owner_id      UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name          TEXT NOT NULL CHECK (name ~ '^[a-z0-9][a-z0-9._-]{0,62}$'),
    prompt        TEXT NOT NULL CHECK (length(prompt) BETWEEN 1 AND 20000),
    -- What the runner clones: an https/ssh/file git URL and a ref.
    repo          TEXT NOT NULL CHECK (length(repo) BETWEEN 1 AND 1000),
    ref           TEXT NOT NULL DEFAULT 'HEAD' CHECK (length(ref) BETWEEN 1 AND 200),
    model         TEXT NOT NULL,
    budget_micros BIGINT NOT NULL CHECK (budget_micros > 0 AND budget_micros <= 100000000),
    -- Standard 5-field cron in UTC; NULL = on demand only.
    cron          TEXT,
    next_run_at   TIMESTAMPTZ,
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (team_id, name),
    CHECK ((cron IS NULL) = (next_run_at IS NULL) OR NOT enabled)
);
CREATE INDEX jobs_due ON jobs (next_run_at) WHERE enabled AND cron IS NOT NULL;

CREATE TABLE job_runs (
    id           UUID PRIMARY KEY,                 -- UUIDv7
    job_id       UUID NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    status       TEXT NOT NULL CHECK (status IN ('queued','running','done','failed','cancelled','needs_input')),
    trigger      TEXT NOT NULL CHECK (trigger IN ('schedule','manual','retry')),
    attempt      INT NOT NULL DEFAULT 1 CHECK (attempt BETWEEN 1 AND 3),
    queued_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at   TIMESTAMPTZ,
    heartbeat_at TIMESTAMPTZ,
    finished_at  TIMESTAMPTZ,
    runner_id    UUID REFERENCES users(id),
    -- The short-lived token minted for this run (revoked when it ends).
    token_id     UUID REFERENCES tokens(id),
    outcome      JSONB,
    event_count  BIGINT NOT NULL DEFAULT 0 CHECK (event_count >= 0)
);
CREATE INDEX job_runs_queue ON job_runs (queued_at) WHERE status = 'queued';
CREATE INDEX job_runs_job ON job_runs (job_id, queued_at DESC);
-- At most one queued or running run per job: schedules never pile up.
CREATE UNIQUE INDEX job_runs_one_live ON job_runs (job_id) WHERE status IN ('queued','running');

CREATE TABLE job_run_events (
    run_id UUID NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,
    seq    BIGINT NOT NULL CHECK (seq >= 0),
    at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    body   JSONB NOT NULL,
    PRIMARY KEY (run_id, seq)
);

-- Notifications for people: job results now, review items later.
CREATE TABLE outbox (
    id         BIGSERIAL PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('job_result')),
    body       JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    read_at    TIMESTAMPTZ
);
CREATE INDEX outbox_unread ON outbox (user_id, created_at) WHERE read_at IS NULL;
