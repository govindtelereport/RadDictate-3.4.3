//! Continuous dictation with a cloud speech-to-text provider: the same
//! pause-based chunker the local models use, but each finished chunk is sent
//! as its own provider request and inserted at the caret when it returns.
//!
//! A failed provider request never discards audio (H3): the chunk is retried
//! with backoff, later frames keep flowing into the chunker, and a chunk that
//! still fails after its retries is held so a later successful request — or
//! the stop-time recovery pass — can still transcribe it. Each live chunk
//! request is bounded by a short timeout and races the worker's cancel flag
//! (M1), so Stop and Cancel are never parked behind a stalled provider.
//!
//! Insertion keeps spoken order (H4): while any earlier chunk is unresolved,
//! later successes are held back rather than typed, and a recovered chunk is
//! followed by everything held behind it. A stop that still has unresolved
//! audio reports failure (not a partial success), which sends the action
//! layer to the whole-recording WAV fallback.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use log::{info, warn};

use super::chunked::{split_incomplete_marker_suffix, trim_edge_silence};
use super::inserter::IncrementalInserter;
use super::{StreamCmd, TranscriptionManager};
use crate::audio_toolkit::chunking::{Chunker, PauseChunkingConfig};
use crate::managers::audio::create_detector;
use crate::settings::AppSettings;

/// Retries for one live chunk request (an immediate first attempt plus
/// these two backoff retries), before the chunk is parked for recovery.
const CHUNK_RETRIES: usize = 2;
/// Backoff between retries of the same chunk.
const CHUNK_RETRY_BACKOFF: Duration = Duration::from_millis(400);
/// Timeout for one live chunk request. A pause chunk is a few seconds of
/// audio; a provider that cannot answer it well inside this window is
/// stalled, and the user must not wait the file-transcription timeout for
/// Stop or Cancel to take effect. Large-file/batch keeps the long timeout.
const CHUNK_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// A chunk this short after trimming has no speech to transcribe.
const SILENT_CHUNK_MAX_SAMPLES: usize = 16_000 / 20; // 50 ms of trimmed audio
/// Only near-digital silence is skipped (fail-open): a fixed speech-level
/// floor would silently discard quiet speech from a low-gain microphone,
/// which is a data loss no hallucination guard can repair. This floor is
/// roughly -74 dBFS — quantization noise on a muted mic sits below it,
/// everything above is sent to the provider.
const SILENT_CHUNK_RMS_FLOOR: f64 = 0.0002;
/// The whisper filler replies are only treated as hallucinations when the
/// audio that produced them was also far below speech level: a deliberately
/// dictated "Thank you." in an email is real dictation at normal volume.
const FILLER_QUIET_RMS_FLOOR: f64 = 0.01;
/// Distinguished error text for a request aborted by the user's cancel.
/// Never retried, never classified as a network failure.
const CANCELLED_ERROR: &str = "\u{0}dictation-cancelled";

/// One continuous cloud dictation session: cuts the recording at pauses,
/// sends each finished chunk to the provider as its own request, and inserts
/// the processed chunk at the caret while the recording continues.
pub(super) struct CloudContinuousSession<'a> {
    tm: &'a TranscriptionManager,
    settings: AppSettings,
    cancelled: Arc<AtomicBool>,
    chunker: Chunker,
    inserter: IncrementalInserter<'a>,
    /// Raw transcript per chunk sequence, in spoken order (`None` while a
    /// chunk is unresolved). History, preview and the final clipboard text
    /// all join this, so their order matches the spoken order.
    transcripts_by_seq: Vec<Option<String>>,
    /// RMS energy per chunk sequence, for the filler hallucination guard.
    chunk_rms: Vec<Option<f64>>,
    /// Sequence number of the next chunk the chunker produces.
    next_seq: usize,
    /// Tracks what may be inserted at the caret right now, in spoken order.
    insertion: InsertionOrder,
    /// Chunks whose requests failed all retries, in spoken order with their
    /// sequence numbers. The authoritative record of unresolved audio: a
    /// non-empty list means the session outcome is an error and the whole
    /// recording WAV must be the fallback.
    failed_chunks: Vec<(usize, Vec<f32>)>,
    /// A command marker split across two chunks is held until its closing
    /// brace/bracket arrives, as in the local chunk path.
    pending_marker_fragment: String,
    /// Trailing words that may be the first words of a multiword spoken
    /// command; held until the next provider chunk completes it.
    pending_command_fragment: String,
    /// The error of the last failed chunk, for the recovery notice.
    last_error: Option<String>,
}

