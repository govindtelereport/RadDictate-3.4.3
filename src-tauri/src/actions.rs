#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use crate::apple_intelligence;
use crate::audio_feedback::{play_feedback_sound, play_feedback_sound_blocking, SoundType};
use crate::audio_toolkit::VadPolicy;
use crate::managers::audio::{recording_notice_code, AudioRecordingManager};
use crate::managers::history::HistoryManager;
use crate::managers::model::ModelManager;
use crate::managers::transcription::policy::{live_decode, LiveDecode, ModelTraits};
use crate::managers::transcription::StreamWorkKind;
use crate::managers::transcription::{Transcription, TranscriptionManager};
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::settings::{get_settings, AppSettings, MedicalMarkerRule, OverlayStyle, APPLE_INTELLIGENCE_PROVIDER_ID};
use crate::shortcut;
use crate::tray::{set_tray_state, TrayIconState};
use crate::utils::{
    self, show_processing_overlay, show_recording_overlay, show_transcribing_overlay,
};
use crate::TranscriptionCoordinator;
use log::{debug, error, warn};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_specta::Event;

/// Sent to the main window when a dictation cannot start; the window shows the
/// message as a toast.
#[derive(Clone, serde::Serialize)]
struct RecordingErrorEvent {
    error_type: String,
    detail: Option<String>,
}

/// How a dictation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptionOutcome {
    /// The text was typed.
    Typed,
    /// Nothing was heard, so nothing was typed.
    Empty,
    /// The microphone sent only digital silence (e.g. muted).
    Silent,
    /// Transcribing or pasting failed.
    Failed,
}

/// Emitted when a dictation finishes (not on cancel); onboarding uses it to measure speed.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct TranscriptionCompleteEvent {
    pub outcome: TranscriptionOutcome,
    pub audio_seconds: f64,
    pub wait_seconds: f64,
}

fn emit_transcription_complete(
    app: &AppHandle,
    outcome: TranscriptionOutcome,
    sample_count: usize,
    stop_time: Instant,
) {
    let event = TranscriptionCompleteEvent {
        outcome,
        audio_seconds: sample_count as f64
            / crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE as f64,
        wait_seconds: stop_time.elapsed().as_secs_f64(),
    };
    if let Err(e) = event.emit(app) {
        warn!("Failed to emit transcription complete: {e}");
    }
}

/// Nothing to type: `Silent` if the microphone sent only zeros, else `Empty`.
fn empty_outcome(input_silent: bool) -> TranscriptionOutcome {
    if input_silent {
        TranscriptionOutcome::Silent
    } else {
        TranscriptionOutcome::Empty
    }
}

/// Ends a dictation that has nothing to type. A microphone that sent only
/// digital silence (muted, or the wrong default device) gets a notice, so it
/// doesn't look like the model missed the speech (#1899).
fn finish_without_text(
    app: &AppHandle,
    input_silent: bool,
    sample_count: usize,
    stop_time: Instant,
) {
    if input_silent {
        warn!("The microphone sent only digital silence; nothing was transcribed");
        notices::raise(
            app,
            Notice::new(NoticeCode::MicrophoneSilent, NoticeSource::Dictation),
        );
    } else {
        utils::hide_recording_overlay(app);
    }
    set_tray_state(app, TrayIconState::Idle);
    emit_transcription_complete(app, empty_outcome(input_silent), sample_count, stop_time);
}

/// Ends a dictation whose text was delivered without a paste: SmartCapture
/// took it, or pause chunks already inserted it. A success ends the session's
/// earlier notice, then a failed post-processing is reported.
fn finish_delivered_without_paste(
    app: &AppHandle,
    owns_ui: impl Fn() -> bool,
    post_process_failed: bool,
    sample_count: usize,
    stop_time: Instant,
) {
    let notice = post_process_failed.then(|| {
        Notice::new(NoticeCode::PostProcessFailed, NoticeSource::Dictation)
    });
    match (owns_ui(), notice) {
        (true, Some(notice)) => {
            notices::clear(app, NoticeSource::Dictation);
            notices::raise(app, notice)
        }
        (true, None) => {
            notices::clear(app, NoticeSource::Dictation);
            utils::hide_recording_overlay(app);
        }
        (false, Some(notice)) => notices::raise_without_overlay(app, notice),
        (false, None) => {}
    }
    if owns_ui() {
        set_tray_state(app, TrayIconState::Idle);
    }
    emit_transcription_complete(app, TranscriptionOutcome::Typed, sample_count, stop_time);
}

const CANCELLATION_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Deadline for the whole post-processing step, retries included. The HTTP
/// client only bounds connecting, so an endpoint that accepts the request and
/// never answers would otherwise hold the dictation until a proxy gives up.
const POST_PROCESS_TIMEOUT: Duration = Duration::from_secs(60);

/// Bumped per recording session, so a late paste from an earlier session
/// doesn't reset the tray or hide the overlay of a newer one.
static RECORDING_SESSION: AtomicU64 = AtomicU64::new(0);

/// Drop guard that finishes the transcription pipeline, including immediate
/// model unloading on early exits.
struct FinishGuard(AppHandle, Arc<TranscriptionManager>);
impl Drop for FinishGuard {
    fn drop(&mut self) {
        // The session is over: its cloud-session flag must not leak into a
        // later history or file re-transcription.
        self.1.set_dictation_cloud_session(false);
        // The recording's target window does not outlive its session: a
        // SmartCapture closed after this point belongs to whatever editor it
        // was opened over, not to this recording's (possibly hidden) target.
        self.1.set_incremental_insert_target_window(0);
        self.1.maybe_unload_immediately("transcription session");
        if let Some(c) = self.0.try_state::<TranscriptionCoordinator>() {
            c.notify_processing_finished();
        }
        // The pipeline just freed its large transient buffers (captured PCM,
        // WAV copy, engine scratch); hand the cached pages back to the OS so
        // they don't sit in malloc arenas until they get swapped out (#1792).
        crate::memory::trim_freed_memory();
    }
}

// Shortcut Action Trait
pub trait ShortcutAction: Send + Sync {
    fn start(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str);
    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str);
}

// Transcribe Action
struct TranscribeAction {
    post_process: bool,
    /// The dedicated API key (`transcribe_api`): dictate with the cloud
    /// speech-to-text provider even while the general setting says local.
    use_api: bool,
}

/// Field name for structured output JSON schema
const TRANSCRIPTION_FIELD: &str = "transcription";

/// Strip invisible Unicode characters that some LLMs may insert
fn strip_invisible_chars(s: &str) -> String {
    s.replace(['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}'], "")
}

/// Strip a leading `<think>...</think>` block. Some endpoints can't disable
/// reasoning, and some local servers put the reasoning text into `content`
/// instead of a separate field — without this the user would get the model's
/// chain of thought pasted along with the cleaned transcription.
fn strip_think_block(s: &str) -> &str {
    if let Some(rest) = s.trim_start().strip_prefix("<think>") {
        if let Some(end) = rest.find("</think>") {
            return rest[end + "</think>".len()..].trim_start();
        }
    }
    s
}

/// Build a system prompt from the user's prompt template.
/// Removes `${output}` placeholder since the transcription is sent as the user message.
fn build_system_prompt(prompt_template: &str) -> String {
    prompt_template.replace("${output}", "").trim().to_string()
}

/// Returns `true` when a transcription has no meaningful content to
/// post-process (empty or whitespace-only). Used to skip the post-processing
/// LLM call when nothing was actually transcribed, which would otherwise make
/// the model reply with an error message such as "you need to provide the
/// transcription".
fn is_blank_transcription(transcription: &str) -> bool {
    transcription.trim().is_empty()
}

fn non_blank_post_processed_text(text: String) -> Option<String> {
    if is_blank_transcription(&text) {
        warn!(
            "Post-processing returned an empty response. Falling back to original transcription."
        );
        None
    } else {
        Some(text)
    }
}

async fn complete_unless_cancelled<F, C>(operation: F, is_cancelled: C) -> Option<F::Output>
where
    F: Future,
    C: Fn() -> bool,
{
    tokio::pin!(operation);

    loop {
        if is_cancelled() {
            return None;
        }

        if let Ok(result) =
            tokio::time::timeout(CANCELLATION_POLL_INTERVAL, operation.as_mut()).await
        {
            return Some(result);
        }
    }
}

