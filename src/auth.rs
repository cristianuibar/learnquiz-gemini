use crate::{App, Failure};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cookie::Cookie;
use email_address::{EmailAddress, Options};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use std::io::Read;
use tokio::sync::Semaphore;
use uuid::Uuid;

fn cookie_name(demo: bool) -> &'static str {
    if demo {
        "__Host-learnquiz-demo"
    } else {
        "__Host-learnquiz"
    }
}

fn expired(demo: bool) -> Failure {
    Failure(
        StatusCode::UNAUTHORIZED,
        if demo {
            "Refresh the page to start a new session."
        } else {
            "Log in to continue."
        },
    )
}
const BUSY: Failure = Failure(
    StatusCode::TOO_MANY_REQUESTS,
    "Please try again in a moment.",
);
static HASH_SLOTS: Semaphore = Semaphore::const_new(4);

pub struct Session {
    pub id: Uuid,
    email: Option<String>,
    hash: Vec<u8>,
}

fn token_hash(headers: &HeaderMap, demo: bool) -> Option<Vec<u8>> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(Cookie::split_parse)
        .flatten()
        .find(|cookie| cookie.name() == cookie_name(demo))
        .and_then(|cookie| Uuid::parse_str(cookie.value()).ok())
        .map(|token| Sha256::digest(token.as_bytes()).to_vec())
}

async fn lookup(
    pool: &PgPool,
    headers: &HeaderMap,
    demo: bool,
) -> Result<Option<Session>, Failure> {
    let Some(hash) = token_hash(headers, demo) else {
        return Ok(None);
    };
    let row = sqlx::query_as::<_, (Uuid, Option<String>)>(
        "SELECT id, email FROM sessions JOIN learners ON learner_id = id
         WHERE token_hash = $1 AND expires_at > now() AND ($2 OR email IS NOT NULL)",
    )
    .bind(&hash)
    .bind(demo)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(id, email)| Session { id, email, hash }))
}

fn check_header(headers: &HeaderMap) -> Result<(), Failure> {
    if !headers.get("x-learnquiz").is_some_and(|v| v == "1") {
        return Err(Failure(StatusCode::FORBIDDEN, "Request refused."));
    }
    Ok(())
}

pub async fn session(app: &App, headers: &HeaderMap) -> Result<Session, Failure> {
    check_header(headers)?;
    lookup(&app.pool, headers, app.demo)
        .await?
        .ok_or_else(|| expired(app.demo))
}

fn cookie(token: &str, seconds: u32, demo: bool) -> HeaderValue {
    format!(
        "{}={token}; Path=/; Max-Age={seconds}; HttpOnly; Secure; SameSite=Lax",
        cookie_name(demo)
    )
    .parse()
    .unwrap()
}

async fn issue(db: &mut PgConnection, id: Uuid, demo: bool) -> Result<HeaderValue, Failure> {
    let token = Uuid::new_v4();
    sqlx::query("INSERT INTO sessions (token_hash, learner_id) VALUES ($1, $2)")
        .bind(Sha256::digest(token.as_bytes()).to_vec())
        .bind(id)
        .execute(db)
        .await?;
    Ok(cookie(&token.to_string(), 30 * 86400, demo))
}

pub struct Visit {
    pub id: Uuid,
    pub email: Option<String>,
    pub cookie: Option<HeaderValue>,
}

pub async fn visit(app: &App, headers: &HeaderMap) -> Result<Option<Visit>, Failure> {
    if let Some(current) = lookup(&app.pool, headers, app.demo).await? {
        return Ok(Some(Visit {
            id: current.id,
            email: current.email,
            cookie: None,
        }));
    }
    if !app.demo {
        return Ok(None);
    }
    let mut tx = app.pool.begin().await?;
    let id = sqlx::query_scalar("INSERT INTO learners DEFAULT VALUES RETURNING id")
        .fetch_one(&mut *tx)
        .await?;
    let cookie = issue(&mut tx, id, app.demo).await?;
    tx.commit().await?;
    Ok(Some(Visit {
        id,
        email: None,
        cookie: Some(cookie),
    }))
}

#[derive(Deserialize)]
pub struct Credentials {
    email: String,
    password: String,
}

impl Credentials {
    fn validate(self) -> Result<(String, String), Failure> {
        let email = self.email.trim().to_ascii_lowercase();
        let options = Options::default()
            .without_display_text()
            .without_domain_literal()
            .with_required_tld();
        if email.len() > 254
            || !email.is_ascii()
            || EmailAddress::parse_with_options(&email, options).is_err()
        {
            return Err(Failure(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Enter a valid email address.",
            ));
        }
        if !(10..=laravel::hash::MAX_PASSWORD_BYTES).contains(&self.password.len())
            || self.password.contains('\0')
        {
            return Err(Failure(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Use a password of 10–72 bytes.",
            ));
        }
        Ok((email, self.password))
    }
}

