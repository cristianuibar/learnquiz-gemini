use super::*;

const OBJECTIVE: &str = "Calculate the weight of a 2 kg object on Earth.";
const FIRST: &str = "What does a 2 kg object weigh on Earth?";
const SECOND: &str = "What formula relates weight to mass?";
const THIRD: &str = "What unit measures weight?";
const WEIGHT: &str = "19.6 N";
const FORMULA: &str = "mass times gravitational acceleration";
const UNIT: &str = "newtons";
const WEIGHT_FACT: &str =
    "A 2 kg object on Earth weighs 19.6 N because standard gravity is 9.8 m/s²";
const FORMULA_FACT: &str = "Weight equals mass times gravitational acceleration near Earth, and this relationship explains why objects with greater mass experience stronger gravitational force while the local gravitational field strength remains approximately constant";
const UNIT_FACT: &str = "Weight is a force measured in newtons";
const EXTRA_FACT: &str = "Mass measures the amount of matter in an object";
const APPROXIMATE: &str = "About 20 N";
const CORRECT: &str = "mass times gravitational acceleration";
const HINT: &str = "You are close. Multiplying 2 kg by 9.8 m/s² gives exactly 19.6 N.";
const CORRECT_FEEDBACK: &str = "You multiplied mass by gravitational acceleration correctly.";
const WIDGET: &str = r#"<style>.chip { color: blue }</style><a class="chip" href="https://www.google.com/search?q=weight">weight</a>"#;

fn verdict(grade: &str, feedback: &str, index: i32) -> String {
    json!({"grade":grade,"feedback":feedback,"citationIndex":index}).to_string()
}

fn usage() -> Value {
    json!({
        "promptTokenCount":100,
        "candidatesTokenCount":50,
        "totalTokenCount":150,
        "promptTokensDetails":[{"modality":"TEXT","tokenCount":100}],
        "serviceTier":"standard"
    })
}

fn drafts() -> Response {
    candidate(
        "STOP",
        json!([
            {"prompt":FIRST,"answer":WEIGHT,"fact":1},
            {"prompt":SECOND,"answer":FORMULA,"fact":2},
            {"prompt":THIRD,"answer":UNIT,"fact":3}
        ])
        .to_string(),
    )
}

fn invalid_drafts() -> Response {
    candidate(
        "STOP",
        json!([
            {"prompt":format!("What is the answer to this needlessly long question about weight on Earth that keeps going even though a learner only needs a short natural question {}?", "x".repeat(40)),"answer":WEIGHT,"fact":1},
            {"prompt":"Regarding the state of weight, what does a 2 kg object weigh?","answer":WEIGHT,"fact":1},
            {"prompt":"What is weight? What is mass?","answer":WEIGHT,"fact":1}
        ])
        .to_string(),
    )
}

fn one_valid_draft() -> Response {
    candidate(
        "STOP",
        json!([
            {"prompt":FIRST,"answer":WEIGHT,"fact":1},
            {"prompt":"Regarding the state of weight, what formula relates weight to mass?","answer":FORMULA,"fact":2},
            {"prompt":"What is weight? What is mass?","answer":FORMULA,"fact":2}
        ])
        .to_string(),
    )
}

fn grounding_with_queries(queries: Value) -> Value {
    let facts = [WEIGHT_FACT, FORMULA_FACT, UNIT_FACT, EXTRA_FACT];
    let text = facts
        .iter()
        .enumerate()
        .map(|(index, fact)| format!("{}. {}.", index + 1, fact))
        .collect::<Vec<_>>()
        .join("\n");
    let mut supports = Vec::new();
    for fact in facts {
        let start = text.find(fact).unwrap();
        supports.push(json!({
            "segment":{"startIndex":start,"endIndex":start+fact.len(),"text":fact},
            "groundingChunkIndices":[1]
        }));
    }
    json!({"candidates":[{
        "finishReason":"STOP",
        "content":{"role":"model","parts":[{"text":text}]},
        "groundingMetadata":{
            "webSearchQueries":queries,
            "searchEntryPoint":{"renderedContent":WIDGET},
            "groundingChunks":[
                {"web":{"title":"Uncited","uri":"https://example.org/other"}},
                {"web":{"title":"Physics","uri":"https://example.org/weight"}}
            ],
            "groundingSupports":supports
        }
    }],"usageMetadata":usage()})
}

fn grounding() -> Value {
    grounding_with_queries(json!(["weight"]))
}

fn ungrounded_grounding() -> Response {
    candidate(
        "STOP",
        format!("1. {WEIGHT_FACT}.\n2. {FORMULA_FACT}.\n3. {UNIT_FACT}.\n4. {EXTRA_FACT}."),
    )
}

