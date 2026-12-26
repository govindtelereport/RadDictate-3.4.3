//! The insertion side of continuous dictation, shared by local pause-chunked
//! decoding ([`super::chunked`]) and the cloud continuous worker
//! ([`super::cloud_continuous`]): processed chunk text is typed at the caret of
//! the target window while the recording continues.

use std::sync::mpsc;

use log::{info, warn};
use tauri::Emitter;

use super::TranscriptionManager;
use crate::medical_dictation::MedicalDictationState;
use crate::settings::AppSettings;

/// Inserts one finished pause chunk at a time at the caret of the target
/// window, keeping the spacing, capitalisation, SmartCapture and follow-focus
/// state of the running dictation session.
pub(super) struct IncrementalInserter<'a> {
    tm: &'a TranscriptionManager,
    settings: AppSettings,
    /// Medical capitalization state survives consecutive pause chunks.
    medical_text_state: MedicalDictationState,
    /// Last successfully inserted character; used to put spacing between
    /// chunks without leaving spaces before punctuation/newline markers.
    last_inserted_char: Option<char>,
    inserted_any_text: bool,
    /// Text held when the user switches away from the original foreground window.
    pending_insert_text: String,
    /// Original foreground HWND captured before the recording overlay appeared.
    target_window: isize,
    /// Preserve a line terminator if the initial selection included it. Consumed
    /// exactly once when the first insertion payload is assembled.
    first_insert_preserve_newline: bool,
    /// The stop was already requested; later text is ignored.
    voice_stop_sent: bool,
    /// True until the caret context of the window now receiving text has been
    /// read. Set again whenever follow-focus moves insertion to another window.
    fresh_target: bool,
    /// Character directly before the caret when the context was read.
    caret_preceding_char: Option<char>,
}

impl<'a> IncrementalInserter<'a> {
    pub(super) fn new(tm: &'a TranscriptionManager, settings: AppSettings) -> Self {
        let first_insert_preserve_newline = settings.preserve_line_break_when_replacing_selected_text
            && tm.selection_ends_with_newline() == Some(true);
        Self {
            tm,
            settings,
            medical_text_state: MedicalDictationState::with_initial_caret_case(
                tm.initial_caret_sentence_start(),
            ),
            last_inserted_char: None,
            inserted_any_text: false,
            pending_insert_text: String::new(),
            target_window: tm.incremental_insert_target_window(),
            first_insert_preserve_newline,
            voice_stop_sent: false,
            fresh_target: true,
            caret_preceding_char: None,
        }
    }

    /// The capitalisation state shared by every chunk of this session.
    pub(super) fn medical_state(&mut self) -> &mut MedicalDictationState {
        &mut self.medical_text_state
    }

    /// Insert one finished chunk, then honour a dictated stop command: the text
    /// before the command is typed first, then the recording is toggled off.
    pub(super) fn insert_processed_chunk(&mut self, head: &str, voice_stop: bool) {
        if self.voice_stop_sent {
            return;
        }
        self.insert_chunk_text(head);
        if voice_stop {
            self.voice_stop_sent = true;
            info!("Voice stop command heard; stopping the recording");
            self.tm.request_voice_stop();
        }
    }

