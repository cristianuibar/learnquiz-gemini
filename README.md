# LearnQuiz Gemini

**Where does the water in a puddle go when it dries up?** A learner who answers “rain” has remembered part of the water cycle but mixed up the direction. LearnQuiz gives them a chance to answer in their own words, see why the answer is evaporation, check a source and come back to the same question tomorrow.

**Live app** — Pending deployment by Cristian Uibar.

[Try the local demo](#run-locally) · [Submission](docs/submission.md) · [80-second demo script](docs/demo-script.md) · [Credits](docs/credits.md)

## What a learner can do

- **Create a learning path.** The live app is invite-only, with no guest access or public signup. After logging in, type a topic to get a saved path of three to five lessons, each with a specific goal.
- **Test a lesson.** Answer one question at a time. The correction shows what was right or missing, the reference answer, sources and Google Search suggestions. A quiz can have one or two questions. If neither answer has sufficient support, the app offers no quiz.
- **Plan the next practice.** Each graded question gets a first review 24 hours later, whatever the grade. Home shows the earliest prompt and its local due time or **Due now**. The [scheduler](migrations/0006_spaced_reviews.sql) supports spaced intervals, but the current screen only displays the next review. There’s no review submission or notification.
- **Start from study material.** One unlocked PDF (1–10 pages) or JPEG/PNG (up to 4096 pixels per side), up to 5 MiB, can also produce a path. Only typed topics get web-backed quizzes.

| Local sample correction | Next review |
| --- | --- |
| ![Rain corrected to evaporation with a sample USGS citation](docs/demo/correction.png) | ![The lake question scheduled for the next day](docs/demo/review.png) |

## Run locally

From a clean checkout, use Linux with Rust 1.99.0 (including rustfmt and Clippy), a C/C++ toolchain, CMake, pkg-config, Node.js 24 with npm and a running PostgreSQL 16 server with client tools. PDF validation uses `/usr/bin/prlimit` from util-linux.

Run these commands from the repository root in one shell. They assume local peer authentication, a matching database role allowed to create databases and schemas, and two unused database names. Set `PGHOST` first if your Unix socket directory differs.

```sh
export PGHOST="${PGHOST:-/var/run/postgresql}"
createdb learnquiz
createdb learnquiz_test
export DATABASE_URL="postgres:///learnquiz?host=$PGHOST"
export TEST_DATABASE_URL="postgres:///learnquiz_test?host=$PGHOST"
npm ci
npm run build
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The frontend build includes type checking. Tests leave schemas in the disposable test database. They use local mocks and skip the paid Gemini smoke test. No key is needed for these checks or the demo.

```sh
cargo run --locked -- --demo
```

Open [localhost:8000](http://localhost:8000) in a browser that accepts Secure cookies on localhost. The server runs migrations at startup. **Local demo** uses a separate schema and cookie, with sample content, grading and citations served on loopback. Following a source or search link leaves the app.

1. Choose **Start as a guest** and **Start quiz** under **From ocean to air**.
2. Enter `rain` and choose **Check answer**. Read the puddle explanation and sample source before leaving the correction.
3. Choose **Next question**, check `sun`, then **Finish & see review**. To repeat, **Reset demo** deletes this demo guest’s paths and reviews after confirmation.

Stop the demo with Ctrl+C. To use the regular app, create an account on the same `DATABASE_URL` and start the server:

```sh
cargo run --locked -- create-user learner@example.org </dev/null
cargo run --locked
```

`learnquiz-gemini create-user <email>` refuses an existing email address. Use `learnquiz-gemini set-password <email>` to reset an existing account (or `cargo run --locked -- set-password learner@example.org </dev/null` locally). Both commands accept a password of 10–72 bytes piped on stdin. If stdin is empty, as with `</dev/null`, the command generates a password and prints it once on success. Keep it private and share it through a secure channel.

Without a key, invited users can still log in and reopen saved paths. For live generation, set `GEMINI_API_KEY` privately in the Rust server environment before starting it. Keep it out of Git and frontend variables. Live requests can incur charges.

## Gemini at runtime

The Rust server calls the Gemini API over REST. Text and document requests use `gemini-3.5-flash-lite` through [Gemini::request](src/gemini.rs). The browser calls LearnQuiz routes.

| Action | API and call site |
| --- | --- |
| Create a path | [`POST /paths` or `/paths/document`](src/main.rs) calls [`generate`](src/gemini.rs). `generateContent` takes the topic or inline PDF/image data and returns structured JSON for the lessons. |
| Start a quiz | [`POST /quizzes/{path}/{lesson}`](src/quiz.rs) calls [`quiz`](src/gemini/quiz.rs). One structured `generateContent` request drafts two questions. Separate calls with Grounding with Google Search (`googleSearch`) check the premise and proposed answer. The server requires the exact answer apart from harmless formatting variation, a supporting citation covering it and Search suggestions. An unreadable response does not discard another verified question. If no draft verifies because grounding metadata or the output is unusable, the server makes at most one natural-language Search-oriented verification retry for one draft. |
| Check an answer | [`POST /questions/{id}/answer`](src/quiz.rs) calls [`grade`](src/gemini/grade.rs). Structured `generateContent` compares the submission to the supported answer and returns a grade (correct, partial or incorrect), feedback and a citation index. |
| Ask about a file **(off by default)** | With `GEMINI_FILE_SEARCH=true` and per-file consent, [indexing and Q&A](src/file_search.rs) use [`generateContent`, File Search stores and the `fileSearch` tool](src/gemini/file_search.rs). The server transcribes the file, creates a store using `gemini-embedding-2`, uploads the transcript and polls the operation. `POST /files/{id}/ask` requires a supporting passage from that store. **Mock-tested only.** |
| Read feedback aloud **(off by default)** | With `GEMINI_TTS_ENABLED=true`, [`POST /questions/{id}/speech`](src/quiz.rs) calls [`speech`](src/gemini/speech.rs) on demand. Gemini text-to-speech uses `gemini-3.8-flash-lite-tts:generateContent` with the feedback text and requests audio. The app accepts up to 30 seconds of WAV. |

## Gemini and spending

The server reserves estimated costs against **both** limits in PostgreSQL before each paid attempt. Defaults reset at midnight UTC. Set either variable to zero to block new reservations.

| Server variable | Default per UTC day |
| --- | --- |
| `GEMINI_USER_DAILY_CENTS` | 150 US cents ($1.50) per account |
| `GEMINI_GLOBAL_DAILY_CENTS` | 2,000 US cents ($20) across this database |

A topic or quiz draft reserves $0.002, a document $0.007 and grading $0.003. Each verification conservatively reserves $0.073 including five Search queries. After a successful verification response, that reservation is settled to $0.003 plus $0.014 for each reported Search query, releasing the unused part of the five-query allowance from both the learner and global ledgers. Reported searches above the allowance remain charged. A two-question quiz with one reported Search per verification and both answers graded therefore records an estimated $0.042, up to $0.154 within the five-search allowances before retries or extra searches. Optional transcription, indexing, file Q&A and speech reserve $0.016, $0.004, $0.008 and $0.011 respectively.

Attempts that fail before a billable response, including a quota refusal, server error or connection/timeout before response headers, release their reservations. A successful HTTP response keeps its reservation even when its content is unusable, because generation may be billable. If the server stops while an attempt is in flight, that reservation remains as a conservative upper bound because the provider outcome is unknown. Each paid model attempt is recorded in `gemini_model_calls` with its operation, attempt number, HTTP status and outcome, linked to the estimate and reservation state in `gemini_reservations`; neither table stores prompts, answers or documents.

A 429 is retried at most once, only when Google supplies `Retry-After` or `retryDelay`, after waiting at least that long. A requested delay over 30 seconds fails fast instead of retrying. Other transient server errors, timeouts and connection failures can retry twice. Extra reported searches can push the ledger over budget, and query counts and [provider prices](https://ai.google.dev/gemini-api/docs/pricing) can differ from estimates. These limits cannot guarantee a maximum Google bill.

## Privacy and limitations

- **Identity and progress.** A 30-day Secure, HttpOnly cookie identifies the session. Log in again to reopen your saved paths and reviews if the cookie is lost. PostgreSQL stores session token digests, account email addresses and password hashes, paths, quiz answers, corrections and schedules. The tab keeps the active question ID and draft in session storage.
- **What Google receives.** Live requests send relevant study content, including submitted answers, without adding account or session identifiers. Uploads can include embedded metadata. LearnQuiz discards the original after processing, but saved lessons can reveal its contents. Share only material you can send to Google under its [API terms](https://ai.google.dev/gemini-api/terms).
- **Quiz verification.** Google stores Search grounding prompts, supplied context and output for 30 days. This includes the proposed question and answer, even when File Search is off.
- **Optional File Search.** File Search sends the file again for transcription and stores the transcript at Google. **Remove indexed transcript** requests deletion and keeps the lessons. Access expires after seven days. The server retries cleanup with a configured key, so outages or key removal can delay deletion.
- **Check the evidence.** Models can misread material or grade incorrectly. Search citations support the reference answer. They do not establish that every explanation is correct. The server holds source links and Search suggestions in memory for one delivery, up to 30 minutes. Reloading a graded answer restores feedback without those links. After expiry or a server restart, start a new quiz for unanswered questions.

## Origin and credits

Cristian Uibar started this repository on **1 January 2027** during Google DeepMind and Cerebral Valley’s *Build the future with the Gemini API* hackathon. It is a new, smaller, Gemini-first take on his earlier LearnQuiz idea. No code was copied from `cristianuibar/learnquiz`.

The original work is [MIT licensed](LICENSE). [Credits](docs/credits.md) lists public dependencies and their declared licenses from both lockfiles. Regenerate it with `node scripts/credits.mjs`. See the [deployment runbook](docs/deployment.md) for operator instructions.
