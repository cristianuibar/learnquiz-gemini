use super::*;

const OBJECTIVE: &str = "Calculate the weight of a 2 kg object on Earth.";
const FIRST: &str = "What does a 2 kg object weigh on Earth?";
const SECOND: &str = "What formula relates weight to mass?";
const WEIGHT: &str = "Its weight is 19.6 N at 9.8 m/s².";
const FORMULA: &str = "Weight equals mass times gravitational acceleration.";
const WIDGET: &str = r#"<style>.chip { color: blue }</style><a class="chip" href="https://www.google.com/search?q=weight">weight</a>"#;

fn drafts() -> Response {
    candidate(
        "STOP",
        json!([
            {"prompt":FIRST,"answer":WEIGHT},
            {"prompt":SECOND,"answer":FORMULA}
        ])
        .to_string(),
    )
}

fn grounded(answer: &str) -> Value {
    let text = format!("SUPPORTED\n{answer}");
    json!({"candidates":[{
        "finishReason":"STOP",
        "content":{"role":"model","parts":[{"text":text}]},
        "groundingMetadata":{
            "webSearchQueries":["weight"],
            "searchEntryPoint":{"renderedContent":WIDGET},
            "groundingChunks":[
                {"web":{"title":"Uncited","uri":"https://example.org/other"}},
                {"web":{"title":"Physics","uri":"https://example.org/weight"}}
            ],
            "groundingSupports":[{
                "segment":{"startIndex":10,"endIndex":text.len(),"text":answer},
                "groundingChunkIndices":[1]
            }]
        }
    }]})
}

async fn seeded(responses: Vec<Response>) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    let pool = pool().await;
    let (gemini, calls) = mock_server(&pool, responses, |body| {
        let input = &body["contents"][0]["parts"][0]["text"];
        let config = &body["generationConfig"];
        if config["maxOutputTokens"] != 512 {
            return false;
        }
        if body.get("tools").is_none() {
            return input == OBJECTIVE && config["responseJsonSchema"]["type"] == "array";
        }
        let pair = serde_json::from_str::<Value>(input.as_str().unwrap_or_default()).ok();
        body["tools"] == json!([{"googleSearch":{}}])
            && [(FIRST, WEIGHT), (SECOND, FORMULA)]
                .iter()
                .any(|(q, a)| pair == Some(json!({"question":q,"answer":a})))
    })
    .await;
    let app = router(App {
        pool: pool.clone(),
        gemini,
    });
    let guest = cookie(&send(&app, "/", "", Value::Null).await);
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, guest.parse().unwrap());
    headers.insert("x-learnquiz", "1".parse().unwrap());
    let owner = auth::session(&pool, &headers).await.ok().unwrap().id;
    let path: Uuid = sqlx::query_scalar(
        "INSERT INTO learning_paths (learner_id, topic) VALUES ($1,'Gravity') RETURNING id",
    )
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO lessons VALUES ($1,1,'Weight',$2)")
        .bind(path)
        .bind(OBJECTIVE)
        .execute(&pool)
        .await
        .unwrap();
    (app, pool, guest, path, calls)
}

async fn read(response: Response, status: StatusCode) -> Value {
    assert_eq!(response.status(), status);
    serde_json::from_slice(&to_bytes(response.into_body(), 32_768).await.unwrap()).unwrap()
}