async fn seeded(responses: Vec<Response>) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    seeded_with_limits(None, None, responses).await
}

async fn seeded_with_speech(
    speech_limit: Option<i64>,
    responses: Vec<Response>,
) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    seeded_with_limits(speech_limit, None, responses).await
}

async fn seeded_with_user_limit(
    user_limit: i64,
    responses: Vec<Response>,
) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    seeded_with_limits(None, Some(user_limit), responses).await
}

async fn seeded_with_limits(
    speech_limit: Option<i64>,
    user_limit: Option<i64>,
    responses: Vec<Response>,
) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    seeded_in_pool(pool().await, speech_limit, user_limit, responses).await
}

async fn seeded_isolated(
    responses: Vec<Response>,
) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    seeded_in_pool(isolated_pool().await, None, None, responses).await
}

async fn seeded_in_pool(
    pool: PgPool,
    speech_limit: Option<i64>,
    user_limit: Option<i64>,
    responses: Vec<Response>,
) -> (Router, PgPool, String, Uuid, Arc<AtomicUsize>) {
    let (mut gemini, calls) = mock_server(&pool, responses, |body| {
        let input = &body["contents"][0]["parts"][0]["text"];
        let config = &body["generationConfig"];
        if config["responseModalities"] == json!(["AUDIO"]) {
            return input == HINT
                && config["maxOutputTokens"] == 750
                && config["speechConfig"]["voiceConfig"]["voice"] == "Kore";
        }
        if config["maxOutputTokens"] != 512 {
            return false;
        }
        let pair = serde_json::from_str::<Value>(input.as_str().unwrap_or_default()).ok();
        if body.get("tools").is_none() {
            let schema = &config["responseJsonSchema"];
            if schema["type"] == "array" {
                return pair.is_some_and(|input| {
                    input["objective"] == OBJECTIVE
                        && input["facts"].as_array().is_some_and(|facts| {
                            facts.iter().any(|fact| fact["text"] == WEIGHT_FACT)
                                && facts.iter().any(|fact| fact["text"] == FORMULA_FACT)
                        })
                });
            }
            return config["responseMimeType"] == "application/json"
                && schema["type"] == "object"
                && [(FIRST, WEIGHT, APPROXIMATE), (SECOND, FORMULA, CORRECT), (SECOND, FORMULA, "m/g"), (FIRST, WEIGHT, "m/g")]
                    .iter()
                    .any(|(q, a, submission)| pair == Some(json!({
                        "question":q,"verifiedAnswer":a,"citationIndices":[1],"submission":submission
                    })));
        }
        body["tools"] == json!([{"googleSearch":{"searchTypes":{"webSearch":{}}}}])
            && (input == OBJECTIVE || *input == json!(format!("{OBJECTIVE} authoritative sources facts")))
    })
    .await;
    if let Some(limit) = speech_limit {
        gemini.enable_mock_speech(limit);
    }
    if let Some(limit) = user_limit {
        gemini.user_limit = limit;
    }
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

#[tokio::test]
async fn seeded_lesson_reveals_one_verified_answer_at_a_time_only_to_its_owner() {
    let (app, pool, guest, path, calls) = seeded(vec![
        Json(grounding()).into_response(),
        drafts(),
        candidate("STOP", verdict("partial", HINT, 1)),
        candidate("STOP", verdict("correct", CORRECT_FEEDBACK, 1)),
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
    let id: Uuid = serde_json::from_value(first["id"].clone()).unwrap();
    let resume = |app: &Router, cookie: &str| {
        app.clone().oneshot(
            Request::get(format!("/questions/{id}"))
                .header(header::COOKIE, cookie)
                .header("x-learnquiz", "1")
                .body(Body::empty())
                .unwrap(),
        )
    };
    let restarted = router(App {
        pool: pool.clone(),
        gemini: Gemini::new(pool.clone(), None).unwrap(),
    });
    assert_eq!(
        resume(&restarted, &guest).await.unwrap().status(),
        StatusCode::GONE
    );
    let active = resume(&app, &guest).await.unwrap();
    assert_eq!(active.headers()[header::CACHE_CONTROL], "private, no-store");
    assert_eq!(
        read(active, StatusCode::OK).await,
        json!({"pathId":path,"lesson":1,"id":id,"prompt":FIRST,"submission":null,"result":null})
    );
    assert_eq!(
        resume(&app, &other).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let url = format!("/questions/{id}/answer");
    let input = json!({"answer":APPROXIMATE});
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
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let submit = || send(&app, &url, &guest, input.clone());
    let (a, b) = tokio::join!(submit(), submit());
    let mut result = read(a, StatusCode::OK).await;
    let mut retry = read(b, StatusCode::OK).await;
    if result.get("sources").is_none() {
        std::mem::swap(&mut result, &mut retry);
    }
    assert_eq!(
        result,
        json!({
            "answer":WEIGHT,"grade":"partial","feedback":HINT,"suggestions":WIDGET,
            "sources":[{"uri":"https://example.org/weight","title":"Physics"}],
            "next":{"id":result["next"]["id"],"prompt":SECOND}
        })
    );
    let speech = format!("/questions/{id}/speech");
    assert_eq!(
        send(&app, &speech, &guest, json!({})).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        retry,
        json!({
            "answer":WEIGHT,"grade":"partial","feedback":HINT,"next":result["next"]
        })
    );
    assert_eq!(read(submit().await, StatusCode::OK).await, retry);
    assert_eq!(
        read(resume(&restarted, &guest).await.unwrap(), StatusCode::OK).await,
        json!({"pathId":path,"lesson":1,"id":id,"prompt":FIRST,"submission":APPROXIMATE,"result":retry})
    );
    assert_eq!(
        resume(&app, &other).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, &url, &other, input.clone()).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, &url, &guest, json!({"answer":"19.6 N"}))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let attempts: Vec<(String, String, String, i32)> = sqlx::query_as(
        "SELECT grade, submitted_answer, feedback, (ease * 100)::int
         FROM review_attempts a JOIN review_schedules USING (learner_id, question_id)
         JOIN learning_paths p USING (learner_id)
         WHERE p.id = $1 AND question_id = $2",
    )
    .bind(path)
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        attempts,
        vec![("partial".into(), APPROXIMATE.into(), HINT.into(), 218)]
    );
    let url = format!(
        "/questions/{}/answer",
        result["next"]["id"].as_str().unwrap()
    );
    let result = read(
        send(&app, &url, &guest, json!({"answer":CORRECT})).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["answer"], FORMULA);
    assert_eq!(result["grade"], "correct");
    assert_eq!(result["feedback"], CORRECT_FEEDBACK);
    assert!(result["next"].is_null());
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    let reserved: i64 = sqlx::query_scalar("SELECT reserved_micros FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1")
        .bind(path).fetch_one(&pool).await.unwrap();
    assert_eq!(reserved, 14_620);
}

#[tokio::test]
async fn overlong_questions_are_rejected_before_a_valid_retry_and_invalid_grades_preserve_their_sources()
 {
    let invalid = [
        candidate("STOP", verdict("almost", HINT, 1)),
        candidate("STOP", verdict("correct", HINT, 0)),
        candidate("STOP", verdict("correct", "  ", 1)),
        candidate("STOP", verdict("correct", &"x".repeat(501), 1)),
        candidate("STOP", json!(["correct", HINT, 1]).to_string()),
        candidate("MAX_TOKENS", verdict("correct", HINT, 1)),
    ];
    let failures = invalid.len();
    let mut responses = vec![
        Json(grounding()).into_response(),
        one_valid_draft(),
        invalid_drafts(),
        Json(grounding()).into_response(),
        drafts(),
    ];
    responses.extend(invalid);
    responses.push(candidate(
        "STOP",
        verdict(
            "incorrect",
            "You inverted the formula. Weight is mass times gravitational acceleration.",
            1,
        ),
    ));
    let (app, pool, guest, path, _) = seeded(responses).await;
    let url = format!("/quizzes/{path}/1");
    let failure = read(
        send(&app, &url, &guest, json!({})).await,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(
        failure["error"],
        "We couldn’t ground this lesson in reliable web sources. Try again, or choose another lesson."
    );
    let first = read(
        send(&app, &url, &guest, json!({})).await,
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(first["prompt"], FIRST);
    let saved: Vec<(String, String, Vec<i32>)> = sqlx::query_as(
        "SELECT prompt, answer, citation_indices FROM quiz_questions WHERE path_id = $1 ORDER BY position",
    )
    .bind(path)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        saved,
        vec![
            (FIRST.into(), WEIGHT.into(), vec![1]),
            (SECOND.into(), FORMULA.into(), vec![1])
        ]
    );
    let url = format!("/questions/{}/answer", first["id"].as_str().unwrap());
    let submit = || send(&app, &url, &guest, json!({"answer":"m/g"}));
    for _ in 0..failures {
        assert_eq!(submit().await.status(), StatusCode::BAD_GATEWAY);
    }
    let attempts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM review_attempts a JOIN learning_paths p USING (learner_id) WHERE p.id = $1",
    ).bind(path).fetch_one(&pool).await.unwrap();
    assert_eq!(attempts, 0);
    let result = read(submit().await, StatusCode::OK).await;
    assert_eq!(result["grade"], "incorrect");
    assert!(result["feedback"].as_str().unwrap().starts_with("You "));
    assert_eq!(result["sources"][0]["uri"], "https://example.org/weight");
    assert_eq!(result["suggestions"], WIDGET);
}

#[tokio::test]
async fn exhausted_search_quota_releases_the_failed_grounding_and_saves_no_quiz() {
    let (app, pool, guest, path, calls) =
        seeded(vec![StatusCode::TOO_MANY_REQUESTS.into_response()]).await;
    assert_eq!(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({}))
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let ledger: (i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce((SELECT sum(reserved_micros)::bigint FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1), 0::bigint),
                (SELECT count(*) FROM quiz_questions WHERE path_id = $1),
                (SELECT count(*) FROM gemini_reservations WHERE state = 'open' AND learner_id = (SELECT learner_id FROM learning_paths WHERE id = $1))",
    )
    .bind(path)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ledger, (0, 0, 0));
}

#[tokio::test]
async fn one_fallback_grounding_request_can_recover_sources() {
    let (app, pool, guest, path, calls) = seeded(vec![
        ungrounded_grounding(),
        Json(grounding()).into_response(),
        drafts(),
    ])
    .await;
    let first = read(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({})).await,
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(first["prompt"], FIRST);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let saved: Vec<(String, String, Vec<i32>)> = sqlx::query_as(
        "SELECT prompt, answer, citation_indices FROM quiz_questions WHERE path_id = $1 ORDER BY position",
    )
    .bind(path)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        saved,
        vec![
            (FIRST.into(), WEIGHT.into(), vec![1]),
            (SECOND.into(), FORMULA.into(), vec![1])
        ]
    );
    let reserved: i64 = sqlx::query_scalar(
        "SELECT reserved_micros FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1",
    )
    .bind(path)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reserved, 14_465);
}

