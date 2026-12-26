//! MedASR-specific, local medical dictation formatting. Other transcription
//! models continue to use RadDictate's existing post-processing path.

use once_cell::sync::Lazy;
use regex::{Captures, Regex};

use crate::settings::AppSettings;

#[derive(Debug, Clone, Default)]
pub(crate) struct MedicalDictationState {
    /// Whether the next committed word begins a sentence/paragraph.
    pub(crate) capitalize_next: bool,
    /// True after the first non-whitespace report text has been processed. Used to
    /// avoid introducing a blank first line before an initial section heading.
    pub(crate) has_emitted_text: bool,
    /// Caret context captured before the recording overlay was shown.
    pub(crate) initial_caret_sentence_start: Option<bool>,
    /// Carried across pause chunks; only the first token of a session uses this mode.
    pub(crate) first_dictation_token_processed: bool,
}

impl MedicalDictationState {
    pub(crate) fn new() -> Self {
        Self::with_initial_caret_case(None)
    }

    pub(crate) fn with_initial_caret_case(initial_caret_sentence_start: Option<bool>) -> Self {
        Self {
            capitalize_next: true,
            has_emitted_text: false,
            initial_caret_sentence_start,
            first_dictation_token_processed: false,
        }
    }
}

/// Apply the local MedASR pipeline to one decoded segment. State is shared
/// between continuous-dictation chunks; dictated text is deliberately never logged.
/// Render a cumulative live preview through the same MedASR marker and
/// medical formatting pipeline using a fresh scratch state. It never mutates
/// the state carried by incremental insertion or final history processing.
/// Private-use character the MedASR pipeline leaves where the user dictated the
/// stop command (`{end of dictation}`, `{end dictation}` or `{stop dictation}`).
/// It is never typed: callers split the text here (`split_voice_stop`).
pub(crate) const VOICE_STOP_SENTINEL: char = '\u{E000}';

/// Text before the voice-stop command, and whether the command was present.
/// Anything dictated after the command is dropped.
pub(crate) fn split_voice_stop(text: &str) -> (&str, bool) {
    match text.find(VOICE_STOP_SENTINEL) {
        Some(index) => (&text[..index], true),
        None => (text, false),
    }
}

pub(crate) fn preview_medasr_text(
    input: &str,
    settings: &AppSettings,
    initial_caret_sentence_start: Option<bool>,
) -> String {
    // Reuse only the immutable recording-start caret result. The scratch state
    // is new for every cumulative preview and never mutates insertion state.
    let mut scratch = MedicalDictationState::with_initial_caret_case(initial_caret_sentence_start);
    let processed = process_medasr_text(input, settings, &mut scratch);
    split_voice_stop(&processed).0.to_string()
}

pub(crate) fn process_medasr_text(
    input: &str,
    settings: &AppSettings,
    state: &mut MedicalDictationState,
) -> String {
    process_medical_text(input, settings, state, true, true)
}

/// Apply the medical cleanup pipeline to non-MedASR transcripts. The legacy
/// marker normalizer is retained for those engines, but casing, vocabulary,
/// number conversion, and plain spoken command profiles become model-agnostic.
pub(crate) fn process_other_stt_text(
    input: &str,
    settings: &AppSettings,
    state: &mut MedicalDictationState,
) -> String {
    process_medical_text(input, settings, state, false, false)
}

/// Post-process one finished transcript. Every engine goes through here, so a
/// dictated command or number reads the same whichever service produced it.
///
/// A cloud transcript never passes a local model's vocabulary stage, and a
/// provider without a vocabulary field was given no hint at all, so cloud
/// transcripts are first matched against the custom words (`correct_with_vocabulary`).
/// The medical formatting pipeline then runs, and a dictated stop command ends
/// the text: the command itself is never typed and anything dictated after it
/// is dropped.
pub(crate) fn process_transcript(
    transcription: &str,
    settings: &AppSettings,
    medasr_model: bool,
    initial_caret_sentence_start: Option<bool>,
    cloud_transcript: bool,
) -> String {
    let corrected = correct_with_vocabulary(transcription, settings, cloud_transcript);
    let mut state = MedicalDictationState::with_initial_caret_case(initial_caret_sentence_start);
    if medasr_model {
        let processed = process_medasr_text(&corrected, settings, &mut state);
        return split_voice_stop(&processed)
            .0
            .trim_end_matches(|ch| ch == ' ' || ch == '\t')
            .to_string();
    }
    let processed = process_other_stt_text(&corrected, settings, &mut state);
    let (head, voice_stop) = split_voice_stop(&processed);
    if voice_stop {
        head.trim_end_matches(|ch| ch == ' ' || ch == '\t').to_string()
    } else {
        processed
    }
}

/// One cloud provider's finished pause chunk, ready for incremental insertion:
/// the vocabulary correction every cloud transcript gets, then the same
/// chunk-shaped pipeline MedASR uses (incremental marker rules, terminal
/// full-stop strip, number conversion, capitalisation), and the voice-stop
/// cut. Returns the text to insert and whether a dictated stop command was
/// heard in it. A cloud chunk is always a cloud transcript.
pub(crate) fn process_cloud_chunk(
    text: &str,
    settings: &AppSettings,
    state: &mut MedicalDictationState,
) -> (String, bool) {
    let corrected = correct_with_vocabulary(text, settings, true);
    let processed = process_medasr_text(&corrected, settings, state);
    let (head, voice_stop) = split_voice_stop(&processed);
    (
        head.trim_end_matches(|ch| ch == ' ' || ch == '\t').to_string(),
        voice_stop,
    )
}

/// The transcript with the local vocabulary correction applied, for cloud
/// transcripts only: a local model already receives the custom words before
/// decoding, and sending them through the matcher again would be a second,
/// unrequested pass. The matcher only changes a word that clearly resembles
/// one vocabulary term and no other. `cloud_transcript` says whether THIS
/// transcript came from the cloud provider (the saved setting or the
/// dedicated API-key session), so a history or file job never inherits a
/// stale session flag.
pub(crate) fn correct_with_vocabulary<'a>(
    transcription: &'a str,
    settings: &AppSettings,
    cloud_transcript: bool,
) -> std::borrow::Cow<'a, str> {
    if (settings.stt_api_enabled || cloud_transcript)
        && settings.stt_api_vocabulary_correction_enabled
        && settings.custom_words_enabled
        && !settings.custom_words.is_empty()
    {
        std::borrow::Cow::Owned(crate::audio_toolkit::text::apply_custom_words(
            transcription,
            &settings.custom_words,
            settings.word_correction_threshold,
        ))
    } else {
        std::borrow::Cow::Borrowed(transcription)
    }
}

fn process_medical_text(
    input: &str,
    settings: &AppSettings,
    state: &mut MedicalDictationState,
    use_incremental_marker_normalizer: bool,
    strip_medasr_terminal_period: bool,
) -> String {
    let mut text = input.to_string();

    // A model with built-in cleanup (for example Cohere Transcribe) writes its
    // own sentence punctuation; remove it before any spoken command is
    // converted, so only dictated punctuation survives.
    if settings.medical_scrub_model_punctuation {
        text = scrub_model_punctuation(&text);
    }

    if strip_medasr_terminal_period && settings.medasr_strip_final_period {
        text = strip_automatic_terminal_period(&text);
    }

    if settings.medical_phrase_replacements_enabled {
        text = apply_phrase_replacements(&text, &settings.medical_phrase_replacements);
    }

    if settings.medical_command_profiles_enabled {
        if let Some(profile) = command_profile_for_settings(settings) {
            text = apply_command_profile(&text, &profile.rules);
        }
    }

    // The stop command ends the dictation wherever it appears. MedASR emits
    // it as a braced token; every other engine returns plain words, which are
    // honoured only while spoken commands are enabled. Callers split the text
    // at the sentinel (`split_voice_stop`); nothing dictated afterwards is used.
    static VOICE_STOP: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)\{\s*(?:end of dictation|end dictation|stop dictation)\s*\}")
            .expect("valid voice stop regex")
    });
    text = VOICE_STOP.replace_all(&text, "\u{E000}").into_owned();
    if settings.medical_command_profiles_enabled {
        static SPOKEN_VOICE_STOP: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?i)end of dictation|end dictation|stop dictation")
                .expect("valid spoken voice stop regex")
        });
        // Whole words only: the regex crate has no look-around, so the
        // boundaries are checked here.
        text = SPOKEN_VOICE_STOP
            .replace_all(&text, |caps: &Captures<'_>| {
                let whole = caps.get(0).map_or(0..0, |m| m.start()..m.end());
                let left_ok = text[..whole.start]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !is_command_word_character(ch));
                let right_ok = text[whole.end..]
                    .chars()
                    .next()
                    .is_none_or(|ch| !is_command_word_character(ch));
                if left_ok && right_ok { "\u{E000}".to_string() } else { text[whole].to_string() }
            })
            .into_owned();
    }

    if settings.medical_marker_processing_enabled {
        // Keep legacy/default marker behavior unchanged for non-MedASR models.
        // MedASR's spoken hyphen command intentionally becomes a spaced dash.
        let mut medasr_marker_rules = settings.medical_marker_rules.clone();
        for rule in &mut medasr_marker_rules {
            let marker = rule.marker.trim().to_ascii_lowercase();
            if matches!(marker.as_str(), "{hyphen}" | "{dash}") && rule.replacement == "-" {
                rule.replacement = " - ".to_string();
            }
        }
        text = if use_incremental_marker_normalizer {
            crate::actions::normalize_medical_markers_for_incremental(&text, &medasr_marker_rules)
        } else {
            crate::actions::normalize_medical_markers(&text, &settings.medical_marker_rules)
        };
        if use_incremental_marker_normalizer {
        // The spoken hyphen marker is expanded to " - ". If MedASR already
        // supplied spaces around the marker, collapse only that spaced-dash
        // sequence. Do not touch unspaced clinical compounds such as two-third.
        // Marker normalization trims horizontal whitespace at chunk edges, so
        // normalize a trailing spoken dash first. Preserve a deliberate double dash.
        static TRAILING_DASH: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"[ \t]{2,}-(\n|$)").expect("valid trailing-dash regex")
        });
        text = TRAILING_DASH.replace_all(&text, " -$1").into_owned();
        static SPACED_DASH_RUN: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"[ \t]+(-{1,2})[ \t]+").expect("valid spaced-dash regex")
        });
        text = SPACED_DASH_RUN
            .replace_all(&text, |caps: &Captures<'_>| format!(" {} ", caps.get(1).map_or("-", |m| m.as_str())))
            .into_owned();
        }
        text = normalize_heading_lines(&text);
    }

    // Section-marker replacements begin with a newline to separate headings
    // from preceding prose. At the beginning of a fresh session there is no
    // preceding prose, so discard exactly that synthetic blank line.
    if !state.has_emitted_text {
        text = remove_initial_heading_newline(&text);
    }

    if settings.medasr_number_conversion_enabled {
        text = convert_medical_numbers(&text);
    }
    if settings.medical_range_conversion_enabled {
        text = convert_measurement_ranges(&text);
    }

    text = apply_capitalization(&text, settings, state);
    if text.chars().any(|ch| !ch.is_whitespace()) {
        state.has_emitted_text = true;
    }
    text
}

