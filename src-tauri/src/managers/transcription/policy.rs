//! How audio is decoded: the one place the model's traits and the settings
//! choose between streaming, long-form chunking and a single run.

use crate::engine_supervisor::LoadedInfo;

/// What a model can do that decides how its audio is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelTraits {
    /// Decodes audio incrementally as it is recorded.
    pub streaming: bool,
    /// Keeps its accuracy on audio longer than its native window in one run
    /// (whisper today).
    pub long_form: bool,
}

impl ModelTraits {
    /// The loaded model's own traits: the authority once a model is loaded.
    pub fn of(info: &LoadedInfo) -> Self {
        Self {
            streaming: info.capabilities.supports_streaming,
            long_form: model_keeps_native_long_form(&info.arch, info.supports_long_form),
        }
    }
}

/// Whether an architecture should be decoded as one native long-form pass.
/// MedASR uses CTC and does not need Whisper-style whole-recording long-form
/// decoding. Route it through RadDictate's pause-based chunker so one dictation can
/// remain active while completed audio segments are decoded. Match the model
/// architecture reported by transcribe.cpp, not a display name or file name.
fn model_keeps_native_long_form(arch: &str, engine_supports_long_form: bool) -> bool {
    engine_supports_long_form && !arch.trim().eq_ignore_ascii_case("medasr")
}

/// How a recording is decoded while it is still going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveDecode {
    /// The model decodes the audio as it arrives.
    Stream,
    /// Long audio is cut at pauses and each chunk decoded once its cut is
    /// certain.
    Chunked,
    /// Nothing until the recording stops; then it is decoded in batch.
    None,
}

/// How a whole clip is decoded: a recording without a live result, a
/// re-transcribed history entry, or a file from the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchDecode {
    /// Cut at pauses into chunks of about 30 s, each decoded in turn; a clip
    /// of 40 s or less is one chunk.
    Chunked,
    /// One run.
    Whole,
}

/// Streaming wins: a streaming model handles long audio itself. Continuous
/// dictation overrides the model's native long-form pass for every other
/// model, because its pause chunks are short enough that accuracy does not
/// depend on the whole recording, and each finished chunk is inserted while
/// the dictation continues. Otherwise long audio is chunked unless the model
/// keeps its accuracy on it.
pub fn live_decode(
    model: ModelTraits,
    long_form_chunking: bool,
    continuous_dictation: bool,
) -> LiveDecode {
    if model.streaming {
        LiveDecode::Stream
    } else if continuous_dictation {
        LiveDecode::Chunked
    } else if long_form_chunking && !model.long_form {
        LiveDecode::Chunked
    } else {
        LiveDecode::None
    }
}

/// As live, except that a streaming model takes a whole clip in one run, as
/// it did before long-form chunking existed.
pub fn batch_decode(model: ModelTraits, long_form_chunking: bool) -> BatchDecode {
    if long_form_chunking && !model.long_form && !model.streaming {
        BatchDecode::Chunked
    } else {
        BatchDecode::Whole
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medasr_is_not_treated_as_native_long_form() {
        assert!(!model_keeps_native_long_form("medasr", true));
        assert!(!model_keeps_native_long_form("MedASR", true));
        assert!(!model_keeps_native_long_form(" medasr ", true));
        // Even if the engine does not advertise whole-recording support,
        // MedASR remains eligible for pause-based chunking.
        assert!(!model_keeps_native_long_form("medasr", false));
    }

    #[test]
    fn medasr_uses_live_chunking_when_enabled() {
        let model = ModelTraits {
            streaming: false,
            long_form: model_keeps_native_long_form("medasr", true),
        };
        assert_eq!(live_decode(model, true, true), LiveDecode::Chunked);
        assert_eq!(live_decode(model, false, false), LiveDecode::None);
    }

    #[test]
    fn continuous_dictation_covers_every_model_that_is_not_a_stream() {
        // Whisper keeps its accuracy on whole recordings, but continuous
        // dictation still cuts at pauses so each chunk can be inserted.
        let whisper = ModelTraits {
            streaming: false,
            long_form: model_keeps_native_long_form("whisper", true),
        };
        assert_eq!(live_decode(whisper, true, false), LiveDecode::None);
        assert_eq!(live_decode(whisper, true, true), LiveDecode::Chunked);
        assert_eq!(live_decode(whisper, false, true), LiveDecode::Chunked);
        // A live stream is handled as a stream even with continuous dictation.
        let streaming = ModelTraits { streaming: true, long_form: false };
        assert_eq!(live_decode(streaming, true, true), LiveDecode::Stream);
    }

    #[test]
    fn streaming_models_still_prefer_streaming() {
        let model = ModelTraits {
            streaming: true,
            long_form: false,
        };
        assert_eq!(live_decode(model, true, false), LiveDecode::Stream);
    }
}
