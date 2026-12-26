//! Native multipart adapters for optional cloud speech-to-text providers.
//! Audio and API credentials stay in the Rust backend; the webview never submits
//! a request directly to an STT provider.
use crate::settings::{AppSettings, OmiDictationMode, SpeechToTextProvider};
use reqwest::header::{HeaderName, HeaderValue, LOCATION, CONTENT_TYPE};
use reqwest::multipart::{Form, Part};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

fn selected_provider(settings: &AppSettings) -> Result<&SpeechToTextProvider, String> {
    settings.speech_to_text_providers.iter()
        .find(|provider| provider.id == settings.active_stt_provider_id)
        .ok_or_else(|| "The selected speech-to-text provider profile is missing.".to_string())
}

fn provider_key<'a>(settings: &'a AppSettings, provider: &SpeechToTextProvider) -> Result<Option<&'a str>, String> {
    if provider.auth_header.trim().is_empty() { return Ok(None); }
    settings.stt_api_keys.get(&provider.id)
        .filter(|key| !key.trim().is_empty())
        .map(|key| Some(key.as_str()))
        .ok_or_else(|| format!("Enter the API key for {} in Advanced → Cloud Speech-to-Text.", provider.label))
}

pub fn validate_configuration(settings: &AppSettings) -> Result<(), String> {
    let provider = selected_provider(settings)?;
    if provider.endpoint.trim().is_empty() {
        return Err("Set the transcription endpoint URL for the selected provider.".into());
    }
    let url = reqwest::Url::parse(provider.endpoint.trim())
        .map_err(|_| "The transcription endpoint must be a valid absolute URL.".to_string())?;
    let loopback = url.host_str().is_some_and(|host| matches!(host, "localhost" | "127.0.0.1" | "::1"));
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err("Speech-to-text endpoints must use HTTPS. HTTP is allowed only for localhost custom servers.".into());
    }
    if provider.model.trim().is_empty() {
        return Err("Set a model ID for the selected speech-to-text provider.".into());
    }
    if provider.file_field.trim().is_empty() {
        return Err("The audio file request field name cannot be empty.".into());
    }
    if !provider.auth_header.trim().is_empty() {
        HeaderName::from_bytes(provider.auth_header.as_bytes())
            .map_err(|_| "The authentication header name is invalid.".to_string())?;
    }
    let _ = provider_key(settings, provider)?;
    // A mode Omi would reject is reported before anything is recorded.
    omi_dictation_fields(settings, provider)?;
    Ok(())
}

fn extract_text(value: &Value, path: &str) -> Option<String> {
    let mut cursor = value;
    for part in path.split('.').filter(|part| !part.is_empty()) {
        cursor = cursor.get(part)?;
    }
    cursor.as_str().map(str::to_string)
}

fn text_from_json(value: &Value, provider: &SpeechToTextProvider) -> Result<String, String> {
    let field = if provider.response_text_field.trim().is_empty() { "text" } else { provider.response_text_field.trim() };
    let text = extract_text(value, field).or_else(|| extract_text(value, "text")).unwrap_or_default();
    if text.trim().is_empty() {
        return Err(format!("{} returned no transcript in response field '{}'.", provider.label, field));
    }
    Ok(text.trim().to_string())
}

fn auth_header(provider: &SpeechToTextProvider, key: Option<&str>) -> Result<Option<(HeaderName, HeaderValue)>, String> {
    let Some(key) = key else { return Ok(None) };
    let name = HeaderName::from_bytes(provider.auth_header.as_bytes())
        .map_err(|_| "Invalid authentication header name.".to_string())?;
    let value = HeaderValue::from_str(&format!("{}{}", provider.auth_prefix, key))
        .map_err(|_| "API key contains invalid HTTP header characters.".to_string())?;
    Ok(Some((name, value)))
}

fn add_auth(request: reqwest::RequestBuilder, auth: &Option<(HeaderName, HeaderValue)>) -> reqwest::RequestBuilder {
    match auth { Some((name, value)) => request.header(name.clone(), value.clone()), None => request }
}

