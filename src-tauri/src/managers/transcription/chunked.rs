//! Long-form chunked decoding, shared by a live recording and a batch clip:
//! both cut the same audio at the same pauses and decode it the same way.
//! The insertion of finished chunks into the target window lives in
//! [`super::inserter`], shared with the cloud continuous worker.

use std::time::Instant;

use log::info;
use transcribe_cpp::Transcript;

use super::inserter::IncrementalInserter;
use super::{RunOutcome, RunSetup, TranscriptionManager};
use crate::audio_toolkit::chunking::{Chunker, PauseChunkingConfig};
use crate::engine_supervisor::{CancelMark, EngineError, LoadedInfo};
use crate::language_detection::Plan;
use crate::managers::audio::create_detector;
use crate::settings::{AppSettings, VadBackend};

/// How a chunked decode's runs are set up: known up front (a whole clip), or
/// once the first chunk's audio can pick the language (a live recording).
pub(super) enum ChunkSetup {
    Ready(Box<RunSetup>),
    Pending(Box<PendingSetup>),
}

/// What a chunked decode's setup is resolved from.
pub(super) struct PendingSetup {
    pub plan: Plan,
    pub info: LoadedInfo,
    pub settings: AppSettings,
}

impl ChunkSetup {
    /// The setup, resolving a pending one with `audio`.
    fn resolve(&mut self, tm: &TranscriptionManager, audio: &[f32]) -> &RunSetup {
        if let Self::Pending(pending) = self {
            let setup = tm.setup_for(&pending.info, &pending.settings, &pending.plan, audio);
            *self = Self::Ready(Box::new(setup));
        }
        match self {
            Self::Ready(setup) => setup,
            Self::Pending(_) => unreachable!("resolved above"),
        }
    }
}

/// Cuts audio at pauses as it arrives and decodes each chunk once its cut is
/// certain, so a recording has only its last chunk left when it stops.
pub(super) struct ChunkedDecode<'a> {
    tm: &'a TranscriptionManager,
    /// Every chunk's run stops with one cancel.
    mark: CancelMark,
    setup: ChunkSetup,
    model_id: String,
    chunker: Chunker,
    transcripts: Vec<Transcript>,
    /// Only live sessions publish completed chunks to the recording overlay;
    /// batch/history transcription must not alter a visible live preview.
    preview_chunks: bool,
    /// Per-pause chunks are inserted at the current caret while the recording
    /// continues, for continuous dictation that is not AI-postprocessed.
    insert_completed_chunks: bool,
    /// The settings the live session began with. The processing of an inserted
    /// chunk reads them.
    settings: Option<AppSettings>,
    /// Inserts finished chunks at the caret; present only while
    /// [`Self::insert_completed_chunks`] is set.
    inserter: Option<IncrementalInserter<'a>>,
    /// A command marker split across two decoded chunks is held until its closing
    /// brace/bracket arrives, preventing literal fragments like `{new` in Word.
    pending_marker_fragment: String,
    /// Trailing words that may be the first words of a multiword spoken
    /// command ("new" of "new line"); held until the next chunk completes it.
    pending_command_fragment: String,
    /// True until the first run that failed or was cancelled; nothing more is
    /// decoded after it.
    failure: Option<EngineError>,
}

impl<'a> ChunkedDecode<'a> {
    /// A whole clip (batch or history): RadDictate's long-form chunk policy, no live
    /// preview, nothing inserted into another application.
    pub(super) fn new(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        model_id: &str,
        backend: VadBackend,
    ) -> Self {
        Self::new_with_mode(tm, mark, setup, model_id, backend, false, None)
    }

    /// Live dictation uses sustained pauses as chunk boundaries; batch/history
    /// transcription continues to use the original long-form chunk policy.
    pub(super) fn new_live(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        settings: AppSettings,
        model_id: &str,
        backend: VadBackend,
    ) -> Self {
        Self::new_with_mode(tm, mark, setup, model_id, backend, true, Some(settings))
    }

