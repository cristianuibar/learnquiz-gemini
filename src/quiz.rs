use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use uuid::Uuid;

use crate::{
    App, Failure, auth,
    gemini::{Error, quiz::Attribution},
};

struct Delivery {
    grading: Arc<AsyncMutex<()>>,
    attribution: Attribution,
}

type Pending = Arc<Mutex<HashMap<Uuid, Delivery>>>;
const EXPIRED: Failure = Failure(StatusCode::GONE, "This quiz has expired. Start a new quiz.");

pub fn routes() -> Router<App> {
    Router::new()
        .route("/quizzes/{path}/{lesson}", post(start))
        .route("/questions/{id}", get(resume))
        .route("/questions/{id}/answer", post(answer))
        .route("/questions/{id}/speech", post(speech))
        .layer(Extension(Pending::default()))
}

fn quiz_failure(error: Error, message: &'static str) -> Failure {
    match error {
        Error::Unavailable => Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Quizzes are currently unavailable.",
        ),
        Error::Budget => Failure(
            StatusCode::TOO_MANY_REQUESTS,
            "Today's limit has been reached. Try again after midnight UTC.",
        ),
        Error::Quota => Failure(
            StatusCode::TOO_MANY_REQUESTS,
            "Gemini is at its limit. Please try again later.",
        ),
        Error::Upstream | Error::Unreadable => Failure(StatusCode::BAD_GATEWAY, message),
    }
}

async fn start(
    State(app): State<App>,
    Extension(pending): Extension<Pending>,
    Path((path, lesson)): Path<(Uuid, i16)>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    let objective: String = sqlx::query_scalar(
        "SELECT objective FROM lessons JOIN learning_paths ON path_id = id
         WHERE path_id = $1 AND position = $2 AND learner_id = $3 AND NOT from_document",
    )
    .bind(path)
    .bind(lesson)
    .bind(learner.id)
    .fetch_optional(&app.pool)
    .await?
    .ok_or(Failure(StatusCode::NOT_FOUND, "Lesson not found."))?;
    let questions = app
        .gemini
        .quiz(learner.id, &objective)
        .await
        .map_err(|error| quiz_failure(error, "Couldn't verify the quiz. Please try again."))?;
    let first = questions.first().ok_or(Failure(
        StatusCode::UNPROCESSABLE_ENTITY,
        "We couldn’t ground this lesson in reliable web sources. Try again, or choose another lesson.",
    ))?;
    let prompt = first.prompt.clone();
    let quiz = Uuid::new_v4();
    let mut tx = app.pool.begin().await?;
    let mut delivery = Vec::new();
    for (position, question) in (1_i16..).zip(questions) {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO quiz_questions (path_id, lesson_position, quiz_id, position, prompt, answer, citation_indices)
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
        )
        .bind(path)
        .bind(lesson)
        .bind(quiz)
        .bind(position)
        .bind(question.prompt)
        .bind(question.answer)
        .bind(question.indices)
        .fetch_one(&mut *tx)
        .await?;
        delivery.push((
            id,
            Delivery {
                grading: Arc::default(),
                attribution: question.attribution,
            },
        ));
    }
    tx.commit().await?;
    let ids: Vec<_> = delivery.iter().map(|(id, _)| *id).collect();
    let first = ids[0];
    pending.lock().unwrap().extend(delivery);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        let mut pending = pending.lock().unwrap();
        for id in ids {
            pending.remove(&id);
        }
    });
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(json!({"id":first, "prompt":prompt})),
    ))
}

#[derive(Deserialize)]
struct Submission {
    answer: String,
}

#[derive(sqlx::FromRow)]
struct StoredQuestion {
    path_id: Uuid,
    lesson_position: i16,
    prompt: String,
    answer: String,
    citation_indices: Vec<i32>,
    next: Option<Value>,
    submitted_answer: Option<String>,
    result: Option<Value>,
    speech_window_open: bool,
}

impl StoredQuestion {
    fn correction(&self, app: &App, id: Uuid, mut result: Value) -> Value {
        result["answer"] = json!(self.answer);
        result["next"] = json!(self.next);
        if app.gemini.speech_available() && self.speech_window_open {
            result["speechUrl"] = json!(format!("/questions/{id}/speech"));
        }
        result
    }
}

async fn lock_grading(pending: &Pending, id: Uuid) -> Option<OwnedMutexGuard<()>> {
    let grading = pending.lock().unwrap().get(&id).map(|d| d.grading.clone());
    match grading {
        Some(lock) => Some(lock.lock_owned().await),
        None => None,
    }
}

