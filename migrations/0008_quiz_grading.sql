ALTER TABLE review_attempts
    ADD COLUMN submitted_answer text CHECK (char_length(btrim(submitted_answer)) BETWEEN 1 AND 500),
    ADD COLUMN feedback text CHECK (char_length(btrim(feedback)) BETWEEN 1 AND 500),
    ADD CHECK ((submitted_answer IS NULL) = (feedback IS NULL));
