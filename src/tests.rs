mod quiz;

use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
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
use tower::ServiceExt;

pub async fn pool() -> PgPool {
    static DATABASE: OnceCell<PgConnectOptions> = OnceCell::const_new();
    connect(&DATABASE).await
}

pub async fn budget_pool() -> PgPool {
    static BUDGET: OnceCell<PgConnectOptions> = OnceCell::const_new();
    connect(&BUDGET).await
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

async fn page(response: Response) -> AssertablePage {
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 32_768).await.unwrap();
    AssertablePage::from_body(std::str::from_utf8(&bytes).unwrap())
}

#[tokio::test]
async fn guest_registration_rotates_session_and_login_restores_account() {
    let pool = pool().await;
    let app = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
    });
    let home = send(&app, "/", "", Value::Null).await;
    let guest = cookie(&home);
    page(home)
        .await
        .component("Home")
        .equals("email", Value::Null)
        .equals("geminiAvailable", false);
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, guest.parse().unwrap());
    headers.insert("x-learnquiz", "1".parse().unwrap());
    let learner = auth::session(&pool, &headers).await.ok().unwrap().id;
    let credentials = json!({"email":"Ada@example.org","password":"testing-only"});
    let register = send(&app, "/register", &guest, credentials.clone()).await;
    assert_eq!(register.status(), StatusCode::NO_CONTENT);
    let account = cookie(&register);
    let id: Uuid = sqlx::query_scalar("SELECT id FROM learners WHERE email = 'ada@example.org'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(id, learner);
    assert_eq!(
        send(&app, "/paths", &guest, json!({"topic":"Stars"}))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    page(send(&app, "/", &account, Value::Null).await)
        .await
        .equals("email", "ada@example.org");

    let cross_site = Request::post("/logout")
        .header(header::COOKIE, &account)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(cross_site).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "/logout", &account, Value::Null).await.status(),
        StatusCode::NO_CONTENT
    );
    let fresh = send(&app, "/", &account, Value::Null).await;
    let new_guest = cookie(&fresh);
    page(fresh).await.equals("email", Value::Null);
    let wrong = json!({"email":"ada@example.org","password":"incorrect-test"});
    assert_eq!(
        send(&app, "/login", &new_guest, wrong).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let login = send(&app, "/login", &new_guest, credentials).await;
    assert_eq!(login.status(), StatusCode::NO_CONTENT);
    page(send(&app, "/", &cookie(&login), Value::Null).await)
        .await
        .equals("email", "ada@example.org");
}

#[tokio::test]
async fn login_throttle_survives_a_new_guest_session() {
    let pool = pool().await;
    let app = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
    });
    let guest = cookie(&send(&app, "/", "", Value::Null).await);
    let account = json!({"email":"Grace@example.org","password":"testing-only"});
    assert_eq!(
        send(&app, "/register", &guest, account.clone())
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let guest = cookie(&send(&app, "/", "", Value::Null).await);
    for _ in 0..5 {
        let wrong = json!({"email":"grace@example.org","password":"incorrect-test"});
        assert_eq!(
            send(&app, "/login", &guest, wrong).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let fresh = cookie(&send(&app, "/", "", Value::Null).await);
    assert_eq!(
        send(&app, "/login", &fresh, account.clone()).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    sqlx::query("UPDATE auth_limits SET expires_at = now() WHERE scope = (SELECT id::text FROM learners WHERE email = 'grace@example.org')")
        .execute(&pool).await.unwrap();
    assert_eq!(
        send(&app, "/login", &fresh, account).await.status(),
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
    }}]}))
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
    accepts: fn(&Value) -> bool,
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
    (Gemini::mock(pool.clone(), endpoint), calls)
}

#[tokio::test]
async fn guest_reopens_each_generation_in_order_and_other_guests_cannot() {
    let pool = pool().await;
    let (gemini, _) = mock_gemini(&pool, vec![valid_path(), valid_path()]).await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
    });
    let guest = cookie(&send(&app, "/", "", Value::Null).await);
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
        gemini: Gemini::new(pool, None).unwrap(),
    });
    page(send(&offline, "/", &guest, Value::Null).await)
        .await
        .equals(
            "paths",
            json!([{"id":ids[1],"topic":"Gravity"},{"id":ids[0],"topic":"Gravity"}]),
        );
    let home = send(&offline, "/", "", Value::Null).await;
    let other = cookie(&home);
    page(home).await.has_count("paths", 0);
    for id in ids {
        let url = format!("/paths/{id}");
        page(send(&offline, &url, &guest, Value::Null).await)
            .await
            .equals(
                "path",
                json!({"id":id,"topic":"Gravity","lessons":lessons()}),
            );
        assert_eq!(
            send(&offline, &url, &other, Value::Null).await.status(),
            StatusCode::NOT_FOUND
        );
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
    let app = router(App { pool, gemini });
    let guest = cookie(&send(&app, "/", "", Value::Null).await);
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
    });
    let home = send(&app, "/", "", Value::Null).await;
    let guest = cookie(&home);
    page(home).await.equals("nextReview", Value::Null);
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, guest.parse().unwrap());
    let (learner, _, _) = auth::visit(&db, &headers).await.ok().unwrap();
    let (other, _, _) = auth::visit(&db, &HeaderMap::new()).await.ok().unwrap();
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
