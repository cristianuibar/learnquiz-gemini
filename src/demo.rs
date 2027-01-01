mod science;

use crate::{App, Failure, Gemini, auth};
use axum::{
    Extension, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use sqlx::{PgPool, postgres::PgConnectOptions};
use tokio::net::TcpListener;

#[derive(Clone)]
pub struct Demo;

pub fn enabled() -> bool {
    std::env::args().nth(1).as_deref() == Some("--demo")
}

pub async fn local(url: &str) -> anyhow::Result<Router> {
    let options: PgConnectOptions = url.parse()?;
    let pool = PgPool::connect_with(options.options([("search_path", "learnquiz_demo")])).await?;
    sqlx::query("CREATE SCHEMA IF NOT EXISTS learnquiz_demo")
        .execute(&pool)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    router(pool).await
}

pub async fn router(pool: PgPool) -> anyhow::Result<Router> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/", listener.local_addr()?);
    let mock = Router::new().route("/", post(science::generate));
    tokio::spawn(async move { axum::serve(listener, mock).await });
    let gemini = Gemini::mock(pool.clone(), endpoint)?;
    Ok(crate::router(App {
        pool: pool.clone(),
        gemini,
    })
    .route("/demo/reset", post(reset).with_state(pool))
    .layer(Extension(Demo)))
}

async fn reset(State(pool): State<PgPool>, headers: HeaderMap) -> Result<StatusCode, Failure> {
    let learner = auth::session(&pool, &headers).await?;
    let mut tx = pool.begin().await?;
    let questions: Vec<uuid::Uuid> = sqlx::query_scalar(
        "SELECT q.id FROM quiz_questions q JOIN learning_paths p ON q.path_id = p.id
         WHERE p.learner_id = $1",
    )
    .bind(learner.id)
    .fetch_all(&mut *tx)
    .await?;
    let deleted = sqlx::query("DELETE FROM learners WHERE id = $1 AND email IS NULL")
        .bind(learner.id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(Failure(
            StatusCode::FORBIDDEN,
            "Log out to start a fresh demo.",
        ));
    }
    sqlx::query(
        "DELETE FROM review_questions r WHERE id = ANY($1)
         AND NOT EXISTS (SELECT FROM review_schedules WHERE question_id = r.id)
         AND NOT EXISTS (SELECT FROM review_attempts WHERE question_id = r.id)",
    )
    .bind(questions)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