#[tokio::test]
async fn ungrounded_searches_offer_a_retry_and_leave_no_open_reservation() {
    let (app, pool, guest, path, calls) =
        seeded(vec![ungrounded_grounding(), ungrounded_grounding()]).await;
    let failure = read(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({})).await,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(
        failure["error"],
        "We couldn’t ground this lesson in reliable web sources. Try again, or choose another lesson."
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let ledger: (i64, i64, i64) = sqlx::query_as(
        "SELECT reserved_micros, (SELECT count(*) FROM quiz_questions WHERE path_id = $1),
                (SELECT count(*) FROM gemini_reservations WHERE state = 'open' AND learner_id = (SELECT learner_id FROM learning_paths WHERE id = $1))
         FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1",
    )
    .bind(path)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ledger, (310, 0, 0));
}

#[tokio::test]
async fn grounded_quiz_settles_token_and_reported_search_costs_in_both_ledgers() {
    let (app, pool, guest, path, calls) = seeded_isolated(vec![
        Json(grounding_with_queries(json!(["weight", "mass"]))).into_response(),
        drafts(),
    ])
    .await;
    assert_eq!(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({}))
            .await
            .status(),
        StatusCode::CREATED
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let ledgers: Vec<(String, i64)> =
        sqlx::query_as("SELECT scope, reserved_micros FROM gemini_spend")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(ledgers.len(), 2);
    assert!(ledgers.iter().all(|(_, micros)| *micros == 28_310));
    let reservations: Vec<(i64, String)> =
        sqlx::query_as("SELECT micros, state FROM gemini_reservations ORDER BY created_at")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        reservations,
        vec![(28_155, "billable".into()), (155, "billable".into())]
    );
}