impl<'a> CloudContinuousSession<'a> {
    fn new(
        tm: &'a TranscriptionManager,
        settings: AppSettings,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        let app_handle = tm.app_handle.clone();
        let backend = settings.vad_backend;
        let make_scorer: crate::audio_toolkit::chunking::MakeScorer =
            Box::new(move || create_detector(backend, &app_handle));
        let chunker = Chunker::new_pause_based_with_config(
            make_scorer,
            PauseChunkingConfig {
                pause_ms: settings.medasr_pause_ms,
                min_speech_ms: settings.medasr_min_speech_ms,
                max_segment_s: settings.medasr_max_segment_s,
            },
        );
        Self {
            tm,
            chunker,
            inserter: IncrementalInserter::new(tm, settings.clone()),
            settings,
            cancelled,
            transcripts_by_seq: Vec::new(),
            chunk_rms: Vec::new(),
            next_seq: 0,
            insertion: InsertionOrder::default(),
            failed_chunks: Vec::new(),
            pending_marker_fragment: String::new(),
            pending_command_fragment: String::new(),
            last_error: None,
        }
    }

    fn feed(&mut self, pcm: Vec<f32>) {
        // Audio keeps flowing while a chunk is being retried: a network blip
        // must not throw away the rest of the dictation.
        let chunks = self.chunker.push(pcm);
        self.decode(chunks, false);
    }

    /// Transcribe and insert what is left after the recording stopped.
    fn finish(&mut self) {
        let chunks = self.chunker.finish();
        self.decode(chunks, true);
        if !self.failed_chunks.is_empty() {
            self.recover_failed_chunks();
        }
        // Held words (a partial command or marker) and the trailing-space
        // fix only flush when every chunk resolved: with unresolved audio
        // the whole-recording fallback covers them, and inserting a tail
        // fragment ahead of held text would break spoken order.
        if self.failed_chunks.is_empty() {
            // The held command words came before the held marker fragment in
            // the stream, and held prefixes flush as ordinary words because
            // only complete commands convert.
            if !self.pending_command_fragment.is_empty() {
                let pending = std::mem::take(&mut self.pending_command_fragment);
                self.insert_processed_chunk(&pending);
            }
            if !self.pending_marker_fragment.is_empty() {
                let pending = std::mem::take(&mut self.pending_marker_fragment);
                self.insert_processed_chunk(&pending);
            }
            self.inserter.finish_incremental_spacing();
        }
    }

    /// The stop-time recovery pass: retry every chunk that exhausted its
    /// retries, once more each, in spoken order. A chunk that still fails
    /// keeps its audio (above) and surfaces the session's error; anything
    /// that succeeds is inserted in order together with the chunks held
    /// behind it, so no dictated segment is silently dropped or reordered.
    fn recover_failed_chunks(&mut self) {
        let chunks = std::mem::take(&mut self.failed_chunks);
        let mut remaining: VecDeque<(usize, Vec<f32>)> = chunks.into_iter().collect();
        while let Some((seq, chunk)) = remaining.pop_front() {
            // A cancelled stop must not spend minutes on recovery retries.
            if self.cancelled.load(Ordering::Acquire) {
                warn!("Cloud dictation recovery aborted by cancel");
                self.failed_chunks.push((seq, chunk));
                self.failed_chunks.extend(remaining);
                return;
            }
            // The gap bookkeeping must see which chunks are still unresolved
            // behind this one before the recovered text drains them.
            let remaining_seqs: Vec<usize> =
                remaining.iter().map(|&(failed_seq, _)| failed_seq).collect();
            match self.transcribe_with_retries(&chunk) {
                Ok(text) => {
                    info!("Cloud dictation recovered a failed chunk at stop");
                    self.insertion.note_recovered(seq, &remaining_seqs);
                    self.record_chunk_rms(seq, rms_of(&chunk));
                    self.handle_chunk_text(&text, true, seq);
                }
                Err(error) => {
                    self.last_error = Some(error.clone());
                    warn!("Cloud dictation chunk could not be recovered: {error}");
                    self.failed_chunks.push((seq, chunk));
                }
            }
        }
        // The notice and the error state describe the whole recovery pass,
        // so they are only cleared here, after every chunk was retried and
        // none remain unresolved.
        if self.failed_chunks.is_empty() {
            self.last_error = None;
            let _ = crate::notices::clear_matching(
                &self.tm.app_handle,
                crate::notices::NoticeSource::Dictation,
                Some(crate::notices::NoticeCode::CloudChunkFailed),
            );
        }
    }

