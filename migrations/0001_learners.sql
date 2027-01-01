CREATE TABLE learners (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    email text UNIQUE,
    password_hash text,
    CHECK ((email IS NULL) = (password_hash IS NULL))
);

CREATE TABLE sessions (
    token_hash bytea PRIMARY KEY,
    learner_id uuid NOT NULL REFERENCES learners(id) ON DELETE CASCADE,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '30 days'
);
