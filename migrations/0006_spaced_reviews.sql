CREATE TABLE review_questions (
    id uuid PRIMARY KEY,
    prompt text NOT NULL CHECK (btrim(prompt) <> '')
);

CREATE TABLE review_attempts (
    id uuid PRIMARY KEY,
    learner_id uuid NOT NULL REFERENCES learners(id) ON DELETE CASCADE,
    question_id uuid NOT NULL REFERENCES review_questions(id) ON DELETE CASCADE,
    grade text NOT NULL CHECK (grade IN ('correct', 'partial', 'incorrect')),
    attempted_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE review_schedules (
    learner_id uuid NOT NULL REFERENCES learners(id) ON DELETE CASCADE,
    question_id uuid NOT NULL REFERENCES review_questions(id) ON DELETE CASCADE,
    repetitions integer NOT NULL DEFAULT 0,
    ease numeric NOT NULL DEFAULT 2.5,
    interval_days integer NOT NULL DEFAULT 0,
    due_at timestamptz NOT NULL,
    PRIMARY KEY (learner_id, question_id)
);

CREATE INDEX reviews_by_due_time ON review_schedules (learner_id, due_at, question_id);

CREATE FUNCTION schedule_review() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    quality integer := CASE NEW.grade WHEN 'correct' THEN 5 WHEN 'partial' THEN 2 ELSE 0 END;
    previous review_schedules%ROWTYPE;
    days integer;
BEGIN
    INSERT INTO review_schedules (learner_id, question_id, due_at)
    VALUES (NEW.learner_id, NEW.question_id, NEW.attempted_at)
    ON CONFLICT DO NOTHING;

    SELECT * INTO previous FROM review_schedules
    WHERE learner_id = NEW.learner_id AND question_id = NEW.question_id
    FOR UPDATE;

    days := CASE
        WHEN quality < 3 OR previous.repetitions = 0 THEN 1
        WHEN previous.repetitions = 1 THEN 6
        ELSE least(36500, round(previous.interval_days * previous.ease))
    END;

    UPDATE review_schedules
    SET repetitions = CASE WHEN quality < 3 THEN 0 ELSE previous.repetitions + 1 END,
        ease = greatest(1.3, previous.ease + 0.1 - (5 - quality) * (0.08 + (5 - quality) * 0.02)),
        interval_days = days,
        due_at = NEW.attempted_at + days * interval '24 hours'
    WHERE learner_id = NEW.learner_id AND question_id = NEW.question_id;
    RETURN NEW;
END;
$$;

CREATE TRIGGER schedule_graded_attempt AFTER INSERT ON review_attempts
FOR EACH ROW EXECUTE FUNCTION schedule_review();

CREATE FUNCTION due_reviews(learner uuid, as_of timestamptz DEFAULT now())
RETURNS TABLE (id uuid, prompt text) LANGUAGE sql STABLE AS $$
    SELECT q.id, q.prompt
    FROM review_schedules s JOIN review_questions q ON q.id = s.question_id
    WHERE s.learner_id = learner AND s.due_at <= as_of
    ORDER BY s.due_at, s.question_id
$$;