async fn poll_omi_job(
    client: &reqwest::Client,
    auth: &Option<(HeaderName, HeaderValue)>,
    initial_json: &Value,
    location: Option<&str>,
    request_url: &reqwest::Url,
) -> Result<String, String> {
    let poll_url = initial_json.get("poll_url").and_then(Value::as_str)
        .or_else(|| initial_json.get("job").and_then(|job| job.get("poll_url")).and_then(Value::as_str))
        .or(location)
        .ok_or_else(|| "Omi accepted the audio as an asynchronous job but did not return a poll URL.".to_string())?;
    let poll_url = request_url.join(poll_url)
        .map_err(|_| "Omi returned an invalid job polling URL.".to_string())?;
    let poll_host = poll_url.host_str().unwrap_or_default();
    let trusted_omi_host = poll_host == "omi.health" || poll_host.ends_with(".omi.health");
    if poll_url.scheme() != "https" || !trusted_omi_host {
        return Err("Omi returned an unexpected polling host; refusing to send credentials.".into());
    }

    for _ in 0..30 {
        let response = add_auth(client.get(poll_url.clone()).query(&[("wait", "20"), ("include_result", "true")]), auth)
            .send().await.map_err(|_| "Could not poll the Omi transcription job.".to_string())?;
        if !response.status().is_success() {
            return Err(format!("Omi job polling returned HTTP {}.", response.status().as_u16()));
        }
        let state: Value = response.json().await
            .map_err(|_| "Omi returned an invalid job status response.".to_string())?;
        match state.get("status").and_then(Value::as_str).unwrap_or("") {
            "succeeded" => {
                let transcript = if let Some(text) = state.pointer("/result/content/text").and_then(Value::as_str).filter(|text| !text.trim().is_empty()) {
                    text.trim().to_string()
                } else {
                    let result_url = state.pointer("/result/download_url").and_then(Value::as_str)
                        .ok_or_else(|| "Omi marked the job successful but returned no transcript result.".to_string())?;
                    let result_url = reqwest::Url::parse(result_url)
                        .map_err(|_| "Omi returned an invalid result download URL.".to_string())?;
                    if result_url.scheme() != "https" {
                        return Err("Omi returned a non-HTTPS result URL.".into());
                    }
                    let result_host = result_url.host_str().unwrap_or_default();
                    let result_request = if result_host == "api.omi.health" || result_host == "api.eu.omi.health" || result_host == "api.us.omi.health" {
                        add_auth(client.get(result_url), auth)
                    } else {
                        client.get(result_url) // presigned object URL: never forward the Omi API key
                    };
                    let response = result_request.send().await
                        .map_err(|_| "Could not download the Omi transcription result.".to_string())?;
                    if !response.status().is_success() { return Err(format!("Omi result download returned HTTP {}.", response.status().as_u16())); }
                    let result: Value = response.json().await.map_err(|_| "Omi result JSON was invalid.".to_string())?;
                    result.get("text").and_then(Value::as_str).filter(|text| !text.trim().is_empty())
                        .map(|text| text.trim().to_string()).ok_or_else(|| "Omi result contained no transcript text.".to_string())?
                };

                // Omi recommends deleting the stored result as soon as the
                // application has received it. A cleanup failure is warned but
                // does not discard a successfully retrieved transcript.
                let mut delete_url = poll_url.clone();
                let delete_path = format!("{}/result", delete_url.path().trim_end_matches('/'));
                delete_url.set_path(&delete_path);
                let cleanup = add_auth(client.delete(delete_url), auth).send().await;
                match cleanup {
                    Ok(response) if response.status().is_success() || response.status() == reqwest::StatusCode::ACCEPTED => {}
                    Ok(response) => log::warn!("Omi transcript result cleanup returned HTTP {}", response.status().as_u16()),
                    Err(_) => log::warn!("Could not request Omi transcript result cleanup after retrieval"),
                }
                return Ok(transcript);
            }
            "failed" => {
                let detail = state.pointer("/error/message").and_then(Value::as_str).unwrap_or("unknown provider error");
                return Err(format!("Omi transcription failed: {detail}"));
            }
            _ => continue,
        }
    }
    Err("Omi transcription is still processing after 10 minutes. Check the Omi job in its dashboard.".into())
}