    fn new_with_mode(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        model_id: &str,
        backend: VadBackend,
        pause_based: bool,
        settings: Option<AppSettings>,
    ) -> Self {
        // In batch mode the VAD is only loaded if the audio turns out long
        // enough to cut. Live pause-based mode starts scoring as audio arrives.
        let app_handle = tm.app_handle.clone();
        let make_scorer: crate::audio_toolkit::chunking::MakeScorer =
            Box::new(move || create_detector(backend, &app_handle));
        let pause_config = settings
            .as_ref()
            .map(|settings| PauseChunkingConfig {
                pause_ms: settings.medasr_pause_ms,
                min_speech_ms: settings.medasr_min_speech_ms,
                max_segment_s: settings.medasr_max_segment_s,
            })
            .unwrap_or_default();
        let chunker = if pause_based {
            Chunker::new_pause_based_with_config(make_scorer, pause_config)
        } else {
            Chunker::new(make_scorer)
        };
        let insert_completed_chunks = pause_based && tm.incremental_chunk_insertion_enabled();
        let inserter = if insert_completed_chunks {
            settings
                .as_ref()
                .map(|settings| IncrementalInserter::new(tm, settings.clone()))
        } else {
            None
        };
        Self {
            tm,
            mark,
            setup,
            model_id: model_id.to_string(),
            chunker,
            transcripts: Vec::new(),
            preview_chunks: pause_based,
            insert_completed_chunks,
            settings,
            inserter,
            pending_marker_fragment: String::new(),
            pending_command_fragment: String::new(),
            failure: None,
        }
    }