fn should_use_streaming_overlay(style: OverlayStyle, is_streaming: bool) -> bool {
    style == OverlayStyle::Live && is_streaming
}

/// What became of a transcription's post-processing.
#[derive(Debug, PartialEq, Eq)]
enum PostProcessOutcome {
    /// There was no speech to process.
    Skipped,
    Done(String),
    /// The user asked for it, but it couldn't run or produced nothing, so the
    /// transcript goes out as it is.
    Failed,
}

async fn post_process_transcription(
    settings: &AppSettings,
    transcription: &str,
) -> PostProcessOutcome {
    if is_blank_transcription(transcription) {
        debug!("Post-processing skipped because the transcription is empty");
        return PostProcessOutcome::Skipped;
    }

    let provider = match settings.active_post_process_provider().cloned() {
        Some(provider) => provider,
        None => {
            debug!("Post-processing enabled but no provider is selected");
            return PostProcessOutcome::Failed;
        }
    };

    let model = settings
        .post_process_models
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();

    if model.trim().is_empty() {
        debug!(
            "Post-processing skipped because provider '{}' has no model configured",
            provider.id
        );
        return PostProcessOutcome::Failed;
    }

    let selected_prompt_id = match &settings.post_process_selected_prompt_id {
        Some(id) => id.clone(),
        None => {
            debug!("Post-processing skipped because no prompt is selected");
            return PostProcessOutcome::Failed;
        }
    };

    let prompt = match settings
        .post_process_prompts
        .iter()
        .find(|prompt| prompt.id == selected_prompt_id)
    {
        Some(prompt) => prompt.prompt.clone(),
        None => {
            debug!(
                "Post-processing skipped because prompt '{}' was not found",
                selected_prompt_id
            );
            return PostProcessOutcome::Failed;
        }
    };

    if prompt.trim().is_empty() {
        debug!("Post-processing skipped because the selected prompt is empty");
        return PostProcessOutcome::Failed;
    }

    debug!(
        "Starting LLM post-processing with provider '{}' (model: {})",
        provider.id, model
    );

    let api_key = settings
        .post_process_api_keys
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();

    // Ask these providers to skip reasoning/thinking — post-processing rarely
    // benefits from it and it adds seconds of latency. llm_client picks the
    // field the endpoint understands and retries without it if rejected.
    let disable_reasoning = matches!(provider.id.as_str(), "custom" | "openrouter");

    if provider.supports_structured_output {
        debug!("Using structured outputs for provider '{}'", provider.id);

        let system_prompt = build_system_prompt(&prompt);
        let user_content = transcription.to_string();

        // Handle Apple Intelligence separately since it uses native Swift APIs
        if provider.id == APPLE_INTELLIGENCE_PROVIDER_ID {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                if !apple_intelligence::check_apple_intelligence_availability() {
                    debug!(
                        "Apple Intelligence selected but not currently available on this device"
                    );
                    return PostProcessOutcome::Failed;
                }

                let token_limit = model.trim().parse::<i32>().unwrap_or(0);
                return match apple_intelligence::process_text_with_system_prompt(
                    &system_prompt,
                    &user_content,
                    token_limit,
                ) {
                    Ok(result) => {
                        if result.trim().is_empty() {
                            debug!("Apple Intelligence returned an empty response");
                            PostProcessOutcome::Failed
                        } else {
                            let result = strip_invisible_chars(&result);
                            debug!(
                                "Apple Intelligence post-processing succeeded. Output length: {} chars",
                                result.len()
                            );
                            PostProcessOutcome::Done(result)
                        }
                    }
                    Err(err) => {
                        error!("Apple Intelligence post-processing failed: {}", err);
                        PostProcessOutcome::Failed
                    }
                };
            }

            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            {
                debug!("Apple Intelligence provider selected on unsupported platform");
                return PostProcessOutcome::Failed;
            }
        }

        // Define JSON schema for transcription output
        let json_schema = serde_json::json!({
            "type": "object",
            "properties": {
                (TRANSCRIPTION_FIELD): {
                    "type": "string",
                    "description": "The cleaned and processed transcription text"
                }
            },
            "required": [TRANSCRIPTION_FIELD],
            "additionalProperties": false
        });

        match crate::llm_client::send_chat_completion_with_schema(
            &provider,
            api_key.clone(),
            &model,
            user_content,
            Some(system_prompt),
            Some(json_schema),
            disable_reasoning,
        )
        .await
        {
            Ok(Some(content)) => {
                // Parse the JSON response to extract the transcription field
                let content = strip_think_block(&content);
                match serde_json::from_str::<serde_json::Value>(content) {
                    Ok(json) => {
                        if let Some(transcription_value) =
                            json.get(TRANSCRIPTION_FIELD).and_then(|t| t.as_str())
                        {
                            let result = strip_invisible_chars(transcription_value);
                            debug!(
                                "Structured output post-processing succeeded for provider '{}'. Output length: {} chars",
                                provider.id,
                                result.len()
                            );
                            return PostProcessOutcome::Done(result);
                        } else {
                            error!("Structured output response missing 'transcription' field");
                            return PostProcessOutcome::Done(strip_invisible_chars(content));
                        }
                    }
                    Err(e) => {
                        error!(
                            "Failed to parse structured output JSON: {}. Returning raw content.",
                            e
                        );
                        return PostProcessOutcome::Done(strip_invisible_chars(content));
                    }
                }
            }
            Ok(None) => {
                error!("LLM API response has no content");
                return PostProcessOutcome::Failed;
            }
            Err(e) => {
                warn!(
                    "Structured output failed for provider '{}': {}. Falling back to legacy mode.",
                    provider.id, e
                );
                // Fall through to legacy mode below
            }
        }
    }

    // Legacy mode: Replace ${output} variable in the prompt with the actual text
    let processed_prompt = prompt.replace("${output}", transcription);
    debug!("Processed prompt length: {} chars", processed_prompt.len());

    match crate::llm_client::send_chat_completion(
        &provider,
        api_key,
        &model,
        processed_prompt,
        disable_reasoning,
    )
    .await
    {
        Ok(Some(content)) => {
            let content = strip_invisible_chars(strip_think_block(&content));
            debug!(
                "LLM post-processing succeeded for provider '{}'. Output length: {} chars",
                provider.id,
                content.len()
            );
            PostProcessOutcome::Done(content)
        }
        Ok(None) => {
            error!("LLM API response has no content");
            PostProcessOutcome::Failed
        }
        Err(e) => {
            error!(
                "LLM post-processing failed for provider '{}': {}. Falling back to original transcription.",
                provider.id,
                e
            );
            PostProcessOutcome::Failed
        }
    }
}

pub(crate) struct ProcessedTranscription {
    pub final_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    /// `final_text` is the bare transcript because post-processing failed.
    pub post_process_failed: bool,
}

/// Canonical key for a complete configured marker, e.g. `{Full Stop}` -> `{full stop}`.
/// The marker's delimiter type is retained so curly and square markers cannot collide.
fn canonical_medical_marker(marker: &str) -> Option<String> {
    let marker = marker.trim();
    let (open, close) = match (marker.chars().next()?, marker.chars().last()?) {
        ('{', '}') => ('{', '}'),
        ('[', ']') => ('[', ']'),
        _ => return None,
    };
    let body = marker[open.len_utf8()..marker.len() - close.len_utf8()]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if body.is_empty() {
        return None;
    }
    Some(format!("{open}{body}{close}"))
}

/// Converts known, user-configured MedASR command markers into report text.
/// Unknown square-bracket and curly-brace content is deliberately preserved.
pub(crate) fn normalize_medical_markers(input: &str, rules: &[MedicalMarkerRule]) -> String {
    normalize_medical_markers_mode(input, rules, false)
}

/// Per-chunk variant: keeps leading/trailing newlines because they may be a
/// spoken command at a chunk boundary, rather than unwanted outer whitespace.
pub(crate) fn normalize_medical_markers_for_incremental(
    input: &str,
    rules: &[MedicalMarkerRule],
) -> String {
    normalize_medical_markers_mode(input, rules, true)
}

