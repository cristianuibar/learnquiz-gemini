# LearnQuiz Gemini

Start with a topic and get a lesson title and a concrete learning objective. Try it as a guest or create an account with an email and password. There is no paywall.

This project started from an empty repository on 1 January 2027 for Google DeepMind and Cerebral Valley’s *Build the future with the Gemini API* hackathon. The [roadmap](https://github.com/cristianuibar/learnquiz-gemini/labels/gemini-hackathon) covers learning paths, source-checked quizzes, grading, document input and spaced review. Those features are still in development.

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

Open [localhost:8000](http://localhost:8000) in a browser that permits Secure cookies on localhost. The server binds to loopback and runs pending migrations on startup. Rebuild the assets after frontend changes. The home page and email authentication work without a Gemini key. The preview form shows an offline state until the server has a key.

A 30-day HttpOnly, Secure, SameSite=Lax cookie identifies the session. PostgreSQL stores a digest of its random token. Registration keeps the guest identity and rotates the token. Logging in switches to the existing account. Logout revokes the current session. Five failed logins within a five-minute window block further attempts for that account until the window expires. A successful login resets the account counter. Registration and login share a global limit of 60 attempts per minute. Email is a login identifier only. Email verification and recovery are outside this foundation.

## Gemini and spending

The Rust server sends the topic and a fixed instruction to [Gemini 3.5 Flash-Lite](https://ai.google.dev/gemini-api/docs/models/gemini-3.5-flash-lite) using the official [generateContent REST API](https://ai.google.dev/api/generate-content). It validates the structured JSON before showing it. The preview request contains no email, session cookie or learner ID. Keep the key exclusively in the server process environment and out of frontend variables, files and Git.

| Server variable | Default | Purpose |
| --- | --- | --- |
| `GEMINI_API_KEY` | Unset | Enable lesson previews |
| `GEMINI_USER_DAILY_CENTS` | 150 | Per guest or account per UTC day, in US cents |
| `GEMINI_GLOBAL_DAILY_CENTS` | 2000 | Across all learners per UTC day, in US cents |

Set either limit to zero to block requests. Every attempt reserves $0.002 against both limits in one database transaction before sending. Timeouts, connection failures, HTTP 429 and server errors can trigger up to two retries with exponential backoff. Failed attempts retain their reservations because the provider may have processed them. Clearing cookies creates a new guest but leaves the global limit intact.

This is a conservative application estimate. At [standard pricing](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.5-flash-lite) on 1 January 2027, an allowance of 2,048 input tokens for the fixed prompt, schema and up to 200 topic characters at $0.30 per million plus a maximum of 512 output tokens including thinking at $2.50 per million costs $0.0018944. Recalculate before changing models, pricing, prompts, tools or token limits. The ledger only covers calls made through this application and database.

## Check the foundation

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
npm ci
npm run build
```

Use a disposable `TEST_DATABASE_URL`. Each test run creates an isolated schema and leaves it in the test database. Ordinary tests use a local mock HTTP server. For an explicitly paid smoke test with a server-side key already configured, run `cargo test --locked gemini::tests::live_preview -- --ignored`. It skips the request when the key is absent. Its spend is isolated from the application ledger. GitHub Actions uses a temporary PostgreSQL 16 service, needs no Gemini key and has no deployment step.

## Open-source dependencies

- Rust web and data layer — [laravel-rust](https://crates.io/crates/laravel-rust) 0.7.0 for Inertia pages and the bcrypt password length limit, inertia-laravel-rust, axum, tower-http, tokio, sqlx and PostgreSQL.
- Authentication and API — bcrypt, cookie, email_address, sha2, uuid, reqwest, serde, serde_json and anyhow. Tests also use tower.
- Frontend and build — @inertiajs/react, react, react-dom, @types/react, @types/react-dom, typescript, vite, tailwindcss and @tailwindcss/vite.
- CI — actions/checkout, actions/setup-node and the official postgres image.

[Cargo.lock](Cargo.lock) and [package-lock.json](package-lock.json) list exact versions and transitive dependencies.

## License

[MIT](LICENSE)
