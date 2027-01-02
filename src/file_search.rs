use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{App, Failure, Source, auth, gemini::Error};

const MISSING: Failure = Failure(StatusCode::NOT_FOUND, "Indexed file not found.");
const DELETE_FAILED: Failure = Failure(
    StatusCode::BAD_GATEWAY,
    "Couldn't confirm removal. Search is disabled for this file. We'll retry automatically.",
);

pub fn routes() -> Router<App> {
    Router::new()
        .route("/files/{id}/ask", post(ask))
        .route("/files/{id}/remove", post(remove))
}

async fn reserve(app: &App, learner: Uuid, path: Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = app.pool.begin().await?;
    sqlx::query("LOCK TABLE file_indexes IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let result = sqlx::query(
        "INSERT INTO file_indexes (path_id)
         SELECT $1 FROM file_indexes LEFT JOIN learning_paths ON path_id = id
         HAVING count(*) < 100 AND count(*) FILTER (WHERE learner_id = $2) < 3",
    )
    .bind(path)
    .bind(learner)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result.rows_affected() == 1)
}

pub async fn index(app: &App, learner: Uuid, path: Uuid, source: Source) -> bool {
    if !matches!(reserve(app, learner, path).await, Ok(true)) {
        return false;
    }
    let attempt = async {
        let text = app.gemini.transcript(learner, source).await.ok()?;
        let (store, reservation, request_id) = app.gemini.create_store(learner).await.ok()?;
        let stored = sqlx::query_scalar::<_, Uuid>(
            "UPDATE file_indexes SET store = $2 WHERE path_id = $1 RETURNING path_id",
        )
        .bind(path)
        .bind(&store)
        .fetch_one(&app.pool)
        .await
        .ok();
        if stored.is_none() {
            let _ = app.gemini.finish_reservation(&reservation, false).await;
            return None;
        }
        app.gemini
            .upload_transcript(&store, &text, reservation, request_id)
            .await
            .ok()?;
        sqlx::query_scalar::<_, Uuid>(
            "UPDATE file_indexes SET ready = true, expires_at = now() + interval '7 days'
             WHERE path_id = $1 AND expires_at > now() RETURNING path_id",
        )
        .bind(path)
        .fetch_one(&app.pool)
        .await
        .ok()
    };
    if matches!(
        tokio::time::timeout(Duration::from_secs(25), attempt).await,
        Ok(Some(_))
    ) {
        return true;
    }
    let _ = discard(app, path).await;
    false
}

async fn discard(app: &App, path: Uuid) -> Result<(), Failure> {
    let store: Option<String> =
        sqlx::query_scalar("SELECT store FROM file_indexes WHERE path_id = $1 AND NOT ready")
            .bind(path)
            .fetch_optional(&app.pool)
            .await?
            .flatten();
    if let Some(store) = store {
        app.gemini
            .delete_store(&store)
            .await
            .map_err(|_| DELETE_FAILED)?;
    }
    sqlx::query("DELETE FROM file_indexes WHERE path_id = $1 AND NOT ready")
        .bind(path)
        .execute(&app.pool)
        .await?;
    Ok(())
}

pub async fn sweep(app: &App) -> Result<(), sqlx::Error> {
    let paths = sqlx::query_scalar(
        "UPDATE file_indexes SET ready = false
         WHERE expires_at <= now() OR NOT EXISTS (SELECT FROM learning_paths WHERE id = path_id)
         RETURNING path_id",
    )
    .fetch_all(&app.pool)
    .await?;
    for path in paths {
        let _ = discard(app, path).await;
    }
    Ok(())
}

pub async fn cleanup(app: App) {
    loop {
        let _ = sweep(&app).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn remove(
    State(app): State<App>,
    Path(path): Path<Uuid>,
    headers: HeaderMap,
) -> Result<StatusCode, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE file_indexes SET ready = false, expires_at = now()
         FROM learning_paths WHERE path_id = $1 AND id = path_id AND learner_id = $2 AND store IS NOT NULL
         RETURNING path_id",
    )
    .bind(path)
    .bind(learner.id)
    .fetch_optional(&app.pool)
    .await?
    .ok_or(MISSING)?;
    discard(&app, path).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Question {
    position: i16,
    question: String,
}

async fn ask(
    State(app): State<App>,
    Path(path): Path<Uuid>,
    headers: HeaderMap,
    Json(input): Json<Question>,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    if !app.gemini.search_available() {
        return Err(MISSING);
    }
    let question = input.question.trim();
    if question.is_empty() || question.chars().count() > 500 || question.contains(char::is_control)
    {
        return Err(Failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Ask a question of up to 500 characters.",
        ));
    }
    let (store, objective): (String, String) = sqlx::query_as(
        "SELECT store, objective FROM file_indexes JOIN learning_paths ON id = path_id
         JOIN lessons USING (path_id) WHERE path_id = $1 AND learner_id = $2 AND position = $3
         AND from_document AND ready AND expires_at > now()",
    )
    .bind(path)
    .bind(learner.id)
    .bind(input.position)
    .fetch_optional(&app.pool)
    .await?
    .ok_or(MISSING)?;
    let result = app
        .gemini
        .ask_file(learner.id, &store, &objective, question)
        .await
        .map_err(|error| match error {
            Error::Budget | Error::Quota => Failure(
                StatusCode::TOO_MANY_REQUESTS,
                "Search limit reached. Try again later.",
            ),
            _ => Failure(
                StatusCode::BAD_GATEWAY,
                "Couldn't search this file. Please try again.",
            ),
        })?
        .ok_or(Failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "No supporting passage found. Try a different question.",
        ))?;
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(result)))
}