#[tokio::test]
async fn seeded_lesson_reveals_one_verified_answer_at_a_time_only_to_its_owner() {
    let (app, pool, guest, path, calls) = seeded(vec![
        drafts(),
        Json(grounded(WEIGHT)).into_response(),
        Json(grounded(FORMULA)).into_response(),
    ])
    .await;
    let other = cookie(&send(&app, "/", "", Value::Null).await);
    let url = format!("/quizzes/{path}/1");
    assert_eq!(
        send(&app, &url, &other, json!({})).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let first = read(
        send(&app, &url, &guest, json!({})).await,
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(first, json!({"id":first["id"],"prompt":FIRST}));
    let html = send(&app, &format!("/paths/{path}"), &guest, Value::Null).await;
    let props = serde_json::to_string(&page(html).await.page().props).unwrap();
    for hidden in [WEIGHT, FORMULA, SECOND, "https://example.org/weight"] {
        assert!(!props.contains(hidden));
    }
    let url = format!("/questions/{}/answer", first["id"].as_str().unwrap());
    let input = json!({"answer":"About 20 N"});
    assert_eq!(
        send(&app, &url, &other, input.clone()).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, &url, &guest, json!({"answer":"  "}))
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let result = read(
        send(&app, &url, &guest, input.clone()).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        result,
        json!({
            "answer":WEIGHT,"suggestions":WIDGET,
            "sources":[{"uri":"https://example.org/weight","title":"Physics"}],
            "next":{"id":result["next"]["id"],"prompt":SECOND}
        })
    );
    assert_eq!(
        send(&app, &url, &guest, input.clone()).await.status(),
        StatusCode::GONE
    );
    let url = format!(
        "/questions/{}/answer",
        result["next"]["id"].as_str().unwrap()
    );
    let result = read(send(&app, &url, &guest, input).await, StatusCode::OK).await;
    assert_eq!(result["answer"], FORMULA);
    assert!(result["next"].is_null());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let reserved: i64 = sqlx::query_scalar("SELECT reserved_micros FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1")
        .bind(path).fetch_one(&pool).await.unwrap();
    assert_eq!(reserved, 148_000);
}

#[tokio::test]
async fn only_cited_answers_survive_disputes_empty_grounding_and_unrelated_evidence() {
    let mut disputed = grounded(WEIGHT);
    disputed["candidates"][0]["content"]["parts"][0]["text"] = json!(format!("DISPUTED\n{WEIGHT}"));
    let mut unrelated = grounded(FORMULA);
    unrelated["candidates"][0]["groundingMetadata"]["groundingSupports"][0]["segment"] =
        json!({"startIndex":0,"endIndex":9,"text":"SUPPORTED"});
    let (app, pool, guest, path, _) = seeded(vec![
        drafts(),
        candidate("STOP", format!("SUPPORTED\n{WEIGHT}")),
        Json(unrelated).into_response(),
        drafts(),
        Json(disputed).into_response(),
        Json(grounded(FORMULA)).into_response(),
    ])
    .await;
    let url = format!("/quizzes/{path}/1");
    assert_eq!(
        send(&app, &url, &guest, json!({})).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let first = read(
        send(&app, &url, &guest, json!({})).await,
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(first["prompt"], SECOND);
    let saved: Vec<(String, String, Vec<i32>)> = sqlx::query_as(
        "SELECT prompt, answer, citation_indices FROM quiz_questions WHERE path_id = $1",
    )
    .bind(path)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(saved, vec![(SECOND.into(), FORMULA.into(), vec![1])]);
}

#[tokio::test]
async fn exhausted_search_quota_charges_each_attempt_and_saves_no_partial_quiz() {
    let mut verified = grounded(WEIGHT);
    verified["candidates"][0]["groundingMetadata"]["webSearchQueries"] =
        json!(["weight", "mass", "gravity", "newtons", "kg", "Earth"]);
    let mut responses = vec![drafts(), Json(verified).into_response()];
    responses.extend((0..3).map(|_| StatusCode::TOO_MANY_REQUESTS.into_response()));
    let (app, pool, guest, path, calls) = seeded(responses).await;
    let url = format!("/quizzes/{path}/1");
    assert_eq!(
        send(&app, &url, &guest, json!({})).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    let ledger: (i64, i64) = sqlx::query_as(
        "SELECT reserved_micros, (SELECT count(*) FROM quiz_questions WHERE path_id = $1)
         FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1",
    )
    .bind(path)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ledger, (308_000, 0));
}
