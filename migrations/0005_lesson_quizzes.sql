CREATE TABLE quiz_questions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    path_id uuid NOT NULL,
    lesson_position smallint NOT NULL,
    quiz_id uuid NOT NULL,
    position smallint NOT NULL CHECK (position BETWEEN 1 AND 2),
    prompt text NOT NULL CHECK (char_length(btrim(prompt)) BETWEEN 1 AND 240),
    answer text NOT NULL CHECK (char_length(btrim(answer)) BETWEEN 1 AND 240),
    citation_indices integer[] NOT NULL CHECK (cardinality(citation_indices) > 0),
    verified_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (path_id, lesson_position) REFERENCES lessons(path_id, position) ON DELETE CASCADE,
    UNIQUE (quiz_id, position)
);
