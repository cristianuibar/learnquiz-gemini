use axum::{Json, http::StatusCode};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct Lesson {
    title: &'static str,
    objective: &'static str,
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
        questions: [
            Question {
                prompt: "What process turns liquid water at the surface of a lake into vapor?",
                answer: "evaporation",
                correct: "Exactly. During evaporation, water molecules escape into the air as a gas.",
                incorrect: "The process is evaporation. Think of a puddle drying up on a warm day.",
            },
            Question {
                prompt: "What star supplies the energy that drives ocean evaporation?",
                answer: "sun",
                correct: "Yes. Energy from the Sun helps water molecules escape the ocean surface.",
                incorrect: "The Sun heats the ocean surface, giving water the energy to evaporate.",
            },
        ],
    },
    Lesson {
        title: "Inside a cloud",
        objective: "Describe how cooling water vapor forms droplets in clouds.",
        questions: [
            Question {
                prompt: "What process turns water vapor into tiny droplets in a cloud?",
                answer: "condensation",
                correct: "Yes. Condensation turns invisible vapor into visible droplets.",
                incorrect: "This is condensation. The same change fogs up a cold window.",
            },
            Question {
                prompt: "What state of matter is water in when it forms a droplet?",
                answer: "liquid",
                correct: "Right. A droplet is a tiny ball of liquid water.",
                incorrect: "A droplet is liquid water. Water vapor is the gas it formed from.",
            },
        ],
    },
    Lesson {
        title: "Back to Earth",
        objective: "Identify ways water falls from clouds back to Earth.",
        questions: [
            Question {
                prompt: "What term covers rain, snow, sleet and hail falling from clouds?",
                answer: "precipitation",
                correct: "Yes. Precipitation brings water back to the surface in several forms.",
                incorrect: "The umbrella term is precipitation. It includes both drops and ice.",
            },
            Question {
                prompt: "What falls from clouds as flakes of ice crystals?",
                answer: "snow",
                correct: "Right. Ice crystals can join together to form snowflakes.",
                incorrect: "Snow falls in flakes. Hail falls in lumps of ice.",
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
    } else if let Some(lesson) = LESSONS.iter().find(|lesson| lesson.objective == input) {
        json!(lesson.questions).to_string()
    } else {
        let data: Value = serde_json::from_str(input).map_err(|_| StatusCode::BAD_REQUEST)?;
        let question = LESSONS
            .iter()
            .flat_map(|lesson| &lesson.questions)
            .find(|q| data["question"] == q.prompt)
            .ok_or(StatusCode::BAD_REQUEST)?;
        let answer = question.answer;
        if body["tools"][0]["googleSearch"].is_object() && data["answer"] == answer {
            let text = format!("SUPPORTED\n{answer}");
            candidate["groundingMetadata"] = json!({
                "groundingChunks": [{"web": {
                    "title": "Sample source · USGS Water Cycle",
                    "uri": "https://www.usgs.gov/special-topics/water-science-school/science/water-cycle"
                }}],
                "groundingSupports": [{
                    "segment": {"text": answer, "startIndex": "SUPPORTED\n".len(), "endIndex": text.len()},
                    "groundingChunkIndices": [0]
                }],
                "searchEntryPoint": {
                    "renderedContent": r#"<a href="https://www.google.com/search?q=water+cycle" target="_blank" rel="noopener noreferrer">Sample Google search · water cycle</a>"#
                }
            });
            text
        } else if data["verifiedAnswer"] == answer && data["citationIndices"] == json!([0]) {
            let submission = data["submission"].as_str().ok_or(StatusCode::BAD_REQUEST)?;
            let normalized = submission.trim().trim_end_matches('.').to_ascii_lowercase();
            let correct = normalized.strip_prefix("the ").unwrap_or(&normalized) == answer;
            json!({
                "grade": if correct { "correct" } else { "incorrect" },
                "feedback": if correct { question.correct } else { question.incorrect },
                "citationIndex": 0
            })
            .to_string()
        } else {
            return Err(StatusCode::BAD_REQUEST);
        }
    };
    candidate["content"] = json!({"parts": [{"text": text}]});
    Ok(Json(json!({"candidates": [candidate]})))
}
