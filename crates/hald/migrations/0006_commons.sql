-- Commons v0 (findings/00 §7, findings/06 §5.2): verified, declarative team
-- knowledge with exact ids, exact bodies, provenance, and forced RLS.
--
-- Identity rules (the contract every client relies on):
--   * findings.id is a UUIDv7 minted by hald: globally unique, time-sortable,
--     never reused, never changed. GET by id returns that row or nothing.
--   * content_sha256 = sha256(body as stored, byte for byte). The body is
--     never trimmed or normalized, so the hash always matches what GET returns.
--     One live (draft/active) finding per (team, content): saving the same
--     body again returns the same id.
--   * context_hash = sha256("hal.commons.v1\0" || nfc_lower_ws(question) ||
--     "\0" || canonical_json(context_key)); see hald::commons::context_hash.
--   * Embeddings live in finding_embeddings keyed by (finding, field, model):
--     re-embedding with a new model never touches a finding or its id.

CREATE EXTENSION IF NOT EXISTS vector;
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- Sealed teams (the Safety team): no grants and nothing org-wide, enforced
-- by trigger. Their findings belong in a separate database (§5.6).
ALTER TABLE teams ADD COLUMN sealed BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE findings (
    id              UUID PRIMARY KEY,
    team_id         UUID NOT NULL REFERENCES teams(id),
    author_id       UUID NOT NULL REFERENCES users(id),
    title           TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
    question        TEXT NOT NULL CHECK (length(question) BETWEEN 1 AND 2000),
    body            TEXT NOT NULL CHECK (length(body) BETWEEN 1 AND 65536),
    summary         TEXT NOT NULL CHECK (length(summary) BETWEEN 1 AND 1200),
    kind            TEXT NOT NULL CHECK (kind IN ('fact','analysis','measurement','decision','code','procedure_draft')),
    tags            TEXT[] NOT NULL DEFAULT '{}',
    lang            TEXT NOT NULL DEFAULT 'en' CHECK (lang IN ('en','ne','mixed')),
    visibility      TEXT NOT NULL DEFAULT 'team' CHECK (visibility IN ('private','team','granted','org')),
    status          TEXT NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft','active','stale','superseded','quarantined','retracted')),
    -- 0 unverified · 1 agent-checked · 2 test or rubric · 3 human-verified
    trust           SMALLINT NOT NULL DEFAULT 0 CHECK (trust BETWEEN 0 AND 3),
    tainted         BOOLEAN NOT NULL DEFAULT FALSE,
    context_key     JSONB NOT NULL DEFAULT '{}',
    context_hash    BYTEA NOT NULL CHECK (length(context_hash) = 32),
    content_sha256  BYTEA NOT NULL CHECK (length(content_sha256) = 32),
    fresh           TEXT NOT NULL DEFAULT 'slow' CHECK (fresh IN ('volatile','fast','slow','static')),
    valid_from      TIMESTAMPTZ NOT NULL DEFAULT now(),
    valid_to        TIMESTAMPTZ,
    recorded_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    invalidated_at  TIMESTAMPTZ,
    expires_at      TIMESTAMPTZ,
    review_at       TIMESTAMPTZ,
    last_verified_at TIMESTAMPTZ,
    verified_by     UUID REFERENCES users(id),
    verify_method   TEXT,
    superseded_by   UUID REFERENCES findings(id),
    provenance      JSONB NOT NULL,
    cost_tokens_original INTEGER CHECK (cost_tokens_original IS NULL OR cost_tokens_original >= 0),
    hits            INTEGER NOT NULL DEFAULT 0 CHECK (hits >= 0),
    neg_feedback    INTEGER NOT NULL DEFAULT 0 CHECK (neg_feedback >= 0),
    tsv             TSVECTOR GENERATED ALWAYS AS (
        setweight(to_tsvector('english'::regconfig, title || ' ' || question), 'A') ||
        setweight(to_tsvector('nepali'::regconfig,  title || ' ' || question), 'A') ||
        setweight(to_tsvector('simple'::regconfig,  summary), 'B')
    ) STORED,
    CHECK (NOT (visibility = 'org' AND tainted)),
    CHECK (status <> 'active' OR trust > 0 OR visibility IN ('private','team')),
    CHECK (superseded_by IS NULL OR superseded_by <> id)
);
CREATE UNIQUE INDEX findings_live_content ON findings (team_id, content_sha256)
    WHERE status IN ('draft','active');