#[tokio::test]
async fn unreadable_draft_is_retried_without_losing_grounded_questions() {
    let (app, pool, guest, path, calls) = seeded(vec![
        Json(grounding()).into_response(),
        candidate("MAX_TOKENS", "incomplete".into()),
        drafts(),
    ])
    .await;
    let first = read(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({})).await,
        StatusCode::CREATED,
    )
    .await;
    assert_eq!(first["prompt"], FIRST);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let saved: Vec<(String, Vec<i32>)> = sqlx::query_as(
        "SELECT prompt, citation_indices FROM quiz_questions WHERE path_id = $1 ORDER BY position",
    )
    .bind(path)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        saved,
        vec![(FIRST.into(), vec![1]), (SECOND.into(), vec![1])]
    );
    let reserved: i64 = sqlx::query_scalar(
        "SELECT reserved_micros FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1",
    )
    .bind(path)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reserved, 14_465);
}

#[tokio::test]
async fn grounding_reservation_still_enforces_the_learner_cap_before_provider_calls() {
    let (app, pool, guest, path, calls) = seeded_with_user_limit(43_999, vec![]).await;
    assert_eq!(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({}))
            .await
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let ledger: (i64, i64) = sqlx::query_as(
        "SELECT coalesce((SELECT sum(reserved_micros)::bigint FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1), 0::bigint),
                (SELECT count(*) FROM quiz_questions WHERE path_id = $1)",
    )
    .bind(path)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ledger, (0, 0));
}