    fn insert_chunk_text(&mut self, head: &str) {
        // The discard consumption and the queue-or-paste decision are one
        // serialized transition with the SmartCapture close: a close that
        // begins while this chunk is in flight either fully precedes this
        // decision (paste directly) or fully follows it (queue for the box),
        // never half of each (NEW-05).
        let (discard, session_open) = self.tm.take_smart_capture_chunk_decision();
        if let Some(tail) = discard {
            self.apply_smart_capture_discard_effect(tail);
        }
        self.follow_focus_and_probe();
        let settings = &self.settings;
        let mut formatted = head.trim_end_matches(|ch| ch == ' ' || ch == '\t').to_string();
        // Nothing has been inserted into this window yet: never start with
        // stray horizontal whitespace, and add a single space only when the
        // character before the caret is a word character or closing punctuation.
        if self.last_inserted_char.is_none() && self.pending_insert_text.is_empty() {
            formatted = formatted.trim_start_matches(|ch| ch == ' ' || ch == '\t').to_string();
            if settings.smart_leading_space
                && crate::clipboard::needs_leading_space(self.caret_preceding_char)
                && formatted.chars().next().is_some_and(char::is_alphanumeric)
            {
                formatted.insert(0, ' ');
            }
        }
        // A newline-only chunk is meaningful; don't drop it merely because trim()
        // would classify it as whitespace. Pure empty/space chunks are skipped.
        if formatted.is_empty() || (formatted.trim().is_empty() && !formatted.contains('\n')) {
            return;
        }
        let insertion = if should_prepend_chunk_space(self.last_inserted_char, &formatted) {
            format!(" {formatted}")
        } else {
            formatted
        };
        // While SmartCapture is visible, keep completed text in this session's
        // insertion queue. If the user closes it, the next chunk (or stop-time
        // flush) resumes incremental insertion at the original target caret.
        if session_open {
            self.pending_insert_text.push_str(&insertion);
            self.last_inserted_char = insertion.chars().last().or(self.last_inserted_char);
            return;
        }

        let mut payload = self.pending_insert_text.clone();
        payload.push_str(&insertion);
        let preserve_was_set = self.first_insert_preserve_newline;
        payload = apply_selected_line_terminator_once(payload, &mut self.first_insert_preserve_newline);
        if preserve_was_set && !self.first_insert_preserve_newline {
            // The preserved terminator was just applied to this insertion;
            // clear the shared session state so a later SmartCapture close
            // cannot apply the same line break a second time.
            self.tm.set_selection_ends_with_newline(None);
        }
        let payload_last_char = payload.chars().last().or(self.last_inserted_char);
        match paste_into_target_caret(self.tm, payload.clone(), self.target_window) {
            Ok(Some(true)) => {
                self.pending_insert_text.clear();
                self.tm.set_incremental_text_held(false);
                self.last_inserted_char = payload_last_char;
                self.inserted_any_text = true;
                self.tm.mark_incremental_chunk_inserted();
            }
            // Wrong focus, an unavailable paste method, or a transient clipboard
            // error must not redirect dictation into another application. Keep
            // the complete chunk queue for a later attempt or final clipboard copy.
            Ok(None) | Ok(Some(false)) => {
                self.pending_insert_text = payload;
                self.tm.set_incremental_text_held(true);
                self.last_inserted_char = payload_last_char;
                self.tm.mark_incremental_chunk_inserted();
            }
            Err(error) => {
                warn!("Could not insert completed dictation chunk: {error}");
                self.pending_insert_text = payload;
                self.tm.set_incremental_text_held(true);
                self.last_inserted_char = payload_last_char;
                self.tm.mark_incremental_chunk_inserted();
                let _ = self.tm.app_handle.emit("paste-error", ());
            }
        }
    }

    /// SmartCapture was closed and its edited text inserted by the window itself:
    /// drop whatever this session had queued for it and continue spacing from the
    /// last character of the inserted text.
    /// Apply the effect of a SmartCapture close discard that was consumed
    /// under the state lock: the queued text is dropped (the edited box text
    /// was inserted instead) and chunk spacing continues from its tail.
    fn apply_smart_capture_discard_effect(&mut self, tail: Option<char>) {
        self.pending_insert_text.clear();
        self.tm.set_incremental_text_held(false);
        if tail.is_some() {
            self.last_inserted_char = tail;
            self.inserted_any_text = true;
            self.fresh_target = false;
            // The close payload already carried the preserved line
            // terminator: the dismiss consumed the shared session
            // state. This inserter captured the same state at
            // construction and must not append a second line break to
            // the next chunk.
            if self.first_insert_preserve_newline
                && self.tm.selection_ends_with_newline().is_none()
            {
                self.first_insert_preserve_newline = false;
            }
        }
    }