async fn revoke(db: &mut PgConnection, session: &Session, demo: bool) -> Result<(), Failure> {
    let result = sqlx::query("DELETE FROM sessions WHERE token_hash = $1 AND expires_at > now()")
        .bind(&session.hash)
        .execute(db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(expired(demo));
    }
    Ok(())
}

fn changed(cookie: HeaderValue) -> Response {
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn throttle(pool: &PgPool, scope: &str, limit: i32, minutes: i32) -> Result<(), Failure> {
    let count = sqlx::query(
        "INSERT INTO auth_limits AS a (scope, attempts, expires_at)
         VALUES ($1, 1, now() + make_interval(mins => $3))
         ON CONFLICT (scope) DO UPDATE SET
             attempts = CASE WHEN a.expires_at <= now() THEN 1 ELSE a.attempts + 1 END,
             expires_at = CASE WHEN a.expires_at <= now() THEN excluded.expires_at ELSE a.expires_at END
         WHERE a.expires_at <= now() OR a.attempts < $2"
    ).bind(scope).bind(limit).bind(minutes).execute(pool).await?;
    if count.rows_affected() == 0 {
        return Err(Failure(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many attempts. Try again in a few minutes.",
        ));
    }
    Ok(())
}

async fn password_job<T: Send + 'static>(
    job: impl FnOnce() -> bcrypt::BcryptResult<T> + Send + 'static,
) -> Result<T, Failure> {
    let slot = HASH_SLOTS.try_acquire().map_err(|_| BUSY)?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        job()
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or(BUSY)
}

pub fn read_password(mut input: impl Read) -> anyhow::Result<(String, bool)> {
    let mut password = String::new();
    input
        .by_ref()
        .take(laravel::hash::MAX_PASSWORD_BYTES as u64 + 3)
        .read_to_string(&mut password)?;
    if password.ends_with('\n') {
        password.pop();
        if password.ends_with('\r') {
            password.pop();
        }
    }
    anyhow::ensure!(
        !password.contains(['\r', '\n']),
        "Password must not contain line breaks."
    );
    if password.is_empty() {
        let random = [*Uuid::new_v4().as_bytes(), *Uuid::new_v4().as_bytes()].concat();
        return Ok((URL_SAFE_NO_PAD.encode(random), true));
    }
    Ok((password, false))
}

async fn account_hash(email: &str, password: &str) -> anyhow::Result<(String, String)> {
    let (email, password) = Credentials {
        email: email.into(),
        password: password.into(),
    }
    .validate()
    .map_err(|error| anyhow::anyhow!(error.1))?;
    let cost = if cfg!(test) { 4 } else { bcrypt::DEFAULT_COST };
    let hash = tokio::task::spawn_blocking(move || bcrypt::hash(password, cost)).await??;
    Ok((email, hash))
}

pub async fn create_user(pool: &PgPool, email: &str, password: &str) -> anyhow::Result<()> {
    let (email, hash) = account_hash(email, password).await?;
    let inserted = sqlx::query(
        "INSERT INTO learners (email, password_hash) VALUES ($1, $2) ON CONFLICT (email) DO NOTHING",
    )
    .bind(email)
    .bind(hash)
    .execute(pool)
    .await?;
    anyhow::ensure!(
        inserted.rows_affected() == 1,
        "An account with that email already exists."
    );
    Ok(())
}

pub async fn set_password(pool: &PgPool, email: &str, password: &str) -> anyhow::Result<()> {
    let (email, hash) = account_hash(email, password).await?;
    let mut tx = pool.begin().await?;
    let id: Uuid =
        sqlx::query_scalar("UPDATE learners SET password_hash = $2 WHERE email = $1 RETURNING id")
            .bind(email)
            .bind(hash)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow::anyhow!("No account found with that email."))?;
    sqlx::query("DELETE FROM sessions WHERE learner_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Response, Failure> {
    check_header(&headers)?;
    let (email, password) = input.validate()?;
    throttle(&app.pool, "global", 60, 1).await?;
    let account = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, password_hash FROM learners WHERE email = $1",
    )
    .bind(email)
    .fetch_optional(&app.pool)
    .await?;
    let Some((id, hash)) = account else {
        return Err(invalid_login());
    };
    let scope = id.to_string();
    throttle(&app.pool, &scope, 5, 5).await?;
    if !password_job(move || bcrypt::verify(password, &hash)).await? {
        return Err(invalid_login());
    }
    let mut tx = app.pool.begin().await?;
    if let Some(hash) = token_hash(&headers, app.demo) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(hash)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM auth_limits WHERE scope = $1")
        .bind(scope)
        .execute(&mut *tx)
        .await?;
    let cookie = issue(&mut tx, id, app.demo).await?;
    tx.commit().await?;
    Ok(changed(cookie))
}

fn invalid_login() -> Failure {
    Failure(StatusCode::UNAUTHORIZED, "Incorrect email or password.")
}

pub async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<Response, Failure> {
    let current = session(&app, &headers).await?;
    revoke(&mut *app.pool.acquire().await?, &current, app.demo).await?;
    Ok(changed(cookie("", 0, app.demo)))
}
