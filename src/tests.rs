use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use laravel::inertia::AssertablePage;
use serde_json::Value;
use sqlx::postgres::PgConnectOptions;
use tokio::sync::OnceCell;
use tower::ServiceExt;
use uuid::Uuid;

pub async fn pool() -> PgPool {
    static DATABASE: OnceCell<PgConnectOptions> = OnceCell::const_new();
    let options = DATABASE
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
    let request = if path == "/" {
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
        send(&app, "/preview", &guest, json!({"topic":"Stars"}))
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