pub(crate) fn command_profile_for_settings(settings: &AppSettings) -> Option<&crate::settings::MedicalCommandProfile> {
    let id = if settings.medical_command_profile_auto {
        if settings.stt_api_enabled {
            match settings.active_stt_provider_id.as_str() {
                "groq" => "whisper",
                "voxtral" => "voxtral",
                "elevenlabs" => "elevenlabs",
                "omi" => "omi",
                _ => "custom",
            }
        } else {
            let model = settings.selected_model.to_ascii_lowercase();
            if model.contains("medasr") { "medasr" }
            else if model.contains("parakeet") { "parakeet" }
            else if model.contains("whisper") { "whisper" }
            // An unrecognized local family (e.g. cohere_v2) gets the
            // default rule set, never the user's manually selected profile:
            // Auto mode must not silently inherit an unrelated manual
            // selection the user made for a different model (#8).
            else { "medasr" }
        }
    } else {
        settings.active_medical_command_profile_id.as_str()
    };
    settings.medical_command_profiles.iter().find(|profile| profile.id == id)
        .or_else(|| settings.medical_command_profiles.iter().find(|profile| profile.id == settings.active_medical_command_profile_id))
}

/// Every configured multiword spoken phrase that a pause can split: command
/// rules and phrase replacements, lowercased and split into words.
pub(crate) fn multiword_command_phrases(settings: &AppSettings) -> Vec<Vec<String>> {
    let mut phrases: Vec<Vec<String>> = Vec::new();
    let mut push = |phrase: &str| {
        let words: Vec<String> = phrase
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        if words.len() >= 2 {
            phrases.push(words);
        }
    };
    if settings.medical_command_profiles_enabled {
        if let Some(profile) = command_profile_for_settings(settings) {
            for rule in &profile.rules {
                push(&rule.phrase);
            }
        }
    }
    if settings.medical_phrase_replacements_enabled {
        for replacement in &settings.medical_phrase_replacements {
            push(&replacement.find);
        }
    }
    phrases
}

/// Hold a trailing partial spoken command for the next chunk: "new" may be
/// the first word of "new line", "full" of "full stop". A word run is held
/// only while it is a strict prefix of a configured phrase and not itself a
/// complete phrase, so ordinary words are inserted immediately and an
/// unfinished prefix at the end of dictation is flushed as plain words.
pub(crate) fn split_incomplete_command_suffix(
    text: &str,
    phrases: &[Vec<String>],
    flush: bool,
) -> (String, String) {
    if flush || phrases.is_empty() {
        return (text.to_string(), String::new());
    }
    let max_words = phrases.iter().map(|phrase| phrase.len()).max().unwrap_or(0);
    if max_words < 2 {
        return (text.to_string(), String::new());
    }
    // Word boundaries as byte offsets. A word is an alphanumeric run, the
    // same definition the command matcher uses.
    let mut word_starts: Vec<usize> = Vec::new();
    let mut word_ends: Vec<usize> = Vec::new();
    let mut in_word = false;
    for (offset, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if !in_word {
                word_starts.push(offset);
                in_word = true;
            }
        } else if in_word {
            word_ends.push(offset);
            in_word = false;
        }
    }
    if in_word {
        word_ends.push(text.len());
    }
    let Some(last_end) = word_ends.last() else {
        return (text.to_string(), String::new());
    };
    // Only a clean trailing word can be a held prefix: text ending in
    // punctuation ("full.") is left for normal processing. Trailing spaces
    // and tabs are not punctuation — an ASR chunk that ends "there is a
    // new " must still hold "new" for the next chunk to complete the
    // command (#7). The held fragment keeps the original tail so the
    // concatenation stays byte-faithful.
    let core_end = text.trim_end_matches(|ch| ch == ' ' || ch == '\t').len();
    if *last_end != core_end {
        return (text.to_string(), String::new());
    }
    let available = word_starts.len();
    let max_hold = (max_words - 1).min(available);
    for held in (1..=max_hold).rev() {
        let start = word_starts[available - held];
        let held_words: Vec<String> = text[start..]
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let is_strict_prefix = phrases
            .iter()
            .any(|phrase| phrase.len() > held_words.len() && phrase[..held_words.len()] == held_words[..]);
        let is_complete_phrase = phrases
            .iter()
            .any(|phrase| phrase.len() == held_words.len() && phrase[..] == held_words[..]);
        if is_strict_prefix && !is_complete_phrase {
            return (text[..start].to_string(), text[start..].to_string());
        }
    }
    (text.to_string(), String::new())
}

pub(crate) fn apply_command_profile(input: &str, rules: &[crate::settings::MedicalCommandRule]) -> String {
    let mut ordered: Vec<_> = rules.iter().filter(|rule| !rule.phrase.trim().is_empty()).collect();
    ordered.sort_by_key(|rule| std::cmp::Reverse(rule.phrase.chars().count()));
    let mut output = input.to_string();
    // Braced marker syntax and square-bracket headings/values are handled by
    // the marker normalizer. Command profiles must not rewrite their contents
    // (e.g. `{period}` must not become `{.}` before the marker pass runs).
    static MARKER_SPAN: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"\{[^{}]*\}|\[[^\[\]]*\]").expect("valid marker-span regex")
    });
    for rule in ordered {
        let marker_spans: Vec<(usize, usize)> = MARKER_SPAN
            .find_iter(&output)
            .map(|matched| (matched.start(), matched.end()))
            .collect();
        let terms = rule.phrase.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"[ \t]+");
        if terms.is_empty() { continue; }
        let Ok(pattern) = Regex::new(&format!(r"(?i){}", terms)) else { continue };
        let starts_word = rule.phrase.chars().next().is_some_and(is_word_character);
        let ends_word = rule.phrase.chars().last().is_some_and(is_word_character);
        let replacement = rule.replacement.replace(r"\n", "\n").replace(r"\t", "\t");
        let mut rebuilt = String::with_capacity(output.len());
        let mut cursor = 0usize;
        for matched in pattern.find_iter(&output) {
            // A word glued to a hyphen or apostrophe is part of a compound
            // ("comma-shaped", "colon's"), never a spoken command.
            let left_ok = !starts_word
                || matched.start() == 0
                || output[..matched.start()].chars().next_back().is_none_or(|ch| !is_command_word_character(ch));
            let right_ok = !ends_word
                || matched.end() == output.len()
                || output[matched.end()..].chars().next().is_none_or(|ch| !is_command_word_character(ch));
            let starts_inside_marker = marker_spans
                .iter()
                .any(|(start, end)| matched.start() >= *start && matched.start() < *end);
            if !left_ok || !right_ok || starts_inside_marker
                || starts_plain_phrase(matched.as_str(), &output[matched.end()..])
            {
                continue;
            }
            rebuilt.push_str(&output[cursor..matched.start()]);
            rebuilt.push_str(&preserve_leading_capital(matched.as_str(), &replacement));
            cursor = matched.end();
            // A cleanup model writes its own full stop or comma directly after
            // a spoken line break ("new line."), which would otherwise begin
            // the next line with punctuation. Consume it: punctuation glued to
            // a line-break command is never dictated there on purpose.
            if replacement.contains('\n') {
                cursor += leading_sentence_punctuation_len(&output[cursor..]);
            }
        }
        if cursor > 0 { rebuilt.push_str(&output[cursor..]); output = rebuilt; }
    }
    output
}

/// A spoken command that also opens an ordinary phrase is no command when the
/// next word on the same line completes that phrase: "a comma shaped opacity"
/// and "the comma sign" are findings, not "a , shaped opacity".
const COMMANDS_WITH_PLAIN_FOLLOWERS: &[(&str, &[&str])] =
    &[("comma", &["shaped", "like", "sign", "signs"])];

/// Whether a matched command is followed on the same line by one of the plain
/// words listed for it in `COMMANDS_WITH_PLAIN_FOLLOWERS`.
fn starts_plain_phrase(command: &str, rest: &str) -> bool {
    let follower: String = rest
        .trim_start_matches(|ch| ch == ' ' || ch == '\t')
        .chars()
        .map(|ch| ch.to_ascii_lowercase())
        .take_while(char::is_ascii_alphabetic)
        .collect();
    !follower.is_empty()
        && COMMANDS_WITH_PLAIN_FOLLOWERS.iter().any(|(listed, followers)| {
            listed.eq_ignore_ascii_case(command.trim()) && followers.contains(&follower.as_str())
        })
}

fn preserve_leading_capital(matched: &str, replacement: &str) -> String {
    let source_capital = matched.chars().find(|ch| ch.is_alphabetic()).is_some_and(char::is_uppercase);
    if !source_capital { return replacement.to_string(); }
    let Some((index, first)) = replacement.char_indices().find(|(_, ch)| ch.is_alphabetic()) else { return replacement.to_string() };
    let mut output = String::with_capacity(replacement.len());
    output.push_str(&replacement[..index]);
    output.extend(first.to_uppercase());
    output.push_str(&replacement[index + first.len_utf8()..]);
    output
}

fn remove_initial_heading_newline(input: &str) -> String {
    // Marker rules may each introduce newlines. Remove leading blank lines only
    // when the first nonblank line is a recognized section heading.
    let mut offset = 0usize;
    for line_with_ending in input.split_inclusive('\n') {
        let line = line_with_ending.strip_suffix('\n').unwrap_or(line_with_ending);
        let trimmed = line.trim_matches(|ch| ch == ' ' || ch == '\t');
        if trimmed.is_empty() {
            offset += line_with_ending.len();
            continue;
        }
        if matches!(trimmed.to_ascii_lowercase().as_str(),
            "technique:" | "findings:" | "clinical profile:" | "report:" | "impression:" | "history:")
        {
            return input[offset..].to_string();
        }
        return input.to_string();
    }
    input.to_string()
}

/// Remove sentence punctuation the speech model wrote by itself, so only
/// punctuation dictated as a spoken command remains. Used with models that
/// clean up text on their own (for example Cohere Transcribe): their full
/// stops and commas are prosody guesses, not commands. Keeps decimals
/// ("2.5"), digit group separators ("1,000") and times ("12:30"), keeps
/// hyphens and apostrophes, and never touches the contents of a `{...}` or
/// `[...]` marker.
fn scrub_model_punctuation(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut output = String::with_capacity(input.len());
    let mut inside_marker: Option<(char, char)> = None;
    for (index, &ch) in chars.iter().enumerate() {
        if let Some((_, closer)) = inside_marker {
            output.push(ch);
            if ch == closer {
                inside_marker = None;
            }
            continue;
        }
        match ch {
            '{' => {
                inside_marker = Some(('{', '}'));
                output.push(ch);
            }
            '[' => {
                inside_marker = Some(('[', ']'));
                output.push(ch);
            }
            '.' | ',' | ';' | ':' | '!' | '?' | '…' => {
                let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
                let next = chars.get(index + 1).copied();
                // A digit on both sides is a decimal, a digit group separator
                // or a time: "2.5", "1,000" and "12:30" stay as dictated.
                let between_digits = previous.is_some_and(|c| c.is_ascii_digit())
                    && next.is_some_and(|c| c.is_ascii_digit());
                if between_digits {
                    output.push(ch);
                }
            }
            _ => output.push(ch),
        }
    }
    output
}

/// The byte length of the run of horizontal whitespace and sentence
/// punctuation at the start of `text`: the punctuation a cleanup model writes
/// right after a spoken line break. 0 unless the run contains punctuation.
pub(crate) fn leading_sentence_punctuation_len(text: &str) -> usize {
    let mut end = 0usize;
    let mut saw_punctuation = false;
    for (offset, ch) in text.char_indices() {
        match ch {
            ' ' | '\t' => end = offset + ch.len_utf8(),
            '.' | ',' | ';' | ':' | '!' | '?' | '…' => {
                saw_punctuation = true;
                end = offset + ch.len_utf8();
            }
            _ => break,
        }
    }
    if saw_punctuation {
        end
    } else {
        0
    }
}

