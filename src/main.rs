mod auth;
mod gemini;
#[cfg(test)]
mod tests;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use gemini::Gemini;
use laravel::inertia::{Config, Inertia};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

#[derive(Clone)]
struct App {
    pool: PgPool,
    gemini: Gemini,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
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
        .route("/preview", post(preview))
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

async fn home(
    State(app): State<App>,
    headers: HeaderMap,
    inertia: Inertia,
) -> Result<Response, Failure> {
    let (email, cookie) = auth::visit(&app.pool, &headers).await?;
    let page = inertia.render(
        "Home",
        json!({
            "email": email,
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

async fn preview(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Topic>,
) -> Result<Json<gemini::Preview>, Failure> {
    let learner = auth::session(&app.pool, &headers).await?;
    let topic = input.topic.trim();
    if topic.is_empty() || topic.chars().count() > 200 {
        return Err(Failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a topic of up to 200 characters.",
        ));
    }
    app.gemini
        .preview(learner.id, topic)
        .await
        .map(Json)
        .map_err(|error| match error {
            gemini::Error::Budget => Failure(
                StatusCode::TOO_MANY_REQUESTS,
                "Today's limit has been reached. Try again after midnight UTC.",
            ),
            gemini::Error::Unavailable => Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "Lesson previews are unavailable right now.",
            ),
            gemini::Error::Upstream => Failure(
                StatusCode::BAD_GATEWAY,
                "Couldn't create a preview. Please try again.",
            ),
        })
}