CREATE INDEX findings_context ON findings (context_hash) WHERE status = 'active';
CREATE INDEX findings_tsv ON findings USING gin (tsv);
CREATE INDEX findings_question_trgm ON findings USING gin (question gin_trgm_ops);
CREATE INDEX findings_tags ON findings USING gin (tags);
CREATE INDEX findings_team_status ON findings (team_id, status, expires_at);

-- Immutable history: version 1 is the body as first saved.
CREATE TABLE finding_versions (
    finding_id     UUID NOT NULL REFERENCES findings(id),
    version        INT NOT NULL CHECK (version >= 1),
    body           TEXT NOT NULL,
    summary        TEXT NOT NULL,
    content_sha256 BYTEA NOT NULL CHECK (length(content_sha256) = 32),
    op             TEXT NOT NULL CHECK (op IN ('created','modified','status','redacted')),
    actor          UUID NOT NULL REFERENCES users(id),
    session_id     TEXT,
    at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (finding_id, version)
);

-- What a finding depends on; a changed pin makes it stale.
CREATE TABLE finding_sources (
    finding_id  UUID NOT NULL REFERENCES findings(id),
    kind        TEXT NOT NULL CHECK (kind IN ('url','git_blob','dataset','model','package','finding')),
    ref         TEXT NOT NULL CHECK (length(ref) BETWEEN 1 AND 1000),
    pinned      TEXT NOT NULL CHECK (length(pinned) BETWEEN 1 AND 200),
    untrusted   BOOLEAN NOT NULL DEFAULT FALSE,
    checked_at  TIMESTAMPTZ,
    still_valid BOOLEAN,
    PRIMARY KEY (finding_id, kind, ref)
);
CREATE INDEX finding_sources_ref ON finding_sources (kind, ref);

-- Cross-team sharing: default deny, explicit, expiring.
CREATE TABLE finding_grants (
    finding_id   UUID NOT NULL REFERENCES findings(id),
    grantee_team UUID NOT NULL REFERENCES teams(id),
    granted_by   UUID NOT NULL REFERENCES users(id),
    approved_by  UUID NOT NULL REFERENCES users(id),
    expires_at   TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (finding_id, grantee_team)
);