fn strip_automatic_terminal_period(input: &str) -> String {
    let trimmed_end = input.trim_end_matches(|c: char| c.is_whitespace());
    if trimmed_end.ends_with("{full stop}")
        || trimmed_end.ends_with("{fullstop}")
        || trimmed_end.ends_with("{period}")
    {
        return input.to_string();
    }
    // Exactly two terminal dots are usually an accidental duplicate full stop;
    // preserve three-dot ellipses but remove the model-added final dot from "..".
    if trimmed_end.ends_with("..") && !trimmed_end.ends_with("...") {
        let dot_index = trimmed_end.len() - 1;
        let mut output = String::with_capacity(input.len() - 1);
        output.push_str(&input[..dot_index]);
        output.push_str(&input[dot_index + 1..]);
        return output;
    }
    if !trimmed_end.ends_with('.') || trimmed_end.ends_with("...") {
        return input.to_string();
    }
    let period_index = trimmed_end.len() - 1;
    let mut output = String::with_capacity(input.len() - 1);
    output.push_str(&input[..period_index]);
    output.push_str(&input[period_index + 1..]);
    output
}

fn apply_phrase_replacements(
    input: &str,
    rules: &[crate::settings::MedicalPhraseReplacement],
) -> String {
    let mut ordered: Vec<_> = rules.iter().filter(|rule| !rule.find.trim().is_empty()).collect();
    ordered.sort_by_key(|rule| std::cmp::Reverse(rule.find.chars().count()));
    let mut output = input.to_string();
    for rule in ordered {
        // Words of a phrase are joined with horizontal whitespace only: a
        // phrase must never match across a line break, or the replacement
        // would consume the paragraph structure (A3). Users who want a
        // multi-line replacement write \n in the replacement text instead.
        let terms = rule
            .find
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"[ \t]+");
        let Ok(regex) = Regex::new(&format!(r"(?i){}", terms)) else { continue };
        let replacement = rule.replacement.replace(r"\n", "\n").replace(r"\t", "\t");
        let find_starts_word = rule.find.chars().next().is_some_and(is_word_character);
        let find_ends_word = rule.find.chars().last().is_some_and(is_word_character);
        let mut replaced = String::with_capacity(output.len());
        let mut cursor = 0usize;
        for matched in regex.find_iter(&output) {
            let left_ok = !find_starts_word
                || matched.start() == 0
                || output[..matched.start()]
                    .chars()
                    .next_back()
                    .map_or(true, |ch| !is_word_character(ch));
            let right_ok = !find_ends_word
                || matched.end() == output.len()
                || output[matched.end()..]
                    .chars()
                    .next()
                    .map_or(true, |ch| !is_word_character(ch));
            if !left_ok || !right_ok {
                continue;
            }
            replaced.push_str(&output[cursor..matched.start()]);
            replaced.push_str(&preserve_leading_capital(matched.as_str(), &replacement));
            cursor = matched.end();
        }
        if cursor > 0 {
            replaced.push_str(&output[cursor..]);
            output = replaced;
        }
    }
    output
}

fn is_word_character(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Boundary character for spoken commands. Wider than a word character, so a
/// phrase inside a hyphenated or possessive compound is left untouched.
fn is_command_word_character(ch: char) -> bool {
    is_word_character(ch) || ch == '-' || ch == '\''
}


fn normalize_heading_lines(input: &str) -> String {
    static HEADING: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^\s*(technique|findings|clinical\s+profile|report|impression|history)\s*:?\s*$")
            .expect("valid heading regex")
    });
    input
        .split('\n')
        .map(|line| {
            let without_horizontal = line.trim_matches(|c| c == ' ' || c == '\t');
            HEADING
                .captures(without_horizontal)
                .map(|captures| {
                    let heading = captures.get(1).map_or("", |m| m.as_str());
                    let normalized = match heading.to_ascii_lowercase().as_str() {
                        "technique" => "Technique:",
                        "findings" => "Findings:",
                        "clinical profile" => "Clinical Profile:",
                        "report" => "Report:",
                        "impression" => "Impression:",
                        "history" => "History:",
                        _ => return without_horizontal.to_string(),
                    };
                    normalized.to_string()
                })
                .unwrap_or_else(|| line.to_string())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Ordinal words followed by one of these words stay spelled out
/// ("third ventricle" is not rewritten to "3rd ventricle", "a second opinion"
/// is an idiom and not an ordinal). Add further lowercase words here to extend
/// the skip list.
const ORDINAL_SKIP_NEXT_WORDS: &[&str] = &["ventricle", "ventricles", "opinion", "look"];

/// True when the first word of `after` (the text following an ordinal) is on
/// the ordinal skip list. Only spaces/tabs are skipped, so a word on a later
/// line is never consulted; surrounding punctuation is ignored.
fn ordinal_followed_by_skip_word(after: &str) -> bool {
    let same_line = after.trim_start_matches(|ch| ch == ' ' || ch == '\t');
    if same_line.starts_with('\n') || same_line.starts_with('\r') {
        return false;
    }
    same_line
        .split_whitespace()
        .next()
        .map(|word| {
            word.trim_matches(|ch: char| !ch.is_alphabetic())
                .to_ascii_lowercase()
        })
        .is_some_and(|word| ORDINAL_SKIP_NEXT_WORDS.contains(&word.as_str()))
}

fn convert_medical_numbers(input: &str) -> String {
    let mut output = convert_segment_and_level_numbers(input);

    static ORDINAL: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)\b(first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|eleventh|twelfth|thirteenth|fourteenth|fifteenth|sixteenth|seventeenth|eighteenth|nineteenth|twentieth)\b")
            .expect("valid ordinal regex")
    });
    let ordinal_source = output.clone();
    output = ORDINAL
        .replace_all(&ordinal_source, |caps: &Captures<'_>| {
            let found = caps.get(0).map_or("", |m| m.as_str());
            let start = caps.get(0).map_or(0, |m| m.start());
            let before = &ordinal_source[..start];
            // A cardinal in front makes a fraction ("two-thirds", "two thirds"),
            // a duration ("two second delay") or a compound ordinal
            // ("twenty-first"), never an ordinal of its own ("two 2nd").
            let previous_word = before
                .trim_end_matches(|c: char| c.is_whitespace() || c == '-')
                .split_whitespace()
                .last();
            if previous_word.is_some_and(|word| parse_number_word(word).is_some()) {
                return found.to_string();
            }
            let end = caps.get(0).map_or(start, |m| m.end());
            if ordinal_followed_by_skip_word(&ordinal_source[end..]) {
                return found.to_string();
            }
            let value = match found.to_ascii_lowercase().as_str() {
                "first" => "1st", "second" => "2nd", "third" => "3rd", "fourth" => "4th",
                "fifth" => "5th", "sixth" => "6th", "seventh" => "7th", "eighth" => "8th",
                "ninth" => "9th", "tenth" => "10th", "eleventh" => "11th", "twelfth" => "12th",
                "thirteenth" => "13th", "fourteenth" => "14th", "fifteenth" => "15th", "sixteenth" => "16th",
                "seventeenth" => "17th", "eighteenth" => "18th", "nineteenth" => "19th", "twentieth" => "20th",
                _ => found,
            };
            value.to_string()
        })
        .into_owned();

    // Only complete, grammatical number expressions are matched. Invalid runs
    // such as "two three" are guarded below so neither token is converted in
    // isolation. "three and four" remains two independent numbers because an
    // unqualified "and" is not part of the expression grammar.
    static NUM_PHRASE: Lazy<Regex> = Lazy::new(|| {
        let small = r"(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen)";
        let digit = r"(?:one|two|three|four|five|six|seven|eight|nine)";
        let tens = r"(?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)";
        let under_100 = format!(r"(?:{tens}(?:[ -]+{digit})?|{small})");
        let under_1000 = format!(r"(?:(?:{digit})[ -]+hundred(?:[ -]+(?:and[ -]+)?{under_100})?|{under_100})");
        let integer = format!(r"(?:{under_1000}[ -]+thousand(?:[ -]+(?:and[ -]+)?{under_1000})?|{under_1000})");
        let decimal_digit = r"(?:zero|one|two|three|four|five|six|seven|eight|nine)";
        let decimal = format!(r"{integer}[ -]+point[ -]+{decimal_digit}(?:[ -]+{decimal_digit})*");
        Regex::new(&format!(r"(?i)\b(?:{decimal}|{integer})\b"))
            .expect("valid grammatical number phrase regex")
    });

    let number_source = output.clone();
    output = NUM_PHRASE
        .replace_all(&number_source, |caps: &Captures<'_>| {
            let found = caps.get(0).map_or("", |m| m.as_str());
            let start = caps.get(0).map_or(0, |m| m.start());
            let end = caps.get(0).map_or(start, |m| m.end());
            let before = &number_source[..start];
            let after = &number_source[end..];

            // Do not turn adjacent number words into a fabricated sum or a
            // list of numbers. They may be a spoken sequence/code ("one two
            // three") rather than a cardinal number phrase.
            if adjacent_number_component_before(before)
                || adjacent_number_component_after(after)
                || one_connected_to_or_or_to(before, found, after)
            {
                return found.to_string();
            }
            // Explicitly protect fractional constructions such as
            // "two-thirds", "two thirds" and "three-fourths" from cardinal
            // conversion: only the numerator would become a digit
            // ("2-thirds").
            if follows_fraction_denominator(after) {
                return found.to_string();
            }
            if before
                .split_whitespace()
                .last()
                .is_some_and(|word| matches!(word.to_ascii_lowercase().as_str(), "the" | "these" | "those" | "both" | "either"))
            {
                return found.to_string();
            }
            if before
                .split_whitespace()
                .last()
                .is_some_and(|word| matches!(word.to_ascii_lowercase().as_str(), "level" | "levels" | "segment" | "segments"))
                && follows_a_few(after)
            {
                return found.to_string();
            }
            let Some(number) = parse_number_phrase(found) else { return found.to_string() };
            if number == "1" && !(starts_with_unit(after) || starts_and_number_unit(after)) {
                return found.to_string();
            }
            number
        })
        .into_owned();

    static PLUS: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(\bHU\s+value\s+)plus\s+(\d+(?:\.\d+)?)")
            .expect("valid HU plus regex")
    });
    output = PLUS.replace_all(&output, "$1+$2").into_owned();
    static MINUS: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(\bHU\s+value\s+)minus\s+(\d+(?:\.\d+)?)")
            .expect("valid HU minus regex")
    });
    let output = MINUS.replace_all(&output, "$1-$2").into_owned();
    static THORACIC_LEVEL: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)\bT[ \t]+(one|two|1|2)\b").expect("valid T1/T2 sequence regex")
    });
    THORACIC_LEVEL.replace_all(&output, |caps: &Captures<'_>| {
        let value = caps.get(1).map_or("", |m| m.as_str());
        let normalized = if value.eq_ignore_ascii_case("one") || value == "1" {
            "T1"
        } else {
            "T2"
        };
        normalized.to_string()
    }).into_owned()
}

/// Units that turn "N to M <unit>" into a hyphenated range ("1-2 mm").
const RANGE_UNIT_SYMBOLS: &[&str] = &["mm", "cm", "ml", "cc", "hu", "mg", "%"];
/// The same units spoken in full ("one to two millimetres"). They are written
/// as the symbol in a range, like the dictated symbol.
const RANGE_UNIT_WORDS: &[(&str, &[&str])] = &[
    ("mm", &["millimetres", "millimetre", "millimeters", "millimeter"]),
    ("cm", &["centimetres", "centimetre", "centimeters", "centimeter"]),
    ("ml", &["millilitres", "millilitre", "milliliters", "milliliter"]),
];

