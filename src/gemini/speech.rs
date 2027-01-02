use super::{Error, Gemini, candidate_part};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.8-flash-lite-tts:generateContent";
const SECONDS: usize = 30;
const MAX_WAV: usize = 44 + 24_000 * 2 * SECONDS;
const SPEECH_MICROS: i64 = 11_000;

impl Gemini {
    #[cfg(test)]
    pub fn enable_mock_speech(&mut self, user_limit: i64) {
        self.speech_endpoint = Some(self.endpoint.clone());
        self.user_limit = user_limit;
    }

    pub fn speech_available(&self) -> bool {
        self.speech_endpoint.is_some()
    }

    pub async fn speech(&self, learner: Uuid, feedback: &str) -> Result<Vec<u8>, Error> {
        let endpoint = self.speech_endpoint.as_ref().ok_or(Error::Unavailable)?;
        let key = self.key.as_ref().ok_or(Error::Unavailable)?;
        if feedback.trim().is_empty() || feedback.chars().count() > 500 {
            return Err(Error::Unavailable);
        }
        let body = json!({
            "contents": [{"role":"user","parts":[{"text":feedback}]}],
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "maxOutputTokens": 25 * SECONDS,
                "speechConfig": {"voiceConfig":{"voice":"Kore"}}
            }
        });
        let reservation = self.reserve_spend(learner, SPEECH_MICROS).await?;
        let request_id = Uuid::new_v4();
        let call = self
            .start_attempt(&reservation, "speech", request_id, 0)
            .await?;
        let mut response = match self
            .client
            .post(endpoint)
            .header("x-goog-api-key", key.clone())
            .json(&body)
            .send()
            .await
        {
            Ok(response) => response,
            Err(_) => {
                self.finish_attempt(&call, None, "failed").await?;
                self.finish_reservation(&reservation, false).await?;
                return Err(Error::Upstream);
            }
        };
        let status = response.status();
        if !status.is_success() {
            self.finish_attempt(&call, Some(status), "failed").await?;
            self.finish_reservation(&reservation, false).await?;
            if status == StatusCode::TOO_MANY_REQUESTS {
                return Err(Error::Quota);
            }
            return Err(Error::Upstream);
        }
        self.finish_attempt(&call, Some(status), "success").await?;
        self.finish_reservation(&reservation, true).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Upstream)? {
            if bytes.len() + chunk.len() > MAX_WAV.div_ceil(3) * 4 + 16_384 {
                return Err(Error::Upstream);
            }
            bytes.extend_from_slice(&chunk);
        }
        let result: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Upstream)?;
        let audio = &candidate_part(&result["candidates"][0])?["inlineData"];
        if audio["mimeType"] != "audio/wav" {
            return Err(Error::Upstream);
        }
        let wav = STANDARD
            .decode(audio["data"].as_str().ok_or(Error::Upstream)?)
            .map_err(|_| Error::Upstream)?;
        validate_wav(&wav)?;
        Ok(wav)
    }
}

fn validate_wav(wav: &[u8]) -> Result<(), Error> {
    let len = wav.len();
    if !(46..=MAX_WAV).contains(&len)
        || !len.is_multiple_of(2)
        || &wav[..4] != b"RIFF"
        || wav[4..8] != ((len - 8) as u32).to_le_bytes()
        || &wav[8..16] != b"WAVEfmt "
        || wav[16..20] != 16_u32.to_le_bytes()
        || wav[20..22] != 1_u16.to_le_bytes()
        || wav[22..24] != 1_u16.to_le_bytes()
        || wav[24..28] != 24_000_u32.to_le_bytes()
        || wav[28..32] != 48_000_u32.to_le_bytes()
        || wav[32..34] != 2_u16.to_le_bytes()
        || wav[34..36] != 16_u16.to_le_bytes()
        || &wav[36..40] != b"data"
        || wav[40..44] != ((len - 44) as u32).to_le_bytes()
    {
        return Err(Error::Upstream);
    }
    Ok(())
}