CREATE TABLE finding_feedback (
    id         BIGSERIAL PRIMARY KEY,
    finding_id UUID NOT NULL REFERENCES findings(id),
    user_id    UUID NOT NULL REFERENCES users(id),
    session_id TEXT,
    verdict    TEXT NOT NULL CHECK (verdict IN ('correct','wrong','stale','unsafe')),
    note       TEXT NOT NULL DEFAULT '',
    at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- One row per (finding, field, model). Exact KNN in v0; an HNSW index per
-- model (cast to its fixed dimension) once a partition passes ~50k rows.
CREATE TABLE finding_embeddings (
    finding_id UUID NOT NULL REFERENCES findings(id) ON DELETE CASCADE,
    field      TEXT NOT NULL CHECK (field IN ('question','summary')),
    model      TEXT NOT NULL CHECK (length(model) BETWEEN 1 AND 200),
    dim        INT NOT NULL CHECK (dim BETWEEN 1 AND 4096),
    emb        vector NOT NULL CHECK (vector_dims(emb) = dim),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (finding_id, field, model)
);

CREATE TABLE review_queue (
    id         BIGSERIAL PRIMARY KEY,
    team_id    UUID NOT NULL REFERENCES teams(id),
    source     TEXT NOT NULL CHECK (source IN ('dream','save','flag','scan')),
    finding_id UUID REFERENCES findings(id),
    proposal   JSONB NOT NULL,
    status     TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','accepted','rejected')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_by UUID REFERENCES users(id),
    decided_at TIMESTAMPTZ
);

-- Append-only audit with a hash chain: hash = sha256(prev_hash || canonical
-- event). hald writes it under an advisory lock; nobody may edit or delete.
CREATE TABLE commons_events (
    id         BIGSERIAL PRIMARY KEY,
    at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    actor      UUID NOT NULL REFERENCES users(id),
    session_id TEXT,
    action     TEXT NOT NULL CHECK (action IN ('search','hit_reuse','hit_verify','miss','save','update',
                                               'feedback','verify','share','quarantine','redact')),
    finding_id UUID,
    details    JSONB NOT NULL DEFAULT '{}',
    prev_hash  BYTEA NOT NULL CHECK (length(prev_hash) = 32),
    hash       BYTEA NOT NULL UNIQUE CHECK (length(hash) = 32)
);

CREATE FUNCTION commons_events_append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'commons_events is append-only';
END $$;
CREATE TRIGGER commons_events_no_change BEFORE UPDATE OR DELETE ON commons_events
    FOR EACH ROW EXECUTE FUNCTION commons_events_append_only();
CREATE TRIGGER commons_events_no_truncate BEFORE TRUNCATE ON commons_events
    FOR EACH STATEMENT EXECUTE FUNCTION commons_events_append_only();

-- Sealed teams never share (defense in depth, §5.2).
CREATE FUNCTION commons_sealed_guard() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_TABLE_NAME = 'findings' THEN
        IF NEW.visibility IN ('granted','org')
           AND EXISTS (SELECT 1 FROM teams WHERE id = NEW.team_id AND sealed) THEN
            RAISE EXCEPTION 'sealed teams cannot share findings';
        END IF;
    ELSIF TG_TABLE_NAME = 'finding_grants' THEN
        IF EXISTS (SELECT 1 FROM findings f JOIN teams t ON t.id = f.team_id
                    WHERE f.id = NEW.finding_id AND t.sealed) THEN
            RAISE EXCEPTION 'sealed teams cannot share findings';
        END IF;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER findings_sealed BEFORE INSERT OR UPDATE ON findings
    FOR EACH ROW EXECUTE FUNCTION commons_sealed_guard();
CREATE TRIGGER finding_grants_sealed BEFORE INSERT OR UPDATE ON finding_grants
    FOR EACH ROW EXECUTE FUNCTION commons_sealed_guard();

-- ---------------------------------------------------------------- RLS
-- Commons queries run as hal_app (not the owner, no BYPASSRLS), with the
-- caller set per transaction by hald's auth layer, never by the model:
--   SET LOCAL ROLE hal_app; SELECT set_config('app.user_id', '<uuid>', true);
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'hal_app') THEN
        CREATE ROLE hal_app NOLOGIN NOSUPERUSER NOBYPASSRLS;
    END IF;
    EXECUTE format('GRANT hal_app TO %I', current_user);
END $$;

GRANT USAGE ON SCHEMA public TO hal_app;
GRANT SELECT ON memberships, teams TO hal_app;
GRANT SELECT, INSERT, UPDATE ON findings, finding_sources TO hal_app;
GRANT SELECT, INSERT ON finding_versions, finding_feedback, finding_embeddings, finding_grants TO hal_app;
GRANT SELECT, INSERT ON review_queue TO hal_app;
-- Events: append, and read only the chain head's id and hash. Other teams'
-- queries and details are never readable through hal_app.
GRANT INSERT ON commons_events TO hal_app;
GRANT SELECT (id, hash) ON commons_events TO hal_app;
GRANT USAGE ON SEQUENCE finding_feedback_id_seq, review_queue_id_seq, commons_events_id_seq TO hal_app;

CREATE FUNCTION app_user() RETURNS uuid LANGUAGE sql STABLE SECURITY INVOKER AS
$$ SELECT nullif(current_setting('app.user_id', true), '')::uuid $$;
-- Guests (app.guest = 'true') get no team scope: only the org-wide shelf.
CREATE FUNCTION app_teams() RETURNS uuid[] LANGUAGE sql STABLE SECURITY INVOKER AS
$$ SELECT CASE WHEN current_setting('app.guest', true) = 'true' THEN '{}'::uuid[]
               ELSE (SELECT coalesce(array_agg(team_id), '{}') FROM memberships WHERE user_id = app_user())
          END $$;

ALTER TABLE findings ENABLE ROW LEVEL SECURITY;
ALTER TABLE findings FORCE ROW LEVEL SECURITY;
CREATE POLICY findings_read ON findings FOR SELECT TO hal_app USING (
    (status <> 'draft' OR author_id = app_user())
    AND (
        (team_id = ANY (app_teams()) AND (visibility <> 'private' OR author_id = app_user()))
        OR (visibility = 'granted' AND EXISTS (
                SELECT 1 FROM finding_grants g
                 WHERE g.finding_id = findings.id AND g.grantee_team = ANY (app_teams())
                   AND g.expires_at > now()))
        OR (visibility = 'org' AND status = 'active' AND trust >= 2)
    ));
