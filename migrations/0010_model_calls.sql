CREATE TABLE gemini_reservations (
    id uuid PRIMARY KEY,
    learner_id uuid NOT NULL,
    utc_day date NOT NULL,
    micros bigint NOT NULL CHECK (micros >= 0),
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'billable', 'released')),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX gemini_reservations_by_learner ON gemini_reservations (learner_id, utc_day, created_at);

CREATE TABLE gemini_model_calls (
    id uuid PRIMARY KEY,
    reservation_id uuid NOT NULL REFERENCES gemini_reservations(id),
    request_id uuid NOT NULL,
    learner_id uuid NOT NULL,
    operation text NOT NULL CHECK (char_length(btrim(operation)) BETWEEN 1 AND 80),
    attempt smallint NOT NULL CHECK (attempt >= 0),
    status smallint,
    outcome text NOT NULL DEFAULT 'inflight' CHECK (outcome IN ('inflight', 'success', 'failed')),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX gemini_model_calls_by_learner ON gemini_model_calls (learner_id, created_at);