fn normalize_medical_markers_mode(
    input: &str,
    rules: &[MedicalMarkerRule],
    preserve_boundary_newlines: bool,
) -> String {
    let replacements: HashMap<String, String> = rules
        .iter()
        .filter_map(|rule| {
            canonical_medical_marker(&rule.marker).map(|key| {
                let replacement = rule
                    .replacement
                    .replace(r"\n", "\n")
                    .replace(r"\t", "\t");
                (key, replacement)
            })
        })
        .collect();

    // Parse complete markers rather than using case-sensitive string replace.
    // This accepts mixed case and repeated whitespace inside markers.
    let chars: Vec<char> = input.chars().collect();
    let mut output = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let opener = chars[i];
        let closer = match opener {
            '{' => Some('}'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(closer) = closer {
            if let Some(offset) = chars[i + 1..].iter().position(|&ch| ch == closer) {
                let end = i + 1 + offset;
                let marker: String = chars[i..=end].iter().collect();
                if let Some(key) = canonical_medical_marker(&marker) {
                    if let Some(replacement) = replacements.get(&key) {
                        output.push_str(replacement);
                        i = end + 1;
                        // Some MedASR/RadDictate templates emit headings as
                        // [FINDINGS]:. The colon belongs to the heading marker,
                        // so consume it after recognized square-bracket tags.
                        if opener == '[' {
                            let mut colon_index = i;
                            while colon_index < chars.len()
                                && chars[colon_index].is_whitespace()
                                && chars[colon_index] != '\n'
                            {
                                colon_index += 1;
                            }
                            if colon_index < chars.len() && chars[colon_index] == ':' {
                                i = colon_index + 1;
                            }
                        }
                        // A cleanup model writes its own full stop or comma
                        // directly after a line-break marker ("{new line}."),
                        // which would otherwise begin the next line with
                        // punctuation. Punctuation glued to a line break is
                        // never dictated there on purpose.
                        if replacement.contains('\n') {
                            let tail: String = chars[i..].iter().collect();
                            i += crate::medical_dictation::leading_sentence_punctuation_len(&tail);
                        }
                        continue;
                    }
                }
            }
        }
        output.push(opener);
        i += 1;
    }

    // Remove spaces introduced around spoken punctuation, while preserving
    // ordinary spaces and the user's intentional paragraph structure.
    static SPACE_BEFORE_PUNCTUATION: Lazy<regex::Regex> = Lazy::new(|| {
        regex::Regex::new(r"[ \t]+([.,:;?!])").expect("valid punctuation-spacing regex")
    });
    static SPACE_AFTER_OPENING: Lazy<regex::Regex> = Lazy::new(|| {
        regex::Regex::new(r"([\[(])[ \t]+").expect("valid opening-bracket regex")
    });
    static SPACE_BEFORE_CLOSING: Lazy<regex::Regex> = Lazy::new(|| {
        regex::Regex::new(r"[ \t]+([\])])").expect("valid closing-bracket regex")
    });

    let output = SPACE_BEFORE_PUNCTUATION.replace_all(&output, "$1");
    let output = SPACE_AFTER_OPENING.replace_all(&output, "$1");
    let output = SPACE_BEFORE_CLOSING.replace_all(&output, "$1");
    let output = output.replace("\r\n", "\n").replace('\r', "\n");
    if preserve_boundary_newlines {
        // Trim only horizontal whitespace at each line edge. A newline may
        // itself be the entire command in this chunk, so do not trim it away.
        // This preserves `A\n`, `A\n\n`, and leading heading newlines.
        output
            .split('\n')
            .map(|line| line.trim_matches(|ch| ch == ' ' || ch == '\t'))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        // Keep legacy whole-transcript behavior for non-MedASR models.
        output.split('\n').map(str::trim).collect::<Vec<_>>().join("\n").trim().to_string()
    }
}

/// Process one dictation transcript: vocabulary correction, medical
/// formatting and optional AI post-processing. `dictation_cloud_session`
/// says whether THIS transcript was dictated through the cloud provider (the
/// dedicated API key): it comes from the session that produced the
/// transcript, never from process-wide state a later job could inherit.
pub(crate) async fn process_transcription_output(
    app: &AppHandle,
    transcription: &str,
    post_process: bool,
    initial_caret_sentence_start: Option<bool>,
    dictation_cloud_session: bool,
) -> ProcessedTranscription {
    let settings = get_settings(app);
    let selected_model_is_medasr = !settings.stt_api_enabled
        && !dictation_cloud_session
        && app
        .state::<Arc<ModelManager>>()
        .get_model_info(&settings.selected_model)
        .map(|model| {
            model.id.to_ascii_lowercase().contains("medasr")
                || model.name.to_ascii_lowercase().contains("medasr")
                || model.filename.to_ascii_lowercase().contains("medasr")
        })
        .unwrap_or_else(|| settings.selected_model.to_ascii_lowercase().contains("medasr"));
    // A cloud dictation session's chunks were inserted through the MedASR
    // chunk pipeline (`process_cloud_chunk`); its final joined transcript
    // must run through that same pipeline, or the history/clipboard text
    // can differ from what was typed at the caret (marker handling and the
    // automatic terminal period are MedASR-pipeline options).
    let use_medasr_pipeline = selected_model_is_medasr || dictation_cloud_session;
    // Vocabulary correction, medical formatting and the voice-stop command are
    // shared by every engine; see `medical_dictation::process_transcript`.
    let mut final_text = crate::medical_dictation::process_transcript(
        transcription,
        &settings,
        use_medasr_pipeline,
        initial_caret_sentence_start,
        dictation_cloud_session,
    );
    let mut post_processed_text: Option<String> = None;
    let mut post_process_prompt: Option<String> = None;
    let mut post_process_failed = false;

    if post_process {
        // A reply that's blank once cleaned is no better than none.
        let outcome = match tokio::time::timeout(
            POST_PROCESS_TIMEOUT,
            post_process_transcription(&settings, &final_text),
        )
        .await
        {
            Ok(PostProcessOutcome::Done(text)) => non_blank_post_processed_text(text)
                .map_or(PostProcessOutcome::Failed, PostProcessOutcome::Done),
            Ok(outcome) => outcome,
            Err(_) => {
                warn!(
                    "Post-processing timed out after {:?}; pasting the original transcription",
                    POST_PROCESS_TIMEOUT
                );
                PostProcessOutcome::Failed
            }
        };
        match outcome {
            PostProcessOutcome::Skipped => {}
            PostProcessOutcome::Failed => post_process_failed = true,
            PostProcessOutcome::Done(processed_text) => {
                post_processed_text = Some(processed_text.clone());
                final_text = processed_text;

                if let Some(prompt_id) = &settings.post_process_selected_prompt_id {
                    if let Some(prompt) = settings
                        .post_process_prompts
                        .iter()
                        .find(|prompt| &prompt.id == prompt_id)
                    {
                        post_process_prompt = Some(prompt.prompt.clone());
                    }
                }
            }
        }
    }

    ProcessedTranscription {
        final_text,
        post_processed_text,
        post_process_prompt,
        post_process_failed,
    }
}

impl ShortcutAction for TranscribeAction {
    fn start(&self, app: &AppHandle, binding_id: &str, _shortcut_str: &str) {
        let start_time = Instant::now();
        debug!("TranscribeAction::start called for binding: {}", binding_id);

        // Load model in the background
        let tm = app.state::<Arc<TranscriptionManager>>();
        // The voice-stop command must toggle the same binding that started this recording.
        tm.set_recording_binding_id(binding_id);
        let rm = app.state::<Arc<AudioRecordingManager>>();

        // Cloud STT is an alternative to the local ASR model. Validate the
        // provider before opening the microphone; don't trigger model downloads
        // or load a local decoder when the user selected a remote backend. The
        // dedicated API key (transcribe_api) dictates with the cloud provider
        // whatever the general setting says, so both engines stay one keypress
        // away.
        let startup_settings = get_settings(app);
        let api_stt_enabled = startup_settings.stt_api_enabled || self.use_api;
        // Session-scoped cloud flag: this recording ran the cloud pipeline
        // (dedicated key OR the saved cloud setting), so its output
        // processing matches whatever inserted the chunks. The FinishGuard
        // clears it when the session ends.
        tm.set_dictation_cloud_session(api_stt_enabled);
        let kickoff_started = Instant::now();
        // An empty selection has nothing to load; the check below says so.
        let selected_model = startup_settings.selected_model.clone();
        let mut load_started = false;
        if api_stt_enabled {
            if let Err(message) = crate::stt_api::validate_configuration(&startup_settings) {
                let _ = app.emit("recording-error", RecordingErrorEvent {
                    error_type: "stt_provider_configuration".to_string(),
                    detail: Some(message),
                });
                return;
            }
        } else {
            load_started = !selected_model.is_empty() && tm.initiate_model_load(true);
            let rm_clone = Arc::clone(&rm);
            std::thread::spawn(move || {
                if let Err(e) = rm_clone.preload_vad() {
                    debug!("VAD pre-load failed: {}", e);
                }
            });
        }
        let kickoff_elapsed = kickoff_started.elapsed();

        // Don't open the mic if nothing can transcribe the recording. A load
        // started above reports its own failure; one already running doesn't.
        // Cloud STT was preflighted above and needs no local model.
        if !api_stt_enabled && !tm.is_model_loaded() {
            if selected_model.is_empty() {
                warn!("Not starting recording: no model is selected");
                tm.raise_no_model_selected();
                return;
            }
            if let Err(e) = app
                .state::<Arc<ModelManager>>()
                .get_model_path(&selected_model)
            {
                warn!("Not starting recording: no local model can transcribe it ({})", e);
                if !load_started {
                    tm.raise_model_load_failed(&selected_model, &e);
                }
                return;
            }
        }

        let binding_id = binding_id.to_string();
        RECORDING_SESSION.fetch_add(1, Ordering::SeqCst);
        let tray_started = Instant::now();
        set_tray_state(app, TrayIconState::Recording);
        let tray_elapsed = tray_started.elapsed();

        // Get the microphone mode to determine audio feedback timing
        let plan_started = Instant::now();
        let settings = startup_settings;
        let is_always_on = settings.always_on_microphone;

        let selected_model_info = if api_stt_enabled {
            None
        } else {
            app.state::<Arc<ModelManager>>().get_model_info(&settings.selected_model)
        };

        // Use the app-facing model capability as the single pre-recording source
        // for live streaming decisions. Unknown support is represented as false
        // until the model registry is updated by discovery or runtime load.
        let model_supports_streaming = selected_model_info
            .as_ref()
            .map(|m| m.supports_streaming)
            .unwrap_or(false);
        // Continuous dictation covers every model that is not decoded as a
        // live stream: the recording is cut at each sustained pause and every
        // finished chunk is inserted at the caret while dictation continues.
        // A cloud provider sends each finished chunk as its own request. AI
        // post-processing keeps the whole-recording path so the whole report
        // can be polished in one piece.
        let continuous_dictation = settings.continuous_dictation_enabled && !self.post_process;
        let model_uses_pause_chunking =
            !api_stt_enabled && continuous_dictation && !model_supports_streaming;
        let cloud_continuous_dictation = api_stt_enabled && continuous_dictation;
        // The live pause chunker owns its own speech scorer and requires every
        // original sample, including silence. Avoid running a second detector
        // per capture frame only to discard its result. Other model policies
        // remain unchanged; the user's VAD setting still controls their path.
        let vad_policy = if api_stt_enabled || model_uses_pause_chunking || !settings.vad_enabled {
            VadPolicy::Disabled
        } else if model_supports_streaming {
            VadPolicy::Streaming
        } else {
            VadPolicy::Offline
        };
        // Before the model loads, whether it keeps its accuracy on long audio
        // is unknown, so assume not: the worker decides again with the loaded
        // model, and a wrong guess costs only an idle worker.
        let expected_model = ModelTraits {
            streaming: model_supports_streaming,
            long_form: false,
        };
        tm.configure_incremental_chunk_insertion(
            model_uses_pause_chunking || cloud_continuous_dictation,
        );
        let needs_caret_case = settings.medical_capitalization_enabled
            && settings.medical_initial_capitalization_mode == crate::settings::MedicalInitialCapitalizationMode::Smart;
        let needs_selection_line_probe = tm.incremental_chunk_insertion_enabled()
            && settings.preserve_line_break_when_replacing_selected_text;
        let smart_capture_already_open = app
            .get_webview_window("smart_capture")
            .and_then(|window| window.is_visible().ok())
            .unwrap_or(false);
        let smart_capture_will_open =
            settings.smart_capture_enabled || smart_capture_already_open;
        // Incremental insertion reads the caret context lazily, right
        // before its first text is typed (see IncrementalInserter::follow_focus_and_probe),
        // so no keys are sent to whatever window happens to be active when the mic
        // is switched on (a DICOM viewer, for example). Other paths still probe here.
        // A SmartCapture session is the exception (P1#2): the floating window
        // holds focus for the whole recording, so the lazy probe never runs
        // and the editor's selection context must be read here, before
        // SmartCapture takes focus, for the close-time insertion.
        let caret_probe = if (!tm.incremental_chunk_insertion_enabled()
            && (needs_caret_case || needs_selection_line_probe))
            || (smart_capture_will_open
                && (needs_caret_case
                    || settings.preserve_line_break_when_replacing_selected_text))
        {
            crate::clipboard::probe_initial_caret_context(app, tm.incremental_insert_target_window())
        } else { crate::clipboard::CaretProbeResult::default() };
        tm.set_initial_caret_sentence_start(caret_probe.sentence_start);
        tm.set_selection_ends_with_newline(caret_probe.selection_ends_with_newline);
        if api_stt_enabled {
            if cloud_continuous_dictation {
                tm.start_cloud_continuous(settings.clone());
            }
        } else if live_decode(
            expected_model,
            settings.long_form_chunking,
            settings.continuous_dictation_enabled,
        ) != LiveDecode::None {
            tm.start_stream();
        }
        let plan_elapsed = plan_started.elapsed();

        // Native streaming models and chunked MedASR both show the text panel:
        // native streams update continuously; MedASR adds completed pause chunks.
        // Other non-streaming models retain the compact recording pill.
        let overlay_started = Instant::now();
        // SmartCapture opens automatically when enabled, or stays open if it was
        // already opened with its hotkey before the mic was started.
        let smart_capture_started = (settings.smart_capture_enabled || smart_capture_already_open)
            && crate::smart_capture::show_smart_capture(app).is_ok();
        tm.set_smart_capture_session_open(smart_capture_started);
        if !smart_capture_started {
            match settings.overlay_style {
                OverlayStyle::Live
                    if model_supports_streaming || model_uses_pause_chunking || cloud_continuous_dictation =>
                {
                    utils::show_streaming_overlay(app)
                }
                OverlayStyle::Live | OverlayStyle::Minimal => show_recording_overlay(app),
                OverlayStyle::None => {} // show_overlay_state no-ops on None anyway
            }
        }
        // Everything above runs before capture can begin, so each span here is
        // added keypress->capture latency.
        debug!(
            "start-path pre-recording steps: model_kickoff={:?} tray={:?} settings+stream_plan={:?} overlay={:?}",
            kickoff_elapsed,
            tray_elapsed,
            plan_elapsed,
            overlay_started.elapsed()
        );
        debug!("Microphone mode - always_on: {}", is_always_on);

        let mut recording_error: Option<anyhow::Error> = None;
        let recording_start_time = Instant::now();
        match rm.try_start_recording(&binding_id, vad_policy) {
            Ok(readiness) => {
                debug!(
                    "Recording request accepted in {:?}; waiting for first microphone samples",
                    recording_start_time.elapsed()
                );
                let generation = readiness.generation();
                let app_clone = app.clone();
                let rm_clone = Arc::clone(&rm);
                std::thread::spawn(move || {
                    if !readiness.wait() {
                        debug!("Microphone readiness wait ended without receiving samples");
                        return;
                    }

                    // Development-only preview hook for evaluating the brief
                    // arming animation on hardware that normally starts too fast
                    // to make it visible.
                    #[cfg(debug_assertions)]
                    if let Ok(delay_ms) = std::env::var("HANDY_DEBUG_MIC_READY_DELAY_MS")
                        .unwrap_or_default()
                        .parse::<u64>()
                    {
                        let delay_ms = delay_ms.min(10_000);
                        if delay_ms > 0 {
                            debug!("Delaying microphone-ready cue by {delay_ms}ms for UI preview");
                            std::thread::sleep(Duration::from_millis(delay_ms));
                        }
                    }

                    if !rm_clone.is_recording_readiness_current(generation) {
                        debug!("Microphone became ready for an inactive recording");
                        return;
                    }

                    debug!("Microphone is receiving samples; recording is ready");
                    utils::emit_recording_ready(&app_clone);

                    // The start chime is a readiness cue, so it must follow the
                    // first real input callback rather than Stream::play() or a
                    // fixed delay. The helper returns immediately when feedback
                    // is disabled; mute still follows the same readiness point.
                    if rm_clone.is_recording_readiness_current(generation) {
                        play_feedback_sound_blocking(&app_clone, SoundType::Start);
                    }
                    if rm_clone.is_recording_readiness_current(generation) {
                        rm_clone.apply_mute();
                    }
                });
            }
            Err(e) => {
                debug!("Failed to start recording: {}", e);
                recording_error = Some(e);
            }
        }

        if recording_error.is_none() {
            // Dynamically register the cancel shortcut in a separate task to avoid deadlock
            shortcut::register_cancel_shortcut(app);
        } else {
            // Starting failed (for example due to blocked microphone permissions).
            // Revert UI state so we don't stay stuck in the recording overlay.
            tm.cancel_stream();
            set_tray_state(app, TrayIconState::Idle);
            if let Some(err) = recording_error {
                notices::raise(
                    app,
                    Notice::new(recording_notice_code(&err), NoticeSource::Dictation)
                        .with_detail(format!("{err:#}")),
                );
            }
        }

        debug!(
            "TranscribeAction::start completed in {:?}",
            start_time.elapsed()
        );
    }

    fn stop(&self, app: &AppHandle, binding_id: &str, _shortcut_str: &str) {
        // Prevent a slow microphone from emitting a ready event or start chime
        // after the user has already requested stop.
        app.state::<Arc<AudioRecordingManager>>()
            .invalidate_recording_readiness();

        // Unregister the cancel shortcut when transcription stops
        shortcut::unregister_cancel_shortcut(app);

        let stop_time = Instant::now();
        debug!("TranscribeAction::stop called for binding: {}", binding_id);

        let ah = app.clone();
        let rm = Arc::clone(&app.state::<Arc<AudioRecordingManager>>());
        let tm = Arc::clone(&app.state::<Arc<TranscriptionManager>>());
        let hm = Arc::clone(&app.state::<Arc<HistoryManager>>());

        set_tray_state(app, TrayIconState::Transcribing);
        // Stop should give immediate visual feedback. Live streaming can keep
        // the larger panel, but it still switches from listening to a working
        // spinner while the stream finalizes. Non-streaming paths use the
        // compact transcribing pill (None no-ops in show_*).
        let style = get_settings(app).overlay_style;
        // Capture this before finalizing the stream so every later working state
        // targets the same overlay that was shown for this transcription.
        let use_streaming_overlay = should_use_streaming_overlay(style, tm.is_streaming());
        if use_streaming_overlay {
            tm.emit_stream_working(StreamWorkKind::Transcribing);
        } else {
            show_transcribing_overlay(app);
        }

        // Unmute before playing audio feedback so the stop sound is audible
        rm.remove_mute();

        // Play audio feedback for recording stop
        play_feedback_sound(app, SoundType::Stop);

        let binding_id = binding_id.to_string(); // Clone binding_id for the async task
        let post_process = self.post_process;
        // The spawned task cannot borrow the action: pass the engine choice.
        let use_api = self.use_api;
        let cancel_generation = rm.cancel_generation();

        tauri::async_runtime::spawn(async move {
            let _guard = FinishGuard(ah.clone(), Arc::clone(&tm));
            debug!(
                "Starting async transcription task for binding: {}",
                binding_id
            );

            let stop_recording_time = Instant::now();
            if let Some(samples) = rm.stop_recording(&binding_id, cancel_generation) {
                // Read now: by the time transcribing ends, another take may
                // have replaced it.
                let input_silent = rm.last_input_silent();
                debug!(
                    "Recording stopped and samples retrieved in {:?}, sample count: {}",
                    stop_recording_time.elapsed(),
                    samples.len()
                );

                if rm.was_cancelled_since(cancel_generation) {
                    debug!("Transcription operation cancelled after recording stop");
                    tm.cancel_stream();
                    utils::hide_recording_overlay(&ah);
                    set_tray_state(&ah, TrayIconState::Idle);
                    return;
                }

                if samples.is_empty() {
                    debug!("Recording produced no audio samples; skipping persistence");
                    // Tear down any streaming worker so its channel doesn't leak
                    // and block the next start_stream.
                    tm.cancel_stream();
                    finish_without_text(&ah, input_silent, 0, stop_time);
                } else {
                    // Save WAV concurrently with transcription
                    let sample_count = samples.len();
                    let file_name = format!("raddictate-{}.wav", chrono::Utc::now().timestamp());
                    let wav_path = hm.recordings_dir().join(&file_name);
                    let wav_path_for_verify = wav_path.clone();
                    let samples_for_wav = samples.clone();
                    let wav_handle = tauri::async_runtime::spawn_blocking(move || {
                        crate::audio_toolkit::save_wav_file(&wav_path, &samples_for_wav)
                    });

                    // Transcribe concurrently with WAV save: the live decode's
                    // result when it has one (all audio was already fed to it),
                    // otherwise a batch run of the samples. A cancel is surfaced
                    // as an error, so it never starts a batch run.
                    let transcription_time = Instant::now();
                    // A dedicated API-key recording keeps the cloud path even
                    // while the saved setting says local.
                    let api_stt_enabled =
                        get_settings(&ah).stt_api_enabled || use_api;
                    // Continuous cloud dictation flushes its remaining chunk
                    // (the audio after the last pause) without the WAV file;
                    // it replies with the chunks' joined transcript. Without a
                    // session (or when a chunk request failed) this returns
                    // None/Err and the whole-recording path takes over.
                    let cloud_continuous_text = if api_stt_enabled {
                        tm.finalize_cloud_continuous()
                    } else {
                        Ok(None)
                    };
                    let local_transcription = if api_stt_enabled {
                        None
                    } else {
                        Some(tm.transcribe_recording(samples).map_err(|error| error.to_string()))
                    };

                    // Await WAV save and verify. Cloud STT consumes this verified WAV;
                    // local ASR runs in parallel with the save as before.
                    let wav_saved = match wav_handle.await {
                        Ok(Ok(())) => {
                            match crate::audio_toolkit::verify_wav_file(
                                &wav_path_for_verify,
                                sample_count,
                            ) {
                                Ok(()) => true,
                                Err(e) => {
                                    error!("WAV verification failed: {}", e);
                                    false
                                }
                            }
                        }
                        Ok(Err(e)) => {
                            error!("Failed to save WAV file: {}", e);
                            false
                        }
                        Err(e) => {
                            error!("WAV save task panicked: {}", e);
                            false
                        }
                    };

                    // Set when a failed cloud session was recovered by
                    // transcribing the whole saved recording: the chunks
                    // already typed stay, so the recovered transcript must
                    // reach the user via the clipboard, never a paste over
                    // the partial text.
                    let mut recovered_whole_recording = false;
                    // Cloud STT returns plain text; the local engine also reports
                    // the language it ran in. Both arrive below as one result.
                    let transcription_result = if api_stt_enabled {
                        match cloud_continuous_text {
                            // The chunks were already inserted at the caret
                            // while recording; their joined transcript feeds
                            // history and the clipboard fallback only.
                            Ok(Some(text)) => Ok(Transcription { text, language: None }),
                            // No live session (or a chunk failed while
                            // recording): the verified WAV is the recovery
                            // fallback for the whole recording — the chunks
                            // already typed stay, and the rest of the audio
                            // is transcribed as one file.
                            Ok(None) => {
                                if wav_saved {
                                    crate::stt_api::transcribe_file(&get_settings(&ah), &wav_path_for_verify)
                                        .await
                                        .map(|text| Transcription { text, language: None })
                                } else {
                                    Err("The recorded audio could not be saved and verified for cloud transcription.".to_string())
                                }
                            }
                            Err(error) => {
                                if wav_saved {
                                    if rm.was_cancelled_since(cancel_generation) {
                                        // A cancelled stop must not wait out a
                                        // long whole-file provider request.
                                        Err(error)
                                    } else {
                                        debug!("Cloud continuous dictation failed ({error}); recovering with a whole-file transcription of the saved recording");
                                        recovered_whole_recording = true;
                                        crate::stt_api::transcribe_file(&get_settings(&ah), &wav_path_for_verify)
                                            .await
                                            .map(|text| Transcription { text, language: None })
                                    }
                                } else {
                                    Err(error)
                                }
                            }
                        }
                    } else {
                        local_transcription.unwrap_or_else(|| Err("Local transcription was not started.".to_string()))
                    };

                    if rm.was_cancelled_since(cancel_generation) {
                        debug!("Transcription operation cancelled before output handling");
                        utils::hide_recording_overlay(&ah);
                        set_tray_state(&ah, TrayIconState::Idle);
                        return;
                    }

                    match transcription_result {
                        Ok(Transcription {
                            text: transcription,
                            language,
                        }) => {
                            // Completed pause chunks may already have been pasted at
                            // the active caret. Remember this before the whole-run
                            // post-processing below so the report is not inserted twice.
                            let chunks_inserted_during_recording =
                                tm.take_incremental_chunk_insertion_used();
                            let target_window = tm.incremental_insert_target_window();
                            let follow_focus_insertion = get_settings(&ah).follow_focus_insertion;
                            let target_lost_at_stop = !follow_focus_insertion
                                && target_window != 0
                                && !crate::clipboard::is_target_window_foreground(target_window);
                            if target_lost_at_stop {
                                debug!("Incremental target lost at stop; final transcript length={} characters; final newline preserved on clipboard fallback", transcription.chars().count());
                            }
                            let incremental_text_still_held = tm.take_incremental_text_held()
                                || target_lost_at_stop
                                || (recovered_whole_recording && chunks_inserted_during_recording);
                            debug!(
                                "Transcription completed in {:?}: '{}'",
                                transcription_time.elapsed(),
                                utils::redact_text(&transcription)
                            );

                            if post_process {
                                if use_streaming_overlay {
                                    tm.emit_stream_working(StreamWorkKind::Polishing);
                                } else {
                                    show_processing_overlay(&ah);
                                }
                            }
                            let Some(processed) = complete_unless_cancelled(
                                process_transcription_output(
                                    &ah,
                                    &transcription,
                                    post_process,
                                    tm.initial_caret_sentence_start(),
                                    tm.dictation_cloud_session(),
                                ),
                                || rm.was_cancelled_since(cancel_generation),
                            )
                            .await
                            else {
                                debug!("Transcription operation cancelled during output handling");
                                utils::hide_recording_overlay(&ah);
                                set_tray_state(&ah, TrayIconState::Idle);
                                return;
                            };

                            if rm.was_cancelled_since(cancel_generation) {
                                debug!("Transcription operation cancelled before paste");
                                utils::hide_recording_overlay(&ah);
                                set_tray_state(&ah, TrayIconState::Idle);
                                return;
                            }

                            // Save to history if WAV was saved
                            if wav_saved {
                                if let Err(err) = hm.save_entry(
                                    file_name,
                                    processed.final_text.clone(),
                                    post_process,
                                    processed.post_processed_text.clone(),
                                    processed.post_process_prompt.clone(),
                                    language,
                                ) {
                                    error!("Failed to save history entry: {}", err);
                                }
                            }

                            // The user's hook only changes what gets pasted;
                            // history above keeps the text as produced.
                            let Some(final_text) = complete_unless_cancelled(
                                crate::transcription_hook::apply(&ah, processed.final_text),
                                || rm.was_cancelled_since(cancel_generation),
                            )
                            .await
                            else {
                                debug!("Transcription operation cancelled during hook");
                                utils::hide_recording_overlay(&ah);
                                set_tray_state(&ah, TrayIconState::Idle);
                                return;
                            };

                            let post_process_failed = processed.post_process_failed;
                            // Read before any delivery starts, and so before the
                            // next session can begin.
                            let session = RECORDING_SESSION.load(Ordering::SeqCst);
                            let owns_ui = || RECORDING_SESSION.load(Ordering::SeqCst) == session;

                            // SmartCapture takes the report into its own window
                            // instead of the target application.
                            let smart_capture_delivered = if final_text.is_empty() {
                                false
                            } else {
                                match crate::smart_capture::send_final_transcript(&ah, final_text.clone()) {
                                    Ok(visible) => visible,
                                    Err(error) => { error!("Could not send final text to SmartCapture: {error}"); false }
                                }
                            };
                            if smart_capture_delivered {
                                finish_delivered_without_paste(
                                    &ah,
                                    owns_ui,
                                    post_process_failed,
                                    sample_count,
                                    stop_time,
                                );
                            } else if chunks_inserted_during_recording || incremental_text_still_held {
                                // Never paste the full recording over earlier chunks or
                                // into a newly focused application. If the target lock held
                                // text (or focus changed just before stop), keep the final
                                // transcript on the clipboard instead.
                                // An empty transcript must never clear the user's clipboard,
                                // even when the original target lost focus during recording.
                                let mut recovered_clipboard_delivered = false;
                                if !final_text.is_empty() {
                                    let mut clipboard_text = final_text.clone();
                                    if get_settings(&ah).preserve_line_break_when_replacing_selected_text
                                        && tm.selection_ends_with_newline() == Some(true)
                                    {
                                        clipboard_text = crate::clipboard::preserve_selected_line_terminator(&clipboard_text);
                                    }
                                    match crate::clipboard::finish_incremental_session(
                                        &ah,
                                        &clipboard_text,
                                        incremental_text_still_held,
                                    ) {
                                        Ok(()) => recovered_clipboard_delivered = true,
                                        Err(error) => error!("Could not copy final transcript to clipboard: {error}"),
                                    }
                                }
                                finish_delivered_without_paste(
                                    &ah,
                                    owns_ui,
                                    post_process_failed,
                                    sample_count,
                                    stop_time,
                                );
                                if recovered_whole_recording
                                    && chunks_inserted_during_recording
                                    && recovered_clipboard_delivered
                                {
                                    // The dictation could not be finished from
                                    // its chunks: tell the user where the
                                    // complete recovered transcript went,
                                    // after the notice clear above.
                                    let _ = notices::raise_without_overlay(
                                        &ah,
                                        Notice::new(
                                            NoticeCode::CloudChunkFailed,
                                            NoticeSource::Dictation,
                                        )
                                        .with_detail(
                                            "A dictation chunk could not be transcribed. The complete recording's transcript was copied to the clipboard; paste it where it belongs.".to_string(),
                                        ),
                                    );
                                }
                            } else if final_text.is_empty() {
                                finish_without_text(&ah, input_silent, sample_count, stop_time);
                            } else {
                                let ah_clone = ah.clone();
                                let paste_time = Instant::now();
                                let mut final_text = final_text;
                                if get_settings(&ah).preserve_line_break_when_replacing_selected_text
                                    && tm.selection_ends_with_newline() == Some(true)
                                {
                                    final_text = crate::clipboard::preserve_selected_line_terminator(&final_text);
                                }
                                let rm_for_paste = Arc::clone(&rm);
                                // The original target is checked again right before
                                // the paste. Long API or LLM processing can outlast
                                // its focus; never inject into a DICOM viewer or an
                                // unrelated window opened while transcription ran.
                                let paste_target_window = target_window;
                                let follows_focus = follow_focus_insertion;
                                // Taken before the paste thread exists, and so
                                // before the next session can start.
                                let session = RECORDING_SESSION.load(Ordering::SeqCst);
                                // Off the main thread: paste sleeps between steps, and a
                                // paste into RadDictate's own windows needs the main thread free.
                                std::thread::Builder::new()
                                    .name("paste".into())
                                    .spawn(move || {
                                        if rm_for_paste.was_cancelled_since(cancel_generation) {
                                            debug!(
                                                "Transcription operation cancelled before paste"
                                            );
                                            utils::hide_recording_overlay(&ah_clone);
                                            set_tray_state(&ah_clone, TrayIconState::Idle);
                                            return;
                                        }

                                        // A new session may have taken over the
                                        // UI while this paste ran.
                                        let owns_ui =
                                            || RECORDING_SESSION.load(Ordering::SeqCst) == session;
                                        let target_lost = !follows_focus
                                            && paste_target_window != 0
                                            && !crate::clipboard::is_target_window_foreground(paste_target_window);
                                        let (outcome, notice) = if target_lost {
                                            // The report goes to the clipboard rather
                                            // than into whichever window has focus now.
                                            match crate::clipboard::write_text(
                                                &ah_clone,
                                                &crate::clipboard::uppercase_if_caps_lock(final_text.clone()),
                                            ) {
                                                Ok(()) => {
                                                    let _ = ah_clone.emit("transcription-copied-to-clipboard", ());
                                                    let notice = post_process_failed.then(|| {
                                                        Notice::new(
                                                            NoticeCode::PostProcessFailed,
                                                            NoticeSource::Dictation,
                                                        )
                                                    });
                                                    (TranscriptionOutcome::Typed, notice)
                                                }
                                                Err(error) => {
                                                    error!("Target window changed before final paste and clipboard fallback failed: {error}");
                                                    (
                                                        TranscriptionOutcome::Failed,
                                                        Some(Notice::new(
                                                            NoticeCode::PasteFailed,
                                                            NoticeSource::Dictation,
                                                        )),
                                                    )
                                                }
                                            }
                                        } else {
                                            match utils::paste(final_text, ah_clone.clone()) {
                                                Ok(utils::PasteOutcome::Pasted) => {
                                                    debug!(
                                                        "Text pasted successfully in {:?}",
                                                        paste_time.elapsed()
                                                    );
                                                    // Leave a newer session's notice alone.
                                                    if owns_ui() {
                                                        notices::clear(
                                                            &ah_clone,
                                                            NoticeSource::Dictation,
                                                        );
                                                    }
                                                    let notice = post_process_failed.then(|| {
                                                        Notice::new(
                                                            NoticeCode::PostProcessFailed,
                                                            NoticeSource::Dictation,
                                                        )
                                                    });
                                                    (TranscriptionOutcome::Typed, notice)
                                                }
                                                Ok(utils::PasteOutcome::Blocked) => (
                                                    TranscriptionOutcome::Failed,
                                                    Some(Notice::new(
                                                        NoticeCode::PasteBlockedElevated,
                                                        NoticeSource::Dictation,
                                                    )),
                                                ),
                                                Err(e) => {
                                                    error!("Failed to paste transcription: {}", e);
                                                    (
                                                        TranscriptionOutcome::Failed,
                                                        Some(Notice::new(
                                                            NoticeCode::PasteFailed,
                                                            NoticeSource::Dictation,
                                                        )),
                                                    )
                                                }
                                            }
                                        };
                                        match (owns_ui(), notice) {
                                            (true, Some(notice)) => {
                                                notices::raise(&ah_clone, notice)
                                            }
                                            (true, None) => {
                                                utils::hide_recording_overlay(&ah_clone)
                                            }
                                            (false, Some(notice)) => {
                                                notices::raise_without_overlay(&ah_clone, notice)
                                            }
                                            (false, None) => {}
                                        }
                                        if owns_ui() {
                                            set_tray_state(&ah_clone, TrayIconState::Idle);
                                        }
                                        emit_transcription_complete(
                                            &ah_clone,
                                            outcome,
                                            sample_count,
                                            stop_time,
                                        );
                                    })
                                    .map(|_| ())
                                    .unwrap_or_else(|e| {
                                        error!("Failed to start the paste thread: {:?}", e);
                                        utils::hide_recording_overlay(&ah);
                                        set_tray_state(&ah, TrayIconState::Idle);
                                        emit_transcription_complete(
                                            &ah,
                                            TranscriptionOutcome::Failed,
                                            sample_count,
                                            stop_time,
                                        );
                                    });
                            }
                        }
                        Err(err) => {
                            if rm.was_cancelled_since(cancel_generation) {
                                debug!(
                                    "Transcription operation cancelled after transcription error"
                                );
                                utils::hide_recording_overlay(&ah);
                                set_tray_state(&ah, TrayIconState::Idle);
                                return;
                            }

                            error!("Transcription failed: {}", err);
                            notices::raise(
                                &ah,
                                Notice::new(
                                    NoticeCode::TranscriptionFailed,
                                    NoticeSource::Dictation,
                                )
                                .with_detail(err.to_string()),
                            );
                            // Save entry with empty text so user can retry
                            if wav_saved {
                                if let Err(save_err) = hm.save_entry(
                                    file_name,
                                    String::new(),
                                    post_process,
                                    None,
                                    None,
                                    None,
                                ) {
                                    error!("Failed to save failed history entry: {}", save_err);
                                }
                            }
                            set_tray_state(&ah, TrayIconState::Idle);
                            emit_transcription_complete(
                                &ah,
                                TranscriptionOutcome::Failed,
                                sample_count,
                                stop_time,
                            );
                        }
                    }
                }
            } else {
                debug!("No samples retrieved from recording stop");
                // Tear down any streaming worker so its channel doesn't leak.
                tm.cancel_stream();
                utils::hide_recording_overlay(&ah);
                set_tray_state(&ah, TrayIconState::Idle);
                if !rm.was_cancelled_since(cancel_generation) {
                    emit_transcription_complete(&ah, TranscriptionOutcome::Empty, 0, stop_time);
                }
            }
        });

        debug!(
            "TranscribeAction::stop completed in {:?}",
            stop_time.elapsed()
        );
    }
}

// SmartCapture hotkey: opens the floating editor, or asks it to close (which
// inserts its text at the caret). Works with or without the "open automatically"
// setting.
struct SmartCaptureToggleAction;

impl ShortcutAction for SmartCaptureToggleAction {
    fn start(&self, app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        let Some(window) = app.get_webview_window("smart_capture") else {
            return;
        };
        if window.is_visible().unwrap_or(false) {
            // The window owns the edited text, so let it insert on close.
            let _ = window.emit("smartcapture-close-request", ());
        } else if crate::smart_capture::show_smart_capture(app).is_ok() {
            if let Some(tm) = app.try_state::<Arc<TranscriptionManager>>() {
                tm.set_smart_capture_session_open(true);
            }
        }
    }

    fn stop(&self, _app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {}
}

// Cancel Action
struct CancelAction;

impl ShortcutAction for CancelAction {
    fn start(&self, app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        utils::cancel_current_operation(app);
    }

    fn stop(&self, _app: &AppHandle, _binding_id: &str, _shortcut_str: &str) {
        // Nothing to do on stop for cancel
    }
}

// Test Action
struct TestAction;

impl ShortcutAction for TestAction {
    fn start(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        log::info!(
            "Shortcut ID '{}': Started - {} (App: {})", // Changed "Pressed" to "Started" for consistency
            binding_id,
            shortcut_str,
            app.package_info().name
        );
    }

    fn stop(&self, app: &AppHandle, binding_id: &str, shortcut_str: &str) {
        log::info!(
            "Shortcut ID '{}': Stopped - {} (App: {})", // Changed "Released" to "Stopped" for consistency
            binding_id,
            shortcut_str,
            app.package_info().name
        );
    }
}

// Static Action Map
pub static ACTION_MAP: Lazy<HashMap<String, Arc<dyn ShortcutAction>>> = Lazy::new(|| {
    let mut map = HashMap::new();
    map.insert(
        "transcribe".to_string(),
        Arc::new(TranscribeAction {
            post_process: false,
            use_api: false,
        }) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "transcribe_with_post_process".to_string(),
        Arc::new(TranscribeAction { post_process: true, use_api: false }) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "transcribe_api".to_string(),
        Arc::new(TranscribeAction { post_process: false, use_api: true }) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "cancel".to_string(),
        Arc::new(CancelAction) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "smart_capture_toggle".to_string(),
        Arc::new(SmartCaptureToggleAction) as Arc<dyn ShortcutAction>,
    );
    map.insert(
        "test".to_string(),
        Arc::new(TestAction) as Arc<dyn ShortcutAction>,
    );
    map
});

#[cfg(test)]
mod tests {
    use super::{
        complete_unless_cancelled, is_blank_transcription, normalize_medical_markers,
        normalize_medical_markers_for_incremental, non_blank_post_processed_text,
        post_process_transcription, should_use_streaming_overlay, strip_invisible_chars,
        strip_think_block, PostProcessOutcome,
    };
    use crate::settings::{get_default_settings, AppSettings, MedicalMarkerRule, OverlayStyle};
    use std::future;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    /// Settings that run unstructured post-processing against `base_url`.
    fn post_process_settings(base_url: &str) -> AppSettings {
        let mut settings = get_default_settings();
        let provider = settings
            .post_process_providers
            .iter_mut()
            .find(|provider| provider.id == settings.post_process_provider_id)
            .expect("the default provider exists");
        provider.base_url = base_url.to_string();
        provider.supports_structured_output = false;
        let provider_id = provider.id.clone();
        settings
            .post_process_models
            .insert(provider_id, "model".to_string());
        settings.post_process_selected_prompt_id =
            settings.post_process_prompts.first().map(|p| p.id.clone());
        settings
    }

    /// Answers one chat completion request with `body`, and returns its URL.
    fn serve_once(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 8192];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });
        format!("http://{address}")
    }

    fn run_post_process(settings: &AppSettings, transcription: &str) -> PostProcessOutcome {
        tauri::async_runtime::block_on(post_process_transcription(settings, transcription))
    }

    #[test]
    fn blank_speech_is_skipped_but_missing_setup_failed() {
        let settings = post_process_settings("http://127.0.0.1:1");
        assert_eq!(
            run_post_process(&settings, "  "),
            PostProcessOutcome::Skipped
        );

        let mut settings = post_process_settings("http://127.0.0.1:1");
        settings.post_process_models.clear();
        assert_eq!(
            run_post_process(&settings, "hello"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn a_post_processing_reply_is_done() {
        let url = serve_once(r#"{"choices":[{"message":{"content":"polished"}}]}"#);
        assert_eq!(
            run_post_process(&post_process_settings(&url), "hello"),
            PostProcessOutcome::Done("polished".to_string())
        );
    }

    #[test]
    fn a_post_processing_reply_with_no_content_failed() {
        let url = serve_once(r#"{"choices":[]}"#);
        assert_eq!(
            run_post_process(&post_process_settings(&url), "hello"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn blank_transcription_is_detected() {
        assert!(is_blank_transcription(""));
        assert!(is_blank_transcription("   "));
        assert!(is_blank_transcription("\t\n  \r\n"));
    }

    #[test]
    fn non_blank_transcription_is_kept() {
        assert!(!is_blank_transcription("hello"));
        assert!(!is_blank_transcription("  hello  "));
    }

    #[test]
    fn blank_post_processed_text_is_rejected() {
        for text in ["", "   ", "\t\n\r\n", "\u{00A0}\u{2003}"] {
            assert_eq!(non_blank_post_processed_text(text.to_string()), None);
        }
    }

    #[test]
    fn cleaned_empty_post_processed_text_is_rejected() {
        for text in [
            "\u{200B}\u{200C}\u{200D}\u{FEFF}",
            "<think>reasoning only</think>",
            "<think>reasoning only</think>\n\u{200B} ",
        ] {
            let text = strip_invisible_chars(strip_think_block(text));
            assert_eq!(non_blank_post_processed_text(text), None);
        }
    }

    #[test]
    fn non_blank_post_processed_text_is_preserved() {
        for text in ["Cleaned text.", "  정리된 문장입니다.\n", "0"] {
            assert_eq!(
                non_blank_post_processed_text(text.to_string()),
                Some(text.to_string())
            );
        }
    }

    #[test]
    fn completed_operation_returns_its_output() {
        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            future::ready("done"),
            || false,
        ));

        assert_eq!(result, Some("done"));
    }

    #[test]
    fn pending_operation_stops_after_cancellation() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancelled_for_thread = Arc::clone(&cancelled);
        let cancel_thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            cancelled_for_thread.store(true, Ordering::Release);
        });

        let result = tauri::async_runtime::block_on(complete_unless_cancelled(
            future::pending::<()>(),
            || cancelled.load(Ordering::Acquire),
        ));

        cancel_thread.join().unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn leading_think_block_is_stripped() {
        assert_eq!(
            strip_think_block("<think>pondering...</think>Cleaned text."),
            "Cleaned text."
        );
        assert_eq!(
            strip_think_block("  \n<think>multi\nline</think>\n  Cleaned text."),
            "Cleaned text."
        );
    }

    #[test]
    fn content_without_think_block_is_unchanged() {
        assert_eq!(strip_think_block("Cleaned text."), "Cleaned text.");
        assert_eq!(
            strip_think_block("Mentions <think> mid-sentence."),
            "Mentions <think> mid-sentence."
        );
        // Unclosed block: leave untouched rather than guess
        assert_eq!(
            strip_think_block("<think>never closed"),
            "<think>never closed"
        );
    }

    #[test]
    fn live_overlay_uses_streaming_states_only_for_streaming_models() {
        assert!(should_use_streaming_overlay(OverlayStyle::Live, true));
        assert!(!should_use_streaming_overlay(OverlayStyle::Live, false));
        assert!(!should_use_streaming_overlay(OverlayStyle::Minimal, true));
        assert!(!should_use_streaming_overlay(OverlayStyle::None, true));
    }

    #[test]
    fn medical_markers_become_punctuation_and_line_breaks() {
        let rules = crate::settings::get_default_settings().medical_marker_rules;
        assert_eq!(
            normalize_medical_markers("Liver {comma} normal{full stop}", &rules),
            "Liver, normal."
        );
        assert_eq!(
            normalize_medical_markers("A{new line}B{new paragraph}C", &rules),
            "A\nB\n\nC"
        );
        assert_eq!(
            normalize_medical_markers("A {Full   Stop} B {QUESTION MARK}", &rules),
            "A. B?"
        );
    }

    #[test]
    fn aliases_newline_and_section_colon_are_normalized_incrementally() {
        let rules = crate::settings::get_default_settings().medical_marker_rules;
        assert_eq!(
            normalize_medical_markers("A{newline}B{next paragraph}C", &rules),
            "A\nB\n\nC"
        );
        assert_eq!(
            normalize_medical_markers("[FINDINGS]: no free fluid", &rules),
            "Findings\nno free fluid"
        );
        assert_eq!(
            normalize_medical_markers_for_incremental("{newline}", &rules),
            "\n"
        );
        assert_eq!(
            normalize_medical_markers_for_incremental("[Impression]", &rules),
            "\nImpression\n"
        );
        assert_eq!(normalize_medical_markers("A {new line}", &rules), "A");
        assert_eq!(normalize_medical_markers("A {new paragraph}", &rules), "A");
        assert_eq!(normalize_medical_markers("[Findings]", &rules), "Findings");
        assert_eq!(normalize_medical_markers_for_incremental("A {new line}", &rules), "A\n");
        assert_eq!(normalize_medical_markers_for_incremental("A {new paragraph}", &rules), "A\n\n");
        assert_eq!(normalize_medical_markers_for_incremental("[Findings]", &rules), "\nFindings\n");
    }

    #[test]
    fn bracket_and_parenthesis_commands_follow_voice_command_meaning() {
        let rules = crate::settings::get_default_settings().medical_marker_rules;
        assert_eq!(
            normalize_medical_markers("{open bracket}5 mg{close bracket}", &rules),
            "(5 mg)"
        );
        assert_eq!(
            normalize_medical_markers("{open parenthesis}left{close parenthesis}", &rules),
            "(left)"
        );
        assert_eq!(
            normalize_medical_markers("{open square bracket}5 mg{close square bracket}", &rules),
            "[5 mg]"
        );
    }

    #[test]
    fn known_section_markers_become_plain_headings() {
        let rules = crate::settings::get_default_settings().medical_marker_rules;
        assert_eq!(
            normalize_medical_markers("[Findings]Normal study[Impression]No abnormality", &rules),
            "Findings\nNormal study\nImpression\nNo abnormality"
        );
        assert_eq!(
            normalize_medical_markers("[clinical profile]History text", &rules),
            "Clinical Profile\nHistory text"
        );
    }

    #[test]
    fn unknown_brackets_and_braces_are_preserved() {
        let rules = crate::settings::get_default_settings().medical_marker_rules;
        assert_eq!(
            normalize_medical_markers("Dose [5 mg], {custom marker}", &rules),
            "Dose [5 mg], {custom marker}"
        );
    }

    #[test]
    fn user_added_marker_rules_are_applied() {
        let rules = vec![MedicalMarkerRule {
            marker: "{end of report}".to_string(),
            replacement: r"\nEND OF REPORT\n".to_string(),
        }];
        assert_eq!(
            normalize_medical_markers("Text {End Of Report} done", &rules),
            "Text\nEND OF REPORT\ndone"
        );
    }

}