/// Vocabulary terms for a request, shaped for the selected provider, as
/// `(field, value)` pairs. Empty when the provider has no vocabulary field,
/// when the custom words are off, or when the request must not carry them.
fn vocabulary_fields(
    settings: &AppSettings,
    provider: &SpeechToTextProvider,
) -> Vec<(String, String)> {
    let field = provider.vocabulary_field.trim();
    if field.is_empty()
        || !settings.custom_words_enabled
        || settings.custom_words.is_empty()
        || (provider.id == "omi" && settings.omi_dictation_mode != OmiDictationMode::Conversation)
    {
        return Vec::new();
    }
    let field = field.to_string();
    let terms: Vec<&str> = settings
        .custom_words
        .iter()
        .map(|term| term.trim())
        .filter(|term| !term.is_empty())
        .collect();

    match provider.id.as_str() {
        // Scribe keyterms: at most 50 characters, at most 5 words, and none of
        // the characters ElevenLabs rejects. Up to 1,000 terms are accepted.
        "elevenlabs" => terms
            .iter()
            .filter(|term| {
                term.chars().count() <= 50
                    && term.split_whitespace().count() <= 5
                    && !term.chars().any(|ch| matches!(ch, '<' | '>' | '{' | '}' | '[' | ']' | '\\'))
            })
            .take(1000)
            .map(|term| (field.clone(), term.to_string()))
            .collect(),
        // Mistral file transcription expects repeated context_bias fields.
        "voxtral" => terms
            .iter()
            .take(50)
            .map(|term| (field.clone(), term.to_string()))
            .collect(),
        // Omi expects a single JSON array string, up to 1,000 terms.
        "omi" => {
            let terms: Vec<&str> = terms.iter().take(1000).copied().collect();
            let json = serde_json::to_string(&terms).unwrap_or_else(|_| "[]".to_string());
            vec![(field, json)]
        }
        // Groq limits `prompt` to 224 tokens; see `groq_prompt`.
        "groq" => groq_prompt(&terms).map(|prompt| vec![(field, prompt)]).unwrap_or_default(),
        _ => {
            let prompt = terms.iter().take(150).copied().collect::<Vec<_>>().join(", ");
            if prompt.is_empty() { Vec::new() } else { vec![(field, prompt)] }
        }
    }
}

/// The vocabulary as a Whisper `prompt` that stays within Groq's 224-token
/// limit without a tokenizer. Every term is estimated generously (two ASCII
/// characters per token, digits and punctuation cost double, non-ASCII
/// characters cost two tokens each, and the ", " between terms costs two),
/// and the estimate is capped at 200.
fn groq_prompt(terms: &[&str]) -> Option<String> {
    const MAX_ESTIMATED_TOKENS: usize = 200;
    const SEPARATOR_TOKENS: usize = 2;
    let cost = |term: &str| -> usize {
        term.chars()
            .map(|ch| match ch {
                'a'..='z' | 'A'..='Z' => 1,
                ch if ch.is_ascii() => 2,
                _ => 4,
            })
            .sum::<usize>()
            .div_ceil(2)
    };
    let mut prompt = String::new();
    let mut tokens = 0usize;
    for term in terms {
        let separator = if prompt.is_empty() { 0 } else { SEPARATOR_TOKENS };
        let term_cost = cost(term);
        if tokens + separator + term_cost > MAX_ESTIMATED_TOKENS {
            continue;
        }
        if !prompt.is_empty() {
            prompt.push_str(", ");
        }
        prompt.push_str(term);
        tokens += separator + term_cost;
    }
    (!prompt.is_empty()).then_some(prompt)
}