    /// Re-target insertion to the window that is active now (when follow-focus
    /// is enabled) and read the caret context once for each window that is about
    /// to receive its first text. Reading it here, rather than when the mic is
    /// switched on, means keys are never sent to a DICOM viewer or to the wrong
    /// editor, and a window change mid-session starts with fresh capitalisation
    /// and spacing state.
    fn follow_focus_and_probe(&mut self) {
        let settings = &self.settings;
        let (follow_focus, needs_case, needs_selection, smart_space) = (
            settings.follow_focus_insertion,
            settings.medical_capitalization_enabled
                && settings.medical_initial_capitalization_mode
                    == crate::settings::MedicalInitialCapitalizationMode::Smart,
            settings.preserve_line_break_when_replacing_selected_text,
            settings.smart_leading_space,
        );
        if self.tm.smart_capture_session_open() {
            return;
        }
        if follow_focus {
            let foreground = super::foreground_window_handle();
            if foreground != 0 && foreground != self.target_window {
                info!("Dictation target window changed; re-reading caret context");
                self.target_window = foreground;
                self.tm.set_incremental_insert_target_window(foreground);
                self.fresh_target = true;
                self.last_inserted_char = None;
            }
        }
        if !self.fresh_target {
            return;
        }
        self.fresh_target = false;
        let mut probe = crate::clipboard::CaretProbeResult::default();
        if self.target_window != 0 && (needs_case || needs_selection || smart_space) {
            probe = probe_caret_on_main_thread(self.tm, self.target_window);
        }
        self.tm.set_initial_caret_sentence_start(probe.sentence_start);
        self.tm.set_selection_ends_with_newline(probe.selection_ends_with_newline);
        self.caret_preceding_char = probe.preceding_char;
        self.first_insert_preserve_newline =
            needs_selection && probe.selection_ends_with_newline == Some(true);
        self.medical_text_state =
            MedicalDictationState::with_initial_caret_case(probe.sentence_start);
    }

    /// Try the held queue one final time, but only if the original target is still
    /// foreground. The user preference for a trailing space applies only after
    /// successful insertion, never while text is being held.
    pub(super) fn finish_incremental_spacing(&mut self) {
        // Same serialized close/decision transition as insert_chunk_text, so
        // the stop-time flush cannot race a close half-way (NEW-05).
        let (discard, session_open) = self.tm.take_smart_capture_chunk_decision();
        if let Some(tail) = discard {
            self.apply_smart_capture_discard_effect(tail);
        }
        if session_open {
            return;
        }
        if !self.pending_insert_text.is_empty() {
            self.pending_insert_text = apply_selected_line_terminator_once(
                std::mem::take(&mut self.pending_insert_text),
                &mut self.first_insert_preserve_newline,
            );
            let pending = self.pending_insert_text.clone();
            // The paste call takes `pending` by value, so capture its last
            // character first; the success branch below still needs it.
            let pending_last_char = pending.chars().last().or(self.last_inserted_char);
            match paste_into_target_caret(self.tm, pending, self.target_window) {
                Ok(Some(true)) => {
                    self.pending_insert_text.clear();
                    self.tm.set_incremental_text_held(false);
                    self.inserted_any_text = true;
                    self.tm.mark_incremental_chunk_inserted();
                    self.last_inserted_char = pending_last_char;
                }
                Ok(None) | Ok(Some(false)) => {}
                Err(error) => warn!("Could not flush held dictation text: {error}"),
            }
        }

        let settings = &self.settings;
        if !settings.append_trailing_space
            || !self.inserted_any_text
            || !self.pending_insert_text.is_empty()
            || self.last_inserted_char.is_none_or(char::is_whitespace)
        {
            return;
        }
        match paste_into_target_caret(self.tm, " ".to_string(), self.target_window) {
            Ok(Some(true)) => self.last_inserted_char = Some(' '),
            Ok(None) | Ok(Some(false)) => {}
            Err(error) => {
                warn!("Could not append final dictation space: {error}");
                let _ = self.tm.app_handle.emit("paste-error", ());
            }
        }
    }
}

/// Apply the detected selection line break to exactly one insertion payload.
/// The flag is consumed when the payload is prepared, not when a paste receipt
/// arrives: if the paste is held/retried, the queued payload already contains it.
fn apply_selected_line_terminator_once(mut payload: String, preserve: &mut bool) -> String {
    if *preserve {
        payload = crate::clipboard::preserve_selected_line_terminator(&payload);
        *preserve = false;
    }
    payload
}