/// The symbol for a unit matched at the end of a range.
fn range_unit_symbol(unit: &str) -> &str {
    let lowered = unit.to_ascii_lowercase();
    RANGE_UNIT_WORDS
        .iter()
        .find(|(_, words)| words.contains(&lowered.as_str()))
        .map_or(unit, |(symbol, _)| symbol)
}

/// "1 to 2 mm" becomes "1-2 mm"; "one to two millimetres" becomes "1-2 mm".
/// Runs after number-word conversion, so only digits (plus a lone "one", which
/// number conversion deliberately leaves alone next to "to") need to be
/// matched. A range needs a unit right after the second number, and "from 5 to
/// 8 mm" / "between ..." are not ranges.
pub(crate) fn convert_measurement_ranges(input: &str) -> String {
    static RANGE: Lazy<Regex> = Lazy::new(|| {
        let mut units: Vec<&str> = RANGE_UNIT_SYMBOLS.to_vec();
        units.extend(RANGE_UNIT_WORDS.iter().flat_map(|(_, words)| words.iter().copied()));
        // Longest first, so "millimetres" is not left as "millimetre" + "s",
        // which would be rejected as a unit that continues.
        units.sort_by_key(|unit| std::cmp::Reverse(unit.len()));
        let units = units
            .iter()
            .map(|unit| regex::escape(unit))
            .collect::<Vec<_>>()
            .join("|");
        Regex::new(&format!(
            r"(?i)\b(\d+(?:\.\d+)?|one)([ \t]+to[ \t]+)(\d+(?:\.\d+)?|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve)([ \t]*)({units})"
        ))
        .expect("valid measurement range regex")
    });
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for caps in RANGE.captures_iter(input) {
        let Some(whole) = caps.get(0) else { continue };
        // The unit must end here ("mm", not "mmol" or "mmHg").
        let unit_continues = input[whole.end()..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric);
        let prior_word = input[..whole.start()]
            .split_whitespace()
            .next_back()
            .map(|word| {
                word.trim_matches(|ch: char| !ch.is_alphabetic())
                    .to_ascii_lowercase()
            });
        let not_a_range = prior_word
            .as_deref()
            .is_some_and(|word| matches!(word, "from" | "between"));
        if unit_continues || not_a_range {
            continue;
        }
        // Number conversion leaves both words of "one to two" untouched, so a
        // small number word may still be present on either side.
        let digits = |raw: &str| -> String {
            if raw.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
                raw.to_string()
            } else {
                parse_number_word(&raw.to_ascii_lowercase())
                    .map_or_else(|| raw.to_string(), |value| value.to_string())
            }
        };
        output.push_str(&input[cursor..whole.start()]);
        output.push_str(&format!(
            "{}-{}{}{}",
            digits(caps.get(1).map_or("", |m| m.as_str())),
            digits(caps.get(3).map_or("", |m| m.as_str())),
            caps.get(4).map_or("", |m| m.as_str()),
            range_unit_symbol(caps.get(5).map_or("", |m| m.as_str())),
        ));
        cursor = whole.end();
    }
    output.push_str(&input[cursor..]);
    output
}

const SEGMENT_LEVEL_NUMBER: &str = r"(?:twelve|eleven|ten|nine|eight|seven|six|five|four|three|two|one|1[0-2]|[1-9])";
const SEGMENT_LEVEL_SUFFIX: &str = r"(?:[ \t]+(?-i:[ABC])\b)?";

/// One number of a segment/level list, with its optional A/B/C suffix.
fn segment_level_number_token() -> &'static Regex {
    static TOKEN: Lazy<Regex> = Lazy::new(|| {
        Regex::new(&format!(r"(?i)\b({SEGMENT_LEVEL_NUMBER})(?:[ \t]+((?-i:[ABC]))\b)?"))
            .expect("valid segment/level numeral regex")
    });
    &TOKEN
}

/// The numbers of a segment/level list as Roman numerals. A list dictated
/// without commas ("one two and three") is written with them ("I, II and
/// III"); separators that were dictated (comma, "and", "to", hyphen) are kept
/// as spoken.
fn roman_list_numbers(numbers: &str) -> String {
    let tokens: Vec<(usize, usize)> = segment_level_number_token()
        .find_iter(numbers)
        .map(|token| (token.start(), token.end()))
        .collect();
    let mut separated = String::new();
    let mut cursor = 0usize;
    for (index, &(start, end)) in tokens.iter().enumerate() {
        let between = &numbers[cursor..start];
        if index > 0 && between.trim().is_empty() {
            separated.push_str(", ");
        } else {
            separated.push_str(between);
        }
        separated.push_str(&numbers[start..end]);
        cursor = end;
    }
    separated.push_str(&numbers[cursor..]);
    segment_level_number_token()
        .replace_all(&separated, |number_caps: &Captures<'_>| {
            let raw = number_caps.get(1).map_or("", |m| m.as_str());
            let roman = if raw.chars().all(|ch| ch.is_ascii_digit()) {
                raw.parse::<u8>()
                    .ok()
                    .and_then(roman_numeral_from_value)
                    .map(str::to_string)
                    .unwrap_or_else(|| raw.to_string())
            } else {
                roman_numeral(raw).to_string()
            };
            let suffix = number_caps.get(2).map_or("", |m| m.as_str()).to_ascii_lowercase();
            format!("{roman}{suffix}")
        })
        .into_owned()
}

/// Byte length of the continuation of a list that was dictated without
/// commas. `rest` is the text right after a matched list: in "levels one two
/// and three" the list regex stops after "one" and this returns the length of
/// " two and three". A number that belongs to what follows is not a
/// continuation: "level one two-vessel disease" and "type two three millimeter
/// cyst" have no comma, "and" or "to" between two of their numbers, so nothing
/// is added and the text is handled as before.
fn unseparated_list_tail_len(rest: &str) -> usize {
    static TAIL: Lazy<Regex> = Lazy::new(|| {
        Regex::new(&format!(
            r"^[ \t]+{SEGMENT_LEVEL_NUMBER}{SEGMENT_LEVEL_SUFFIX}(?:(?:[ \t]*,[ \t]*|[ \t]+and[ \t]+|[ \t]+to[ \t]+|[ \t]*-[ \t]*|[ \t]+){SEGMENT_LEVEL_NUMBER}{SEGMENT_LEVEL_SUFFIX})*"
        ))
        .expect("valid unseparated list tail regex")
    });
    let Some(run) = TAIL.find(rest) else { return 0 };
    let mut previous_end: Option<usize> = None;
    for token in segment_level_number_token().find_iter(run.as_str()) {
        if let Some(end) = previous_end {
            let between = run.as_str()[end..token.start()].trim();
            if matches!(between, "," | "and" | "to") {
                return run.end();
            }
        }
        previous_end = Some(token.end());
    }
    0
}

fn convert_segment_and_level_numbers(input: &str) -> String {
    static CONTEXT: Lazy<Regex> = Lazy::new(|| {
        Regex::new(&format!(
            r"(?i)\b(segment|segments|level|levels|type|types)[ \t]+({SEGMENT_LEVEL_NUMBER}{SEGMENT_LEVEL_SUFFIX}(?:(?:[ \t]*,[ \t]*|[ \t]+and[ \t]+|[ \t]+to[ \t]+|[ \t]*-[ \t]*){SEGMENT_LEVEL_NUMBER}{SEGMENT_LEVEL_SUFFIX})*)"
        ))
        .expect("valid segment/level context regex")
    });
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for caps in CONTEXT.captures_iter(input) {
        let Some(whole) = caps.get(0) else { continue };
        // A list dictated without commas ("levels one two and three") continues
        // past the regex match.
        let list_end = whole.end() + unseparated_list_tail_len(&input[whole.end()..]);
        let numbers = &input[caps.get(2).map_or(whole.end(), |m| m.start())..list_end];
        // The regex crate has no look-ahead. Validate the end boundary so
        // partial tokens/values such as "tenderness", "100" and "3.5" are never
        // converted as level/segment numbers.
        //
        // In "level two A few nodes", A/a is an article, not a suffix when
        // followed by "few". Leave this ambiguous phrase intact rather than
        // producing the misleading "level II a few nodes".
        let left_alone = segment_level_match_continues_token(input, list_end)
            || follows_a_few(&input[list_end..])
            || (numbers.trim_end().ends_with(" A")
                && starts_with_few_on_same_line(&input[list_end..]));
        output.push_str(&input[cursor..whole.start()]);
        if left_alone {
            output.push_str(&input[whole.start()..list_end]);
        } else {
            output.push_str(caps.get(1).map_or("", |m| m.as_str()));
            output.push(' ');
            output.push_str(&roman_list_numbers(numbers));
        }
        cursor = list_end;
    }
    output.push_str(&input[cursor..]);
    output
}

fn segment_level_match_continues_token(input: &str, end: usize) -> bool {
    let remainder = &input[end..];
    let mut chars = remainder.chars();
    match chars.next() {
        Some(ch) if ch.is_alphanumeric() || ch == '_' => true,
        Some('.') => chars.next().is_some_and(|ch| ch.is_ascii_digit()),
        _ => false,
    }
}

fn follows_a_few(after: &str) -> bool {
    let same_line = after.trim_start_matches(|ch| ch == ' ' || ch == '\t');
    if same_line.starts_with('\n') || same_line.starts_with('\r') {
        return false;
    }
    let mut words = same_line.split_whitespace();
    words.next().is_some_and(|word| word.eq_ignore_ascii_case("a"))
        && words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("few"))
}

fn starts_with_few_on_same_line(after: &str) -> bool {
    let same_line = after.trim_start_matches(|ch| ch == ' ' || ch == '\t');
    if same_line.starts_with('\n') || same_line.starts_with('\r') {
        return false;
    }
    same_line.split_whitespace().next().is_some_and(|word| word.eq_ignore_ascii_case("few"))
}

fn roman_numeral(word: &str) -> &'static str {
    match word.to_ascii_lowercase().as_str() {
        "one" => "I", "two" => "II", "three" => "III", "four" => "IV", "five" => "V",
        "six" => "VI", "seven" => "VII", "eight" => "VIII", "nine" => "IX", "ten" => "X",
        "eleven" => "XI", "twelve" => "XII", _ => "",
    }
}

fn roman_numeral_from_value(value: u8) -> Option<&'static str> {
    match value {
        1 => Some("I"), 2 => Some("II"), 3 => Some("III"), 4 => Some("IV"),
        5 => Some("V"), 6 => Some("VI"), 7 => Some("VII"), 8 => Some("VIII"),
        9 => Some("IX"), 10 => Some("X"), 11 => Some("XI"), 12 => Some("XII"),
        _ => None,
    }
}

fn parse_number_word(word: &str) -> Option<u64> {
    Some(match word.to_ascii_lowercase().as_str() {
        "zero" => 0, "one" => 1, "two" => 2, "three" => 3, "four" => 4, "five" => 5,
        "six" => 6, "seven" => 7, "eight" => 8, "nine" => 9, "ten" => 10,
        "eleven" => 11, "twelve" => 12, "thirteen" => 13, "fourteen" => 14, "fifteen" => 15,
        "sixteen" => 16, "seventeen" => 17, "eighteen" => 18, "nineteen" => 19,
        "twenty" => 20, "thirty" => 30, "forty" => 40, "fifty" => 50, "sixty" => 60,
        "seventy" => 70, "eighty" => 80, "ninety" => 90, "hundred" => 100, "thousand" => 1000,
        _ => return None,
    })
}