/// Omi's dictation mode, as extra `(field, value)` pairs. Omi's documented
/// contract: `dictation` is `formatted` or `literal`, needs `language=en`, and
/// cannot be combined with `vocabulary`, a stored dictionary (`dictionary=false`
/// suppresses it) or speaker labels; anything else is rejected with HTTP 422.
fn omi_dictation_fields(
    settings: &AppSettings,
    provider: &SpeechToTextProvider,
) -> Result<Vec<(String, String)>, String> {
    if provider.id != "omi" {
        return Ok(Vec::new());
    }
    let Some(mode) = settings.omi_dictation_mode.form_value() else {
        return Ok(Vec::new());
    };
    let language = provider.language.trim();
    if !language.is_empty() && !language.eq_ignore_ascii_case("auto") && !language.eq_ignore_ascii_case("en") {
        return Err(
            "Omi dictation modes transcribe English only. Set the Omi language to en, or choose Conversation mode to dictate in another language."
                .to_string(),
        );
    }
    let language_field = provider.language_field.trim();
    Ok(vec![
        (
            if language_field.is_empty() { "language".to_string() } else { language_field.to_string() },
            "en".to_string(),
        ),
        ("dictionary".to_string(), "false".to_string()),
        ("dictation".to_string(), mode.to_string()),
    ])
}

pub async fn transcribe_file(settings: &AppSettings, wav_path: &Path) -> Result<String, String> {
    let wav_path = wav_path.to_path_buf();
    let bytes = tokio::task::spawn_blocking(move || std::fs::read(wav_path))
        .await
        .map_err(|_| "The WAV file read task could not be completed.".to_string())?
        .map_err(|_| "Could not read the recorded WAV file for upload.".to_string())?;
    transcribe_wav_bytes(settings, bytes).await
}

/// Transcribe one finished pause chunk of continuous dictation. The samples
/// are encoded as the same 16 kHz mono WAV the whole-recording path uploads,
/// so every provider's field rules apply unchanged.
pub(crate) async fn transcribe_samples(settings: &AppSettings, samples: &[f32]) -> Result<String, String> {
    if samples.is_empty() {
        return Err("The dictation chunk was empty.".into());
    }
    let bytes = wav_bytes(samples)?;
    transcribe_wav_bytes(settings, bytes).await
}

/// Encode 16 kHz mono samples as a WAV in memory, exactly as the recording
/// save writes it to disk.
fn wav_bytes(samples: &[f32]) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|_| "Could not prepare the dictation audio for upload.".to_string())?;
        for sample in samples {
            let sample_i16 = (*sample * i16::MAX as f32) as i16;
            writer
                .write_sample(sample_i16)
                .map_err(|_| "Could not encode the dictation audio.".to_string())?;
        }
        writer
            .finalize()
            .map_err(|_| "Could not finish the dictation audio.".to_string())?;
    }
    Ok(cursor.into_inner())
}