    /// The chunks' joined transcript, or the error that left audio
    /// untranscribed. `None` when nothing was decoded (the caller falls back
    /// to a whole-recording transcription). The failed queue is the
    /// authority: a session that recovered chunk B but not chunk A has
    /// `last_error` reset, yet audio is still missing, so it must still
    /// return `Err` and trigger the whole-recording fallback.
    fn outcome(&self) -> Result<Option<String>, String> {
        if !self.failed_chunks.is_empty() {
            return Err(self.last_error.clone().unwrap_or_else(|| {
                format!(
                    "{} cloud dictation chunk(s) could not be transcribed.",
                    self.failed_chunks.len()
                )
            }));
        }
        let texts = self
            .transcripts_by_seq
            .iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>();
        if texts.is_empty() {
            Ok(None)
        } else {
            Ok(Some(crate::audio_toolkit::chunking::join_transcripts(&texts)))
        }
    }

    fn decode(&mut self, chunks: Vec<Vec<f32>>, flush_last: bool) {
        let total_chunks = chunks.len();
        for (chunk_index, chunk) in chunks.into_iter().enumerate() {
            if self.cancelled.load(Ordering::Acquire) {
                return;
            }
            let chunk = trim_edge_silence(chunk);
            if chunk.is_empty() {
                continue;
            }
            // Near-silence guard (M2): a trimmed-to-nothing or extremely
            // quiet chunk is not sent; whisper-family providers hallucinate
            // filler text ("Thank you.", prompt echoes) on such audio, and a
            // request on silence costs money for nothing. The floor only
            // catches near-digital silence: quiet speech is never discarded.
            if is_probably_silent(&chunk) {
                info!("Skipping a near-silent cloud dictation chunk");
                continue;
            }
            let seq = self.next_seq;
            self.next_seq += 1;
            self.record_chunk_rms(seq, rms_of(&chunk));
            let is_final_chunk = flush_last && chunk_index + 1 == total_chunks;
            let started = Instant::now();
            let text = match self.transcribe_with_retries(&chunk) {
                Ok(text) => text,
                Err(error) => {
                    if error == CANCELLED_ERROR {
                        return;
                    }
                    warn!("Continuous cloud dictation chunk failed: {error}");
                    // The audio is kept for the stop-time recovery pass; the
                    // session continues, and the user is told now, not at
                    // stop: a network blip must never look like silence.
                    // Continue the loop: the remaining chunks of this batch
                    // must still be attempted (they are held in order, not
                    // inserted ahead of the gap), never dropped.
                    self.notice_chunk_failed(&error);
                    self.insertion.note_failed(seq);
                    // An incomplete command/marker tail was dictated before
                    // the failure; its completing words sit inside the
                    // failed chunk's audio. Flush the held words now, at the
                    // caret (their true spoken position, ahead of the gap),
                    // so a later recovery cannot splice them after itself.
                    if !self.pending_command_fragment.is_empty() {
                        let pending = std::mem::take(&mut self.pending_command_fragment);
                        self.insert_processed_chunk(&pending);
                    }
                    if !self.pending_marker_fragment.is_empty() {
                        let pending = std::mem::take(&mut self.pending_marker_fragment);
                        self.insert_processed_chunk(&pending);
                    }
                    self.failed_chunks.push((seq, chunk));
                    self.last_error = Some(error);
                    continue;
                }
            };
            let audio_secs = chunk.len() as f64 / 16_000.0;
            let elapsed_secs = started.elapsed().as_secs_f64().max(1e-6);
            info!(
                "Cloud dictation chunk {} ({:.1}s of audio) transcribed in {:.2}s",
                seq + 1,
                audio_secs,
                elapsed_secs
            );
            self.handle_chunk_text(&text, is_final_chunk, seq);
        }
    }

