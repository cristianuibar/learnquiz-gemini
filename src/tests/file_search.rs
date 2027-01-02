use super::*;
use axum::http::{Method, Uri};

const STORE: &str = "fileSearchStores/gravity";
const PASSAGE: &str = "On Earth, gravitational acceleration is 9.8 m/s².";
const ANSWER: &str = "9.8 m/s².";
const QUESTION: &str = "What is gravitational acceleration on Earth?";

fn cited(store: &str, segment: &str) -> Response {
    Json(json!({"candidates":[{
        "finishReason":"STOP",
        "content":{"role":"model","parts":[{"text":ANSWER}]},
        "groundingMetadata":{
            "groundingChunks":[
                {"retrievedContext":{"fileSearchStore":STORE,"text":"Uncited passage."}},
                {"retrievedContext":{"fileSearchStore":store,"text":PASSAGE}}
            ],
            "groundingSupports":[{
                "segment":{"startIndex":0,"endIndex":segment.len(),"text":segment},
                "groundingChunkIndices":[1]
            }]
        }
    }]}))
    .into_response()
}

fn path_response() -> Response {
    candidate(
        "STOP",
        json!({"topic":"Gravity","lessons":lessons()}).to_string(),
    )
}

async fn server(
    pool: PgPool,
    enabled: bool,
    responses: Vec<Response>,
) -> (App, Arc<Mutex<Vec<String>>>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = calls.clone();
    let responses = Arc::new(Mutex::new(VecDeque::from(responses)));
    let mock = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: String| async move {
            log.lock().unwrap().push(format!("{method} {uri}"));
            assert_eq!(headers["x-goog-api-key"], "fixture");
            if uri.path() == "/" {
                let request: Value = serde_json::from_str(&body).unwrap();
                if request.get("tools").is_some() {
                    assert_eq!(
                        request["tools"],
                        json!([{"fileSearch":{"fileSearchStoreNames":[STORE],"topK":1}}])
                    );
                    assert!(request["contents"].to_string().contains(QUESTION));
                } else {
                    assert_eq!(
                        request["contents"][0]["parts"][0],
                        inline("image/png", &photo(ImageFormat::Png))
                    );
                }
            } else if uri.path().starts_with("/upload/") {
                assert!(
                    headers[header::CONTENT_TYPE]
                        .to_str()
                        .unwrap()
                        .starts_with("multipart/related")
                );
                assert!(body.contains("text/plain") && body.contains(PASSAGE));
            }
            responses.lock().unwrap().pop_front().unwrap()
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let mut gemini = Gemini::mock(pool.clone(), endpoint).unwrap();
    gemini.file_search = enabled;
    (App { pool, gemini }, calls)
}

async fn read(response: Response, status: StatusCode) -> Value {
    assert_eq!(response.status(), status);
    serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap()
}

async fn create(app: &Router, opt_in: bool, indexed: bool) -> (String, String) {
    let guest = cookie(&send(app, "/", "", Value::Null).await);
    let mut request = upload(&guest, photo(ImageFormat::Png));
    if opt_in {
        *request.uri_mut() = "/paths/document?index=true".parse().unwrap();
    }
    let response = read(
        app.clone().oneshot(request).await.unwrap(),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(response["indexed"], indexed);
    (guest, response["id"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn indexing_requires_both_configuration_and_learner_consent() {
    for (enabled, opt_in) in [(false, true), (true, false)] {
        let (app, calls) = server(pool().await, enabled, vec![path_response()]).await;
        create(&router(app), opt_in, false).await;
        assert_eq!(*calls.lock().unwrap(), ["POST /"]);
    }
}

fn indexing(store: &str, result: Value) -> Vec<Response> {
    vec![
        path_response(),
        candidate("STOP", PASSAGE.to_owned()),
        Json(json!({"name":store})).into_response(),
        Json(json!({"name":format!("{store}/upload/operations/op")})).into_response(),
        Json(result).into_response(),
    ]
}

#[tokio::test]
async fn failed_import_deletes_the_store_and_preserves_the_private_path() {
    let mut responses = indexing(
        "fileSearchStores/failed",
        json!({"done":true,"error":{"code":3,"message":"Invalid file"}}),
    );
    responses.push(Json(json!({})).into_response());
    let (app, calls) = server(pool().await, true, responses).await;
    let app = router(app);
    let (owner, id) = create(&app, true, false).await;
    let other = cookie(&send(&app, "/", "", Value::Null).await);
    assert_private_path(&app, &owner, &other, &id, true).await;
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "POST /",
            "POST /",
            "POST /v1beta/fileSearchStores",
            "POST /upload/v1beta/fileSearchStores/failed:uploadToFileSearchStore?uploadType=multipart",
            "GET /v1beta/fileSearchStores/failed/upload/operations/op",
            "DELETE /v1beta/fileSearchStores/failed?force=true",
        ]
    );
}

#[tokio::test]
async fn owner_gets_only_cited_answers_and_can_retry_removal_after_a_provider_failure() {
    let mut responses = indexing(
        STORE,
        json!({"done":true,"response":{
            "documentName":"fileSearchStores/gravity/documents/doc"
        }}),
    );
    responses.extend([
        cited("fileSearchStores/other", ANSWER),
        cited(STORE, "9.8"),
        cited(STORE, ANSWER),
        StatusCode::SERVICE_UNAVAILABLE.into_response(),
        StatusCode::NOT_FOUND.into_response(),
    ]);
    let (mut state, calls) = server(pool().await, true, responses).await;
    state.gemini.user_limit = 28_310;
    let pool = state.pool.clone();
    let app = router(state);
    let (owner, id) = create(&app, true, true).await;
    page(send(&app, &format!("/paths/{id}"), &owner, Value::Null).await)
        .await
        .equals("fileIndexed", true);
    let other = cookie(&send(&app, "/", "", Value::Null).await);
    let ask = format!("/files/{id}/ask");
    let remove = format!("/files/{id}/remove");
    let question = json!({"position":1,"question":QUESTION});
    assert_eq!(
        send(&app, &ask, &other, question.clone()).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, &remove, &other, json!({})).await.status(),
        StatusCode::NOT_FOUND
    );
    for _ in 0..2 {
        assert_eq!(
            send(&app, &ask, &owner, question.clone()).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let result = read(
        send(&app, &ask, &owner, question.clone()).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result, json!({"answer":ANSWER,"passage":PASSAGE}));
    assert_eq!(
        send(&app, &ask, &owner, question.clone()).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    for status in [StatusCode::BAD_GATEWAY, StatusCode::NO_CONTENT] {
        assert_eq!(
            send(&app, &remove, &owner, json!({})).await.status(),
            status
        );
    }
    assert_eq!(
        send(&app, &ask, &owner, question).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_private_path(&app, &owner, &other, &id, true).await;
    let logged: Vec<(String, i64)> = sqlx::query_as(
        "SELECT operation, count(*) FROM gemini_model_calls
         WHERE learner_id = (SELECT learner_id FROM learning_paths WHERE id = $1)
           AND operation IN ('fileSearchStore', 'fileSearchUpload')
         GROUP BY operation ORDER BY operation",
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        logged,
        vec![
            ("fileSearchStore".into(), 1),
            ("fileSearchUpload".into(), 1)
        ]
    );
    assert_eq!(
        &calls.lock().unwrap()[5..],
        [
            "POST /",
            "POST /",
            "POST /",
            "DELETE /v1beta/fileSearchStores/gravity?force=true",
            "DELETE /v1beta/fileSearchStores/gravity?force=true",
        ]
    );
}

#[tokio::test]
async fn insufficient_index_budget_stops_before_creating_a_store() {
    let (mut state, calls) = server(
        pool().await,
        true,
        vec![
            path_response(),
            Json(json!({"candidates":[{"finishReason":"STOP","content":{
                "role":"model","parts":[{"text":PASSAGE}]
            }}]}))
            .into_response(),
        ],
    )
    .await;
    state.gemini.user_limit = 20_154;
    create(&router(state), true, false).await;
    assert_eq!(*calls.lock().unwrap(), ["POST /", "POST /"]);
}

#[tokio::test]
async fn full_storage_keeps_upload_ephemeral_and_expiry_retries_even_with_search_off() {
    let (mut state, calls) = server(
        connect(&OnceCell::new()).await,
        true,
        vec![
            path_response(),
            StatusCode::SERVICE_UNAVAILABLE.into_response(),
            Json(json!({})).into_response(),
        ],
    )
    .await;
    let app = router(state.clone());
    let owner = cookie(&send(&app, "/", "", Value::Null).await);
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, owner.parse().unwrap());
    let (learner, _, _) = auth::visit(&state.pool, &headers).await.ok().unwrap();
    let path: Uuid = sqlx::query_scalar(
        "WITH paths AS (
             INSERT INTO learning_paths (learner_id, topic, from_document)
             SELECT $1, 'Gravity', true FROM generate_series(1,3) RETURNING id
         )
         INSERT INTO file_indexes (path_id, store, ready)
         SELECT id, 'fileSearchStores/' || id, true FROM paths RETURNING path_id",
    )
    .bind(learner)
    .fetch_one(&state.pool)
    .await
    .unwrap();
    let mut request = upload(&owner, photo(ImageFormat::Png));
    *request.uri_mut() = "/paths/document?index=true".parse().unwrap();
    let response = read(
        app.clone().oneshot(request).await.unwrap(),
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(response["indexed"], false);
    sqlx::query("UPDATE file_indexes SET expires_at = now() WHERE path_id = $1")
        .bind(path)
        .execute(&state.pool)
        .await
        .unwrap();
    page(send(&app, &format!("/paths/{path}"), &owner, Value::Null).await)
        .await
        .equals("fileIndexed", false);
    state.gemini.file_search = false;
    for _ in 0..3 {
        crate::file_search::sweep(&state).await.unwrap();
    }
    let delete = format!("DELETE /v1beta/fileSearchStores/{path}?force=true");
    assert_eq!(*calls.lock().unwrap(), ["POST /", &delete, &delete]);
}

#[tokio::test]
async fn slow_transcription_does_not_block_ephemeral_uploads() {
    let pending = Arc::new(tokio::sync::Notify::new());
    let mut responses = Vec::new();
    for _ in 0..3 {
        responses.push(path_response());
        let started = pending.clone();
        let stalled = tokio_stream::once(()).then(move |_| {
            started.notify_one();
            std::future::pending::<Result<String, std::io::Error>>()
        });
        responses.push(Response::new(Body::from_stream(stalled)));
    }
    responses.push(path_response());
    let (state, _) = server(pool().await, true, responses).await;
    let app = router(state);
    let mut uploads = tokio::task::JoinSet::new();
    for _ in 0..3 {
        let app = app.clone();
        uploads.spawn(async move { create(&app, true, false).await });
        tokio::time::timeout(std::time::Duration::from_secs(3), pending.notified())
            .await
            .unwrap();
    }
    create(&app, false, false).await;
}
