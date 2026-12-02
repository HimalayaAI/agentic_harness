-- The self-improving loop, v0 (findings/00 §8): deterministic proposals
-- from session outcomes go to the review queue; nothing changes shared
-- state until a person accepts it.

-- Each team's playbook: accepted lessons, ≤200 lines, injected into the
-- system prompt of the team's next sessions. Every change is a version.
CREATE TABLE team_playbooks (
    team_id    UUID PRIMARY KEY REFERENCES teams(id) ON DELETE CASCADE,
    version    INT NOT NULL DEFAULT 0 CHECK (version >= 0),
    lines      JSONB NOT NULL DEFAULT '[]'
               CHECK (jsonb_typeof(lines) = 'array' AND jsonb_array_length(lines) <= 200),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE team_playbook_versions (
    team_id    UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    version    INT NOT NULL CHECK (version >= 1),
    lines      JSONB NOT NULL,
    review_id  BIGINT REFERENCES review_queue(id),
    changed_by UUID REFERENCES users(id),
    at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, version)
);

-- Per-team switches the loop may propose (and roll back).
CREATE TABLE team_settings (
    team_id       UUID PRIMARY KEY REFERENCES teams(id) ON DELETE CASCADE,
    routine_local BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE dream_runs (
    id        BIGSERIAL PRIMARY KEY,
    team_id   UUID NOT NULL REFERENCES teams(id) ON DELETE CASCADE,
    at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    proposals INT NOT NULL DEFAULT 0
);
CREATE INDEX dream_runs_team ON dream_runs (team_id, at DESC);

-- One open proposal per subject: re-running a dream doesn't duplicate.
ALTER TABLE review_queue ADD COLUMN key TEXT;
ALTER TABLE review_queue ADD COLUMN note TEXT;
CREATE UNIQUE INDEX review_queue_open_key ON review_queue (team_id, key) WHERE status = 'open' AND key IS NOT NULL;