    /// A whole clip's chunks, decoded in order, and the setup they ran with.
    pub(super) fn decode_clip(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        audio: Vec<f32>,
        model_id: &str,
        backend: VadBackend,
    ) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        let mut decode = Self::new(tm, mark, setup, model_id, backend);
        decode.push(audio);
        decode.finish()
    }

    /// Samples pushed so far.
    pub(super) fn samples(&self) -> usize {
        self.chunker.samples()
    }

    /// Chunks decoded so far.
    pub(super) fn decoded(&self) -> usize {
        self.transcripts.len()
    }

    /// Whether a failure already ended the decode; [`finish`](Self::finish)
    /// reports it.
    pub(super) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    /// Adds audio, decoding each chunk it makes certain.
    pub(super) fn push(&mut self, pcm: Vec<f32>) {
        if self.failure.is_some() {
            return;
        }
        let chunks = self.chunker.push(pcm);
        self.decode(chunks, false);
    }

    /// Decodes what is left. Every chunk's transcript in order and the setup
    /// they ran with, or the run that failed or was cancelled.
    pub(super) fn finish(mut self) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        if self.failure.is_none() {
            let chunks = self.chunker.finish();
            self.decode(chunks, true);
            if self.failure.is_none() {
                if let Some(inserter) = self.inserter.as_mut() {
                    inserter.finish_incremental_spacing();
                }
            }
        }
        // Held command prefixes and marker tails are the user's words: flush
        // them outside the failure guard, or a decode error would silently
        // swallow dictated text. Held command words are strict prefixes of
        // commands, so they flush as ordinary words.
        if self.insert_completed_chunks && !self.pending_command_fragment.is_empty() {
            let pending = std::mem::take(&mut self.pending_command_fragment);
            self.insert_processed_chunk(&pending, None);
        }
        if self.insert_completed_chunks && !self.pending_marker_fragment.is_empty() {
            let pending = std::mem::take(&mut self.pending_marker_fragment);
            self.insert_processed_chunk(&pending, None);
        }
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        if self.transcripts.len() > 1 {
            info!(
                "Decoded {:.1}s of audio in {} chunks",
                self.samples() as f64 / 16_000.0,
                self.transcripts.len()
            );
        }
        // No chunk at all (no audio) still needs a setup to finish with.
        self.setup.resolve(self.tm, &[]);
        let ChunkSetup::Ready(setup) = self.setup else {
            unreachable!("resolved above")
        };
        Ok((self.transcripts, *setup))
    }

    fn decode(&mut self, chunks: Vec<Vec<f32>>, flush_last: bool) {
        let total_chunks = chunks.len();
        for (chunk_index, chunk) in chunks.into_iter().enumerate() {
            if self.failure.is_some() {
                return;
            }
                let chunk = if self.insert_completed_chunks {
                    trim_edge_silence(chunk)
                } else {
                    chunk
                };
                if chunk.is_empty() {
                    continue;
                }
                // The first chunk picks the language for every chunk.
                let run_options = self.setup.resolve(self.tm, &chunk).run_options.clone();
            let audio_secs = chunk.len() as f64 / 16_000.0;
            let started = Instant::now();
            match self
                .tm
                .run_batch(self.mark, chunk, &run_options, &self.model_id)
            {
                Ok(transcript) => {
                    let transcript_text = transcript.text.clone();
                    let transcript_language = transcript.language.clone();
                    self.transcripts.push(transcript);
                    let is_final_chunk = flush_last && chunk_index + 1 == total_chunks;
                    // Keep RadDictate's own live transcript overlay updated for users
                    // who want a preview in addition to direct target insertion.
                    // Hide an unfinished marker tail until the next chunk closes it;
                    // otherwise the pill/editor briefly shows raw tokens such as "{new".
                    if self.preview_chunks {
                        let preview = crate::audio_toolkit::chunking::join_transcripts(
                            &self
                                .transcripts
                                .iter()
                                .map(|transcript| transcript.text.as_str())
                                .collect::<Vec<_>>(),
                        );
                        let (safe_preview, _) = split_incomplete_marker_suffix(&preview, is_final_chunk);
                        let display = self.settings.as_ref().map(|settings| {
                            crate::medical_dictation::preview_medasr_text(
                                &safe_preview,
                                settings,
                                self.tm.initial_caret_sentence_start(),
                            )
                        });
                        super::emit_stream_text_with_display(&self.tm.app_handle, &preview, "", display);
                    }
                    if self.insert_completed_chunks {
                        // Held command words came before a held marker fragment
                        // in the stream, so they rejoin the next chunk first.
                        let combined = format!(
                            "{}{}{}",
                            self.pending_command_fragment, self.pending_marker_fragment, transcript_text
                        );
                        let (safe_text, pending) = split_incomplete_marker_suffix(&combined, is_final_chunk);
                        self.pending_marker_fragment = pending;
                        let (safe_text, pending_command) = self.settings
                            .as_ref()
                            .map(|settings| crate::medical_dictation::split_incomplete_command_suffix(
                                &safe_text,
                                &crate::medical_dictation::multiword_command_phrases(settings),
                                is_final_chunk,
                            ))
                            .unwrap_or_else(|| (safe_text.clone(), String::new()));
                        self.pending_command_fragment = pending_command;
                        if !safe_text.is_empty() {
                            self.insert_processed_chunk(&safe_text, transcript_language);
                        }
                    }
                    // Real-time factor: audio seconds decoded per second of
                    // wall clock. Floored so a near-instant decode reports a
                    // large factor instead of infinity.
                    let elapsed_secs = started.elapsed().as_secs_f64().max(1e-6);
                    info!(
                        "Decoded long-form chunk {} ({:.1}s of audio) in {:.2}s ({:.0}x real time)",
                        self.transcripts.len(),
                        audio_secs,
                        elapsed_secs,
                        audio_secs / elapsed_secs
                    );
                }
                Err(e) => {
                    info!("Chunk decoding stopped: {}", e);
                    self.failure = Some(e);
                }
            }
        }
    }

    /// Run one chunk through this engine's own text finishing and the medical
    /// pipeline, then hand the finished text to the session's inserter.
    fn insert_processed_chunk(&mut self, raw_text: &str, language: Option<String>) {
        let Some(inserter) = self.inserter.as_mut() else {
            return;
        };
        let Some(settings) = self.settings.as_ref() else {
            return;
        };
        // Decoding the chunk this text came from has already resolved the setup.
        let setup = self.setup.resolve(self.tm, &[]).clone();
        let cleaned = super::finish_text(
            RunOutcome {
                setup,
                text: raw_text.to_string(),
                model_detected_language: language,
            },
            settings,
        );
        let formatted = crate::medical_dictation::process_medasr_text(
            &cleaned,
            settings,
            inserter.medical_state(),
        );
        // Cut at the voice-stop command; it is never typed.
        let (head, voice_stop) = crate::medical_dictation::split_voice_stop(&formatted);
        let head = head.trim_end_matches(|ch| ch == ' ' || ch == '\t').to_string();
        inserter.insert_processed_chunk(&head, voice_stop);
    }
}