fn parse_number_phrase(phrase: &str) -> Option<String> {
    let normalized = phrase.to_ascii_lowercase().replace('-', " ");
    let words = normalized.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    if words.is_empty() { return None; }
    let point_positions = words.iter().enumerate().filter(|(_, word)| word.as_str() == "point").map(|(index, _)| index).collect::<Vec<_>>();
    if !point_positions.is_empty() {
        if point_positions.len() != 1 { return None; }
        let point = point_positions[0];
        if point == 0 || point + 1 >= words.len() { return None; }
        let integer = parse_integer_words(&words[..point])?;
        let decimals = words[point + 1..]
            .iter()
            .map(|word| parse_number_word(word).filter(|number| *number < 10).map(|number| number.to_string()))
            .collect::<Option<Vec<_>>>()?;
        if decimals.is_empty() { return None; }
        return Some(format!("{}.{}", integer, decimals.join("")));
    }
    Some(parse_integer_words(&words)?.to_string())
}

/// A deliberately narrow English cardinal grammar. Connective "and" is only
/// accepted immediately after a hundred/thousand multiplier; arbitrary runs
/// of number words never get summed.
fn parse_integer_words(words: &[String]) -> Option<u64> {
    if words.is_empty() { return None; }
    let thousand_positions = words.iter().enumerate().filter(|(_, word)| word.as_str() == "thousand").map(|(index, _)| index).collect::<Vec<_>>();
    if thousand_positions.len() > 1 { return None; }
    if let Some(&position) = thousand_positions.first() {
        if position == 0 { return None; }
        let left = parse_under_1000(&words[..position])?;
        if left == 0 { return None; }
        let mut right_words = &words[position + 1..];
        if right_words.first().is_some_and(|word| word == "and") {
            right_words = &right_words[1..];
            if right_words.is_empty() { return None; }
        }
        let right = if right_words.is_empty() { 0 } else { parse_under_1000(right_words)? };
        return Some(left.saturating_mul(1000).saturating_add(right));
    }
    parse_under_1000(words)
}

fn parse_under_1000(words: &[String]) -> Option<u64> {
    if words.is_empty() { return None; }
    if words.len() >= 2 && words[1] == "hundred" {
        let multiplier = parse_number_word(&words[0])?;
        if !(1..=9).contains(&multiplier) { return None; }
        let mut remainder = &words[2..];
        if remainder.first().is_some_and(|word| word == "and") {
            remainder = &remainder[1..];
            if remainder.is_empty() { return None; }
        }
        let tail = if remainder.is_empty() { 0 } else { parse_under_100(remainder)? };
        return Some(multiplier * 100 + tail);
    }
    parse_under_100(words)
}

fn parse_under_100(words: &[String]) -> Option<u64> {
    if words.is_empty() || words.iter().any(|word| word == "and" || word == "hundred" || word == "thousand") {
        return None;
    }
    if words.len() == 1 {
        let value = parse_number_word(&words[0])?;
        return (value <= 90).then_some(value).filter(|value| *value < 20 || *value % 10 == 0);
    }
    if words.len() == 2 {
        let tens = parse_number_word(&words[0])?;
        let unit = parse_number_word(&words[1])?;
        if tens >= 20 && tens <= 90 && tens % 10 == 0 && (1..=9).contains(&unit) {
            return Some(tens + unit);
        }
    }
    None
}

fn one_connected_to_or_or_to(before: &str, found: &str, after: &str) -> bool {
    let phrase = found.trim();
    let before_words = before.split_whitespace().collect::<Vec<_>>();
    let after_words = after.split_whitespace().collect::<Vec<_>>();
    let is_one = phrase.eq_ignore_ascii_case("one");
    if is_one && after_words.len() >= 2
        && matches!(after_words[0].to_ascii_lowercase().as_str(), "or" | "to")
        && parse_number_word_token(after_words[1]).is_some()
    {
        return true;
    }
    before_words.len() >= 2
        && before_words[before_words.len() - 2].eq_ignore_ascii_case("one")
        && matches!(before_words[before_words.len() - 1].to_ascii_lowercase().as_str(), "or" | "to")
        && parse_number_word_token(phrase).is_some()
}

fn parse_number_word_token(word: &str) -> Option<u64> {
    parse_number_word(word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()))
}

fn is_ordinal_word(word: &str) -> bool {
    matches!(word.to_ascii_lowercase().as_str(), "first" | "second" | "third" | "fourth" | "fifth" | "sixth" | "seventh" | "eighth" | "ninth" | "tenth" | "eleventh" | "twelfth" | "thirteenth" | "fourteenth" | "fifteenth" | "sixteenth" | "seventeenth" | "eighteenth" | "nineteenth" | "twentieth")
}

/// True when a number word is followed by an ordinal word, so the phrase is a
/// fraction, a duration or a compound ordinal and stays as dictated:
/// "two-thirds", "two thirds", "three-fourths", "two second delay",
/// "twenty-first". Only the first word would be converted otherwise
/// ("2-thirds").
///
/// Spelled apart, "seconds" and "firsts" are not accepted: "two seconds" is a
/// duration that should read "2 seconds".
fn follows_fraction_denominator(after: &str) -> bool {
    let hyphenated = after.trim_start().starts_with('-');
    let word = after
        .trim_start_matches(|c: char| c.is_whitespace() || c == '-')
        .split(|c: char| !c.is_alphabetic())
        .next()
        .unwrap_or("");
    if is_ordinal_word(word) {
        return true;
    }
    let Some(singular) = word.strip_suffix('s') else { return false };
    is_ordinal_word(singular)
        && (hyphenated || !matches!(singular.to_ascii_lowercase().as_str(), "first" | "second"))
}

fn is_number_component(word: &str) -> bool {
    matches!(word.to_ascii_lowercase().as_str(),
        "zero" | "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine" |
        "ten" | "eleven" | "twelve" | "thirteen" | "fourteen" | "fifteen" | "sixteen" | "seventeen" | "eighteen" | "nineteen" |
        "twenty" | "thirty" | "forty" | "fifty" | "sixty" | "seventy" | "eighty" | "ninety" | "hundred" | "thousand" | "point")
}

fn adjacent_number_component_before(before: &str) -> bool {
    let trimmed = before.trim_end_matches(|ch: char| ch.is_whitespace() || ch == '-');
    let word = trimmed.rsplit(|ch: char| !ch.is_alphabetic()).next().unwrap_or("");
    is_number_component(word)
}

fn adjacent_number_component_after(after: &str) -> bool {
    let trimmed = after.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '-');
    let word = trimmed.split(|ch: char| !ch.is_alphabetic()).next().unwrap_or("");
    is_number_component(word)
}

fn starts_with_unit(after: &str) -> bool {
    static UNIT: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^\s*(?:hours?|minutes?|seconds?|days?|weeks?|months?|years?|centimeters?|centimetres?|millimeters?|millimetres?|meters?|metres?|kilometers?|kilometres?|cm|mm|km|m|kilograms?|kg|grams?|g|milligrams?|mg|milliliters?|millilitres?|ml|litres?|liters?|degrees?|°|percent|percentage|times|fold|mmol|meq|hz|bpm)\b")
            .expect("valid unit regex")
    });
    UNIT.is_match(after)
}

/// "one and two millimetres": the "one" opens a pair whose second number is
/// followed by a unit, so both become digits ("1 and 2 millimetres") instead
/// of the mixed "one and 2 millimetres".
fn starts_and_number_unit(after: &str) -> bool {
    let mut words = after.split_whitespace();
    words.next().is_some_and(|word| word.eq_ignore_ascii_case("and"))
        && words.next().is_some_and(|word| parse_number_word_token(word).is_some())
        && words.next().is_some_and(starts_with_unit)
}

fn apply_capitalization(
    input: &str,
    settings: &AppSettings,
    state: &mut MedicalDictationState,
) -> String {
    use crate::settings::MedicalInitialCapitalizationMode as FirstLetterMode;

    let mut output = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0usize;
    let enabled = settings.medical_capitalization_enabled;
    let mode = settings.medical_initial_capitalization_mode;
    // Master switch OFF, or the "Leave to the application" mode: the first
    // letter of a dictation is not touched, so an editor that capitalises as
    // you type (Word, in Direct paste mode) can do it. With the master switch
    // OFF nothing else is capitalised either. Protected terms are always
    // restored (see `protected_term_form`).
    let leave_first_letter = !enabled || mode == FirstLetterMode::LeaveToApp;
    let mut cap_next = enabled && state.capitalize_next;

    while index < chars.len() {
        let ch = chars[index];
        if ch == '\n' {
            output.push(ch);
            cap_next = enabled;
            index += 1;
            continue;
        }
        if ch.is_alphanumeric() || ch == '\'' || ch == '-' {
            let start = index;
            while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == '\'' || chars[index] == '-') {
                index += 1;
            }
            let token: String = chars[start..index].iter().collect();
            let mut normalized = token.clone();
            if !state.first_dictation_token_processed {
                if token.chars().next().is_some_and(char::is_alphabetic) && !leave_first_letter {
                    let uppercase = match mode {
                        FirstLetterMode::Uppercase => true,
                        FirstLetterMode::Lowercase | FirstLetterMode::LeaveToApp => false,
                        FirstLetterMode::Smart => {
                            let explicit_line_boundary = output.ends_with('\n') || output.ends_with('\r');
                            let prefix = output.trim_end_matches(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r'));
                            let explicit_sentence_boundary = prefix.chars().next_back().is_some_and(|previous| {
                                matches!(previous, '.' | '?' | '!' | ':')
                            });
                            let explicit_boundary = explicit_line_boundary || explicit_sentence_boundary;
                            explicit_boundary || state.initial_caret_sentence_start.unwrap_or(true)
                        }
                    };
                    log::info!(
                        "First letter of dictation: mode={:?}, caret_sentence_start={:?}, uppercase={}",
                        mode,
                        state.initial_caret_sentence_start,
                        uppercase
                    );
                    normalized = change_first_alpha(&token, uppercase);
                }
                // Digits/ordinals count as the first token too; never capitalize
                // the first letter later in a token such as 2nd or 3x2.
                state.first_dictation_token_processed = true;
            } else if enabled && cap_next && token.chars().next().is_some_and(char::is_alphabetic) {
                normalized = change_first_alpha(&token, true);
            }
            if let Some(protected) = protected_term_form(&token, &settings.medical_protected_terms) {
                normalized = protected;
            }
            output.push_str(&normalized);
            cap_next = false;
            continue;
        }
        output.push(ch);
        if enabled && matches!(ch, '.' | '?' | '!') {
            let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(index + 1).copied();
            let decimal_point = ch == '.' && previous.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit());
            if !decimal_point && (next.is_none() || next.is_some_and(char::is_whitespace)) {
                cap_next = true;
            }
        }
        index += 1;
    }

    state.capitalize_next = enabled && ends_at_boundary(&output);
    output
}

/// The user's spelling of a protected term ("CT", "MRI", "HBsAg") when `token`
/// is that term in any casing, or the term followed by a hyphenated tail
/// ("ct-guided" -> "CT-guided"). Applies in every capitalisation mode, so
/// acronyms are neither lowercased at a dictation start nor left lowercase
/// mid-sentence.
fn protected_term_form(token: &str, terms: &[String]) -> Option<String> {
    let lowered = token.to_lowercase();
    if let Some(term) = terms.iter().find(|term| term.to_lowercase() == lowered) {
        return Some(term.clone());
    }
    let (head, tail) = token.split_once('-')?;
    if head.is_empty() {
        return None;
    }
    let head_lowered = head.to_lowercase();
    terms
        .iter()
        .find(|term| term.to_lowercase() == head_lowered)
        .map(|term| format!("{term}-{tail}"))
}