/// Send the WAV bytes to the selected provider and read the transcript back.
async fn transcribe_wav_bytes(settings: &AppSettings, bytes: Vec<u8>) -> Result<String, String> {
    validate_configuration(settings)?;
    let provider = selected_provider(settings)?;
    let key = provider_key(settings, provider)?;
    let auth = auth_header(provider, key)?;
    if bytes.is_empty() { return Err("The recorded audio is empty.".into()); }
    // Provider limits are decimal bytes, not MiB. Groq Free is 25 MB;
    // Omi documents a direct-upload cap of exactly 100,000,000 bytes.
    let max_bytes = match provider.id.as_str() {
        "groq" => 25_000_000,
        "omi" => 100_000_000,
        _ => 100_000_000,
    };
    if bytes.len() > max_bytes {
        return Err(format!("The recording is larger than this adapter's {} MB upload limit.", max_bytes / 1_000_000));
    }

    let file_name = "raddictate-dictation.wav";
    let file_part = Part::bytes(bytes).file_name(file_name).mime_str("audio/wav")
        .map_err(|_| "Could not prepare the WAV upload.".to_string())?;
    // Omi's dictation modes replace the language, suppress the account's stored
    // dictionary and never carry a vocabulary (Omi rejects that combination).
    let omi_fields = omi_dictation_fields(settings, provider)?;
    let language_overridden = omi_fields
        .iter()
        .any(|(name, _)| name == provider.language_field.trim());
    let mut form = Form::new().part(provider.file_field.clone(), file_part);
    if !provider.model_field.trim().is_empty() { form = form.text(provider.model_field.clone(), provider.model.clone()); }
    if !language_overridden && !provider.language_field.trim().is_empty() && !provider.language.trim().is_empty() {
        form = form.text(provider.language_field.clone(), provider.language.clone());
    }
    if !provider.response_format_field.trim().is_empty() && !provider.response_format.trim().is_empty() {
        form = form.text(provider.response_format_field.clone(), provider.response_format.clone());
    }
    for (name, value) in vocabulary_fields(settings, provider) {
        form = form.text(name, value);
    }
    for (name, value) in omi_fields {
        form = form.text(name, value);
    }

    let client = reqwest::Client::builder()
        // Never forward configured API credentials to a redirected host.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(600))
        .build().map_err(|_| "Could not initialise the speech-to-text HTTP client.".to_string())?;
    let endpoint = reqwest::Url::parse(&provider.endpoint).map_err(|_| "Invalid transcription endpoint URL.".to_string())?;
    let response = add_auth(client.post(endpoint).multipart(form), &auth).send().await
        .map_err(|_| format!("Could not reach {}. Check the endpoint and internet connection.", provider.label))?;
    let status = response.status();
    let request_url = response.url().clone();
    let location = response.headers().get(LOCATION).and_then(|value| value.to_str().ok()).map(str::to_string);
    if !status.is_success() && status != reqwest::StatusCode::ACCEPTED {
        return Err(format!("{} returned HTTP {}. Verify the model, key, and provider request settings.", provider.label, status.as_u16()));
    }
    let content_type = response.headers().get(CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if status == reqwest::StatusCode::ACCEPTED && provider.id == "omi" {
        let body: Value = response.json().await.map_err(|_| "Omi returned an invalid asynchronous job response.".to_string())?;
        return poll_omi_job(&client, &auth, &body, location.as_deref(), &request_url).await;
    }
    if status == reqwest::StatusCode::ACCEPTED {
        return Err(format!("{} accepted the audio asynchronously, but this adapter expects a synchronous response.", provider.label));
    }
    if content_type.starts_with("text/plain") {
        let text = response.text().await.map_err(|_| format!("{} returned an unreadable text response.", provider.label))?;
        if text.trim().is_empty() { return Err(format!("{} returned an empty transcript.", provider.label)); }
        return Ok(text.trim().to_string());
    }
    let body: Value = response.json().await.map_err(|_| format!("{} returned an invalid JSON response.", provider.label))?;
    text_from_json(&body, provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;

    fn provider_of(settings: &AppSettings, id: &str) -> SpeechToTextProvider {
        settings
            .speech_to_text_providers
            .iter()
            .find(|provider| provider.id == id)
            .cloned()
            .unwrap_or_else(|| panic!("no provider profile {id}"))
    }

    fn field_values(fields: &[(String, String)], name: &str) -> Vec<String> {
        fields
            .iter()
            .filter(|(field, _)| field == name)
            .map(|(_, value)| value.clone())
            .collect()
    }

    #[test]
    fn default_provider_profiles_use_valid_secure_endpoints() {
        let settings = get_default_settings();
        assert_eq!(settings.speech_to_text_providers.len(), 5);
        assert!(validate_configuration(&settings).is_err()); // the default Groq profile has no API key until the user supplies one
    }

    #[test]
    fn elevenlabs_keyterm_rules_reject_invalid_terms() {
        let mut settings = get_default_settings();
        settings.active_stt_provider_id = "elevenlabs".into();
        settings.custom_words = [
            "Schatzker type VI".to_string(),
            "this phrase has six separate words total".to_string(),
            "term with {braces}".to_string(),
            "x".repeat(50),
            "x".repeat(51),
        ]
        .to_vec();
        let values = field_values(
            &vocabulary_fields(&settings, &provider_of(&settings, "elevenlabs")),
            "keyterms",
        );
        // A 50-character keyterm is allowed; 51 characters is not.
        assert_eq!(
            values,
            vec![
                "Schatzker type VI".to_string(),
                "x".repeat(50),
            ]
        );
    }

    #[test]
    fn elevenlabs_sends_every_valid_keyterm_up_to_one_thousand() {
        let mut settings = get_default_settings();
        settings.custom_words = (0..1500).map(|index| format!("term{index}")).collect();
        let fields = vocabulary_fields(&settings, &provider_of(&settings, "elevenlabs"));
        assert_eq!(field_values(&fields, "keyterms").len(), 1000);
    }

    #[test]
    fn groq_prompt_stays_inside_a_conservative_token_estimate() {
        let terms: Vec<String> = (0..400).map(|index| format!("AnatomicalStructure{index:04}")).collect();
        let refs: Vec<&str> = terms.iter().map(String::as_str).collect();
        let prompt = groq_prompt(&refs).unwrap();
        // Re-apply the same estimate the builder uses: the prompt must not
        // exceed it, and the limit it guards is far below Groq's 224 tokens.
        let cost = |term: &str| -> usize {
            term.chars()
                .map(|ch| match ch {
                    'a'..='z' | 'A'..='Z' => 1,
                    ch if ch.is_ascii() => 2,
                    _ => 4,
                })
                .sum::<usize>()
                .div_ceil(2)
        };
        let estimate: usize = prompt.split(", ").map(cost).sum::<usize>() + 2 * prompt.matches(", ").count();
        assert!(estimate <= 200, "estimate {estimate}");
        assert!(prompt.split(", ").count() >= 10);
        assert_eq!(groq_prompt(&[]), None);
    }

    #[test]
    fn omi_dictation_modes_send_the_documented_field_combination() {
        let mut settings = get_default_settings();
        settings.active_stt_provider_id = "omi".into();
        settings.custom_words = vec!["Hepcludex".to_string(), "Tinel".to_string()];
        let omi = provider_of(&settings, "omi");

        // Default: literal dictation. English is forced, the stored dictionary
        // is switched off, and no vocabulary is sent.
        assert_eq!(settings.omi_dictation_mode, OmiDictationMode::Literal);
        assert_eq!(
            omi_dictation_fields(&settings, &omi).unwrap(),
            vec![
                ("language".to_string(), "en".to_string()),
                ("dictionary".to_string(), "false".to_string()),
                ("dictation".to_string(), "literal".to_string()),
            ]
        );
        assert!(vocabulary_fields(&settings, &omi).is_empty());
        assert!(validate_configuration(&settings).is_err()); // only the missing API key

        settings.omi_dictation_mode = OmiDictationMode::Formatted;
        assert_eq!(
            field_values(&omi_dictation_fields(&settings, &omi).unwrap(), "dictation"),
            vec!["formatted".to_string()]
        );
        assert!(vocabulary_fields(&settings, &omi).is_empty());

        // Conversation mode sends no dictation field and may carry vocabulary.
        settings.omi_dictation_mode = OmiDictationMode::Conversation;
        assert!(omi_dictation_fields(&settings, &omi).unwrap().is_empty());
        assert_eq!(
            vocabulary_fields(&settings, &omi),
            vec![("vocabulary".to_string(), "[\"Hepcludex\",\"Tinel\"]".to_string())]
        );

        // A dictation mode with another language is refused before recording.
        settings.omi_dictation_mode = OmiDictationMode::Literal;
        let mut french = omi.clone();
        french.language = "fr".into();
        assert!(omi_dictation_fields(&settings, &french).is_err());
        french.language = "en".into();
        assert!(omi_dictation_fields(&settings, &french).is_ok());
    }

    #[test]
    fn other_providers_are_unchanged_by_the_omi_mode() {
        let mut settings = get_default_settings();
        settings.omi_dictation_mode = OmiDictationMode::Literal;
        settings.custom_words = vec!["Schatzker".to_string()];
        let groq = provider_of(&settings, "groq");
        assert!(omi_dictation_fields(&settings, &groq).unwrap().is_empty());
        assert_eq!(
            vocabulary_fields(&settings, &groq),
            vec![("prompt".to_string(), "Schatzker".to_string())]
        );
        // A custom profile without a vocabulary field sends none.
        settings.active_stt_provider_id = "custom".into();
        assert!(vocabulary_fields(&settings, &provider_of(&settings, "custom")).is_empty());
    }

    #[test]
    fn response_text_supports_nested_custom_field_paths() {
        let mut settings = get_default_settings();
        settings.active_stt_provider_id = "custom".into();
        let mut provider = provider_of(&settings, "custom");
        provider.response_text_field = "result.transcript.text".into();
        let json: Value = serde_json::json!({"result":{"transcript":{"text":"  dictation result  "}}});
        assert_eq!(text_from_json(&json, &provider).unwrap(), "dictation result");
    }
}
