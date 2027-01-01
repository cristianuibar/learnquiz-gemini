use crate::{App, Failure};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use cookie::Cookie;
use email_address::{EmailAddress, Options};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use tokio::sync::Semaphore;
use uuid::Uuid;

fn cookie_name() -> &'static str {
    if crate::demo::enabled() {
        "__Host-learnquiz-demo"
    } else {
        "__Host-learnquiz"
    }
}

const EXPIRED: Failure = Failure(
    StatusCode::UNAUTHORIZED,
    "Refresh the page to start a new session.",
);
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

async fn lookup(pool: &PgPool, headers: &HeaderMap) -> Result<Option<Session>, Failure> {
    let Some(token) = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(Cookie::split_parse)
        .flatten()
        .find(|cookie| cookie.name() == cookie_name())
        .and_then(|cookie| Uuid::parse_str(cookie.value()).ok())
    else {
        return Ok(None);
    };
    let hash = Sha256::digest(token.as_bytes()).to_vec();
    let row = sqlx::query_as::<_, (Uuid, Option<String>)>(
        "SELECT id, email FROM sessions JOIN learners ON learner_id = id
         WHERE token_hash = $1 AND expires_at > now()",
    )
    .bind(&hash)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(id, email)| Session { id, email, hash }))
}

pub async fn session(pool: &PgPool, headers: &HeaderMap) -> Result<Session, Failure> {
    if !headers.get("x-learnquiz").is_some_and(|v| v == "1") {
        return Err(Failure(StatusCode::FORBIDDEN, "Request refused."));
    }
    lookup(pool, headers).await?.ok_or(EXPIRED)
}

fn cookie(token: &str, seconds: u32) -> HeaderValue {
    format!(
        "{}={token}; Path=/; Max-Age={seconds}; HttpOnly; Secure; SameSite=Lax",
        cookie_name()
    )
    .parse()
    .unwrap()
}

async fn issue(db: &mut PgConnection, id: Uuid) -> Result<HeaderValue, Failure> {
    let token = Uuid::new_v4();
    sqlx::query("INSERT INTO sessions (token_hash, learner_id) VALUES ($1, $2)")
        .bind(Sha256::digest(token.as_bytes()).to_vec())
        .bind(id)
        .execute(db)
        .await?;
    Ok(cookie(&token.to_string(), 30 * 86400))
}

pub async fn visit(
    pool: &PgPool,
    headers: &HeaderMap,
) -> Result<(Uuid, Option<String>, Option<HeaderValue>), Failure> {
    if let Some(current) = lookup(pool, headers).await? {
        return Ok((current.id, current.email, None));
    }
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar("INSERT INTO learners DEFAULT VALUES RETURNING id")
        .fetch_one(&mut *tx)
        .await?;
    let cookie = issue(&mut tx, id).await?;
    tx.commit().await?;
    Ok((id, None, Some(cookie)))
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

async fn revoke(db: &mut PgConnection, session: &Session) -> Result<(), Failure> {
    let result = sqlx::query("DELETE FROM sessions WHERE token_hash = $1 AND expires_at > now()")
        .bind(&session.hash)
        .execute(db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(EXPIRED);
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

pub async fn register(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Response, Failure> {
    let current = session(&app.pool, &headers).await?;
    if current.email.is_some() {
        return Err(Failure(StatusCode::CONFLICT, "Already logged in."));
    }
    let (email, password) = input.validate()?;
    throttle(&app.pool, "global", 60, 1).await?;
    let hash = password_job(move || {
        bcrypt::hash(password, if cfg!(test) { 4 } else { bcrypt::DEFAULT_COST })
    })
    .await?;
    let mut tx = app.pool.begin().await?;
    revoke(&mut tx, &current).await?;
    sqlx::query(
        "UPDATE learners SET email = $1, password_hash = $2 WHERE id = $3 AND email IS NULL",
    )
    .bind(email)
    .bind(hash)
    .bind(current.id)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            Failure(StatusCode::CONFLICT, "That email is already registered.")
        } else {
            error.into()
        }
    })?;
    let cookie = issue(&mut tx, current.id).await?;
    tx.commit().await?;
    Ok(changed(cookie))
}

pub async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Credentials>,
) -> Result<Response, Failure> {
    let current = session(&app.pool, &headers).await?;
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
    revoke(&mut tx, &current).await?;
    sqlx::query("DELETE FROM auth_limits WHERE scope = $1")
        .bind(scope)
        .execute(&mut *tx)
        .await?;
    let cookie = issue(&mut tx, id).await?;
    tx.commit().await?;
    Ok(changed(cookie))
}

fn invalid_login() -> Failure {
    Failure(StatusCode::UNAUTHORIZED, "Incorrect email or password.")
}

pub async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<Response, Failure> {
    let current = session(&app.pool, &headers).await?;
    revoke(&mut *app.pool.acquire().await?, &current).await?;
    Ok(changed(cookie("", 0)))
}