fn change_first_alpha(token: &str, uppercase: bool) -> String {
    // Sentence-start casing must not alter letters inside a token beginning
    // with a digit (e.g. 1st, 2nd, 3x2).
    if !token.chars().next().is_some_and(char::is_alphabetic) {
        return token.to_string();
    }
    let Some(index) = token.chars().position(char::is_alphabetic) else { return token.to_string() };
    let byte_index = token.char_indices().nth(index).map(|(i, _)| i).unwrap_or(0);
    let character = token[byte_index..].chars().next().unwrap_or_default();
    let mut output = String::with_capacity(token.len());
    output.push_str(&token[..byte_index]);
    if uppercase { output.extend(character.to_uppercase()); } else { output.extend(character.to_lowercase()); }
    output.push_str(&token[byte_index + character.len_utf8()..]);
    output
}

fn ends_at_boundary(text: &str) -> bool {
    match text.chars().rev().find(|c| *c != ' ' && *c != '\t') {
        Some('\n' | '.' | '?' | '!' | ':') => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_tail_holds_only_incomplete_prefixes() {
        let phrases = vec![
            vec!["new".to_string(), "line".to_string()],
            vec!["full".to_string(), "stop".to_string()],
            vec!["insert".to_string(), "at".to_string(), "caption".to_string()],
            vec!["stop".to_string(), "dictation".to_string()],
            // "stop" is also a complete command of its own.
            vec!["stop".to_string()],
        ];
        let split = |text: &str| {
            split_incomplete_command_suffix(text, &phrases, false)
        };
        // A strict prefix at the end is held back.
        assert_eq!(split("new"), ("".to_string(), "new".to_string()));
        assert_eq!(split("there is a new"), ("there is a ".to_string(), "new".to_string()));
        assert_eq!(split("Full"), ("".to_string(), "Full".to_string()));
        // Two of three words of a longer command hold together.
        assert_eq!(split("insert at"), ("".to_string(), "insert at".to_string()));
        assert_eq!(
            split("study shows insert at"),
            ("study shows ".to_string(), "insert at".to_string())
        );
        // A complete phrase is not held: this chunk converts it.
        assert_eq!(split("new line"), ("new line".to_string(), "".to_string()));
        assert_eq!(split("add new line"), ("add new line".to_string(), "".to_string()));
        // A word that is both complete and a prefix is not held either.
        assert_eq!(split("stop"), ("stop".to_string(), "".to_string()));
        // Unrelated words pass through.
        assert_eq!(split("no finding"), ("no finding".to_string(), "".to_string()));
        // Text ending in punctuation is left for normal processing.
        assert_eq!(split("full."), ("full.".to_string(), "".to_string()));
        // Trailing spaces/tabs do not block the hold (#7): an ASR chunk that
        // ends "there is a new " still holds "new" (with its original tail,
        // so the concatenation stays byte-faithful) and the next chunk can
        // complete the command.
        assert_eq!(
            split("there is a new "),
            ("there is a ".to_string(), "new ".to_string())
        );
        assert_eq!(
            split("study shows insert at\t"),
            ("study shows ".to_string(), "insert at\t".to_string())
        );
        // A newline is a real boundary, not horizontal whitespace: the hold
        // must not cross it.
        assert_eq!(
            split("there is a new\n"),
            ("there is a new\n".to_string(), "".to_string())
        );
        // Flush emits everything as plain words.
        assert_eq!(
            split_incomplete_command_suffix("a new", &phrases, true),
            ("a new".to_string(), "".to_string())
        );
    }


    use super::*;
    use crate::settings::get_default_settings;

    fn process(raw: &str) -> String {
        let settings = get_default_settings();
        process_medasr_text(raw, &settings, &mut MedicalDictationState::new())
    }

    #[test]
    fn preserves_explicit_line_break_and_full_stop_commands() {
        assert_eq!(process("{newline} [TECHNIQUE]: x {full stop}"), "Technique:\nX.");
        assert_eq!(process("no evidence of midline shift {full stop} {newline} multiple lymph nodes {full stop}"), "No evidence of midline shift.\nMultiple lymph nodes.");
        assert_eq!(process("A {new line}"), "A\n");
        assert_eq!(process("A {new paragraph}"), "A\n\n");
    }

    #[test]
    fn applies_default_medical_phrase_rules() {
        assert_eq!(process("CNS cox {full stop}"), "CNS Koch's.");
        assert_eq!(process("HUvue plus 300"), "HU value +300");
        assert_eq!(process("HU value minus 12.5"), "HU value -12.5");
        assert_eq!(process("infection {hyphen}"), "Infection -");
        assert_eq!(process("a  --  b"), "A -- b");
        assert_eq!(process("No free fluid .."), "No free fluid.");
        assert_eq!(process("infection {hyphen} to rule out cox"), "Infection - to rule out Koch's");
        assert_eq!(process("may represent infection {hyphen} to rule out cox."), "May represent infection - to rule out Koch's");
        assert_eq!(process("the finding was plus 300"), "The finding was plus 300");
    }

    #[test]
    fn converts_ordinal_and_anatomical_lists() {
        assert_eq!(process("fracture of right first {comma} second {comma} third ribs {full stop}"), "Fracture of right 1st, 2nd, 3rd ribs.");
        assert_eq!(process("one hour later {full stop}"), "1 hour later.");
        assert_eq!(process("a larger one {full stop}"), "A larger one.");
        assert_eq!(process("the two lesions {full stop}"), "The two lesions.");
        assert_eq!(process("few lymph nodes at left level one B {comma} two {comma} three {full stop}"), "Few lymph nodes at left level Ib, II, III.");
        assert_eq!(process("lesion in segment six {comma} seven and eight of the liver {full stop}"), "Lesion in segment VI, VII and VIII of the liver.");
        assert_eq!(process("lesion in segment six of the liver {full stop}"), "Lesion in segment VI of the liver.");
        assert_eq!(process("a two-third thickness tear {full stop}"), "A two-third thickness tear.");
    }

    #[test]
    fn ordinals_before_skip_list_words_stay_spelled_out() {
        assert_eq!(process("third ventricle is normal {full stop}"), "Third ventricle is normal.");
        assert_eq!(process("fourth ventricles are midline {full stop}"), "Fourth ventricles are midline.");
        assert_eq!(process("fifth rib fracture {full stop}"), "5th rib fracture.");
    }

    #[test]
    fn spoken_size_ranges_become_hyphenated_before_a_unit() {
        assert_eq!(convert_measurement_ranges("few 1 to 2 mm size calculi"), "few 1-2 mm size calculi");
        assert_eq!(convert_measurement_ranges("measuring 0.5 to 1.5 cm"), "measuring 0.5-1.5 cm");
        assert_eq!(convert_measurement_ranges("at 10 to 15 HU"), "at 10-15 HU");
        assert_eq!(convert_measurement_ranges("about 20 to 30%"), "about 20-30%");
        assert_eq!(convert_measurement_ranges("one to 2 mm"), "1-2 mm");
        assert_eq!(convert_measurement_ranges("one to two mm"), "1-2 mm");
        assert_eq!(convert_medical_numbers_and_ranges("one to two mm"), "1-2 mm");
    }

    #[test]
    fn size_range_rule_leaves_non_ranges_alone() {
        assert_eq!(convert_measurement_ranges("grew from 5 to 8 mm"), "grew from 5 to 8 mm");
        assert_eq!(convert_measurement_ranges("between 3 to 4 mm"), "between 3 to 4 mm");
        assert_eq!(convert_measurement_ranges("1 to 2 weeks"), "1 to 2 weeks");
        assert_eq!(convert_measurement_ranges("2 to 3 mmHg"), "2 to 3 mmHg");
        assert_eq!(convert_measurement_ranges("up to 2 mm"), "up to 2 mm");
        assert_eq!(convert_measurement_ranges("1 to 2"), "1 to 2");
    }

    fn convert_medical_numbers_and_ranges(input: &str) -> String {
        convert_measurement_ranges(&convert_medical_numbers(input))
    }

    #[test]
    fn end_of_dictation_marker_becomes_a_stop_sentinel_that_is_never_text() {
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        let processed = process_medasr_text("no free fluid {end of dictation} ignored words", &settings, &mut state);
        let (head, stop) = split_voice_stop(&processed);
        assert!(stop, "{processed:?}");
        assert_eq!(head.trim_end(), "No free fluid");
        let mut other = MedicalDictationState::new();
        let plain_processed = process_medasr_text("no free fluid", &settings, &mut other);
        let (plain, no_stop) = split_voice_stop(&plain_processed);
        assert!(!no_stop);
        assert_eq!(plain, "No free fluid");
        let preview = preview_medasr_text("no free fluid {stop dictation}", &settings, Some(true));
        assert!(!preview.contains(VOICE_STOP_SENTINEL), "{preview:?}");
    }

    #[test]
    fn number_parser_requires_a_valid_cardinal_grammar() {
        assert_eq!(convert_medical_numbers("measures three and four mm"), "measures 3 and 4 mm");
        assert_eq!(convert_medical_numbers("no point of tenderness"), "no point of tenderness");
        assert_eq!(convert_medical_numbers("point two lesions"), "point two lesions");
        assert_eq!(convert_medical_numbers("views one two three four"), "views one two three four");
        assert_eq!(convert_medical_numbers("two three"), "two three");
        assert_eq!(convert_medical_numbers("twenty twenty"), "twenty twenty");
        assert_eq!(convert_medical_numbers("one hundred and twenty mm"), "120 mm");
        assert_eq!(convert_medical_numbers("twenty five mm"), "25 mm");
        assert_eq!(convert_medical_numbers("two point five cm"), "2.5 cm");
        assert_eq!(convert_medical_numbers("a two-third thickness tear"), "a two-third thickness tear");
        assert_eq!(convert_medical_numbers("T two weighted image"), "T2 weighted image");
        assert_eq!(convert_medical_numbers("T one weighted image"), "T1 weighted image");
        assert_eq!(convert_medical_numbers("one or two nodules"), "one or two nodules");
        assert_eq!(convert_medical_numbers("one to two nodules"), "one to two nodules");
        assert_eq!(convert_medical_numbers("one or two, possibly more"), "one or two, possibly more");
        assert_eq!(convert_medical_numbers("one to two."), "one to two.");
    }

    #[test]
    fn rest_of_phrase_has_no_special_capitalization_rule() {
        let settings = get_default_settings();
        let mut mid_sentence = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("the rest of the pancreas", &settings, &mut mid_sentence), "the rest of the pancreas");

        let mut sentence_start = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("the rest of the pancreas", &settings, &mut sentence_start), "The rest of the pancreas");
        assert_eq!(process("Rest of the CT {full stop}"), "Rest of the CT.");
    }

    #[test]
    fn capitalization_does_not_change_letters_inside_digit_led_tokens() {
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        assert_eq!(apply_capitalization("1st 3x2 2nd", &settings, &mut state), "1st 3x2 2nd");
    }

    #[test]
    fn segment_level_suffixes_require_uppercase_source_letters_and_support_digits_ranges() {
        assert_eq!(convert_segment_and_level_numbers("level two a few nodes"), "level two a few nodes");
        assert_eq!(convert_segment_and_level_numbers("level two A few nodes"), "level two A few nodes");
        assert_eq!(convert_medical_numbers("level two a few nodes"), "level two a few nodes");
        assert_eq!(convert_medical_numbers("level two A few nodes"), "level two A few nodes");
        assert_eq!(convert_segment_and_level_numbers("level two\nB symptoms present"), "level II\nB symptoms present");
        assert_eq!(convert_segment_and_level_numbers("level two B few nodes"), "level IIb few nodes");
        assert_eq!(convert_segment_and_level_numbers("segment 6"), "segment VI");
        assert_eq!(convert_segment_and_level_numbers("segment six to eight"), "segment VI to VIII");
        assert_eq!(convert_segment_and_level_numbers("segment 6 - 8"), "segment VI - VIII");
        assert_eq!(convert_segment_and_level_numbers("segment six of the liver"), "segment VI of the liver");
        assert_eq!(convert_segment_and_level_numbers("level tenderness noted"), "level tenderness noted");
        assert_eq!(convert_segment_and_level_numbers("segment 100 mm"), "segment 100 mm");
        assert_eq!(convert_segment_and_level_numbers("level 3.5 cm"), "level 3.5 cm");
    }

    #[test]
    fn auto_profile_unknown_local_family_falls_back_to_default_not_manual() {
        // Auto mode with an unrecognized local family (e.g. cohere_v2)
        // must resolve to the default rule set, never silently inherit the
        // profile the user last selected manually for another model (#8).
        let mut settings = crate::settings::get_default_settings();
        settings.medical_command_profile_auto = true;
        settings.stt_api_enabled = false;
        settings.selected_model = "cohere-transcribe-2.0-nano".to_string();
        settings.active_medical_command_profile_id = "whisper".to_string();
        let profile = command_profile_for_settings(&settings).expect("a profile resolves");
        assert_eq!(profile.id, "medasr");
    }

