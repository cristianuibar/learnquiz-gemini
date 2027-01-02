mod file_search;
mod quiz;

use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageFormat;
use laravel::inertia::AssertablePage;
use serde_json::Value;
use sqlx::postgres::PgConnectOptions;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::OnceCell;
use tokio_stream::StreamExt;
use tower::ServiceExt;

#[test]
fn bind_addr_defaults_to_loopback_and_accepts_an_override() {
    assert_eq!(bind_addr(None).unwrap().to_string(), "127.0.0.1:8000");
    assert_eq!(
        bind_addr(Some("0.0.0.0:8000")).unwrap().to_string(),
        "0.0.0.0:8000"
    );
    assert!(bind_addr(Some("not-an-address")).is_err());
}

#[tokio::test]
async fn assets_revalidate_and_html_uses_the_build_version() {
    let pool = pool().await;
    let app = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool, None).unwrap(),
        demo: false,
    });
    let name = format!("cache-test-{}.css", Uuid::new_v4());
    let path = std::path::Path::new("public/assets").join(&name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "body{}").unwrap();
    let asset = app
        .clone()
        .oneshot(
            Request::get(format!("/assets/{name}?v=old"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(asset.headers()[header::CACHE_CONTROL], "no-cache");
    std::fs::remove_file(path).unwrap();
    let missing = app
        .clone()
        .oneshot(
            Request::get("/assets/definitely-missing.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(missing.headers()[header::CACHE_CONTROL], "no-cache");

    let home = send(&app, "/", "", Value::Null).await;
    assert_eq!(home.status(), StatusCode::OK);
    let bytes = to_bytes(home.into_body(), 32_768).await.unwrap();
    let html = std::str::from_utf8(&bytes).unwrap();
    assert!(
        html.contains(&format!(r#"href="/assets/app.css?v={BUILD_ID}""#)),
        "{html}"
    );
    assert!(
        html.contains(&format!(r#"src="/assets/app.js?v={BUILD_ID}""#)),
        "{html}"
    );
}

pub async fn pool() -> PgPool {
    static DATABASE: OnceCell<PgConnectOptions> = OnceCell::const_new();
    connect(&DATABASE).await
}

pub async fn isolated_pool() -> PgPool {
    connect(&OnceCell::new()).await
}

async fn connect(database: &OnceCell<PgConnectOptions>) -> PgPool {
    let options = database
        .get_or_init(|| async {
            let options: PgConnectOptions = std::env::var("TEST_DATABASE_URL")
                .expect("Set TEST_DATABASE_URL to a disposable database")
                .parse()
                .unwrap();
            let db = PgPool::connect_with(options.clone()).await.unwrap();
            let schema = format!("test_{}", Uuid::new_v4().simple());
            sqlx::query(&format!("CREATE SCHEMA {schema}"))
                .execute(&db)
                .await
                .unwrap();
            let options = options.options([("search_path", schema)]);
            let pool = PgPool::connect_with(options.clone()).await.unwrap();
            sqlx::migrate!().run(&pool).await.unwrap();
            options
        })
        .await;
    PgPool::connect_with(options.clone()).await.unwrap()
}

async fn send(app: &Router, path: &str, cookie: &str, data: Value) -> Response {
    let request = if path == "/" || path.starts_with("/paths/") {
        Request::get(path)
    } else {
        Request::post(path)
            .header("x-learnquiz", "1")
            .header(header::CONTENT_TYPE, "application/json")
    };
    app.clone()
        .oneshot(
            request
                .header(header::COOKIE, cookie)
                .body(Body::from(data.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}

fn cookie(response: &Response) -> String {
    response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn read(response: Response, status: StatusCode) -> Value {
    assert_eq!(response.status(), status);
    serde_json::from_slice(&to_bytes(response.into_body(), 32_768).await.unwrap()).unwrap()
}

async fn page(response: Response) -> AssertablePage {
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 32_768).await.unwrap();
    AssertablePage::from_body(std::str::from_utf8(&bytes).unwrap())
}

#[tokio::test]
async fn live_visits_and_removed_signup_do_not_create_accounts_or_sessions() {
    let pool = connect(&OnceCell::new()).await;
    let (gemini, calls) = mock_gemini(&pool, vec![]).await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    for path in ["/".to_owned(), format!("/paths/{}", Uuid::new_v4())] {
        let home = send(&app, &path, "", Value::Null).await;
        assert!(!home.headers().contains_key(header::SET_COOKIE));
        page(home)
            .await
            .component("Home")
            .equals("email", Value::Null)
            .equals("path", Value::Null)
            .equals("nextReview", Value::Null)
            .equals("reviewAt", Value::Null)
            .equals("demo", false)
            .equals("geminiAvailable", false)
            .has_count("paths", 0);
    }
    let credentials = json!({"email":"ada@example.org","password":"testing-only"});
    let registration = send(&app, "/register", "", credentials).await;
    assert_eq!(registration.status(), StatusCode::NOT_FOUND);
    assert!(!registration.headers().contains_key(header::SET_COOKIE));
    let counts: (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM learners), (SELECT count(*) FROM sessions)")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(counts, (0, 0));

    let demo = demo::router(pool.clone()).await.unwrap();
    let guest = cookie(&send(&demo, "/", "", Value::Null).await);
    let legacy = guest.replacen("__Host-learnquiz-demo=", "__Host-learnquiz=", 1);
    let home = send(&app, "/", &legacy, Value::Null).await;
    assert!(!home.headers().contains_key(header::SET_COOKIE));
    page(home)
        .await
        .equals("email", Value::Null)
        .has_count("paths", 0);
    let id = Uuid::new_v4();
    for session in ["", legacy.as_str()] {
        let paths = [
            ("/paths".to_owned(), json!({"topic":"Stars"})),
            (format!("/quizzes/{id}/1"), json!({})),
            (format!("/questions/{id}/answer"), json!({"answer":"rain"})),
            (format!("/questions/{id}/speech"), json!({})),
            (
                format!("/files/{id}/ask"),
                json!({"position":1,"question":"What is gravity?"}),
            ),
            (format!("/files/{id}/remove"), json!({})),
        ];
        for (path, data) in paths {
            assert_eq!(
                send(&app, &path, session, data).await.status(),
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
        let resume = Request::get(format!("/questions/{id}"))
            .header("x-learnquiz", "1")
            .header(header::COOKIE, session)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(resume).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let document = upload(session, photo(ImageFormat::Png));
        assert_eq!(
            app.clone().oneshot(document).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

const TEST_PASSWORD: &str = "testing-only";
static LOGIN_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[test]
fn read_password_rejects_embedded_line_breaks() {
    assert_eq!(
        auth::read_password(&b"testing-only\n"[..]).unwrap(),
        (TEST_PASSWORD.to_owned(), false)
    );
    for input in ["testing\n-only\n", "testing\r-only\r\n", "testing-only\n\n"] {
        assert_eq!(
            auth::read_password(input.as_bytes())
                .unwrap_err()
                .to_string(),
            "Password must not contain line breaks."
        );
    }
}

async fn invited_session(app: &Router, pool: &PgPool, email: &str) -> String {
    auth::create_user(pool, email, TEST_PASSWORD).await.unwrap();
    let _guard = LOGIN_TEST_LOCK.lock().await;
    let login = send(
        app,
        "/login",
        "",
        json!({"email":email,"password":TEST_PASSWORD}),
    )
    .await;
    assert_eq!(login.status(), StatusCode::NO_CONTENT);
    cookie(&login)
}

async fn learner_id(pool: &PgPool, email: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM learners WHERE email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn fresh_session(app: &Router, pool: &PgPool) -> (String, Uuid) {
    let email = format!("{}@example.org", Uuid::new_v4());
    let session = invited_session(app, pool, &email).await;
    (session, learner_id(pool, &email).await)
}

#[tokio::test]
async fn admin_created_users_can_log_in_rotate_the_session_and_log_out() {
    let pool = connect(&OnceCell::new()).await;
    let app = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
        demo: false,
    });
    let email = "ada@example.org";
    let (password, generated) = auth::read_password(&b"testing-only\r\n"[..]).unwrap();
    assert_eq!(password, TEST_PASSWORD);
    assert!(!generated);
    auth::create_user(&pool, " Ada@example.org ", &password)
        .await
        .unwrap();
    assert_eq!(
        auth::create_user(&pool, "ADA@example.org", &password)
            .await
            .unwrap_err()
            .to_string(),
        "An account with that email already exists."
    );
    assert!(
        auth::create_user(&pool, "not-an-email", &password)
            .await
            .is_err()
    );
    assert!(
        auth::create_user(&pool, "short@example.org", "short")
            .await
            .is_err()
    );
    let credentials = json!({"email":email,"password":password});
    let cross_site = Request::post("/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(credentials.to_string()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(cross_site).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let _guard = LOGIN_TEST_LOCK.lock().await;
    let wrong = json!({"email":email,"password":"incorrect-test"});
    assert_eq!(
        send(&app, "/login", "", wrong).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let login = send(&app, "/login", "", credentials.clone()).await;
    assert_eq!(login.status(), StatusCode::NO_CONTENT);
    let account = cookie(&login);
    page(send(&app, "/", &account, Value::Null).await)
        .await
        .equals("email", email);

    let login = send(&app, "/login", &account, credentials.clone()).await;
    assert_eq!(login.status(), StatusCode::NO_CONTENT);
    let rotated = cookie(&login);
    assert_ne!(rotated, account);
    assert_eq!(
        send(&app, "/paths", &account, json!({"topic":"Stars"}))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let cross_site = Request::post("/logout")
        .header(header::COOKIE, &rotated)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(cross_site).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let logout = send(&app, "/logout", &rotated, Value::Null).await;
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);
    assert!(
        logout.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    let home = send(&app, "/", &rotated, Value::Null).await;
    assert!(!home.headers().contains_key(header::SET_COOKIE));
    page(home).await.equals("email", Value::Null);

    let mut active = Vec::new();
    for _ in 0..2 {
        let login = send(&app, "/login", "", credentials.clone()).await;
        assert_eq!(login.status(), StatusCode::NO_CONTENT);
        active.push(cookie(&login));
    }
    auth::set_password(&pool, email, "replacement-password")
        .await
        .unwrap();
    for session in active {
        assert_eq!(
            send(&app, "/paths", &session, json!({"topic":"Stars"}))
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        auth::set_password(&pool, "unknown@example.org", "replacement-password")
            .await
            .unwrap_err()
            .to_string(),
        "No account found with that email."
    );
    assert_eq!(
        send(&app, "/login", "", credentials).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let login = send(
        &app,
        "/login",
        "",
        json!({"email":email,"password":"replacement-password"}),
    )
    .await;
    assert_eq!(login.status(), StatusCode::NO_CONTENT);
    page(send(&app, "/", &cookie(&login), Value::Null).await)
        .await
        .equals("email", email);
    let (generated_password, generated) = auth::read_password(std::io::empty()).unwrap();
    assert!(generated);
    assert_eq!(generated_password.len(), 43);
    let generated_email = "generated@example.org";
    auth::create_user(&pool, generated_email, &generated_password)
        .await
        .unwrap();
    let login = send(
        &app,
        "/login",
        "",
        json!({"email":generated_email,"password":generated_password}),
    )
    .await;
    assert_eq!(login.status(), StatusCode::NO_CONTENT);
    page(send(&app, "/", &cookie(&login), Value::Null).await)
        .await
        .equals("email", generated_email);
}

#[tokio::test]
async fn login_throttles_globally_and_per_account_without_a_session() {
    let pool = connect(&OnceCell::new()).await;
    let app = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
        demo: false,
    });
    let email = "grace@example.org";
    auth::create_user(&pool, email, TEST_PASSWORD)
        .await
        .unwrap();
    let _guard = LOGIN_TEST_LOCK.lock().await;
    let account = json!({"email":email,"password":TEST_PASSWORD});
    for _ in 0..5 {
        let wrong = json!({"email":email,"password":"incorrect-test"});
        assert_eq!(
            send(&app, "/login", "", wrong).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        send(&app, "/login", "", account.clone()).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    sqlx::query("UPDATE auth_limits SET expires_at = now() WHERE scope = $1")
        .bind(learner_id(&pool, email).await.to_string())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        send(&app, "/login", "", account.clone()).await.status(),
        StatusCode::NO_CONTENT
    );
    let limits: Vec<String> = sqlx::query_scalar("SELECT scope FROM auth_limits")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(limits, ["global"]);
    for _ in 7..60 {
        let unknown = json!({"email":"unknown@example.org","password":TEST_PASSWORD});
        assert_eq!(
            send(&app, "/login", "", unknown).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        send(&app, "/login", "", account.clone()).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    sqlx::query("UPDATE auth_limits SET expires_at = now() WHERE scope = 'global'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        send(&app, "/login", "", account).await.status(),
        StatusCode::NO_CONTENT
    );
}

fn lessons() -> Value {
    json!([
        {"title":"Mass","objective":"Compare the masses of two objects."},
        {"title":"Gravity","objective":"Predict the direction of attraction between two masses."},
        {"title":"Weight","objective":"Calculate the weight of a 2 kg object on Earth."}
    ])
}

fn candidate(reason: &str, text: String) -> Response {
    Json(json!({"candidates":[{"finishReason":reason,"content":{
        "role":"model","parts":[{"text":text}]
    }}],"usageMetadata":{
        "promptTokenCount":100,
        "candidatesTokenCount":50,
        "totalTokenCount":150,
        "promptTokensDetails":[{"modality":"TEXT","tokenCount":100}],
        "serviceTier":"standard"
    }}))
    .into_response()
}

pub fn valid_path() -> Response {
    candidate("STOP", json!({"lessons": lessons()}).to_string())
}

pub async fn mock_gemini(pool: &PgPool, responses: Vec<Response>) -> (Gemini, Arc<AtomicUsize>) {
    mock_server(pool, responses, |body| {
        let config = &body["generationConfig"];
        let schema = &config["responseJsonSchema"];
        config["responseMimeType"] == "application/json"
            && config["maxOutputTokens"] == 512
            && schema["type"] == "object"
            && schema["properties"]["lessons"]["type"] == "array"
            && body["contents"][0]["parts"][0]["text"] == "Gravity"
    })
    .await
}

async fn mock_server(
    pool: &PgPool,
    responses: Vec<Response>,
    accepts: impl Fn(&Value) -> bool + Clone + Send + Sync + 'static,
) -> (Gemini, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let responses = Arc::new(Mutex::new(VecDeque::from(responses)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    let mock = Router::new().route(
        "/",
        post(
            move |headers: HeaderMap, Json(body): Json<Value>| async move {
                counter.fetch_add(1, Ordering::SeqCst);
                if headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()) != Some("fixture")
                    || !accepts(&body)
                {
                    return StatusCode::BAD_REQUEST.into_response();
                }
                responses.lock().unwrap().pop_front().unwrap()
            },
        ),
    );
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    (Gemini::mock(pool.clone(), endpoint).unwrap(), calls)
}

async fn assert_private_path(
    app: &Router,
    guest: &str,
    other: &str,
    id: &str,
    from_document: bool,
) {
    let url = format!("/paths/{id}");
    page(send(app, &url, guest, Value::Null).await)
        .await
        .equals(
            "path",
            json!({"id":id,"topic":"Gravity","fromDocument":from_document,"lessons":lessons()}),
        );
    assert_eq!(
        send(app, &url, other, Value::Null).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn owner_reopens_each_generation_in_order_and_other_users_cannot() {
    let pool = pool().await;
    let (gemini, _) = mock_gemini(&pool, vec![valid_path(), valid_path()]).await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    let (guest, _) = fresh_session(&app, &pool).await;
    let mut ids = Vec::new();
    for _ in 0..2 {
        let response = send(&app, "/paths", &guest, json!({"topic":" Gravity "})).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        let data: Value = serde_json::from_slice(&body).unwrap();
        ids.push(data["id"].as_str().unwrap().to_owned());
    }
    assert_ne!(ids[0], ids[1]);
    let offline = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
        demo: false,
    });
    page(send(&offline, "/", &guest, Value::Null).await)
        .await
        .equals(
            "paths",
            json!([{"id":ids[1],"topic":"Gravity"},{"id":ids[0],"topic":"Gravity"}]),
        );
    let (other, _) = fresh_session(&offline, &pool).await;
    let home = send(&offline, "/", &other, Value::Null).await;
    page(home).await.has_count("paths", 0);
    for id in ids {
        assert_private_path(&offline, &guest, &other, &id, false).await;
    }
}

#[tokio::test]
async fn failed_generations_leave_no_partial_path_and_allow_retry() {
    let pool = pool().await;
    let mut malformed = lessons();
    malformed[2]["objective"] = json!("  ");
    let mut interrupted = lessons();
    interrupted[1]["title"] = json!("Fail this insert");
    sqlx::query(
        "ALTER TABLE lessons ADD CONSTRAINT reject_fixture CHECK (title <> 'Fail this insert')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let valid = json!({"lessons":lessons()}).to_string();
    let (gemini, _) = mock_gemini(
        &pool,
        vec![
            candidate("STOP", "{".into()),
            candidate("STOP", json!({"lessons":malformed}).to_string()),
            candidate("MAX_TOKENS", valid.clone()),
            candidate("STOP", json!({"lessons":interrupted}).to_string()),
            candidate("STOP", valid),
        ],
    )
    .await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    let (guest, _) = fresh_session(&app, &pool).await;
    for expected in [
        StatusCode::BAD_GATEWAY,
        StatusCode::BAD_GATEWAY,
        StatusCode::BAD_GATEWAY,
        StatusCode::SERVICE_UNAVAILABLE,
    ] {
        let response = send(&app, "/paths", &guest, json!({"topic":"Gravity"})).await;
        assert_eq!(response.status(), expected);
        page(send(&app, "/", &guest, Value::Null).await)
            .await
            .has_count("paths", 0);
    }
    assert_eq!(
        send(&app, "/paths", &guest, json!({"topic":"Gravity"}))
            .await
            .status(),
        StatusCode::CREATED
    );
    page(send(&app, "/", &guest, Value::Null).await)
        .await
        .has_count("paths", 1);
}

async fn review_question(pool: &PgPool, prompt: &str) -> Uuid {
    sqlx::query_scalar("INSERT INTO review_questions VALUES (gen_random_uuid(), $1) RETURNING id")
        .bind(prompt)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn attempt(pool: &PgPool, id: Uuid, learner: Uuid, question: Uuid, grade: &str, at: &str) {
    sqlx::query(
        "INSERT INTO review_attempts (id, learner_id, question_id, grade, attempted_at)
         VALUES ($1, $2, $3, $4, $5::text::timestamptz) ON CONFLICT (id) DO NOTHING",
    )
    .bind(id)
    .bind(learner)
    .bind(question)
    .bind(grade)
    .bind(at)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn reviews_follow_recall_and_ignore_retried_attempts() {
    let db = pool().await;
    let learner: Uuid = sqlx::query_scalar("INSERT INTO learners DEFAULT VALUES RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    let question = review_question(&db, "What is mass?").await;
    let first = Uuid::new_v4();
    let submit = || {
        attempt(
            &db,
            first,
            learner,
            question,
            "correct",
            "2027-01-01 12:00Z",
        )
    };
    tokio::join!(submit(), submit());
    for (grade, at, interval, repetitions, ease) in [
        ("correct", "2027-01-02 12:00Z", 6, 2, 270),
        ("correct", "2027-01-08 12:00Z", 16, 3, 280),
        ("partial", "2027-01-24 12:00Z", 1, 0, 248),
        ("correct", "2027-01-25 12:00Z", 1, 1, 258),
        ("incorrect", "2027-01-26 12:00Z", 1, 0, 178),
        ("incorrect", "2027-01-27 12:00Z", 1, 0, 130),
    ] {
        attempt(&db, Uuid::new_v4(), learner, question, grade, at).await;
        submit().await;
        let stored: (i32, i32, i32, bool) = sqlx::query_as(
            "SELECT interval_days, repetitions, (ease * 100)::int,
                    due_at = $3::text::timestamptz + interval_days * interval '24 hours'
             FROM review_schedules WHERE learner_id = $1 AND question_id = $2",
        )
        .bind(learner)
        .bind(question)
        .bind(at)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(stored, (interval, repetitions, ease, true));
    }
}

#[tokio::test]
async fn review_queue_is_due_first_at_the_boundary_and_private_across_refreshes() {
    let db = pool().await;
    let app = router(App {
        pool: db.clone(),
        gemini: Gemini::new(db.clone(), None).unwrap(),
        demo: false,
    });
    let (guest, learner) = fresh_session(&app, &db).await;
    let (_, other) = fresh_session(&app, &db).await;
    let home = send(&app, "/", &guest, Value::Null).await;
    page(home).await.equals("nextReview", Value::Null);
    let first = review_question(&db, "What is gravity?").await;
    let second = review_question(&db, "What is weight?").await;
    for (owner, question, at) in [
        (other, second, "2000-01-01 00:00Z"),
        (learner, second, "2000-01-03 00:00Z"),
        (learner, first, "2000-01-02 00:00Z"),
    ] {
        attempt(&db, Uuid::new_v4(), owner, question, "incorrect", at).await;
    }

    let reopened = pool().await;
    for (at, expected) in [
        ("2000-01-02 23:59:59.999999Z", vec![]),
        ("2000-01-03 00:00Z", vec![first]),
        ("2000-01-04 00:00Z", vec![first, second]),
    ] {
        let due: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM due_reviews($1, $2::text::timestamptz)")
                .bind(learner)
                .bind(at)
                .fetch_all(&reopened)
                .await
                .unwrap();
        assert_eq!(due, expected);
    }
    for _ in 0..2 {
        page(send(&app, "/", &guest, Value::Null).await)
            .await
            .equals(
                "nextReview",
                json!({"id":first, "prompt":"What is gravity?"}),
            );
    }
}

fn photo(format: ImageFormat) -> Vec<u8> {
    let mut output = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(128, 128, |x, y| {
        image::Rgb([(x * y) as u8, x as u8, y as u8])
    })
    .write_to(&mut output, format)
    .unwrap();
    output.into_inner()
}

fn pdf(count: i32) -> Vec<u8> {
    use lopdf::{Document, Object, dictionary};

    let mut doc = Document::with_version("1.5");
    doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    let pages = doc.new_object_id();
    let kids: Vec<Object> = (0..count)
        .map(|_| {
            doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages})
                .into()
        })
        .collect();
    doc.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages", "Count" => count, "Kids" => kids,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! {}
        }
        .into(),
    );
    let root = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    let xref = bytes.windows(5).position(|w| w == b"xref\n").unwrap();
    let table = std::str::from_utf8(&bytes[xref..])
        .unwrap()
        .replace(" \n", "\n");
    bytes.truncate(xref);
    bytes.extend_from_slice(table.as_bytes());
    bytes
}

fn upload(guest: &str, data: Vec<u8>) -> Request<Body> {
    Request::post("/paths/document")
        .header(header::COOKIE, guest)
        .header("x-learnquiz", "1")
        .header(header::CONTENT_TYPE, "application/pdf")
        .body(Body::from(data))
        .unwrap()
}

async fn document_server(
    pool: &PgPool,
    exchanges: Vec<(Value, Response)>,
) -> (Gemini, Arc<AtomicUsize>) {
    let (parts, responses): (VecDeque<_>, _) = exchanges.into_iter().unzip();
    let parts = Arc::new(Mutex::new(parts));
    mock_server(pool, responses, move |body| {
        let config = &body["generationConfig"];
        let schema = &config["responseJsonSchema"];
        body.get("tools").is_none()
            && config["responseMimeType"] == "application/json"
            && config["maxOutputTokens"] == 512
            && schema["properties"]["lessons"]["type"] == "array"
            && schema["properties"]["topic"]["type"] == "string"
            && schema["required"]
                .as_array()
                .is_some_and(|fields| fields.contains(&json!("topic")))
            && parts.lock().unwrap().pop_front().as_ref() == body["contents"][0]["parts"].get(0)
    })
    .await
}

fn inline(mime: &str, bytes: &[u8]) -> Value {
    json!({"inlineData":{"mimeType":mime,"data":STANDARD.encode(bytes)}})
}

#[tokio::test]
async fn documents_create_private_paths_from_detected_file_content() {
    let pool = pool().await;
    let files = [
        ("image/jpeg", photo(ImageFormat::Jpeg)),
        ("image/png", photo(ImageFormat::Png)),
        ("application/pdf", pdf(10)),
    ];
    let path = json!({"topic":"Gravity","lessons":lessons()});
    let exchanges = files
        .iter()
        .map(|(mime, bytes)| (inline(mime, bytes), candidate("STOP", path.to_string())))
        .collect();
    let (gemini, calls) = document_server(&pool, exchanges).await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    let (guest, _) = fresh_session(&app, &pool).await;
    let (other, _) = fresh_session(&app, &pool).await;
    for (mime, mut bytes) in files {
        if mime == "image/jpeg" {
            bytes.extend_from_slice(b"private phone trailer");
        }
        let response = app.clone().oneshot(upload(&guest, bytes)).await.unwrap();
        assert_eq!(response.status(), StatusCode::CREATED, "{mime}");
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        let data: Value = serde_json::from_slice(&bytes).unwrap();
        let id = data["id"].as_str().unwrap();
        assert_private_path(&app, &guest, &other, id, true).await;
        let quiz = send(&app, &format!("/quizzes/{id}/1"), &guest, json!({})).await;
        assert_eq!(quiz.status(), StatusCode::NOT_FOUND);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn invalid_uploads_are_refused_before_sending_any_data() {
    let pool = pool().await;
    let (gemini, calls) = mock_gemini(&pool, vec![]).await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    let (guest, _) = fresh_session(&app, &pool).await;
    let mut stalled = upload(&guest, vec![]);
    *stalled.body_mut() = Body::from_stream(tokio_stream::once(()).then(|_| async {
        tokio::time::pause();
        tokio::time::sleep(std::time::Duration::from_secs(31)).await;
        Ok::<_, std::io::Error>("incomplete")
    }));
    let response = app.clone().oneshot(stalled).await.unwrap();
    tokio::time::resume();
    assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
    let mut cross_site = upload(&guest, pdf(1));
    cross_site.headers_mut().remove("x-learnquiz");
    let mut corrupt = photo(ImageFormat::Png);
    corrupt.drain(40..80);
    let mut oversized = pdf(1);
    oversized.resize(5 * 1024 * 1024 + 1, 0);
    for (request, expected) in [
        (cross_site, StatusCode::FORBIDDEN),
        (upload("", pdf(1)), StatusCode::UNAUTHORIZED),
        (
            upload(&guest, b"plain text".to_vec()),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (upload(&guest, corrupt), StatusCode::UNPROCESSABLE_ENTITY),
        (
            upload(&guest, b"%PDF-1.7 corrupt".to_vec()),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (upload(&guest, pdf(11)), StatusCode::UNPROCESSABLE_ENTITY),
        (upload(&guest, oversized), StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    page(send(&app, "/", &guest, Value::Null).await)
        .await
        .has_count("paths", 0);
}

#[tokio::test]
async fn failed_documents_reserve_only_billable_responses_without_saving_a_path() {
    let pool = pool().await;
    let bytes = photo(ImageFormat::Png);
    let exchanges = [
        StatusCode::SERVICE_UNAVAILABLE.into_response(),
        StatusCode::TOO_MANY_REQUESTS.into_response(),
        StatusCode::SERVICE_UNAVAILABLE.into_response(),
        candidate("STOP", json!({"topic":"","lessons":[]}).to_string()),
    ]
    .into_iter()
    .map(|response| (inline("image/png", &bytes), response))
    .collect();
    let (gemini, calls) = document_server(&pool, exchanges).await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    let (guest, learner) = fresh_session(&app, &pool).await;
    let request = upload(&guest, bytes.clone());
    for (request, expected, attempts, spent) in [
        (request, StatusCode::TOO_MANY_REQUESTS, 2, 0),
        (
            upload(&guest, bytes),
            StatusCode::UNPROCESSABLE_ENTITY,
            4,
            155,
        ),
    ] {
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
        assert_eq!(calls.load(Ordering::SeqCst), attempts);
        let reserved: Option<i64> = sqlx::query_scalar(
            "SELECT sum(reserved_micros)::bigint FROM gemini_spend WHERE scope = $1",
        )
        .bind(learner.to_string())
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(reserved.unwrap_or(0), spent);
        page(send(&app, "/", &guest, Value::Null).await)
            .await
            .has_count("paths", 0);
    }
}

#[tokio::test]
async fn slow_gemini_requests_keep_their_upload_slots() {
    let pool = pool().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gemini = Gemini::mock(
        pool.clone(),
        format!("http://{}/", listener.local_addr().unwrap()),
    )
    .unwrap();
    let app = router(App {
        pool: pool.clone(),
        gemini,
        demo: false,
    });
    let (guest, _) = fresh_session(&app, &pool).await;
    let mut requests = tokio::task::JoinSet::new();
    let mut connections = Vec::new();
    for _ in 0..3 {
        requests.spawn(app.clone().oneshot(upload(&guest, photo(ImageFormat::Png))));
        let (connection, _) =
            tokio::time::timeout(std::time::Duration::from_secs(3), listener.accept())
                .await
                .unwrap()
                .unwrap();
        connections.push(connection);
    }
    let next = app.oneshot(upload(&guest, vec![])).await.unwrap();
    assert_eq!(next.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn demo_reset_is_private_and_the_demo_keeps_the_correction_and_schedule() {
    let pool = pool().await;
    let live = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
        demo: false,
    });
    let app = demo::router(pool.clone()).await.unwrap();
    let home = send(&app, "/", "", Value::Null).await;
    let mut guest = cookie(&home);
    assert!(guest.starts_with("__Host-learnquiz-demo="));
    page(home)
        .await
        .equals("demo", true)
        .equals("email", Value::Null);
    let mut prompts = Vec::new();
    for run in 0..2 {
        let path = read(
            send(&app, "/paths", &guest, json!({"topic":"The water cycle"})).await,
            StatusCode::CREATED,
        )
        .await;
        let start = format!("/quizzes/{}/1", path["id"].as_str().unwrap());
        let question = read(
            send(&app, &start, &guest, json!({})).await,
            StatusCode::CREATED,
        )
        .await;
        prompts.push(question["prompt"].clone());
        let answer = format!("/questions/{}/answer", question["id"].as_str().unwrap());
        let submit = |cookie| send(&app, &answer, cookie, json!({"answer":"rain"}));
        assert_eq!(submit(&guest).await.status(), StatusCode::OK);
        let reset = "/demo/reset";
        assert_eq!(
            send(&live, reset, &guest, json!({})).await.status(),
            StatusCode::NOT_FOUND
        );
        if run == 0 {
            assert_eq!(
                send(&app, reset, &guest, json!({})).await.status(),
                StatusCode::NO_CONTENT
            );
            assert_eq!(submit(&guest).await.status(), StatusCode::UNAUTHORIZED);
            let fresh = send(&app, "/", &guest, Value::Null).await;
            guest = cookie(&fresh);
            page(fresh)
                .await
                .has_count("paths", 0)
                .equals("nextReview", Value::Null);
        } else {
            let (account, _) = fresh_session(&app, &pool).await;
            assert_eq!(
                send(&app, reset, &account, json!({})).await.status(),
                StatusCode::FORBIDDEN
            );
            let other = cookie(&send(&app, "/", "", Value::Null).await);
            assert_eq!(
                send(&app, reset, &other, json!({})).await.status(),
                StatusCode::NO_CONTENT
            );
            let home = page(send(&app, "/", &guest, Value::Null).await).await;
            assert!(home.page().props["reviewAt"].is_number());
            home.has_count("paths", 1).equals("nextReview", question);
            let result = read(submit(&guest).await, StatusCode::OK).await;
            assert_eq!(result["grade"], "incorrect");
            assert_eq!(result["answer"], "evaporation");
        }
    }
    assert_eq!(prompts[0], prompts[1]);
}
