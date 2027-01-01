CREATE TABLE gemini_spend (
    utc_day date NOT NULL,
    scope text NOT NULL,
    reserved_micros bigint NOT NULL CHECK (reserved_micros >= 0),
    PRIMARY KEY (utc_day, scope)
);
