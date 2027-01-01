# LearnQuiz Gemini

Enter a topic to create a saved learning path. Each lesson has one objective. Reopen any path from **Saved paths** as a guest or create an account with an email and password. There is no paywall.

This project started from an empty repository on 1 January 2027 for Google DeepMind and Cerebral Valley’s *Build the future with the Gemini API* hackathon. The [roadmap](https://github.com/cristianuibar/learnquiz-gemini/labels/gemini-hackathon) covers source-checked quizzes, grading, document input and spaced review. Those features are still in development.

## Run locally

Use Rust 1.99 with the 2024 edition, Node.js 24 and PostgreSQL 16. The following example assumes local peer authentication and permission to create databases. Set the two URLs to your own local databases if needed.

```sh
createdb learnquiz
createdb learnquiz_test
export DATABASE_URL="postgres:///learnquiz"
export TEST_DATABASE_URL="postgres:///learnquiz_test"
npm ci
npm run build
cargo run --locked
```

Open [localhost:8000](http://localhost:8000) in a browser that permits Secure cookies on localhost. The server binds to loopback and runs pending migrations on startup. Rebuild the assets after frontend changes. The home page, email authentication and saved paths work without a Gemini key. Creating a path requires a configured server.

A 30-day HttpOnly, Secure, SameSite=Lax cookie identifies the session. PostgreSQL stores a digest of its random token. Registration keeps the guest identity and rotates the token. Logging in switches to the existing account. Logout revokes the current session. Five failed logins within a five-minute window block further attempts for that account until the window expires. A successful login resets the account counter. Registration and login share a global limit of 60 attempts per minute. Email is a login identifier only. Email verification and recovery are outside this foundation.

## Saved paths

The home page starts a guest session and lists only that learner’s paths, newest first. Keep the cookie to return as a guest. Registering preserves the paths. Logging in to a different account switches to its paths.

`POST /paths` takes `{"topic":"Gravity"}` with the session cookie and `X-LearnQuiz: 1`. Each successful generation returns HTTP 201 and a new `{"id":"<uuid>"}`, even for a repeated topic. The browser opens `GET /paths/{id}`. Refreshing reads PostgreSQL without spending more. Missing paths and paths owned by someone else both return 404.

- `learning_paths` stores a UUID, the session’s `learner_id`, the trimmed topic (1–200 characters) and `created_at`.
- `lessons` uses `(path_id, position)` as its primary key. Positions start at 1 in response order. Each row has a title and a single objective. Deleting a learner cascades to paths and lessons.

The server validates the whole response before opening a transaction for the path and its lessons. A failed write rolls back the whole path. If generation fails, the form keeps the topic for **Try again**. If the connection drops after commit, check **Saved paths** before retrying.

## Spaced reviews

The home page shows **Next review** or **No reviews due right now.** For the current session, `due_reviews(learner_id)` returns questions due at or before the database clock, earliest first, breaking ties by question UUID. Home reads only the first ID and prompt. Refreshing leaves the schedule unchanged.

The scheduler takes trusted, completed attempts in chronological order. The question interface is just a UUID and prompt, so a quiz can use its existing question ID. Only seed questions the learner may access. Grading and answer submission are separate work. To try a review in a disposable local database, register as `review@example.org` and run this seed twice. The second run leaves the same question due.

```sql
INSERT INTO review_questions (id, prompt)
VALUES ('00000000-0000-4000-8000-000000000001', 'What is the unit of force?')
ON CONFLICT (id) DO NOTHING;

INSERT INTO review_attempts (id, learner_id, question_id, grade, attempted_at)
SELECT '00000000-0000-4000-8000-000000000002', id,
       '00000000-0000-4000-8000-000000000001', 'incorrect', now() - interval '25 hours'
FROM learners WHERE email = 'review@example.org'
ON CONFLICT (id) DO NOTHING;
```

Use the same attempt UUID on every retry. Each successful insert updates the learner’s schedule for that question in the same transaction. SM-2 maps `correct` to quality 5, `partial` to 2 and `incorrect` to 0. Only full recall advances the streak. The first two successes schedule 1 and 6 days. Later successes multiply the previous interval by the previous ease, rounded to the nearest day and capped at 36,500 days. Quality below 3 resets the streak and schedules one day. Ease starts at 2.5 and changes by +0.10, −0.32 or −0.80 respectively, with a floor of 1.3. Each day is 24 hours from the attempt time.

## Gemini and spending

The Rust server sends the topic and a fixed instruction to [Gemini 3.5 Flash-Lite](https://ai.google.dev/gemini-api/docs/models/gemini-3.5-flash-lite) using the official [generateContent REST API](https://ai.google.dev/api/generate-content). The server sends the topic as user data and never adds an email, session cookie or learner ID. Keep the key exclusively in the server process environment and out of frontend variables, files and Git.

The system instruction treats the topic as data, ignores embedded instructions and asks for 3–5 short lessons in the topic’s language, progressing from fundamentals to application. It requests one observable, measurable outcome per lesson. The JSON schema requires an ordered `lessons` array with exactly two fields per item.

```json
{
  "lessons": [
    {"title": "Mass", "objective": "Compare the masses of two objects."},
    {"title": "Gravity", "objective": "Predict the direction of attraction between two masses."},
    {"title": "Weight", "objective": "Calculate the weight of a 2 kg object on Earth."}
  ]
}
```

Only a completed (`STOP`) candidate with one JSON text part is accepted. Titles and objectives must be nonempty after trimming, have no control characters and fit within 120 and 240 characters respectively. The prompt specifies measurability. Validation checks structure and text limits.

| Server variable | Default | Purpose |
| --- | --- | --- |
| `GEMINI_API_KEY` | Unset | Enable path generation |
| `GEMINI_USER_DAILY_CENTS` | 150 | Per guest or account per UTC day, in US cents |
| `GEMINI_GLOBAL_DAILY_CENTS` | 2000 | Across all learners per UTC day, in US cents |

Set either limit to zero to block requests. Every attempt reserves $0.002 against both limits in one database transaction before sending. Timeouts, connection failures, HTTP 429 and server errors can trigger up to two retries with exponential backoff. Failed attempts retain their reservations because the provider may have processed them. Clearing cookies creates a new guest but leaves the global limit intact.

This is a conservative application estimate. At [standard pricing](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.5-flash-lite) on 1 January 2027, an allowance of 2,048 input tokens for the fixed prompt, schema and up to 200 topic characters at $0.30 per million plus a maximum of 512 output tokens including thinking at $2.50 per million costs $0.0018944. Recalculate before changing models, pricing, prompts, tools or token limits. The ledger only covers calls made through this application and database.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
npm ci
npm run build
```

Use a disposable `TEST_DATABASE_URL`. Tests create isolated schemas for the application and the concurrent spending checks and leave them in the test database. A local REST mock exercises successful generation, malformed and truncated output, rollback, retry and access from separate guest sessions. For an explicitly paid smoke test with a server-side key already configured, run `cargo test --locked gemini::tests::live_learning_path -- --ignored`. It skips the request when the key is absent. Its spend is isolated from the application ledger. GitHub Actions uses a temporary PostgreSQL 16 service, needs no Gemini key and has no deployment step.

## Open-source dependencies

- Rust web and data layer — [laravel-rust](https://crates.io/crates/laravel-rust) 0.7.0 for Inertia pages and the bcrypt password length limit, inertia-laravel-rust, axum, tower-http, tokio, sqlx and PostgreSQL.
- Authentication and API — bcrypt, cookie, email_address, sha2, uuid, reqwest, serde, serde_json and anyhow. Tests also use tower.
- Frontend and build — @inertiajs/react, react, react-dom, @types/react, @types/react-dom, typescript, vite, tailwindcss and @tailwindcss/vite.
- CI — actions/checkout, actions/setup-node and the official postgres image.

[Cargo.lock](Cargo.lock) and [package-lock.json](package-lock.json) list exact versions and transitive dependencies.

## License

[MIT](LICENSE)
