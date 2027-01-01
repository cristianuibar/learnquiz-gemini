mod auth;
mod document;
mod gemini;
mod quiz;
#[cfg(test)]
mod tests;

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use gemini::{Gemini, Source};
use laravel::inertia::{Config, Inertia};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use std::sync::Arc;
use tokio::sync::Semaphore;
use uuid::Uuid;

#[derive(Clone)]
struct App {
    pool: PgPool,
    gemini: Gemini,
}

fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--check-pdf") {
        return document::check_pdf();
    }
    serve()
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    let gemini = Gemini::from_env(pool.clone())?;
    sqlx::migrate!().run(&pool).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8000").await?;
    axum::serve(listener, router(App { pool, gemini })).await?;
    Ok(())
}

fn router(app: App) -> Router {
    let config = Config::new().root_view(|view: &inertia::View<'_>| {
        format!(include_str!("../resources/app.html"), view.body)
    });
    Router::new()
        .route("/", get(home))
        .route("/register", post(auth::register))
        .route("/login", post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/paths", post(create_path))
        .route(
            "/paths/document",
            post(create_document_path).layer(Extension(Arc::new(Semaphore::new(3)))),
        )
        .route("/paths/{id}", get(home))
        .merge(quiz::routes())
        .layer(DefaultBodyLimit::max(4096))
        .layer(inertia::axum::InertiaLayer::new(config))
        .nest_service(
            "/assets",
            tower_http::services::ServeDir::new("public/assets"),
        )
        .with_state(app)
}

struct Failure(StatusCode, &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, "Please try again later.")
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct SavedPath {
    id: Uuid,
    topic: String,
    #[serde(skip)]
    from_document: bool,
}

async fn home(
    State(app): State<App>,
    headers: HeaderMap,
    inertia: Inertia,
    requested: Option<Path<Uuid>>,
) -> Result<Response, Failure> {
    let (learner, email, cookie) = auth::visit(&app.pool, &headers).await?;
    let paths = sqlx::query_as::<_, SavedPath>(
        "SELECT id, topic, from_document FROM learning_paths WHERE learner_id = $1 ORDER BY created_at DESC, id",
    )
    .bind(learner)
    .fetch_all(&app.pool)
    .await?;
    let path = if let Some(Path(id)) = requested {
        let saved = paths
            .iter()
            .find(|p| p.id == id)
            .ok_or(Failure(StatusCode::NOT_FOUND, "Path not found."))?;
        let lessons = sqlx::query_as::<_, gemini::Lesson>(
            "SELECT title, objective FROM lessons WHERE path_id = $1 ORDER BY position",
        )
        .bind(id)
        .fetch_all(&app.pool)
        .await?;
        Some(
            json!({"id": id, "topic": saved.topic, "fromDocument": saved.from_document, "lessons": lessons}),
        )
    } else {
        None
    };
    let next_review = if path.is_none() {
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, prompt FROM due_reviews($1) LIMIT 1")
            .bind(learner)
            .fetch_optional(&app.pool)
            .await?
            .map(|(id, prompt)| json!({"id": id, "prompt": prompt}))
    } else {
        None
    };
    let page = inertia.render(
        "Home",
        json!({
            "email": email,
            "paths": paths,
            "path": path,
            "nextReview": next_review,
            "geminiAvailable": app.gemini.available()
        }),
    );
    let mut response = laravel::http::IntoResponse::into_response(page).into_http();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    headers.insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    if let Some(cookie) = cookie {
        headers.insert(header::SET_COOKIE, cookie);
    }
    Ok(response)
}

#[derive(Deserialize)]
struct Topic {
    topic: String,
}

async fn create_path(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Topic>,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    let topic = input.topic.trim();
    if !gemini::valid_topic(topic) {
        return Err(Failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a topic of up to 200 characters.",
        ));
    }
    generate_path(app, learner.id, Source::Topic(topic.to_owned())).await
}

async fn create_document_path(
    State(app): State<App>,
    Extension(uploads): Extension<Arc<Semaphore>>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    let (source, _permit) = document::read(body, uploads).await?;
    generate_path(app, learner.id, source).await
}

async fn generate_path(
    app: App,
    learner: Uuid,
    source: Source,
) -> Result<impl IntoResponse, Failure> {
    let from_document = matches!(source, Source::Document { .. });
    let path = app
        .gemini
        .generate(learner, source)
        .await
        .map_err(|error| match error {
            gemini::Error::Unreadable => Failure(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Couldn't read learning material. Try a clearer photo or another document.",
            ),
            gemini::Error::Budget => Failure(
                StatusCode::TOO_MANY_REQUESTS,
                "Today's limit has been reached. Try again after midnight UTC.",
            ),
            gemini::Error::Unavailable => Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Creating new paths is currently unavailable.",
            ),
            gemini::Error::Quota => Failure(
                StatusCode::TOO_MANY_REQUESTS,
                "Gemini is at its limit. Please try again later.",
            ),
            gemini::Error::Upstream => Failure(
                StatusCode::BAD_GATEWAY,
                "Couldn't create a path. Please try again.",
            ),
        })?;

    let mut tx = app.pool.begin().await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO learning_paths (learner_id, topic, from_document) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(learner)
    .bind(path.topic)
    .bind(from_document)
    .fetch_one(&mut *tx)
    .await?;
    for (position, lesson) in (1_i16..).zip(path.lessons) {
        sqlx::query(
            "INSERT INTO lessons (path_id, position, title, objective) VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(position)
        .bind(lesson.title)
        .bind(lesson.objective)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({"id": id}))))
}