fn wav(samples: u32) -> Vec<u8> {
    let size = samples * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(24_000u32.to_le_bytes());
    bytes.extend(48_000u32.to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    bytes.resize(44 + size as usize, 0);
    bytes
}

fn audio(bytes: &[u8]) -> Response {
    use base64::{Engine, engine::general_purpose::STANDARD};
    Json(json!({"candidates":[{"finishReason":"STOP","content":{
        "role":"model","parts":[{"inlineData":{"mimeType":"audio/wav","data":STANDARD.encode(bytes)}}]
    }}]})).into_response()
}

#[tokio::test]
async fn speech_is_private_after_reveal_and_releases_failed_attempts_without_blocking_the_quiz() {
    let clip = wav(24_000 * 30);
    let (app, pool, guest, path, calls) = seeded_with_speech(
        Some(198_000),
        vec![
            Json(grounding()).into_response(),
            drafts(),
            candidate("STOP", verdict("partial", HINT, 1)),
            audio(&clip),
            audio(&wav(100)[..200]),
            audio(&wav(24_000 * 30 + 1)),
            StatusCode::TOO_MANY_REQUESTS.into_response(),
            StatusCode::TOO_MANY_REQUESTS.into_response(),
            candidate("STOP", verdict("correct", CORRECT_FEEDBACK, 1)),
        ],
    )
    .await;
    let first = read(
        send(&app, &format!("/quizzes/{path}/1"), &guest, json!({})).await,
        StatusCode::CREATED,
    )
    .await;
    let question = format!("/questions/{}", first["id"].as_str().unwrap());
    let speech = format!("{question}/speech");
    assert_eq!(
        send(&app, &speech, &guest, json!({})).await.status(),
        StatusCode::NOT_FOUND
    );
    let url = format!("{question}/answer");
    let submit = || send(&app, &url, &guest, json!({"answer":APPROXIMATE}));
    let result = read(submit().await, StatusCode::OK).await;
    assert_eq!(result["speechUrl"], speech);
    let other = cookie(&send(&app, "/", "", Value::Null).await);
    assert_eq!(
        send(&app, &speech, &other, json!({})).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let response = send(&app, &speech, &guest, json!({})).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/wav");
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        to_bytes(response.into_body(), clip.len()).await.unwrap(),
        clip
    );
    for (status, attempts) in [
        (StatusCode::BAD_GATEWAY, 5),
        (StatusCode::BAD_GATEWAY, 6),
        (StatusCode::TOO_MANY_REQUESTS, 7),
        (StatusCode::TOO_MANY_REQUESTS, 8),
    ] {
        assert_eq!(
            send(&app, &speech, &guest, json!({})).await.status(),
            status
        );
        assert_eq!(calls.load(Ordering::SeqCst), attempts);
    }
    let reserved: i64 = sqlx::query_scalar("SELECT reserved_micros FROM gemini_spend JOIN learning_paths ON scope = learner_id::text WHERE id = $1")
        .bind(path).fetch_one(&pool).await.unwrap();
    assert_eq!(reserved, 47_465);
    sqlx::query("UPDATE quiz_questions SET verified_at = now() - interval '31 minutes' WHERE path_id = $1 AND position = 1")
        .bind(path).execute(&pool).await.unwrap();
    let retry = read(submit().await, StatusCode::OK).await;
    assert_eq!(retry["feedback"], HINT);
    assert!(retry.get("speechUrl").is_none());
    assert_eq!(
        send(&app, &speech, &guest, json!({})).await.status(),
        StatusCode::NOT_FOUND
    );
    let next = format!(
        "/questions/{}/answer",
        result["next"]["id"].as_str().unwrap()
    );
    let result = read(
        send(&app, &next, &guest, json!({"answer":CORRECT})).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["answer"], FORMULA);
}
