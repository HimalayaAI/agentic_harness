-- Org roles (Phase 3 of the open-source plan): admins create and remove
-- roles and set each function on / off / hidden per role. The function list
-- and the built-in roles' defaults live in code (hal_proto::functions); only
-- an org's changes are stored here, so new functions need no migration.

CREATE TABLE roles (
    name        TEXT PRIMARY KEY CHECK (name ~ '^[a-z][a-z0-9_-]{0,31}$'),
    description TEXT NOT NULL DEFAULT '',
    builtin     BOOLEAN NOT NULL DEFAULT false,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO roles (name, description, builtin) VALUES
    ('admin',  'Runs the org: members, teams, roles, budgets', true),
    ('member', 'A regular member', true),
    ('guest',  'A time-limited visitor', true),
    ('runner', 'A machine that executes job runs', true);

CREATE TABLE role_functions (
    role       TEXT NOT NULL REFERENCES roles (name) ON DELETE CASCADE ON UPDATE CASCADE,
    function   TEXT NOT NULL CHECK (function ~ '^[a-z][a-z0-9_.]{0,63}$'),
    state      TEXT NOT NULL CHECK (state IN ('on', 'off', 'hidden')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (role, function)
);

-- A user's role is any role the org has (it can't be removed while in use).
ALTER TABLE users DROP CONSTRAINT users_role_check;
ALTER TABLE users ADD CONSTRAINT users_role_fkey
    FOREIGN KEY (role) REFERENCES roles (name) ON UPDATE CASCADE;
