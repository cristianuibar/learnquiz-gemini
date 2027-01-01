# LearnQuiz Gemini

Enter a topic or choose a PDF or photo to create a saved learning path. Lessons from typed topics also offer source-checked quizzes with feedback on each answer. Reopen any path from **Saved paths** as a guest or create an account with an email and password. There is no paywall.

This project started from an empty repository on 1 January 2027 for Google DeepMind and Cerebral Valley’s *Build the future with the Gemini API* hackathon. The [roadmap](https://github.com/cristianuibar/learnquiz-gemini/labels/gemini-hackathon) tracks grading and spaced review.

## Run locally

Use Rust 1.99 with the 2024 edition, Node.js 24 and PostgreSQL 16. PDF validation requires Linux with `/usr/bin/prlimit` from util-linux. The following example assumes local peer authentication and permission to create databases. Set the two URLs to your own local databases if needed.

```sh
createdb learnquiz
createdb learnquiz_test
export DATABASE_URL="postgres:///learnquiz"
export TEST_DATABASE_URL="postgres:///learnquiz_test"
npm ci
npm run build
cargo run --locked
```

Open [localhost:8000](http://localhost:8000) in a browser that permits Secure cookies on localhost. The server binds to loopback and runs pending migrations on startup. Rebuild the assets after frontend changes. The home page, email authentication and saved paths work without a Gemini key. Creating a path, starting a quiz and grading an answer require a configured server.

A 30-day HttpOnly, Secure, SameSite=Lax cookie identifies the session. PostgreSQL stores a digest of its random token. Registration keeps the guest identity and rotates the token. Logging in switches to the existing account. Logout revokes the current session. Five failed logins within a five-minute window block further attempts for that account until the window expires. A successful login resets the account counter. Registration and login share a global limit of 60 attempts per minute. Email is a login identifier only. Email verification and recovery are outside this foundation.

## Local guest demo

After building the assets, stop the regular server and run `cargo run --locked -- --demo` with a local `DATABASE_URL` whose role may create schemas. Open [localhost:8000](http://localhost:8000). **Local demo** uses a separate `learnquiz_demo` schema, a separate session cookie and a loopback mock server. It uses no key. The questions, grading and links are samples. Opening a source or search link leaves the app. Live mode uses **Live generation with Gemini** when configured.

For a 60–90 second walkthrough, use Tab and Enter or tap the controls.

1. Choose **Start as a guest** to seed **The water cycle** for this guest. Open **Start quiz** for **From ocean to air**.
2. Type `rain` and refresh. Check the restored answer to see why it should be `evaporation`. Show the explanation and sample source.
3. Choose **Next question**, enter `sun` and check it. Choose **Finish & see review**. The first prompt returns with a review scheduled 24 hours after grading.
4. To repeat, choose **Reset demo** on Home and confirm, then start again. Reset removes the current demo guest and their learning progress. It leaves registered accounts, other guests and spending records alone.
5. On the last take, use **Create account** with disposable details. Refresh and check the same path and review time. Log out to start with a new guest. Stop the process and omit `--demo` to return to the regular app.

Run `cargo test --locked demo_reset` with the disposable test database to repeat the seed, verify isolation and check the saved correction after registration.

## Saved paths

The home page starts a guest session and lists only that learner’s paths, newest first. Keep the cookie to return as a guest. Registering preserves the paths. Logging in to a different account switches to its paths.

`POST /paths` takes `{"topic":"Gravity"}` with the session cookie and `X-LearnQuiz: 1`. Each successful generation returns HTTP 201 and a new `{"id":"<uuid>"}`, even for a repeated topic. The browser opens `GET /paths/{id}`. Refreshing reads PostgreSQL without spending more. Missing paths and paths owned by someone else both return 404.

- `learning_paths` stores a UUID, the session’s `learner_id`, the trimmed topic (1–200 characters) and `created_at`.
- `lessons` uses `(path_id, position)` as its primary key. Positions start at 1 in response order. Each row has a title and a single objective. Deleting a learner cascades to paths and lessons.

The server validates the whole response before opening a transaction for the path and its lessons. A failed write rolls back the whole path. If generation fails, the form keeps the topic for **Try again**. If the connection drops after commit, check **Saved paths** before retrying.

## Lesson quizzes

For a typed topic, choose **Start quiz** under a lesson. `POST /quizzes/{path_id}/{position}` uses the session owner's stored objective to draft two short questions. For each draft, a separate Gemini request uses [Google Search grounding](https://ai.google.dev/gemini-api/docs/google-search?generate-content=true) to check the premise and answer. The server requires an affirmative verdict, the unchanged answer, a matching byte range covering that answer, an associated HTTPS web citation and Search Suggestions. It drops disputed and unsupported items. No verified questions returns 422. Budget or provider quota exhaustion returns 429 without saving a partial quiz.

The server saves the supported drafts, their order, verification time and cited chunk indices together. It returns just the first question ID and prompt. Neither answers nor citations appear in page props. Quiz routes require the session cookie and `X-LearnQuiz: 1`.

The tab keeps the active question ID and draft in session storage for each path. On refresh, `GET /questions/{id}` returns the owner’s prompt and, only after grading, the submission and correction. It never calls Gemini or replays Search content. A failed request keeps the input available for retry. If the quiz expires, choose **Exit quiz** and start another.

`POST /questions/{id}/answer` accepts `{"answer":"About 20 N"}` from the owner. Blank answers and answers over 500 characters return 422 before any spending. Gemini compares the submission to the stored question and verified statement. The server requires a structured grade (`correct`, `partial` or `incorrect`), feedback and an index from the citations supporting that statement. Invalid grades return 502 and leave the question open. The learner sees the explanation, verified answer, sources and Search Suggestions inline, then can advance to the next prompt.

Each quiz question UUID identifies one initial attempt. The trimmed submission, grade and feedback are saved under the learner in the same transaction that schedules review. Concurrent submissions wait for that question’s grading to finish. Repeating the same answer returns the saved correction without another request or schedule change. A different answer after completion returns 409. Another learner gets 404.

[Google's terms](https://ai.google.dev/gemini-api/terms#grounding-with-google-search) restrict reuse of Search content. Source links, titles and the supplied widget stay in memory pending one delivery to the requesting learner, for at most 30 minutes. They never enter PostgreSQL. After expiry or restart, unanswered questions require a new quiz. A retry of a completed attempt recovers the grade and feedback without replaying Search content. The UI shows linked sources and the supplied HTML and CSS alongside the answer at the same width, with direct navigation and no tracking. It withholds the result if the widget cannot be safely rendered. See the [display requirements](https://cloud.google.com/vertex-ai/generative-ai/docs/grounding/grounding-search-suggestions). Google retains grounding inputs and output for 30 days.

To try the seeded lesson without a key, set `TEST_DATABASE_URL` as above and run `cargo test --locked seeded_lesson_reveals`. The mock asks what a 2 kg object weighs on Earth. Submitting “About 20 N” earns partial credit and reveals 19.6 N at 9.8 m/s², a Physics source and a second question about the formula.

### Read aloud

After grading, use **Read aloud** with Enter or Space. The same button stops loading or playback. Replay uses the clip already in the tab. Moving on releases the clip. Audio failures leave the text, sources and quiz controls available.

Speech is off by default. With a server key and `GEMINI_TTS_ENABLED=true`, the answer includes a `speechUrl`. The browser requests it only on activation. `POST /questions/{id}/speech` requires the session cookie and `X-LearnQuiz: 1`. During the quiz’s 30-minute window, the server sends only the grading explanation from the learner’s completed attempt (up to 500 characters) to [Gemini 3.8 Flash-Lite TTS](https://ai.google.dev/gemini-api/docs/models/gemini-3.8-flash-lite-tts) using [single-speaker speech generation](https://ai.google.dev/gemini-api/docs/speech-generation?generate-content=true). It returns a private, non-cacheable WAV of at most 30 seconds.

Run `cargo test --locked speech_is_private` against the disposable test database for mock playback responses and refusals. The local mock demo leaves speech off. Check keyboard play, stop, replay and advancing during playback. Set the flag to `false` or unset it and restart the server to disable speech.

## Spaced reviews

After grading, **Next review** shows the learner’s earliest scheduled prompt and the local date and time, or **Due now** when it is due. The database breaks ties by question UUID. Refreshing leaves the schedule unchanged. `due_reviews(learner_id)` returns only questions due at or before the database clock.

The scheduler takes trusted, completed attempts in chronological order. The first graded attempt adds the question UUID and prompt to the review queue. Only seed questions the learner may access. To try a review in a disposable local database, register as `review@example.org` and run this seed twice. The second run leaves the same question due.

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

## PDFs and photos

Choose one PDF, JPEG or PNG up to **5 MiB** and select **Start as a guest** or **Create path**. Use an unlocked PDF with 1–10 pages or a clear photo up to 4096 pixels per side. Export a shorter PDF or crop the photo if it exceeds these limits. Remove the file to switch back to a typed topic.

`POST /paths/document` takes the raw file body with the same session cookie and `X-LearnQuiz: 1` header and returns the same path ID response. The server checks the bytes, parses the PDF page tree or decodes the image in memory, and rejects invalid uploads before spending. The server accepts three file requests at a time, including those waiting for Gemini. Each upload has 30 seconds to arrive. A separate process checks each PDF with a 192 MiB address space, three CPU seconds and a five-second deadline. PDF object and cross-reference streams are limited to 8 MiB each after decompression.

On submission, the server sends the **PDF or still image**, including embedded metadata, inline to Google Gemini with its detected media type, a fixed instruction and a response schema. JPEG data after the end of the still image, such as a motion clip, is stripped. Gemini returns a topic and lessons together. No filename, account details, Search tools or Files API are used. Only upload material you can share with Google. [Google’s terms](https://ai.google.dev/gemini-api/terms) govern its use and retention of the data.

LearnQuiz discards the original after processing, including on failure. It never writes uploads to disk, public storage or logs. The generated topic, titles and objectives can reflect file content and are saved privately. A flag on the path prevents Search-backed quizzes from using file-derived lessons. The browser keeps the selection for retry after an error until you remove it or leave the page.

## Optional File Search

Leave `GEMINI_FILE_SEARCH` unset. This integration has only been checked with a local mock. Verify the [File Search API](https://ai.google.dev/gemini-api/docs/file-search), citations, pricing and remote deletion in an approved test project before enabling it. Setting the server variable to exactly `true` with a server key shows an unchecked consent box for each selected PDF or photo. Without both settings and explicit consent the upload stays ephemeral.

Consent adds `?index=true` to `POST /paths/document`. The ordinary private path is saved first. The server sends the same validated file inline again to Gemini 3.5 Flash-Lite for a verbatim transcript. Only a completed, nonempty transcript up to 16 KiB goes to a new [File Search store](https://ai.google.dev/api/file-search/file-search-stores) using Gemini Embedding 2. This gives photos a text passage to cite even when direct image retrieval would only provide a media ID. Transcription can misread or omit text. Check the original before relying on an answer. Upload only material you have permission to share and retain with Google.

The response includes `indexed` alongside `id`. Indexing has three slots separate from the upload slots. Busy, failed, over-budget or timed-out indexing returns the saved path with `indexed: false`. There is no background re-upload. Open an indexed path, select a lesson and ask a question of up to 500 characters. `POST /files/{id}/ask` takes `{"position":1,"question":"What does mass measure?"}`. The server looks up the lesson objective and single-file store through the session owner's path. It sends the objective and question to Gemini with File Search only. The answer must have a matching grounding segment covering the whole answer and a cited text chunk from that store. Missing support returns 422. LearnQuiz saves neither transcripts nor questions and answers in PostgreSQL.

**Retention.** Each learner has up to three indexed files. The database allows 100 across all learners, including pending uploads and cleanup. The cap bounds source text to 1,600 KiB plus Google's index overhead. **Remove indexed transcript** calls `POST /files/{id}/remove`. Both file routes require the session cookie and `X-LearnQuiz: 1`. Removal disables new queries and force-deletes the dedicated remote store and its document. Saved lessons remain. Losing a guest cookie also loses access to removal.

Search access expires after seven days. Google has no automatic index expiry. With a key, the server checks on startup and every minute for expired stores, deleted paths and abandoned imports (after two minutes). Failed deletions keep their slot for retry. Outages and key removal can delay remote deletion. Turning the flag off disables new indexing and querying while retaining removal and cleanup. Keep the database and the same Google project available until cleanup finishes. Google's [terms](https://ai.google.dev/gemini-api/terms) also apply to processing and retention.

**Cost.** In addition to the ordinary upload, both UTC spend limits reserve $0.016 per transcription attempt (16,384 input and 4,096 output tokens), $0.004 before creating the store and indexing once (up to 16,384 text tokens at [$0.20 per million](https://ai.google.dev/gemini-api/docs/pricing#gemini-embedding-2)), and $0.008 per answer attempt (20,480 input including retrieval and 512 output tokens). Chunks have at most 120 whitespace-delimited words without overlap and queries request one chunk. Storage and query embeddings are free. Generation retries reserve again and failures keep reservations. These are conservative estimates, subject to provider tokenization, tool usage and price changes. Deletion works even with both spend limits at zero.

## Gemini and spending

For a typed path, the Rust server sends the topic and a fixed instruction to [Gemini 3.5 Flash-Lite](https://ai.google.dev/gemini-api/docs/models/gemini-3.5-flash-lite) using the official [generateContent REST API](https://ai.google.dev/api/generate-content). The server sends the topic as user data and never adds an email, session cookie or learner ID. Keep the key exclusively in the server process environment and out of frontend variables, files and Git.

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
| `GEMINI_API_KEY` | Unset | Enable path and quiz generation and grading |
| `GEMINI_TTS_ENABLED` | `false` | Enable read aloud only with `true` and a configured key |
| `GEMINI_FILE_SEARCH` | Unset | Allow per-file opt-in to File Search with `true` |
| `GEMINI_USER_DAILY_CENTS` | 150 | Per guest or account per UTC day, in US cents |
| `GEMINI_GLOBAL_DAILY_CENTS` | 2000 | Across all learners per UTC day, in US cents |

Set either limit to zero to block requests. Every attempt reserves $0.002 for a typed topic or quiz draft, or $0.007 for a file against both limits in one database transaction before sending. Timeouts, connection failures, HTTP 429 and server errors can trigger up to two retries with exponential backoff. Failed attempts retain their reservations because the provider may have processed them. Clearing cookies creates a new guest but leaves the global limit intact.

This is a conservative application estimate. At [standard pricing](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.5-flash-lite) on 1 January 2027, an allowance of 2,048 input tokens for the fixed prompt, schema and up to 200 topic characters at $0.30 per million plus a maximum of 512 output tokens including thinking at $2.50 per million costs $0.0018944. A file request allows for 16,384 input tokens including the schema, prompt and up to ten [PDF page images](https://ai.google.dev/gemini-api/docs/document-processing#tokens-and-billing) or one photo. With the same 512 output cap this estimates $0.0061952, rounded up to $0.007 per attempt or $0.021 for three attempts. Recalculate before changing models, pricing, prompts, tools or token limits. The ledger only covers calls made through this application and database.

Each verification attempt reserves $0.003 for tokens plus five [Search queries at $0.014 each](https://ai.google.dev/gemini-api/docs/google-search?generate-content=true#pricing), ignoring free allowances. Grading reserves $0.003 per request without running another search. A two-question quiz without retries reserves $0.148 to generate and $0.006 to grade both answers. Both ledgers include additional reported queries beyond five even if they take the total over a limit. Gemini can run multiple searches and omits uncited queries from `webSearchQueries`. The API provides neither a query cap nor the full billing count, so these reservations cannot guarantee a hard cap on provider charges.

Each speech request reserves $0.011 against the same two daily limits before calling Gemini, with no automatic retries or refunds. At [standard rates from 1 January 2027](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.8-flash-lite-tts), this covers 2,000 input tokens at $1 per million and up to 750 audio tokens at $12 per million (25 tokens per second).

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
npm ci
npm run build
```

Use a disposable `TEST_DATABASE_URL`. Tests create isolated schemas for the application and the concurrent spending checks and leave them in the test database. A local REST mock exercises synthetic PDF, JPEG and PNG uploads, rejected files, unreadable content, upstream failures, spending, successful generation, malformed and truncated output, rollback, retry and access from separate guest sessions. For an explicitly paid smoke test with a server-side key already configured, run `cargo test --locked gemini::tests::live_learning_path -- --ignored`. It skips the request when the key is absent. Its spend is isolated from the application ledger. GitHub Actions uses a temporary PostgreSQL 16 service, needs no Gemini key and has no deployment step.

## Open-source dependencies

- Rust web and data layer — [laravel-rust](https://crates.io/crates/laravel-rust) 0.7.0 for Inertia pages and the bcrypt password length limit, inertia-laravel-rust, axum, tower-http, tokio, sqlx and PostgreSQL.
- Authentication and API — bcrypt, cookie, email_address, sha2, uuid, reqwest, serde, serde_json and anyhow. Tests also use tower and tokio-stream.
- Upload processing — [lopdf](https://crates.io/crates/lopdf) for PDF validation, [util-linux](https://github.com/util-linux/util-linux) for process limits, [zune-jpeg](https://crates.io/crates/zune-jpeg) for JPEG decoding, [image](https://crates.io/crates/image) for PNG decoding and test images and [base64](https://crates.io/crates/base64) for inline requests and speech responses.
- Frontend and build — @inertiajs/react, react, react-dom, @types/react, @types/react-dom, typescript, vite, tailwindcss and @tailwindcss/vite.
- CI — actions/checkout, actions/setup-node and the official postgres image.

[Cargo.lock](Cargo.lock) and [package-lock.json](package-lock.json) list exact versions and transitive dependencies.

## License

[MIT](LICENSE)
