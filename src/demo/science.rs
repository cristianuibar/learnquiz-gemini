use axum::{Json, http::StatusCode};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct Lesson {
    title: &'static str,
    objective: &'static str,
    #[serde(skip)]
    facts: [&'static str; 2],
    #[serde(skip)]
    questions: [Question; 2],
}

#[derive(Serialize)]
struct Question {
    prompt: &'static str,
    answer: &'static str,
    #[serde(skip)]
    correct: &'static str,
    #[serde(skip)]
    incorrect: &'static str,
}

static LESSONS: [Lesson; 3] = [
    Lesson {
        title: "From ocean to air",
        objective: "Explain how water leaves the ocean and what powers that change.",
        facts: [
            "Water leaves a lake through evaporation as liquid turns into vapor.",
            "Energy from the sun helps water molecules escape the ocean surface.",
        ],
        questions: [
            Question {
                prompt: "What process turns liquid water at the surface of a lake into vapor?",
                answer: "evaporation",
                correct: "You got it: evaporation is how water molecules escape into the air as a gas.",
                incorrect: "You are close to the water cycle, but this step is evaporation, like a puddle drying up.",
            },
            Question {
                prompt: "What star supplies the energy that drives ocean evaporation?",
                answer: "sun",
                correct: "You are right: energy from the Sun helps water molecules escape the ocean surface.",
                incorrect: "You need the Sun here because its heat gives surface water the energy to evaporate.",
            },
        ],
    },
    Lesson {
        title: "Inside a cloud",
        objective: "Describe how cooling water vapor forms droplets in clouds.",
        facts: [
            "Cooling air leads to condensation as water vapor forms tiny droplets.",
            "A cloud droplet is liquid water even though vapor is a gas.",
        ],
        questions: [
            Question {
                prompt: "What process turns water vapor into tiny droplets in a cloud?",
                answer: "condensation",
                correct: "You named it correctly: condensation turns invisible vapor into visible droplets.",
                incorrect: "You are looking for condensation, the same change that fogs up a cold window.",
            },
            Question {
                prompt: "What state of matter is water in when it forms a droplet?",
                answer: "liquid",
                correct: "You have it: a droplet is a tiny ball of liquid water.",
                incorrect: "You should choose liquid because a droplet is liquid water, while vapor is a gas.",
            },
        ],
    },
    Lesson {
        title: "Back to Earth",
        objective: "Identify ways water falls from clouds back to Earth.",
        facts: [
            "Rain, snow, sleet and hail are forms of precipitation falling from clouds.",
            "Ice crystals join into snow that falls from clouds in flakes.",
        ],
        questions: [
            Question {
                prompt: "What term covers rain, snow, sleet and hail falling from clouds?",
                answer: "precipitation",
                correct: "You are correct: precipitation brings water back to the surface in several forms.",
                incorrect: "You need the umbrella term precipitation, which includes both drops and ice.",
            },
            Question {
                prompt: "What falls from clouds as flakes of ice crystals?",
                answer: "snow",
                correct: "You spotted it: ice crystals can join together to form snowflakes.",
                incorrect: "You are thinking of frozen precipitation; snow falls in flakes, unlike hail.",
            },
        ],
    },
];

pub(super) async fn generate(Json(body): Json<Value>) -> Result<Json<Value>, StatusCode> {
    let input = body["contents"][0]["parts"][0]["text"]
        .as_str()
        .ok_or(StatusCode::BAD_REQUEST)?;
    let mut candidate = json!({"finishReason": "STOP"});
    let text = if input == "The water cycle" {
        json!({"lessons": LESSONS}).to_string()
    } else if body["tools"][0]["googleSearch"].is_object() {
        let lesson = LESSONS
            .iter()
            .find(|lesson| lesson.objective == input)
            .ok_or(StatusCode::BAD_REQUEST)?;
        let text = lesson
            .facts
            .iter()
            .enumerate()
            .map(|(index, fact)| format!("{}. {fact}", index + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let supports = lesson
            .facts
            .iter()
            .map(|fact| {
                let start = text.find(fact).unwrap();
                json!({
                    "segment": {"text": fact, "startIndex": start, "endIndex": start + fact.len()},
                    "groundingChunkIndices": [0]
                })
            })
            .collect::<Vec<_>>();
        candidate["groundingMetadata"] = json!({
            "groundingChunks": [{"web": {
                "title": "Sample source · USGS Water Cycle",
                "uri": "https://www.usgs.gov/special-topics/water-science-school/science/water-cycle"
            }}],
            "groundingSupports": supports,
            "webSearchQueries": ["water cycle"],
            "searchEntryPoint": {
                "renderedContent": r#"<a href="https://www.google.com/search?q=water+cycle" target="_blank" rel="noopener noreferrer">Sample Google search · water cycle</a>"#
            }
        });
        text
    } else {
        let data: Value = serde_json::from_str(input).map_err(|_| StatusCode::BAD_REQUEST)?;
        if data["facts"].is_array() {
            let lesson = LESSONS
                .iter()
                .find(|lesson| data["objective"] == lesson.objective)
                .ok_or(StatusCode::BAD_REQUEST)?;
            let drafts = lesson
                .questions
                .iter()
                .enumerate()
                .map(|(index, question)| {
                    json!({
                        "prompt": question.prompt,
                        "answer": question.answer,
                        "fact": index + 1
                    })
                })
                .collect::<Vec<_>>();
            json!(drafts).to_string()
        } else {
            let question = LESSONS
                .iter()
                .flat_map(|lesson| &lesson.questions)
                .find(|question| data["question"] == question.prompt)
                .ok_or(StatusCode::BAD_REQUEST)?;
            if data["verifiedAnswer"] != question.answer || data["citationIndices"] != json!([0]) {
                return Err(StatusCode::BAD_REQUEST);
            }
            let submission = data["submission"].as_str().ok_or(StatusCode::BAD_REQUEST)?;
            let normalized = submission.trim().trim_end_matches('.').to_ascii_lowercase();
            let correct = normalized.strip_prefix("the ").unwrap_or(&normalized) == question.answer;
            json!({
                "grade": if correct { "correct" } else { "incorrect" },
                "feedback": if correct { question.correct } else { question.incorrect },
                "citationIndex": 0
            })
            .to_string()
        }
    };
    candidate["content"] = json!({"parts": [{"text": text}]});
    Ok(Json(json!({"candidates": [candidate]})))
}