async fn stored_question(
    app: &App,
    pending: &Pending,
    id: Uuid,
    learner: Uuid,
) -> Result<StoredQuestion, Failure> {
    let question = sqlx::query_as::<_, StoredQuestion>(
        "SELECT q.path_id, q.lesson_position, q.prompt, q.answer, q.citation_indices, a.submitted_answer,
                q.verified_at > now() - interval '30 minutes' AS speech_window_open,
                CASE WHEN a.id IS NOT NULL THEN json_build_object('grade', a.grade, 'feedback', a.feedback) END AS result,
                CASE WHEN n.id IS NOT NULL THEN json_build_object('id', n.id, 'prompt', n.prompt) END AS next
         FROM quiz_questions q JOIN learning_paths p ON q.path_id = p.id
         LEFT JOIN quiz_questions n ON n.quiz_id = q.quiz_id AND n.position = q.position + 1
         LEFT JOIN review_attempts a ON a.id = q.id AND a.learner_id = p.learner_id
         WHERE q.id = $1 AND p.learner_id = $2",
    )
    .bind(id)
    .bind(learner)
    .fetch_optional(&app.pool)
    .await?
    .ok_or(Failure(StatusCode::NOT_FOUND, "Question not found."))?;
    if question.result.is_none() && !pending.lock().unwrap().contains_key(&id) {
        return Err(EXPIRED);
    }
    Ok(question)
}

async fn resume(
    State(app): State<App>,
    Extension(pending): Extension<Pending>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    let _guard = lock_grading(&pending, id).await;
    let mut question = stored_question(&app, &pending, id, learner.id).await?;
    let result = question
        .result
        .take()
        .map(|r| question.correction(&app, id, r));
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(json!({
            "pathId":question.path_id, "lesson":question.lesson_position,
            "id":id, "prompt":question.prompt,
            "submission":question.submitted_answer, "result":result
        })),
    ))
}

async fn answer(
    State(app): State<App>,
    Extension(pending): Extension<Pending>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(input): Json<Submission>,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    let submission = input.answer.trim();
    if !(1..=500).contains(&submission.chars().count()) || submission.contains(char::is_control) {
        return Err(Failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter an answer of up to 500 characters.",
        ));
    }
    let _guard = lock_grading(&pending, id).await;
    let mut question = stored_question(&app, &pending, id, learner.id).await?;
    let result = if let Some(result) = question.result.take() {
        if question.submitted_answer.as_deref() != Some(submission) {
            return Err(Failure(
                StatusCode::CONFLICT,
                "This question was already answered.",
            ));
        }
        result
    } else {
        let grade = app
            .gemini
            .grade(
                learner.id,
                &question.prompt,
                &question.answer,
                &question.citation_indices,
                submission,
            )
            .await
            .map_err(|error| {
                quiz_failure(error, "Couldn't grade your answer. Please try again.")
            })?;
        let mut result = {
            let pending = pending.lock().unwrap();
            json!(pending.get(&id).ok_or(EXPIRED)?.attribution)
        };
        sqlx::query(
            "WITH question AS (
                INSERT INTO review_questions (id, prompt) VALUES ($1, $2) RETURNING id
             )
             INSERT INTO review_attempts (id, learner_id, question_id, grade, submitted_answer, feedback)
             SELECT id, $3, id, $4, $5, $6 FROM question",
        )
        .bind(id)
        .bind(&question.prompt)
        .bind(learner.id)
        .bind(&grade.grade)
        .bind(submission)
        .bind(&grade.feedback)
        .execute(&app.pool)
        .await?;
        pending.lock().unwrap().remove(&id);
        result["grade"] = json!(grade.grade);
        result["feedback"] = json!(grade.feedback);
        result
    };
    let result = question.correction(&app, id, result);
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(result)))
}

async fn speech(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    if !app.gemini.speech_available() {
        return Err(Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "Read aloud is unavailable.",
        ));
    }
    let feedback: String = sqlx::query_scalar(
        "SELECT a.feedback FROM quiz_questions q JOIN learning_paths p ON q.path_id = p.id
         JOIN review_attempts a ON a.id = q.id AND a.learner_id = p.learner_id
         WHERE q.id = $1 AND p.learner_id = $2 AND a.feedback IS NOT NULL
           AND q.verified_at > now() - interval '30 minutes'",
    )
    .bind(id)
    .bind(learner.id)
    .fetch_optional(&app.pool)
    .await?
    .ok_or(Failure(StatusCode::NOT_FOUND, "Explanation not found."))?;
    let wav = app
        .gemini
        .speech(learner.id, &feedback)
        .await
        .map_err(|error| quiz_failure(error, "Couldn't load the audio."))?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        wav,
    ))
}
