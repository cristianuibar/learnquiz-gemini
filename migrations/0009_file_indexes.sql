CREATE TABLE file_indexes (
    path_id uuid PRIMARY KEY,
    store text UNIQUE,
    ready boolean NOT NULL DEFAULT false,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '2 minutes',
    CHECK (NOT ready OR store IS NOT NULL)
);