    /// One provider chunk with bounded retries. Each attempt races the
    /// worker's cancel flag and a short timeout, and the backoff sleeps are
    /// cancel-aware, so Stop/Cancel take effect within a fraction of a
    /// second even mid-request (M1).
    fn transcribe_with_retries(&self, chunk: &[f32]) -> Result<String, String> {
        let mut last_error = String::new();
        for attempt in 0..=CHUNK_RETRIES {
            if attempt > 0 {
                let deadline = Instant::now() + CHUNK_RETRY_BACKOFF;
                while Instant::now() < deadline {
                    if self.cancelled.load(Ordering::Acquire) {
                        return Err(CANCELLED_ERROR.to_string());
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            match self.transcribe_once_timed(chunk) {
                Ok(text) => return Ok(text),
                Err(error) => {
                    if error == CANCELLED_ERROR {
                        return Err(error);
                    }
                    warn!("Cloud dictation chunk attempt {} failed: {error}", attempt + 1);
                    last_error = error;
                }
            }
        }
        Err(last_error)
    }

    /// One request attempt: the async request races the worker's cancel
    /// flag and the chunk timeout on a fresh task.
    fn transcribe_once_timed(&self, chunk: &[f32]) -> Result<String, String> {
        let settings = self.settings.clone();
        let chunk = chunk.to_vec();
        let cancelled = Arc::clone(&self.cancelled);
        let task = tauri::async_runtime::spawn(async move {
            let request = crate::stt_api::transcribe_samples(&settings, &chunk);
            tokio::select! {
                result = tokio::time::timeout(CHUNK_REQUEST_TIMEOUT, request) => {
                    match result {
                        Ok(result) => result,
                        Err(_) => Err("The provider did not answer the dictation chunk in time.".to_string()),
                    }
                }
                _ = cancelled_signal(cancelled) => Err(CANCELLED_ERROR.to_string()),
            }
        });
        tauri::async_runtime::block_on(task)
            .unwrap_or_else(|error| Err(format!("The dictation chunk request task failed: {error}")))
    }

    /// A visible, immediate notice at the first chunk failure, so "still
    /// recording" never silently means "no longer transcribing". The overlay
    /// stays up (recording continues); a later full recovery clears it.
    fn notice_chunk_failed(&self, error: &str) {
        let _ = crate::notices::raise_without_overlay(
            &self.tm.app_handle,
            crate::notices::Notice::new(
                crate::notices::NoticeCode::CloudChunkFailed,
                crate::notices::NoticeSource::Dictation,
            )
            .with_detail(error.to_string()),
        );
    }

    /// Run one successful provider chunk through the shared insert pipeline:
    /// transcript history, live-preview overlay, marker/command fragment
    /// handling, then insertion at the caret in spoken order.
    fn handle_chunk_text(&mut self, text: &str, is_final_chunk: bool, seq: usize) {
        if text.trim().is_empty() {
            // The seq still resolves (with nothing to insert).
            self.insertion.resolve_empty(seq);
            return;
        }
        // Provider hallucination guard (M2): the classic whisper fillers
        // for silence are dropped only when the audio was also far below
        // speech level (a deliberately dictated "Thank you." is real text at
        // normal volume); an exact echo of the vocabulary prompt the request
        // carried is always dropped. Only whole-reply matches go: a genuine
        // dictation that contains one of these phrases never matches.
        if is_probable_hallucination(text, &self.settings, self.chunk_rms_for(seq)) {
            info!("Dropping a hallucinated cloud dictation reply");
            self.insertion.resolve_empty(seq);
            return;
        }
        while self.transcripts_by_seq.len() <= seq {
            self.transcripts_by_seq.push(None);
        }
        self.transcripts_by_seq[seq] = Some(text.to_string());
        // Keep the live transcript overlay updated, like the local chunk
        // path, hiding an unfinished marker tail until the next chunk
        // closes it.
        let preview = crate::audio_toolkit::chunking::join_transcripts(
            &self
                .transcripts_by_seq
                .iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        let (safe_preview, _) = split_incomplete_marker_suffix(&preview, is_final_chunk);
        let display = crate::medical_dictation::preview_medasr_text(
            &safe_preview,
            &self.settings,
            self.tm.initial_caret_sentence_start(),
        );
        super::emit_stream_text_with_display(
            &self.tm.app_handle,
            &preview,
            "",
            Some(display),
        );

        let combined = format!(
            "{}{}{}",
            self.pending_command_fragment, self.pending_marker_fragment, text
        );
        let (safe_text, pending) = split_incomplete_marker_suffix(&combined, is_final_chunk);
        self.pending_marker_fragment = pending;
        let (safe_text, pending_command) = crate::medical_dictation::split_incomplete_command_suffix(
            &safe_text,
            &crate::medical_dictation::multiword_command_phrases(&self.settings),
            is_final_chunk,
        );
        self.pending_command_fragment = pending_command;
        // Spoken order: a success behind an unresolved earlier chunk is held,
        // and everything held behind a newly resolved chunk drains with it.
        let ready = self.insertion.resolve(seq, safe_text);
        for text in ready {
            self.insert_processed_chunk(&text);
        }
    }

    /// One provider chunk through the shared cloud pipeline, then inserted at
    /// the caret.
    fn insert_processed_chunk(&mut self, text: &str) {
        let (head, voice_stop) = crate::medical_dictation::process_cloud_chunk(
            text,
            &self.settings,
            self.inserter.medical_state(),
        );
        self.inserter.insert_processed_chunk(&head, voice_stop);
    }

    /// The RMS energy the chunk had, for the filler hallucination guard.
    /// Chunks that never transcribed (or were dropped as silent) have no
    /// recorded energy and cannot prove hallucination.
    fn chunk_rms_for(&self, seq: usize) -> Option<f64> {
        self.chunk_rms.get(seq).copied().flatten()
    }

    /// Remember a chunk's RMS energy at its sequence position.
    fn record_chunk_rms(&mut self, seq: usize, rms: f64) {
        while self.chunk_rms.len() <= seq {
            self.chunk_rms.push(None);
        }
        self.chunk_rms[seq] = Some(rms);
    }
}

/// Which chunk texts may be inserted at the caret right now, so insertion
/// follows spoken order even when an earlier chunk is waiting on retries
/// (H4): a success that arrives while an earlier chunk is unresolved is
/// held back, and a recovered chunk drains everything held behind it.
///
/// Pure bookkeeping over sequence numbers — no insertion happens here — so
/// the ordering rules are unit-tested directly.
#[derive(Default)]
struct InsertionOrder {
    /// The earliest sequence still unresolved; `None` when the stream has
    /// no gap.
    first_gap: Option<usize>,
    /// Successfully transcribed texts held behind the gap, in spoken order.
    held: VecDeque<(usize, String)>,
    /// The sequence of the last chunk handed to the inserter.
    last_inserted: Option<usize>,
}

impl InsertionOrder {
    /// Register chunk `seq`'s (already fragment-split) text. Returns the
    /// texts that may be inserted now, in spoken order: empty when the text
    /// was held behind an unresolved earlier chunk; the recovered gap plus
    /// everything held behind it when the gap resolved.
    fn resolve(&mut self, seq: usize, text: String) -> Vec<String> {
        if let Some(gap) = self.first_gap {
            if seq > gap {
                // An earlier chunk is still unresolved: hold, never insert.
                self.held.push_back((seq, text));
                return Vec::new();
            }
        }
        debug_assert!(self.last_inserted.is_none_or(|last| seq <= last + 1));
        let mut ready = vec![text];
        self.last_inserted = Some(seq);
        // Drain everything that only waited on this gap. A later still-
        // unresolved chunk stops the drain, keeping its successors held.
        while let Some(&(held_seq, _)) = self.held.front() {
            if Some(held_seq) == self.last_inserted.map(|last| last + 1) {
                let (_, held_text) = self.held.pop_front().expect("front checked");
                self.last_inserted = Some(held_seq);
                ready.push(held_text);
            } else {
                break;
            }
        }
        ready
    }

    /// Record that chunk `seq` failed and is being held for recovery.
    /// Returns whether this opened a new gap (the first failure, or a
    /// failure on the insert frontier).
    fn note_failed(&mut self, seq: usize) {
        if self.first_gap.is_none_or(|gap| seq < gap) {
            self.first_gap = Some(seq);
        }
    }

    /// Record that a chunk produced nothing to insert (an empty or dropped
    /// reply): it still occupies its sequence slot, so later successes are
    /// contiguous with it instead of tripping the order invariant.
    fn resolve_empty(&mut self, seq: usize) {
        if self.first_gap.is_some() {
            // Behind a gap: nothing was held for it, nothing to advance.
            return;
        }
        if self.last_inserted.is_none_or(|last| seq == last + 1) {
            self.last_inserted = Some(seq);
        }
    }

    /// The gap moved: the failed chunk `seq` recovered, so the next
    /// unresolved chunk (if any) is the frontier again. `remaining` lists
    /// the still-unresolved sequence numbers after `seq`, in ascending order.
    fn note_recovered(&mut self, seq: usize, remaining: &[usize]) {
        if self.first_gap == Some(seq) {
            self.first_gap = remaining.first().copied();
        }
    }
}

/// Resolves when the worker's cancel flag is set.
async fn cancelled_signal(cancelled: Arc<AtomicBool>) {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A trimmed chunk this short and quiet has no speech to transcribe.
fn is_probably_silent(chunk: &[f32]) -> bool {
    if chunk.len() < SILENT_CHUNK_MAX_SAMPLES {
        return true;
    }
    rms_of(chunk) < SILENT_CHUNK_RMS_FLOOR
}

/// Root mean square of a PCM chunk.
fn rms_of(chunk: &[f32]) -> f64 {
    (chunk
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum::<f64>()
        / chunk.len() as f64)
        .sqrt()
}

/// Whether a provider reply is a hallucination to drop: the known whisper
/// filler for near-silence, but only when the audio that produced it was
/// also far below speech level; or an exact echo of the vocabulary prompt
/// the request carried. Only whole-reply exact matches are dropped.
fn is_probable_hallucination(
    text: &str,
    settings: &AppSettings,
    chunk_rms: Option<f64>,
) -> bool {
    let reply = text.trim();
    if reply.is_empty() {
        return false;
    }
    const KNOWN_FILLER: &[&str] = &["Thank you.", "Thank you", "Thanks for watching.", "You"];
    if KNOWN_FILLER.iter().any(|phrase| reply.eq_ignore_ascii_case(phrase)) {
        // A filler reply from speech-level audio is a deliberate dictation:
        // keep it. Only near-silence proves hallucination.
        return chunk_rms.is_some_and(|rms| rms < FILLER_QUIET_RMS_FLOOR);
    }
    // The vocabulary prompt is sent as comma-separated terms; an exact echo
    // of it (sometimes capitalized and/or with a trailing period) is a
    // prompt repeat, not dictation.
    if settings.custom_words_enabled && !settings.custom_words.is_empty() {
        let prompt = settings
            .custom_words
            .iter()
            .map(|term| term.trim())
            .filter(|term| !term.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let echo = reply.trim_end_matches(['.', ' ', '!']);
        if !prompt.is_empty() && echo.eq_ignore_ascii_case(&prompt) {
            return true;
        }
    }
    false
}

/// The worker's loop: audio frames and the finalize request arrive on the
/// same channel, so FIFO ordering guarantees every fed frame is processed
/// before finalize runs.
pub(super) fn run(
    tm: &TranscriptionManager,
    rx: mpsc::Receiver<StreamCmd>,
    cancelled: &Arc<AtomicBool>,
    settings: AppSettings,
) {
    let mut session = CloudContinuousSession::new(tm, settings, Arc::clone(cancelled));
    while let Ok(cmd) = rx.recv() {
        match cmd {
            StreamCmd::Feed(pcm) => {
                // Audio queued ahead of a cancel is dropped, not transcribed.
                if cancelled.load(Ordering::Acquire) {
                    continue;
                }
                session.feed(pcm);
            }
            StreamCmd::FinalizeCloud { reply } => {
                session.finish();
                let _ = reply.send(session.outcome());
                return;
            }
            // The local stream worker's finalize; never sent to this worker.
            StreamCmd::Finalize { .. } => return,
            StreamCmd::Cancel => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_probable_hallucination, is_probably_silent, InsertionOrder};
    use crate::settings::get_default_settings;

    fn loud_speech(seconds: f64) -> Vec<f32> {
        let count = (16_000_f64 * seconds) as usize;
        (0..count)
            .map(|i| ((i as f32 / 8.0).sin()) * 0.3)
            .collect()
    }

    #[test]
    fn near_silent_chunks_are_detected_and_loud_speech_is_not() {
        // A whisper of amplitude well below the floor, long enough not to be
        // caught by the length rule: silence.
        let quiet = vec![0.000_05_f32; 16_000];
        assert!(is_probably_silent(&quiet));
        // One second of real speech-level audio is not silence.
        assert!(!is_probably_silent(&loud_speech(1.0)));
        // A very short chunk (trimmed to <50 ms) is treated as silence.
        assert!(is_probably_silent(&loud_speech(0.03)));
        // Quiet-but-real speech from a low-gain microphone (roughly -60 dBFS,
        // above the fail-open floor) must never be discarded as silence.
        let low_gain: Vec<f32> = (0..16_000).map(|i| ((i as f32 / 8.0).sin()) * 0.001).collect();
        assert!(!is_probably_silent(&low_gain));
    }

    #[test]
    fn whisper_filler_and_prompt_echoes_are_hallucinations() {
        // A filler from near-silent audio is dropped; from speech-level
        // audio it is a deliberately dictated phrase and is kept.
        assert!(is_probable_hallucination("Thank you.", &get_default_settings(), Some(0.001)));
        assert!(is_probable_hallucination("thank you", &get_default_settings(), Some(0.002)));
        assert!(!is_probable_hallucination("Thank you.", &get_default_settings(), Some(0.05)));
        // No recorded audio energy (a recovered chunk we have no RMS for)
        // cannot prove hallucination: keep the text.
        assert!(!is_probable_hallucination("Thank you.", &get_default_settings(), None));
        // A genuine dictation that merely contains the filler is kept.
        assert!(!is_probable_hallucination(
            "Thank you. The patient tolerated the procedure.",
            &get_default_settings(),
            Some(0.001)
        ));
        // An exact echo of the vocabulary prompt is dropped regardless of
        // the audio level.
        let mut settings = get_default_settings();
        settings.custom_words_enabled = true;
        settings.custom_words = vec!["apophysis".to_string(), "aec".to_string()];
        assert!(is_probable_hallucination("apophysis, aec", &settings, Some(0.05)));
        assert!(is_probable_hallucination("Apophysis, aec.", &settings, Some(0.001)));
        assert!(!is_probable_hallucination("apophysis", &settings, Some(0.05)));
        // Without custom words the prompt echo cannot match.
        let mut no_words = settings.clone();
        no_words.custom_words.clear();
        assert!(!is_probable_hallucination("apophysis, aec", &no_words, Some(0.001)));
    }

    #[test]
    fn insertion_keeps_spoken_order_across_a_recovered_gap() {
        let mut order = InsertionOrder::default();
        // Healthy stream: everything inserts immediately, in order.
        assert_eq!(order.resolve(0, "a".into()), vec!["a"]);
        assert_eq!(order.resolve(1, "b".into()), vec!["b"]);
        // Chunk 2 fails: chunk 3 succeeds but must be held.
        order.note_failed(2);
        assert_eq!(order.resolve(3, "c".into()), Vec::<String>::new());
        assert_eq!(order.resolve(4, "d".into()), Vec::<String>::new());
        // Chunk 2 recovers: it drains with everything held behind it, in
        // spoken order — never appended after the later chunks.
        order.note_recovered(2, &[]);
        assert_eq!(order.resolve(2, "e".into()), vec!["e", "c", "d"]);
    }

    #[test]
    fn insertion_stops_at_the_next_unresolved_gap() {
        let mut order = InsertionOrder::default();
        order.note_failed(1);
        order.note_failed(3);
        assert_eq!(order.resolve(2, "b".into()), Vec::<String>::new());
        // Resolving the first gap releases 2 but stops at 3.
        order.note_recovered(1, &[3usize]);
        assert_eq!(order.resolve(1, "a".into()), vec!["a", "b"]);
        // Resolving 3 releases nothing more (nothing held behind it yet).
        order.note_recovered(3, &[]);
        assert_eq!(order.resolve(3, "c".into()), vec!["c"]);
        assert_eq!(order.resolve(4, "d".into()), vec!["d"]);
    }

    #[test]
    fn a_permanently_failed_gap_keeps_later_text_held() {
        let mut order = InsertionOrder::default();
        order.note_failed(0);
        assert_eq!(order.resolve(1, "x".into()), Vec::<String>::new());
        assert_eq!(order.resolve(2, "y".into()), Vec::<String>::new());
        // Nothing ever resolves: nothing inserts out of order; the caller's
        // whole-recording fallback covers the missing audio.
        assert!(order.held.iter().all(|&(seq, _)| seq > 0));
    }
}
