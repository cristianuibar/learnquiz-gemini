mod auth;
mod demo;
mod document;
mod file_search;
mod gemini;
mod quiz;
#[cfg(test)]
mod tests;

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use gemini::{Gemini, Source};
use laravel::inertia::{Config, Inertia};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use std::{io, net::SocketAddr, sync::Arc};
use tokio::sync::Semaphore;
use uuid::Uuid;

const BUILD_ID: &str = env!("LEARNQUIZ_BUILD_ID");

#[derive(Clone)]
struct App {
    pool: PgPool,
    gemini: Gemini,
    demo: bool,
}

fn bind_addr(configured: Option<&str>) -> anyhow::Result<SocketAddr> {
    let value = configured.unwrap_or("127.0.0.1:8000");
    value.parse().map_err(|error| {
        anyhow::anyhow!("invalid BIND_ADDR `{value}`: {error}; expected an IP address and port")
    })
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--check-pdf") => document::check_pdf(),
        Some(command @ ("create-user" | "set-password")) => {
            let email = args
                .next()
                .filter(|_| args.next().is_none())
                .ok_or_else(|| anyhow::anyhow!("Usage: learnquiz-gemini {command} <email>"))?;
            manage_account(command, &email)
        }
        _ => serve(),
    }
}

#[tokio::main]
async fn manage_account(command: &str, email: &str) -> anyhow::Result<()> {
    let (password, generated) = auth::read_password(io::stdin().lock())?;
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    sqlx::migrate!().run(&pool).await?;
    if command == "create-user" {
        auth::create_user(&pool, email, &password).await?;
    } else {
        auth::set_password(&pool, email, &password).await?;
    }
    if generated {
        println!("{password}");
    }
    Ok(())
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    let configured = match std::env::var("BIND_ADDR") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => return Err(anyhow::anyhow!("invalid BIND_ADDR: {error}")),
    };
    let listener = tokio::net::TcpListener::bind(bind_addr(configured.as_deref())?).await?;
    let url = std::env::var("DATABASE_URL")?;
    let app = if demo::enabled() {
        demo::local(&url).await?
    } else {
        let pool = PgPool::connect(&url).await?;
        let gemini = Gemini::from_env(pool.clone())?;
        sqlx::migrate!().run(&pool).await?;
        let app = App {
            pool,
            gemini,
            demo: false,
        };
        if app.gemini.available() {
            tokio::spawn(file_search::cleanup(app.clone()));
        }
        router(app)
    };
    axum::serve(listener, app).await?;
    Ok(())
}

fn router(app: App) -> Router {
    let config = Config::new().root_view(|view: &inertia::View<'_>| {
        format!(
            include_str!("../resources/app.html"),
            body = view.body,
            version = BUILD_ID
        )
    });
    Router::new()
        .route("/", get(home))
        .route("/login", post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/paths", post(create_path))
        .route(
            "/paths/document",
            post(create_document_path).layer(Extension(UploadSlots {
                uploads: Arc::new(Semaphore::new(3)),
                indexing: Arc::new(Semaphore::new(3)),
            })),
        )
        .route("/paths/{id}", get(home))
        .merge(file_search::routes())
        .merge(quiz::routes())
        .layer(DefaultBodyLimit::max(4096))
        .layer(inertia::axum::InertiaLayer::new(config))
        .nest_service(
            "/assets",
            tower_http::set_header::SetResponseHeader::overriding(
                tower_http::services::ServeDir::new("public/assets"),
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-cache"),
            ),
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
    let Some(auth::Visit {
        id: learner,
        email,
        cookie,
    }) = auth::visit(&app, &headers).await?
    else {
        return Ok(home_response(
            inertia,
            json!({
                "email": null, "paths": [], "path": null, "demo": false,
                "nextReview": null, "reviewAt": null, "geminiAvailable": false,
                "fileSearchAvailable": false, "fileIndexed": false
            }),
        ));
    };
    let paths = sqlx::query_as::<_, SavedPath>(
        "SELECT id, topic, from_document FROM learning_paths WHERE learner_id = $1 ORDER BY created_at DESC, id",
    )
    .bind(learner)
    .fetch_all(&app.pool)
    .await?;
    let mut indexed = false;
    let path = if let Some(Path(id)) = requested {
        let saved = paths
            .iter()
            .find(|p| p.id == id)
            .ok_or(Failure(StatusCode::NOT_FOUND, "Path not found."))?;
        if saved.from_document {
            indexed = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM file_indexes WHERE path_id = $1 AND ready AND expires_at > now())",
            )
            .bind(id)
            .fetch_one(&app.pool)
            .await?;
        }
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
    let review = if path.is_none() {
        sqlx::query_as::<_, (Uuid, String, bool, f64)>(
            "SELECT q.id, q.prompt, s.due_at <= now(), extract(epoch FROM s.due_at)::float8
             FROM review_schedules s JOIN review_questions q ON q.id = s.question_id
             WHERE s.learner_id = $1 ORDER BY s.due_at, s.question_id LIMIT 1",
        )
        .bind(learner)
        .fetch_optional(&app.pool)
        .await?
    } else {
        None
    };
    let mut response = home_response(
        inertia,
        json!({
            "email": email,
            "paths": paths,
            "path": path,
            "demo": app.demo,
            "nextReview": review.as_ref().map(|(id, prompt, ..)| json!({"id": id, "prompt": prompt})),
            "reviewAt": review.and_then(|(_, _, due, time)| (!due).then_some(time)),
            "geminiAvailable": app.gemini.available(),
            "fileSearchAvailable": app.gemini.search_available(),
            "fileIndexed": indexed
        }),
    );
    if let Some(cookie) = cookie {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    Ok(response)
}

fn home_response(inertia: Inertia, props: serde_json::Value) -> Response {
    let page = inertia.render("Home", props);
    let mut response = laravel::http::IntoResponse::into_response(page).into_http();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
    headers.insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    response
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
    let learner = auth::session(&app, &headers).await?;
    let topic = input.topic.trim();
    if !gemini::valid_topic(topic) {
        return Err(Failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a topic of up to 200 characters.",
        ));
    }
    let id = generate_path(&app, learner.id, &Source::Topic(topic.to_owned())).await?;
    Ok((StatusCode::CREATED, Json(json!({"id": id}))))
}

#[derive(Clone)]
struct UploadSlots {
    uploads: Arc<Semaphore>,
    indexing: Arc<Semaphore>,
}

#[derive(Deserialize)]
struct UploadOptions {
    #[serde(default)]
    index: bool,
}

async fn create_document_path(
    State(app): State<App>,
    Query(options): Query<UploadOptions>,
    Extension(slots): Extension<UploadSlots>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Result<impl IntoResponse, Failure> {
    let learner = auth::session(&app, &headers).await?;
    let (source, permit) = document::read(body, slots.uploads).await?;
    let id = generate_path(&app, learner.id, &source).await?;
    drop(permit);
    let indexed = if options.index
        && app.gemini.search_available()
        && let Ok(_slot) = slots.indexing.try_acquire()
    {
        file_search::index(&app, learner.id, id, source).await
    } else {
        false
    };
    Ok((
        StatusCode::CREATED,
        Json(json!({"id": id, "indexed": indexed})),
    ))
}

async fn generate_path(app: &App, learner: Uuid, source: &Source) -> Result<Uuid, Failure> {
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
    Ok(id)
}