CREATE POLICY findings_insert ON findings FOR INSERT TO hal_app WITH CHECK (
    team_id = ANY (app_teams()) AND author_id = app_user() AND status IN ('draft','quarantined'));
CREATE POLICY findings_update ON findings FOR UPDATE TO hal_app
    USING (team_id = ANY (app_teams())) WITH CHECK (team_id = ANY (app_teams()));
-- No DELETE policy: findings are never deleted (§5.5), only retracted.

ALTER TABLE finding_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE finding_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY versions_read ON finding_versions FOR SELECT TO hal_app
    USING (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id));
CREATE POLICY versions_insert ON finding_versions FOR INSERT TO hal_app
    WITH CHECK (actor = app_user() AND EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id));

ALTER TABLE finding_sources ENABLE ROW LEVEL SECURITY;
ALTER TABLE finding_sources FORCE ROW LEVEL SECURITY;
CREATE POLICY sources_read ON finding_sources FOR SELECT TO hal_app
    USING (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id));
CREATE POLICY sources_write ON finding_sources FOR INSERT TO hal_app
    WITH CHECK (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id AND f.author_id = app_user()));
CREATE POLICY sources_update ON finding_sources FOR UPDATE TO hal_app
    USING (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id AND f.team_id = ANY (app_teams())));

ALTER TABLE finding_embeddings ENABLE ROW LEVEL SECURITY;
ALTER TABLE finding_embeddings FORCE ROW LEVEL SECURITY;
CREATE POLICY embeddings_read ON finding_embeddings FOR SELECT TO hal_app
    USING (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id));
CREATE POLICY embeddings_write ON finding_embeddings FOR INSERT TO hal_app
    WITH CHECK (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id AND f.author_id = app_user()));

ALTER TABLE finding_feedback ENABLE ROW LEVEL SECURITY;
ALTER TABLE finding_feedback FORCE ROW LEVEL SECURITY;
CREATE POLICY feedback_read ON finding_feedback FOR SELECT TO hal_app
    USING (EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id AND f.team_id = ANY (app_teams())));
CREATE POLICY feedback_write ON finding_feedback FOR INSERT TO hal_app
    WITH CHECK (user_id = app_user() AND EXISTS (SELECT 1 FROM findings f WHERE f.id = finding_id));

ALTER TABLE finding_grants ENABLE ROW LEVEL SECURITY;
ALTER TABLE finding_grants FORCE ROW LEVEL SECURITY;
-- The owning team via a definer function: reading findings under RLS here
-- would recurse (findings' own policy reads finding_grants).
CREATE FUNCTION finding_team(fid uuid) RETURNS uuid LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = public AS $$ SELECT team_id FROM findings WHERE id = fid $$;
REVOKE ALL ON FUNCTION finding_team(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION finding_team(uuid) TO hal_app;
CREATE POLICY grants_read ON finding_grants FOR SELECT TO hal_app
    USING (grantee_team = ANY (app_teams()) OR finding_team(finding_id) = ANY (app_teams()));
-- Grants are created by curators through hald's admin path (not hal_app) in v0.

ALTER TABLE review_queue ENABLE ROW LEVEL SECURITY;
ALTER TABLE review_queue FORCE ROW LEVEL SECURITY;
CREATE POLICY review_read ON review_queue FOR SELECT TO hal_app USING (team_id = ANY (app_teams()));
CREATE POLICY review_write ON review_queue FOR INSERT TO hal_app WITH CHECK (team_id = ANY (app_teams()));

ALTER TABLE commons_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE commons_events FORCE ROW LEVEL SECURITY;
CREATE POLICY events_write ON commons_events FOR INSERT TO hal_app WITH CHECK (actor = app_user());
-- The chain head (id, hash only, by column grant) links the next event.
CREATE POLICY events_head ON commons_events FOR SELECT TO hal_app USING (true);

-- hald's own connection (the owner) keeps full access for system work done
-- after an RLS read authorized it: feedback effects, hit counts, verification,
-- retention. FORCE makes this explicit instead of implicit.
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['findings','finding_versions','finding_sources','finding_embeddings',
                             'finding_feedback','finding_grants','review_queue','commons_events'] LOOP
        EXECUTE format('CREATE POLICY owner_all ON %I TO %I USING (true) WITH CHECK (true)', t, current_user);
    END LOOP;
END $$;