#[test]
    fn command_profiles_select_by_provider_family() {
        let mut settings = get_default_settings();
        settings.medical_command_profile_auto = true;
        settings.stt_api_enabled = true;
        settings.active_stt_provider_id = "voxtral".to_string();
        assert_eq!(command_profile_for_settings(&settings).map(|profile| profile.id.as_str()), Some("voxtral"));
        settings.active_stt_provider_id = "elevenlabs".to_string();
        assert_eq!(command_profile_for_settings(&settings).map(|profile| profile.id.as_str()), Some("elevenlabs"));
        settings.active_stt_provider_id = "omi".to_string();
        assert_eq!(command_profile_for_settings(&settings).map(|profile| profile.id.as_str()), Some("omi"));
        settings.stt_api_enabled = false;
        settings.selected_model = "nvidia-parakeet-tdt".to_string();
        assert_eq!(command_profile_for_settings(&settings).map(|profile| profile.id.as_str()), Some("parakeet"));
    }

    #[test]
    fn phrase_replacements_handle_symbol_edges_without_breaking_word_boundaries() {
        use crate::settings::MedicalPhraseReplacement;
        let rules = vec![
            MedicalPhraseReplacement { find: "b+".to_string(), replacement: "plus marker".to_string() },
            MedicalPhraseReplacement { find: "(left)".to_string(), replacement: "left side".to_string() },
        ];
        assert_eq!(apply_phrase_replacements("ab+ b+ x(left) (left)", &rules), "ab+ plus marker xleft side left side");
    }

    #[test]
    fn phrase_replacement_never_crosses_a_line_break() {
        use crate::settings::MedicalPhraseReplacement;
        let rules = vec![MedicalPhraseReplacement {
            find: "left upper lobe".to_string(),
            replacement: "LUL".to_string(),
        }];
        // Same line, any run of spaces or tabs: replaced.
        assert_eq!(apply_phrase_replacements("left  upper lobe", &rules), "LUL");
        assert_eq!(apply_phrase_replacements("left\tupper lobe", &rules), "LUL");
        // A phrase split by a line break is not one phrase: the words and the
        // paragraph structure stay untouched.
        assert_eq!(apply_phrase_replacements("left\nupper lobe", &rules), "left\nupper lobe");
        assert_eq!(apply_phrase_replacements("left\r\nupper lobe", &rules), "left\r\nupper lobe");
        // A blank line between the words is structure, never a match either.
        assert_eq!(
            apply_phrase_replacements("left\n\nupper lobe", &rules),
            "left\n\nupper lobe"
        );
    }

    #[test]
    fn normalizes_medical_headings_and_strips_only_automatic_final_period() {
        assert_eq!(process("[TECHNIQUE]: plain CT {full stop} [FINDINGS]: no free fluid {full stop}"), "Technique:\nPlain CT.\nFindings:\nNo free fluid.");
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        assert_eq!(process_medasr_text("previous sentence", &settings, &mut state), "Previous sentence");
        assert_eq!(process_medasr_text("[TECHNIQUE]: plain CT {full stop}", &settings, &mut state), "\nTechnique:\nPlain CT.");
        assert_eq!(process("No free fluid."), "No free fluid");
        assert_eq!(process("No free fluid {full stop}"), "No free fluid.");
    }

    #[test]
    fn retains_state_across_chunks() {
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        assert_eq!(process_medasr_text("No evidence", &settings, &mut state), "No evidence");
        assert_eq!(process_medasr_text("visualised supra and infratentorial neuroparenchyma appears normal.", &settings, &mut state), "visualised supra and infratentorial neuroparenchyma appears normal");
        assert_eq!(process_medasr_text("multiple lymph nodes {full stop}", &settings, &mut state), "multiple lymph nodes.");
        assert_eq!(process_medasr_text("next phrase {full stop}", &settings, &mut state), "Next phrase.");
    }

    #[test]
    fn initial_capitalization_disabled_never_recapitalizes_after_a_new_line() {
        let mut settings = get_default_settings();
        settings.medical_capitalization_enabled = false;
        let mut state = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(
            process_medasr_text("ordinary words {new line}next words", &settings, &mut state),
            "ordinary words\nnext words"
        );
    }

    #[test]
    fn fresh_dictation_capitalization_modes_override_newline_context() {
        let mut settings = get_default_settings();
        settings.medical_capitalization_enabled = true;
        settings.medical_initial_capitalization_mode = crate::settings::MedicalInitialCapitalizationMode::Smart;
        let mut mid_sentence = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("multiple lymph nodes", &settings, &mut mid_sentence), "multiple lymph nodes");
        let mut sentence_start = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("multiple lymph nodes", &settings, &mut sentence_start), "Multiple lymph nodes");
        let mut newline_command = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("{new line}multiple lymph nodes", &settings, &mut newline_command), "\nMultiple lymph nodes");

        settings.medical_initial_capitalization_mode = crate::settings::MedicalInitialCapitalizationMode::Uppercase;
        let mut uppercase = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("multiple lymph nodes", &settings, &mut uppercase), "Multiple lymph nodes");
        settings.medical_initial_capitalization_mode = crate::settings::MedicalInitialCapitalizationMode::Lowercase;
        let mut lowercase = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("multiple lymph nodes", &settings, &mut lowercase), "multiple lymph nodes");

        settings.medical_capitalization_enabled = false;
        let mut disabled = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("Multiple lymph nodes {new line}Further text", &settings, &mut disabled), "Multiple lymph nodes\nFurther text");
        let mut disabled_lowercase = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("multiple lymph nodes", &settings, &mut disabled_lowercase), "multiple lymph nodes");
        let mut disabled_acronym = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("CT brain normal", &settings, &mut disabled_acronym), "CT brain normal");

        settings.medical_capitalization_enabled = true;
        settings.medical_initial_capitalization_mode = crate::settings::MedicalInitialCapitalizationMode::Lowercase;
        let mut forced_lower_acronym = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("CT brain normal", &settings, &mut forced_lower_acronym), "CT brain normal");
    }

    #[test]
    fn leave_to_app_mode_keeps_the_first_letter_but_still_capitalises_later_sentences() {
        let mut settings = get_default_settings();
        settings.medical_initial_capitalization_mode = crate::settings::MedicalInitialCapitalizationMode::LeaveToApp;
        let mut state = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(
            process_medasr_text("multiple lymph nodes {new line}next phrase", &settings, &mut state),
            "multiple lymph nodes\nNext phrase"
        );
    }

    #[test]
    fn protected_terms_keep_their_casing_in_every_mode() {
        let mut settings = get_default_settings();
        settings.medical_initial_capitalization_mode = crate::settings::MedicalInitialCapitalizationMode::Lowercase;
        let mut state = MedicalDictationState::with_initial_caret_case(Some(true));
        assert_eq!(process_medasr_text("ct guided biopsy of the mri", &settings, &mut state), "CT guided biopsy of the MRI");
        let mut hyphen = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("seen on ct-guided scan", &settings, &mut hyphen), "seen on CT-guided scan");
        settings.medical_protected_terms.push("Koch's".to_string());
        let mut custom = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("suggestive of koch's", &settings, &mut custom), "suggestive of Koch's");
    }

    #[test]
    fn rest_of_phrase_is_not_special_cased() {
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        assert_eq!(process_medasr_text("the rest of the pancreas", &settings, &mut state), "The rest of the pancreas");
        let mut second = MedicalDictationState::with_initial_caret_case(Some(false));
        assert_eq!(process_medasr_text("rest of the CT", &settings, &mut second), "rest of the CT");
    }

    #[test]
    fn converts_type_segment_level_and_extended_ordinal_terms() {
        assert_eq!(convert_segment_and_level_numbers("Schatzker type six fracture"), "Schatzker type VI fracture");
        assert_eq!(convert_segment_and_level_numbers("segments six and seven of liver"), "segments VI and VII of liver");
        assert_eq!(convert_segment_and_level_numbers("right cervical level one and two"), "right cervical level I and II");
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        assert_eq!(process_medasr_text("fracture of second to sixth ribs {full stop}", &settings, &mut state), "Fracture of 2nd to 6th ribs.");
        let mut next = MedicalDictationState::new();
        assert_eq!(process_medasr_text("thirteenth and twentieth ribs", &settings, &mut next), "13th and 20th ribs");
    }

    #[test]
    fn roman_suffix_does_not_consume_new_line_or_a_few_article() {
        assert_eq!(convert_segment_and_level_numbers("level two a few nodes"), "level two a few nodes");
        assert_eq!(convert_segment_and_level_numbers("level two A few nodes"), "level two A few nodes");
        assert_eq!(convert_segment_and_level_numbers("level two\nB symptoms"), "level II\nB symptoms");
    }

    #[test]
    fn command_profiles_do_not_rewrite_braced_or_square_bracket_markers() {
        let settings = get_default_settings();
        let profile = settings.medical_command_profiles.iter().find(|p| p.id == "medasr").unwrap();
        assert_eq!(
            apply_command_profile("{period} {full stop} {new line} [period]", &profile.rules),
            "{period} {full stop} {new line} [period]"
        );
    }

    #[test]
    fn command_profile_does_not_match_across_existing_newlines() {
        let rules = vec![crate::settings::MedicalCommandRule {
            phrase: "new line impression".into(),
            replacement: "BROKEN".into(),
        }];
        assert_eq!(apply_command_profile("new line\nimpression", &rules), "new line\nimpression");
    }

    #[test]
    fn plain_spoken_command_profiles_map_without_brackets() {
        let settings = get_default_settings();
        let mut state = MedicalDictationState::new();
        assert_eq!(process_medasr_text("no evidence of effusion full stop new line impression insert colon normal study", &settings, &mut state), "No evidence of effusion.\nImpression: normal study");
    }


    #[test]
    fn medasr_preview_converts_markers_and_numbers_without_mutating_live_state() {
        let settings = get_default_settings();
        assert_eq!(preview_medasr_text("no pleural effusion {full stop} {new line}", &settings, Some(true)), "No pleural effusion.\n");
        assert_eq!(preview_medasr_text("right cervical level two {full stop}", &settings, Some(true)), "Right cervical level II.");
    }
}

