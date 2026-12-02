-- Guests (findings/00 §9): accounts that expire, short-lived tokens with no
-- refresh, and no use of the lab's Claude unless an admin allows it.

ALTER TABLE users ADD COLUMN expires_at TIMESTAMPTZ;
ALTER TABLE users ADD COLUMN claude_access BOOLEAN NOT NULL DEFAULT TRUE;

UPDATE users
   SET claude_access = FALSE,
       expires_at = COALESCE(expires_at, now() + interval '14 days')
 WHERE role = 'guest';

-- Every guest account ends.
ALTER TABLE users ADD CONSTRAINT guests_expire
    CHECK (role <> 'guest' OR expires_at IS NOT NULL);

-- Guest invites turn into tokens measured in hours, not days.
ALTER TABLE invites ADD COLUMN token_hours INT
    CHECK (token_hours IS NULL OR token_hours BETWEEN 1 AND 24);