/// Decide whether a completed pause chunk needs one separating space.
/// Whitespace and punctuation remain responsible for their own boundaries.
fn should_prepend_chunk_space(previous: Option<char>, next: &str) -> bool {
    let Some(previous) = previous else { return false };
    let Some(first) = next.chars().next() else { return false };
    !previous.is_whitespace()
        && !matches!(previous, '(' | '[' | '/' | '\n' | '\r')
        && !first.is_whitespace()
        && !matches!(first, '.' | ',' | ';' | ':' | '?' | '!' | ')' | ']' | '}' | '\n' | '\r')
}

/// Run the caret-context probe on the UI thread, like incremental pastes, and
/// wait for its result. Any failure leaves the context unknown.
fn probe_caret_on_main_thread(
    tm: &TranscriptionManager,
    target_window: isize,
) -> crate::clipboard::CaretProbeResult {
    let app_handle = tm.app_handle.clone();
    let probe_handle = app_handle.clone();
    let (tx, rx) = mpsc::channel();
    if app_handle
        .run_on_main_thread(move || {
            let result = crate::clipboard::probe_initial_caret_context(&probe_handle, target_window);
            let _ = tx.send(result);
        })
        .is_err()
    {
        return crate::clipboard::CaretProbeResult::default();
    }
    rx.recv().unwrap_or_default()
}

fn paste_into_target_caret(
    tm: &TranscriptionManager,
    text: String,
    target_window: isize,
) -> Result<Option<bool>, String> {
    let app_handle = tm.app_handle.clone();
    let paste_handle = app_handle.clone();
    let (tx, rx) = mpsc::channel();
    app_handle
        .run_on_main_thread(move || {
            // Check focus immediately before clipboard/keystroke injection, on
            // the same UI task, to minimize the window-switch race.
            let result = if crate::clipboard::is_target_window_foreground(target_window) {
                crate::clipboard::paste_incremental(text, paste_handle, target_window).map(Some)
            } else {
                Ok(None)
            };
            let _ = tx.send(result);
        })
        .map_err(|error| format!("Could not schedule paste on UI thread: {error}"))?;
    rx.recv()
        .map_err(|error| format!("Incremental paste did not return: {error}"))?
}

#[cfg(test)]
mod incremental_spacing_tests {
    use super::should_prepend_chunk_space;

    #[test]
    fn inserts_spaces_only_between_word_like_chunks() {
        assert!(should_prepend_chunk_space(Some('d'), "next"));
        assert!(!should_prepend_chunk_space(None, "next"));
        assert!(!should_prepend_chunk_space(Some('d'), "."));
        assert!(!should_prepend_chunk_space(Some('d'), "\n"));
        assert!(!should_prepend_chunk_space(Some('('), "words"));
        assert!(!should_prepend_chunk_space(Some('['), "words"));
        assert!(!should_prepend_chunk_space(Some('/'), "words"));
        assert!(!should_prepend_chunk_space(Some('d'), " words"));
    }

    #[test]
    fn selection_line_terminator_is_applied_once_even_for_retries() {
        let mut preserve = true;
        let first = super::apply_selected_line_terminator_once("replacement.".to_string(), &mut preserve);
        assert_eq!(first, "replacement.\n");
        assert!(!preserve);
        let retry = super::apply_selected_line_terminator_once(first.clone(), &mut preserve);
        assert_eq!(retry, first);

        let mut preserve_existing = true;
        let already_terminated = super::apply_selected_line_terminator_once("replacement.\n".to_string(), &mut preserve_existing);
        assert_eq!(already_terminated, "replacement.\n");
        assert!(!preserve_existing);

        let mut disabled = false;
        assert_eq!(super::apply_selected_line_terminator_once("replacement.".to_string(), &mut disabled), "replacement.");
    }

    #[test]
    fn avoids_spaces_before_punctuation_commands() {
        let previous = "No free fluid".chars().last();
        assert!(!should_prepend_chunk_space(previous, "."));
        assert!(!should_prepend_chunk_space(previous, ","));
        assert!(!should_prepend_chunk_space(previous, ")"));
    }
}