/// Regression tests from the clinical review of the merged build. The same
/// dictated sentence must read the same after every engine's local
/// post-processing, and an ordinary word must never become punctuation or a
/// numeral.
#[cfg(test)]
mod audit_regression {
    use super::*;
    use crate::settings::{get_default_settings, AppSettings, MedicalCommandRule};

    /// The local MedASR model, and every cloud profile. Cloud profiles share
    /// one code path, but each is named so a change to a profile is caught.
    const ENGINES: [&str; 6] = ["medasr", "groq", "voxtral", "elevenlabs", "omi", "custom"];

    fn settings_for(engine: &str) -> AppSettings {
        let mut settings = get_default_settings();
        settings.stt_api_enabled = engine != "medasr";
        settings.active_stt_provider_id = engine.to_string();
        settings
    }

    fn run(engine: &str, input: &str) -> String {
        process_transcript(input, &settings_for(engine), engine == "medasr", None, false)
    }

    fn assert_every_engine(input: &str, expected: &str) {
        for engine in ENGINES {
            assert_eq!(run(engine, input), expected, "{engine}: {input:?}");
        }
    }

    #[test]
    fn words_that_also_name_a_command_stay_words() {
        assert_every_engine("The ascending colon is unremarkable", "The ascending colon is unremarkable");
        assert_every_engine("No abnormality in the last menstrual period history", "No abnormality in the last menstrual period history");
        assert_every_engine("the ascending colon full stop new line period of follow-up", "The ascending colon.\nPeriod of follow-up");
        assert_every_engine("there is a comma shaped opacity", "There is a comma shaped opacity");
        assert_every_engine("the comma sign is seen", "The comma sign is seen");
    }

    #[test]
    fn model_punctuation_after_a_line_break_command_is_dropped() {
        // A cleanup model writes its own full stop or comma after a spoken
        // line break; it must not start the next line with punctuation.
        assert_every_engine(
            "The bladder is normal new line. No focal lesion",
            "The bladder is normal\nNo focal lesion",
        );
        assert_every_engine(
            "The bladder is normal new paragraph, and then some",
            "The bladder is normal\n\nAnd then some",
        );
        // The same through the braced marker.
        assert_every_engine(
            "Liver normal {new line}. Spleen intact",
            "Liver normal\nSpleen intact",
        );
        // A dictated comma is spoken as a word after the line break and kept.
        assert_every_engine(
            "end of paragraph newline comma next sentence",
            "End of paragraph\n, Next sentence",
        );
    }

    #[test]
    fn line_break_punctuation_run_detection() {
        assert_eq!(leading_sentence_punctuation_len(". Next"), 2);
        assert_eq!(leading_sentence_punctuation_len(" ,. so"), 4);
        assert_eq!(leading_sentence_punctuation_len("… rest"), '…'.len_utf8() + 1);
        assert_eq!(leading_sentence_punctuation_len(" Next"), 0);
        assert_eq!(leading_sentence_punctuation_len("new text"), 0);
        assert_eq!(leading_sentence_punctuation_len(""), 0);
    }

    #[test]
    fn scrubbing_model_punctuation_keeps_only_dictated_punctuation() {
        let mut settings = settings_for("groq");
        settings.medical_scrub_model_punctuation = true;
        let processed = process_transcript(
            "Patient is a 55 year old male, and has a 2.5 cm nodule. No mass",
            &settings,
            false,
            None,
            false,
        );
        // The model's comma and full stop are gone; the decimal stays, and the
        // model's capital after the removed full stop is left as spoken.
        assert_eq!(
            processed,
            "Patient is a 55 year old male and has a 2.5 cm nodule No mass"
        );
        // A dictated braced full stop survives the scrub and still becomes a
        // period, so punctuation dictated as a command is never lost.
        let with_marker = process_transcript(
            "Size 2.5 cm {full stop} done",
            &settings,
            false,
            None,
            false,
        );
        assert_eq!(with_marker, "Size 2.5 cm. Done");
    }

    #[test]
    fn cloud_chunks_use_the_shared_chunk_pipeline() {
        let settings = settings_for("groq");
        let mut state = MedicalDictationState::with_initial_caret_case(None);
        let (head, voice_stop) = process_cloud_chunk(
            "fracture of the sixth rib stop dictation",
            &settings,
            &mut state,
        );
        assert_eq!(head, "Fracture of the 6th rib");
        assert!(voice_stop);
        let (head, voice_stop) = process_cloud_chunk(
            "the bladder is normal new line. No focal lesion",
            &settings,
            &mut state,
        );
        assert_eq!(head, "the bladder is normal\nNo focal lesion");
        assert!(!voice_stop);
    }

    #[test]
    fn no_default_profile_turns_an_anatomy_word_into_punctuation() {
        let settings = get_default_settings();
        for profile in &settings.medical_command_profiles {
            assert!(
                profile.rules.iter().all(|rule| !crate::settings::unsafe_default_command_rule(rule)),
                "profile {} still maps an ordinary word to punctuation",
                profile.id
            );
        }
    }

    #[test]
    fn a_profile_may_map_bare_period_and_colon_by_choice() {
        // The two commands are no longer shipped, but nothing stops a person
        // from adding them back to a profile.
        let mut settings = settings_for("groq");
        settings
            .medical_command_profiles
            .iter_mut()
            .find(|profile| profile.id == "whisper")
            .expect("default profiles include whisper")
            .rules
            .extend([
                MedicalCommandRule { phrase: "period".to_string(), replacement: ".".to_string() },
                MedicalCommandRule { phrase: "colon".to_string(), replacement: ":".to_string() },
            ]);
        assert_eq!(process_transcript("impression colon normal period", &settings, false, None, false), "Impression: normal.");
        // They keep the risk that removed them from the defaults.
        assert_eq!(process_transcript("the colon is unremarkable", &settings, false, None, false), "The: is unremarkable");
    }

    #[test]
    fn numbers_convert_only_where_a_report_uses_a_numeral() {
        assert_every_engine("The third ventricle is normal", "The third ventricle is normal");
        assert_every_engine("Fracture of the sixth rib", "Fracture of the 6th rib");
        assert_every_engine("Schatzker type six fracture", "Schatzker type VI fracture");
        assert_every_engine("T2-weighted images", "T2-weighted images");
        assert_every_engine("Lesion measures one to two millimetres", "Lesion measures 1-2 mm");
        assert_every_engine("Two-thirds of the wall thickness", "Two-thirds of the wall thickness");
        assert_every_engine("two thirds of the wall thickness", "Two thirds of the wall thickness");
        assert_every_engine("a two second delay", "A two second delay");
        assert_every_engine("delay of two seconds", "Delay of 2 seconds");
    }

    #[test]
    fn explicit_commands_work_the_same_on_every_engine() {
        let spoken = "no evidence of effusion full stop new line impression insert colon normal study";
        assert_every_engine(spoken, "No evidence of effusion.\nImpression: normal study");
        // MedASR writes commands in braces; a custom endpoint may echo them.
        let braced = "no evidence of effusion {full stop} {new line} impression {colon} normal study";
        assert_every_engine(braced, "No evidence of effusion.\nImpression: normal study");
    }

    #[test]
    fn voice_stop_ends_the_text_on_every_engine() {
        for engine in ENGINES {
            assert_eq!(run(engine, "no free fluid {end of dictation} ignored words"), "No free fluid", "{engine}");
            assert_eq!(run(engine, "no free fluid end of dictation ignored words"), "No free fluid", "{engine}");
            assert_eq!(run(engine, "no free fluid stop dictation, ignored words"), "No free fluid", "{engine}");
            // The command must stand alone.
            assert_eq!(run(engine, "we append dictation results here"), "We append dictation results here", "{engine}");
        }
    }

    #[test]
    fn spoken_voice_stop_needs_spoken_commands_to_be_enabled() {
        let mut settings = settings_for("groq");
        settings.medical_command_profiles_enabled = false;
        assert_eq!(process_transcript("stop dictation now", &settings, false, None, false), "Stop dictation now");
        // The braced token is the engine's own marker and always ends the text.
        assert_eq!(process_transcript("no free fluid {stop dictation}", &settings, false, None, false), "No free fluid");
    }

    #[test]
    fn cloud_transcripts_are_corrected_against_the_vocabulary() {
        let mut settings = settings_for("custom");
        settings.custom_words = vec!["CT".to_string(), "Crohn's disease".to_string()];
        let correct = |input: &str| process_transcript(input, &settings, false, None, false);
        assert_eq!(correct("Crohns disease is seen."), "Crohn's disease is seen.");
        assert_eq!(correct("The ct scan shows crohns disease."), "The CT scan shows Crohn's disease.");
        assert_eq!(correct("Findings:\ncrohns disease is seen."), "Findings:\nCrohn's disease is seen.");
        // Ordinary words that merely sound like an abbreviation are left alone.
        assert_eq!(correct("Cat is seen near the lesion."), "Cat is seen near the lesion.");
        assert_eq!(correct("A cut is seen."), "A cut is seen.");

        for engine in ["groq", "voxtral", "elevenlabs", "omi"] {
            let mut settings = settings_for(engine);
            settings.custom_words = vec!["Crohn's disease".to_string()];
            assert_eq!(process_transcript("crohns disease.", &settings, false, None, false), "Crohn's disease.", "{engine}");
        }
    }

    #[test]
    fn vocabulary_correction_runs_only_when_asked_for_cloud_transcripts() {
        let mut settings = settings_for("groq");
        settings.custom_words = vec!["Crohn's disease".to_string()];
        settings.stt_api_vocabulary_correction_enabled = false;
        assert_eq!(process_transcript("crohns disease.", &settings, false, None, false), "Crohns disease.");

        // A local model receives the vocabulary before decoding; it never gets a second pass.
        settings.stt_api_vocabulary_correction_enabled = true;
        settings.stt_api_enabled = false;
        assert_eq!(process_transcript("crohns disease.", &settings, false, None, false), "Crohns disease.");
    }

    #[test]
    fn a_list_dictated_without_commas_reads_as_one_list() {
        // "Levels I 2 and 3" mixed two numeral styles in one list.
        assert_every_engine("levels one two and three", "Levels I, II and III");
        assert_every_engine("levels one two three and four", "Levels I, II, III and IV");
        assert_every_engine("levels 1 2 and 3", "Levels I, II and III");
        // A number that belongs to what follows is not pulled into the list.
        assert_every_engine("type two three millimeter cyst", "Type II 3 millimeter cyst");
        assert_every_engine("level one two-vessel disease", "Level I 2-vessel disease");
        // Without any comma, "and" or "to" the run is ambiguous and left as before.
        assert_every_engine("levels one two", "Levels I 2");
        assert_every_engine("level two a few nodes", "Level two a few nodes");
    }

    #[test]
    fn paired_numbers_are_written_in_one_style() {
        assert_every_engine("between one and two millimetres", "Between 1 and 2 millimetres");
        // An approximate "one or two" and a fraction stay in words.
        assert_every_engine("one or two millimetres", "One or two millimetres");
        assert_every_engine("size one and a half centimetres", "Size one and a half centimetres");
        assert_every_engine("from one to two millimetres", "From one to two millimetres");
    }

    #[test]
    fn idioms_with_an_ordinal_word_stay_in_words() {
        assert_every_engine("the patient requests a second opinion", "The patient requests a second opinion");
        assert_every_engine("on second look the lesion is visible", "On second look the lesion is visible");
        // An ordinal that names a structure is still written as a numeral.
        assert_every_engine("third cranial nerve palsy", "3rd cranial nerve palsy");
        assert_every_engine("at the second intercostal space", "At the 2nd intercostal space");
    }
}