/// Remove only quiet leading/trailing edges from a pause chunk. The
/// interior, including natural in-sentence pauses, is untouched. A 100 ms pad
/// is retained around detected speech; very quiet recordings fail open.
pub(super) fn trim_edge_silence(mut pcm: Vec<f32>) -> Vec<f32> {
    const RATE: usize = 16_000;
    const WINDOW: usize = RATE / 100; // 10 ms
    const PAD_WINDOWS: usize = 10; // 100 ms
    if pcm.len() < WINDOW * 3 { return pcm; }
    let energies: Vec<f64> = pcm.chunks(WINDOW).map(|frame| {
        frame.iter().map(|sample| f64::from(*sample) * f64::from(*sample)).sum::<f64>()
            / frame.len().max(1) as f64
    }).collect();
    let Some(peak) = energies.iter().copied().reduce(f64::max) else { return pcm };
    // Absolute floor avoids treating normalized low-volume speech as silence;
    // the relative threshold follows the recording's own loudness.
    if peak < 0.000_002_25 { return pcm; }
    let threshold = peak * 0.000_625_f64; // RMS threshold = 2.5% of peak RMS
    let Some(first) = energies.iter().position(|energy| *energy >= threshold) else { return pcm };
    let Some(last) = energies.iter().rposition(|energy| *energy >= threshold) else { return pcm };
    let first = first.saturating_sub(PAD_WINDOWS) * WINDOW;
    let last_end = ((last + PAD_WINDOWS + 1) * WINDOW).min(pcm.len());
    if first >= last_end || last_end - first < WINDOW { return pcm; }
    pcm.drain(last_end..);
    pcm.drain(..first);
    pcm
}

#[cfg(test)]
mod edge_trim_tests {
    use super::trim_edge_silence;

    #[test]
    fn trims_only_edges_and_keeps_interior_silence() {
        let mut pcm = vec![0.0_f32; 16_000];
        pcm[2_000..4_000].fill(0.5);
        pcm[8_000..10_000].fill(0.5);
        let trimmed = trim_edge_silence(pcm);
        assert!(trimmed.len() < 16_000);
        // There is still a long silent interval between the two speech bursts.
        assert!(trimmed[4_000..6_000].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn leaves_very_quiet_audio_unchanged() {
        let pcm = vec![0.001_f32; 3_200];
        assert_eq!(trim_edge_silence(pcm.clone()), pcm);
    }
}

/// Keep a trailing unmatched marker for the next decoded chunk. Markers are
/// short ASCII tokens, so the byte offsets from rfind are valid UTF-8 boundaries.
pub(super) fn split_incomplete_marker_suffix(text: &str, flush: bool) -> (String, String) {
    if flush {
        return (text.to_string(), String::new());
    }
    let unmatched_curly = text.rfind('{').filter(|&index| {
        text[index + 1..].find('}').is_none()
    });
    let unmatched_square = text.rfind('[').filter(|&index| {
        text[index + 1..].find(']').is_none()
    });
    let pending_start = match (unmatched_curly, unmatched_square) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    if let Some(start) = pending_start {
        (text[..start].to_string(), text[start..].to_string())
    } else {
        (text.to_string(), String::new())
    }
}

#[cfg(test)]
mod marker_boundary_tests {
    use super::split_incomplete_marker_suffix;

    #[test]
    fn holds_partial_newline_marker_until_next_chunk() {
        assert_eq!(
            split_incomplete_marker_suffix("Liver normal {new", false),
            ("Liver normal ".to_string(), "{new".to_string())
        );
        assert_eq!(
            split_incomplete_marker_suffix("{new line} Findings", false),
            ("{new line} Findings".to_string(), String::new())
        );
    }

    #[test]
    fn flushes_unclosed_marker_at_recording_stop() {
        assert_eq!(
            split_incomplete_marker_suffix("{new", true),
            ("{new".to_string(), String::new())
        );
    }
}
