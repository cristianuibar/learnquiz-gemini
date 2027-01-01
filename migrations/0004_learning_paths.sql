CREATE TABLE learning_paths (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    learner_id uuid NOT NULL REFERENCES learners(id) ON DELETE CASCADE,
    topic text NOT NULL CHECK (char_length(btrim(topic)) BETWEEN 1 AND 200),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX learning_paths_by_learner ON learning_paths (learner_id, created_at DESC, id);

CREATE TABLE lessons (
    path_id uuid NOT NULL REFERENCES learning_paths(id) ON DELETE CASCADE,
    position smallint NOT NULL CHECK (position BETWEEN 1 AND 5),
    title text NOT NULL CHECK (char_length(btrim(title)) BETWEEN 1 AND 120),
    objective text NOT NULL CHECK (char_length(btrim(objective)) BETWEEN 1 AND 240),
    PRIMARY KEY (path_id, position)
);
