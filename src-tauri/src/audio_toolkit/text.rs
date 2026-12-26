use natural::phonetics::soundex;
use once_cell::sync::Lazy;
use regex::Regex;
use strsim::levenshtein;

/// Builds an n-gram string by cleaning and concatenating words
///
/// Strips punctuation from each word, lowercases, and joins without spaces.
/// This allows matching "Charge B" against "ChargeBee".
fn build_ngram(words: &[&str]) -> String {
    words
        .iter()
        .map(|w| build_match_key(w))
        .collect::<Vec<_>>()
        .concat()
}

fn build_match_key(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

struct CustomWordMatchKey {
    word_index: usize,
    key: String,
}

fn build_custom_word_match_keys(word: &str, word_index: usize) -> Vec<CustomWordMatchKey> {
    let primary_key = build_match_key(word);
    let mut keys = Vec::with_capacity(2);

    // The fallback matcher is intentionally limited to ASCII terms. Its
    // whitespace tokenization and Soundex scoring are not suitable for CJK
    // scripts. Unicode custom words remain available to models that accept
    // them as native decode prompts; they are simply skipped by this fallback.
    if is_supported_fuzzy_key(&primary_key) {
        keys.push(CustomWordMatchKey {
            word_index,
            key: primary_key.clone(),
        });
    }

    if word.contains('&') {
        let expanded_key = build_match_key(&word.replace('&', " and "));
        if is_supported_fuzzy_key(&expanded_key) && expanded_key != primary_key {
            keys.push(CustomWordMatchKey {
                word_index,
                key: expanded_key,
            });
        }
    }

    keys
}

fn is_supported_fuzzy_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric())
}

fn supports_soundex(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_alphabetic())
}

/// Largest edit distance accepted through a Soundex match, by spelling length.
/// Above the spelling threshold a phonetic match is only trusted this far.
const PHONETIC_MAX_DISTANCE_SHORT: usize = 1;
const PHONETIC_MAX_DISTANCE_LONG: usize = 2;
const PHONETIC_SHORT_MAX_LEN: usize = 7;
/// A phonetic match may never exceed this distance as a share of the longer
/// spelling, whatever its absolute distance.
const PHONETIC_MAX_SCORE: f64 = 0.25;
/// The best vocabulary entry must lead the runner-up from a different entry by
/// this much. Two equally close terms mean the word is ambiguous, so it stays.
const MIN_LEAD_OVER_RUNNER_UP: f64 = 0.1;
/// Longest run of transcribed words that may be replaced by one vocabulary entry.
const MAX_NGRAM_WORDS: usize = 5;

/// Phonetic (Soundex) matching is limited to entries that read as one
/// pronounceable word: a single word of at least four letters containing a
/// vowel, not written as an all-caps abbreviation. "CT", "MRI" or "ERCP" share
/// their Soundex code with many ordinary words ("cat", "cut", "coat") and are
/// therefore only ever matched by spelling.
fn is_phonetic_candidate(term: &str) -> bool {
    if term.split_whitespace().count() != 1 {
        return false;
    }
    let letters: Vec<char> = term.chars().filter(|ch| ch.is_alphabetic()).collect();
    letters.len() >= 4
        && letters.iter().any(|ch| matches!(ch.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y'))
        && !letters.iter().all(|ch| ch.is_uppercase())
}

/// Finds the vocabulary entry that a candidate spelling clearly refers to.
///
/// A candidate is matched by spelling (edit distance as a share of the longer
/// spelling, below `threshold`) or, when `allow_phonetic` is set for a single
/// transcribed word, by Soundex for entries that pass `is_phonetic_candidate`
/// and stay within a small edit distance. Words of up to three characters
/// must be spelled exactly. When two different entries are almost equally
/// close, neither is used.
///
/// # Arguments
/// * `candidate` - The cleaned/lowercased candidate string to match
/// * `allow_phonetic` - Whether the candidate is one word, where Soundex applies
/// * `without_end_words` - For a run of words, the same run without its first
///   and without its last word
/// * `custom_words` - Original custom words (for returning the replacement)
/// * `custom_word_match_keys` - Normalized custom-word keys for comparison
/// * `threshold` - Maximum spelling distance to accept (0.0 = exact match)
///
/// # Returns
/// The best matching custom word and its score, if any match was found
fn find_best_match<'a>(
    candidate: &str,
    allow_phonetic: bool,
    without_end_words: Option<(&str, &str)>,
    custom_words: &'a [String],
    custom_word_match_keys: &[CustomWordMatchKey],
    threshold: f64,
) -> Option<(&'a String, f64)> {
    if !is_supported_fuzzy_key(candidate) || candidate.chars().count() > 50 {
        return None;
    }

    let candidate_len = candidate.chars().count();
    // (score, entry) of every accepted entry, lowest score first.
    let mut accepted: Vec<(f64, usize)> = Vec::new();

    for custom_word_key in custom_word_match_keys {
        // Skip if lengths are too different (optimization + prevents over-matching)
        // Use percentage-based check: max 25% length difference (prevents n-grams from
        // matching significantly shorter custom words, e.g., "openaigpt" vs "openai")
        let custom_word_len = custom_word_key.key.chars().count();
        let len_diff = candidate_len.abs_diff(custom_word_len) as f64;
        let max_len = candidate_len.max(custom_word_len) as f64;
        let max_allowed_diff = (max_len * 0.25).max(2.0); // At least 2 chars difference allowed
        if len_diff > max_allowed_diff {
            continue;
        }

        let levenshtein_dist = levenshtein(candidate, &custom_word_key.key);
        let levenshtein_score = if max_len > 0.0 {
            levenshtein_dist as f64 / max_len
        } else {
            1.0
        };

        let by_spelling = if levenshtein_dist == 0 {
            true
        } else if candidate_len <= 3 {
            // "cat", "cut" and "cot" are ordinary words, never a short acronym.
            false
        } else {
            levenshtein_score < threshold
        };
        let phonetic_distance_limit = if candidate_len <= PHONETIC_SHORT_MAX_LEN {
            PHONETIC_MAX_DISTANCE_SHORT
        } else {
            PHONETIC_MAX_DISTANCE_LONG
        };
        // Soundex is an English/ASCII phonetic algorithm. Numeric terms can
        // still use edit distance, but must not receive a phonetic match.
        let by_sound = allow_phonetic
            && levenshtein_dist <= phonetic_distance_limit
            && levenshtein_score <= PHONETIC_MAX_SCORE
            && supports_soundex(candidate)
            && supports_soundex(&custom_word_key.key)
            && is_phonetic_candidate(&custom_words[custom_word_key.word_index])
            && soundex(candidate, &custom_word_key.key);

        // A neighbouring word the entry does not need must not be swallowed:
        // "the left anterior descending arterie" is not the entry "left
        // anterior descending artery" with a stray "the". When dropping an end
        // word brings the run closer to the entry, the longer run is refused
        // and the shorter one is matched where it starts.
        let swallows_end_word = by_spelling
            && without_end_words.is_some_and(|(first, last)| {
                levenshtein(first, &custom_word_key.key) < levenshtein_dist
                    || levenshtein(last, &custom_word_key.key) < levenshtein_dist
            });

        if (by_spelling && !swallows_end_word) || by_sound {
            accepted.push((levenshtein_score, custom_word_key.word_index));
        }
    }

    accepted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let (best_score, best_index) = *accepted.first()?;
    // An exact spelling always wins. Otherwise a second entry that is nearly
    // as close makes the correction a guess.
    if best_score > 0.0 {
        if let Some((runner_up_score, _)) = accepted.iter().find(|(_, index)| *index != best_index) {
            if runner_up_score - best_score < MIN_LEAD_OVER_RUNNER_UP {
                return None;
            }
        }
    }
    Some((&custom_words[best_index], best_score))
}

/// Splits `text` into whitespace-separated words without losing whitespace.
/// `gaps[i]` is the whitespace before `words[i]`; the third item is the
/// whitespace after the last word. Offsets advance by whole characters, so
/// the slices always fall on UTF-8 boundaries.
fn split_words_with_gaps(text: &str) -> (Vec<&str>, Vec<&str>, &str) {
    let mut words = Vec::new();
    let mut gaps = Vec::new();
    let mut offset = 0usize;
    let mut gap_start = 0usize;
    while offset < text.len() {
        let next = text[offset..].chars().next().expect("offset is on a character boundary");
        if next.is_whitespace() {
            offset += next.len_utf8();
            continue;
        }
        gaps.push(&text[gap_start..offset]);
        let word_start = offset;
        while offset < text.len() {
            let ch = text[offset..].chars().next().expect("offset is on a character boundary");
            if ch.is_whitespace() {
                break;
            }
            offset += ch.len_utf8();
        }
        words.push(&text[word_start..offset]);
        gap_start = offset;
    }
    (words, gaps, &text[gap_start..])
}

/// Applies custom word corrections to transcribed text using fuzzy matching
///
/// This function corrects words in the input text by finding the best matches
/// from a list of custom words using a combination of:
/// - Levenshtein distance for string similarity
/// - Soundex phonetic matching for single pronounceable words
/// - N-gram matching for multi-word speech artifacts (e.g., "Charge B" -> "ChargeBee")
///
/// Whitespace between words, including line breaks, is kept as transcribed.
///
/// # Arguments
/// * `text` - The input text to correct
/// * `custom_words` - List of custom words to match against
/// * `threshold` - Maximum spelling distance to accept (0.0 = exact match)
///
/// # Returns
/// The corrected text with custom words applied
pub fn apply_custom_words(text: &str, custom_words: &[String], threshold: f64) -> String {
    if custom_words.is_empty() {
        return text.to_string();
    }

    // Pre-compute normalized comparison keys to avoid repeated allocations.
    let custom_word_match_keys: Vec<CustomWordMatchKey> = custom_words
        .iter()
        .enumerate()
        .flat_map(|(index, word)| build_custom_word_match_keys(word, index))
        .collect();

    let (words, gaps, trailing) = split_words_with_gaps(text);
    let mut result = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let mut best_match: Option<(usize, &String, f64)> = None;

        // Consider n-grams of up to five words and choose the closest match. A
        // longest-first match can consume a following ordinary word when both
        // candidates happen to share a Soundex code (for example,
        // "Charge B, che" matching "ChargeBee").
        for n in (1..=MAX_NGRAM_WORDS).rev() {
            if i + n > words.len() {
                continue;
            }

            let ngram_words = &words[i..i + n];
            // Do not consume across a punctuation boundary. In
            // "Charge B, che", the comma closes the candidate at "B,".
            if ngram_words[..n.saturating_sub(1)]
                .iter()
                .any(|word| !extract_punctuation(word).1.is_empty())
            {
                continue;
            }
            // An n-gram never crosses a line or paragraph boundary: the
            // internal gap is dropped with the match, and dropping a line
            // break merges two dictated lines into one.
            if ngram_words[..n - 1]
                .iter()
                .enumerate()
                .any(|(offset, _)| gaps[i + 1 + offset].contains('\n'))
            {
                continue;
            }
            let ngram = build_ngram(ngram_words);
            let (without_first, without_last) = if n > 1 {
                (
                    Some(build_ngram(&ngram_words[1..])),
                    Some(build_ngram(&ngram_words[..n - 1])),
                )
            } else {
                (None, None)
            };

            if let Some((replacement, score)) = find_best_match(
                &ngram,
                n == 1,
                without_first.as_deref().zip(without_last.as_deref()),
                custom_words,
                &custom_word_match_keys,
                threshold,
            ) {
                let is_better = best_match
                    .as_ref()
                    .is_none_or(|(_, _, best_score)| score < *best_score);
                if is_better {
                    best_match = Some((n, replacement, score));
                }
            }
        }

        // The whitespace before the first word of the match is always kept;
        // the whitespace inside a replaced n-gram is not.
        result.push(gaps[i].to_string());
        if let Some((n, replacement, _)) = best_match {
            let ngram_words = &words[i..i + n];
            // Extract punctuation from first and last words of the n-gram.
            let (prefix, _) = extract_punctuation(ngram_words[0]);
            let (_, suffix) = extract_punctuation(ngram_words[n - 1]);

            // Preserve case from first word.
            let corrected = preserve_case_pattern(ngram_words[0], replacement);

            result.push(format!("{}{}{}", prefix, corrected, suffix));
            i += n;
        } else {
            result.push(words[i].to_string());
            i += 1;
        }
    }
    result.push(trailing.to_string());

    result.concat()}

/// Preserves the case pattern of the original word when applying a replacement
fn preserve_case_pattern(original: &str, replacement: &str) -> String {
    if original.chars().all(|c| c.is_uppercase()) {
        replacement.to_uppercase()
    } else if original.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars: Vec<char> = replacement.chars().collect();
        if let Some(first_char) = chars.get_mut(0) {
            *first_char = first_char.to_uppercase().next().unwrap_or(*first_char);
        }
        chars.into_iter().collect()
    } else {
        replacement.to_string()
    }
}

/// Extracts punctuation prefix and suffix from a word
fn extract_punctuation(word: &str) -> (&str, &str) {
    // String slices use byte offsets. Derive both boundaries from char_indices
    // so multibyte punctuation such as `。` and `「」` can never be split.
    let prefix_end = word
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(index, _)| index)
        .unwrap_or(word.len());
    let suffix_start = word
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(index, c)| index + c.len_utf8())
        .unwrap_or(0);

    let prefix = if prefix_end > 0 {
        &word[..prefix_end]
    } else {
        ""
    };

    let suffix = if suffix_start < word.len() {
        &word[suffix_start..]
    } else {
        ""
    };

    (prefix, suffix)
}

/// Evidence for the language of the text being cleaned.
///
/// This intentionally describes the transcription output, not RadDictate's UI
/// language. Unknown output languages fail closed: built-in filler removal is
/// skipped rather than applying a language profile speculatively.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputLanguageEvidence {
    UserSelected(String),
    ModelConstrained(String),
    /// The transcription model itself identified the language (audio-based
    /// LID, e.g. Whisper in auto mode).
    ModelDetected(String),
    /// RadDictate's spoken-language detector picked it, and the model ran with it.
    Detected(String),
    /// Detected from the transcribed text with high confidence, constrained to
    /// the model's supported languages. Weakest accepted evidence.
    TextDetected(String),
    TranslatedToEnglish,
    Unknown,
}

impl OutputLanguageEvidence {
    pub(crate) fn language(&self) -> Option<&str> {
        match self {
            Self::UserSelected(language)
            | Self::ModelConstrained(language)
            | Self::ModelDetected(language)
            | Self::Detected(language)
            | Self::TextDetected(language) => Some(language),
            Self::TranslatedToEnglish => Some("en"),
            Self::Unknown => None,
        }
    }
}

/// Filler tokens that are not lexical words in any language RadDictate's models can
/// output, so removing them cannot corrupt text regardless of the (possibly
/// unknown) output language. Kept deliberately conservative: anything that is a
/// real word somewhere ("um" pt/de, "ha" es, "ah"/"eh" interjections, "mm"
/// millimetres) belongs in the language-gated lists instead.
const UNIVERSAL_FILLER_WORDS: &[&str] = &[
    "uh", "uhm", "umm", "uhh", "uhhh", "ehh", "ehm", "ahm", "hmm", "hm", "mmm", "хм", "ммм",
];

/// Filler words that are only safe to remove with evidence for the output
/// language, because the same token is a real word elsewhere (e.g. Portuguese
/// "um" = "a/an", German "um" = "at/around", Spanish "ha" = "has").
fn gated_filler_words_for_language(lang: &str) -> &'static [&'static str] {
    let base_lang = lang.split(&['-', '_'][..]).next().unwrap_or(lang);

    match base_lang {
        "en" => &["um", "ah", "eh"],
        "de" => &["äh", "ähm"],
        "fr" => &["euh"],
        _ => &[],
    }
}

static MULTI_SPACE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s{2,}").unwrap());

/// Collapses repeated words (3+ repetitions) to a single instance.
/// E.g., "wh wh wh wh" -> "wh", "I I I I" -> "I"
fn collapse_stutters(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return text.to_string();
    }

    let mut result: Vec<&str> = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let word = words[i];
        let word_lower = word.to_lowercase();

        if word_lower.chars().all(|c| c.is_alphabetic()) {
            // Count consecutive repetitions (case-insensitive)
            let mut count = 1;
            while i + count < words.len() && words[i + count].to_lowercase() == word_lower {
                count += 1;
            }

            // If 3+ repetitions, collapse to single instance
            if count >= 3 {
                result.push(word);
                i += count;
            } else {
                result.push(word);
                i += 1;
            }
        } else {
            result.push(word);
            i += 1;
        }
    }

    result.join(" ")
}

/// Whether a word appended to `kept` would open a sentence: nothing but
/// whitespace so far, or the last visible character ends a sentence.
fn opens_sentence(kept: &str) -> bool {
    kept.trim_end()
        .chars()
        .next_back()
        .is_none_or(|c| matches!(c, '.' | '!' | '?' | '…'))
}

/// Appends `segment` to `kept`. While `capital_owed` is set, the first
/// alphanumeric character of `segment` is uppercased and the debt is settled.
fn push_restoring_capital(kept: &mut String, segment: &str, capital_owed: &mut bool) {
    if *capital_owed {
        if let Some((index, first)) = segment.char_indices().find(|(_, c)| c.is_alphanumeric()) {
            *capital_owed = false;
            kept.push_str(&segment[..index]);
            kept.extend(first.to_uppercase());
            kept.push_str(&segment[index + first.len_utf8()..]);
            return;
        }
    }
    kept.push_str(segment);
}

/// Deletes every match of one filler pattern. A capitalized filler that opened
/// a sentence hands its capital to the word that takes its place, so
/// "Um, so I think" becomes "So I think" rather than "so I think".
fn remove_filler_matches(text: &str, pattern: &Regex) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut resume = 0;
    let mut capital_owed = false;

    for filler in pattern.find_iter(text) {
        push_restoring_capital(&mut kept, &text[resume..filler.start()], &mut capital_owed);
        let capitalized = filler.as_str().starts_with(char::is_uppercase);
        capital_owed |= capitalized && opens_sentence(&kept);
        resume = filler.end();
    }
    push_restoring_capital(&mut kept, &text[resume..], &mut capital_owed);

    kept
}

/// Removes filler words from transcription output when enabled.
///
/// Built-in removal is two-tiered: [`UNIVERSAL_FILLER_WORDS`] apply regardless
/// of language evidence, while [`gated_filler_words_for_language`] tokens are
/// only removed when the output language is known. A custom list is an
/// explicit user override and replaces both tiers without requiring language
/// evidence. `Some(empty vec)` disables removal, preserving the legacy
/// power-user setting. The master toggle takes precedence over both built-in
/// and custom lists.
///
/// # Arguments
/// * `text` - The raw transcription text to filter
/// * `language` - Evidence for the language of the transcription output
/// * `custom_filler_words` - Optional user-provided filler word list. `Some(vec)` overrides
///   language defaults; `Some(empty vec)` disables filtering; `None` uses language defaults.
/// * `enabled` - Whether filler-word removal is enabled
///
/// # Returns
/// The text with configured filler words removed
pub fn remove_filler_words(
    text: &str,
    language: &OutputLanguageEvidence,
    custom_filler_words: &Option<Vec<String>>,
    enabled: bool,
) -> String {
    if !enabled {
        return text.to_string();
    }

    // Build filler patterns from custom list or the built-in tiers
    let patterns: Vec<Regex> = match custom_filler_words {
        Some(words) => words
            .iter()
            .filter_map(|word| Regex::new(&format!(r"(?i)\b{}\b[,.]?", regex::escape(word))).ok())
            .collect(),
        None => UNIVERSAL_FILLER_WORDS
            .iter()
            .chain(
                language
                    .language()
                    .map(gated_filler_words_for_language)
                    .unwrap_or_default(),
            )
            .map(|word| Regex::new(&format!(r"(?i)\b{}\b[,.]?", regex::escape(word))).unwrap())
            .collect(),
    };

    // Remove filler words
    let mut filtered = text.to_string();
    for pattern in &patterns {
        filtered = remove_filler_matches(&filtered, pattern);
    }

    filtered
}

/// Applies non-filler transcription cleanup.
///
/// Kept separate from [`remove_filler_words`] so disabling filler deletion
/// does not also disable the existing repeated-word and whitespace cleanup.
pub fn normalize_transcription_output(text: &str) -> String {
    let mut normalized = collapse_stutters(text);

    // Clean up multiple spaces to single space
    normalized = MULTI_SPACE_PATTERN
        .replace_all(&normalized, " ")
        .to_string();

    // Trim leading/trailing whitespace
    normalized.trim().to_string()
}

/// MedASR's command markers may deliberately create leading/trailing paragraph
/// breaks. Preserve line boundaries for that model while retaining the same
/// stutter and horizontal-space cleanup used by the existing path.
pub fn normalize_transcription_output_preserving_linebreaks(text: &str) -> String {
    let normalized_lines = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized_lines
        .split_inclusive('\n')
        .map(|part| {
            let (line, newline) = part.strip_suffix('\n').map_or((part, ""), |line| (line, "\n"));
            let collapsed = collapse_stutters(line);
            // Own the Cow before trimming to avoid borrowing from a temporary
            // in Rust versions that enforce E0716 strictly.
            let spaced = MULTI_SPACE_PATTERN
                .replace_all(&collapsed, " ")
                .into_owned();
            let horizontal = spaced.trim_matches(|c| c == ' ' || c == '\t');
            format!("{horizontal}{newline}")
        })
        .collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercise the complete cleanup sequence with an explicitly selected
    /// language. Individual tests below predate the split between filler
    /// removal and non-filler normalization.
    fn filter_transcription_output(
        text: &str,
        language: &str,
        custom_filler_words: &Option<Vec<String>>,
    ) -> String {
        let language = OutputLanguageEvidence::UserSelected(language.to_string());
        let filtered = remove_filler_words(text, &language, custom_filler_words, true);
        normalize_transcription_output(&filtered)
    }

    #[test]
    fn incremental_normalization_preserves_boundary_newlines() {
        assert_eq!(normalize_transcription_output_preserving_linebreaks("A\n"), "A\n");
        assert_eq!(normalize_transcription_output_preserving_linebreaks("A\n\n"), "A\n\n");
        assert_eq!(normalize_transcription_output_preserving_linebreaks("\n[Findings]"), "\n[Findings]");
        assert_eq!(normalize_transcription_output_preserving_linebreaks("  A  \n  B  "), "A\nB");
    }

    #[test]
    fn test_apply_custom_words_exact_match() {
        let text = "hello world";
        let custom_words = vec!["Hello".to_string(), "World".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "Hello World");
    }

    #[test]
    fn test_apply_custom_words_fuzzy_match() {
        let text = "helo wrold";
        let custom_words = vec!["hello".to_string(), "world".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "hello world");
    }

    #[test]
    fn test_preserve_case_pattern() {
        assert_eq!(preserve_case_pattern("HELLO", "world"), "WORLD");
        assert_eq!(preserve_case_pattern("Hello", "world"), "World");
        assert_eq!(preserve_case_pattern("hello", "WORLD"), "WORLD");
    }

    #[test]
    fn test_extract_punctuation() {
        assert_eq!(extract_punctuation("hello"), ("", ""));
        assert_eq!(extract_punctuation("!hello?"), ("!", "?"));
        assert_eq!(extract_punctuation("...hello..."), ("...", "..."));
    }

    #[test]
    fn test_extract_punctuation_uses_unicode_boundaries() {
        assert_eq!(extract_punctuation("你好。"), ("", "。"));
        assert_eq!(extract_punctuation("「你好」"), ("「", "」"));
        assert_eq!(extract_punctuation("你好！"), ("", "！"));
    }

    #[test]
    fn test_empty_custom_words() {
        let text = "hello world";
        let custom_words = vec![];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "hello world");
    }

    #[test]
    fn test_filter_filler_words() {
        let text = "So uhm I was thinking uh about this";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "So I was thinking about this");
    }

    #[test]
    fn test_filter_filler_words_case_insensitive() {
        let text = "UHM this is UH a test";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "This is a test");
    }

    #[test]
    fn test_filter_filler_words_with_punctuation() {
        let text = "Well, uhm, I think, uh. that's right";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Well, I think, that's right");
    }

    #[test]
    fn test_filter_cleans_whitespace() {
        let text = "Hello    world   test";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Hello world test");
    }

    #[test]
    fn test_filter_trims() {
        let text = "  Hello world  ";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Hello world");
    }

    #[test]
    fn test_filter_combined() {
        let text = "  Uhm, so I was, uh, thinking about this  ";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "So I was, thinking about this");
    }

    #[test]
    fn test_filter_leading_filler_keeps_sentence_capital() {
        let result = filter_transcription_output("Um, so I think we should ship it.", "en", &None);
        assert_eq!(result, "So I think we should ship it.");

        let result = filter_transcription_output("That works. Um, let me check.", "en", &None);
        assert_eq!(result, "That works. Let me check.");

        // Mid-sentence there is no capital to hand over.
        let result = filter_transcription_output("He said, Um, not today.", "en", &None);
        assert_eq!(result, "He said, not today.");
    }

    #[test]
    fn test_filter_preserves_valid_text() {
        let text = "This is a completely normal sentence.";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "This is a completely normal sentence.");
    }

    #[test]
    fn test_filter_stutter_collapse() {
        let text = "w wh wh wh wh wh wh wh wh wh why";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "w wh why");
    }

    #[test]
    fn test_filter_stutter_short_words() {
        let text = "I I I I think so so so so";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "I think so");
    }

    #[test]
    fn test_filter_stutter_longer_words() {
        let text = "Check data doc doc doc doc documentation.";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Check data doc documentation.");
    }

    #[test]
    fn test_filter_stutter_mixed_case() {
        let text = "No NO no NO no";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "No");
    }

    #[test]
    fn test_filter_stutter_preserves_two_repetitions() {
        let text = "no no is fine";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "no no is fine");
    }

    #[test]
    fn test_filter_english_removes_um() {
        let text = "um I think um this is good";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "I think this is good");
    }

    #[test]
    fn test_filter_portuguese_preserves_um() {
        // "um" means "a/an" in Portuguese
        let text = "um gato bonito";
        let result = filter_transcription_output(text, "pt", &None);
        assert_eq!(result, "um gato bonito");
    }

    #[test]
    fn test_filter_spanish_preserves_ha() {
        // "ha" means "has" in Spanish
        let text = "ha sido un buen día";
        let result = filter_transcription_output(text, "es", &None);
        assert_eq!(result, "ha sido un buen día");
    }

    #[test]
    fn test_filter_language_code_with_region() {
        // "pt-BR" should normalize to "pt"
        let text = "um gato bonito";
        let result = filter_transcription_output(text, "pt-BR", &None);
        assert_eq!(result, "um gato bonito");
    }

    #[test]
    fn test_filter_custom_filler_words_override() {
        let custom = Some(vec!["okay".to_string(), "right".to_string()]);
        let text = "okay so I think right this works";
        let result = filter_transcription_output(text, "en", &custom);
        assert_eq!(result, "so I think this works");
    }

    #[test]
    fn test_filter_custom_filler_words_empty_disables() {
        let custom = Some(vec![]);
        let text = "So uhm I was thinking uh about this";
        let result = filter_transcription_output(text, "en", &custom);
        // No filler words removed since custom list is empty
        assert_eq!(result, "So uhm I was thinking uh about this");
    }

    #[test]
    fn test_filter_unknown_language_still_removes_universal_fillers() {
        let text = "uh I think uhm this works";
        let result = filter_transcription_output(text, "xx", &None);
        assert_eq!(result, "I think this works");
    }

    #[test]
    fn test_filter_unknown_language_does_not_remove_um() {
        let text = "um I think this works";
        let result = filter_transcription_output(text, "xx", &None);
        assert_eq!(result, "um I think this works");
    }

    #[test]
    fn test_filter_unknown_evidence_removes_universal_keeps_gated() {
        let filtered = remove_filler_words(
            "uhh bueno hmm creo que um ha llegado",
            &OutputLanguageEvidence::Unknown,
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&filtered),
            "bueno creo que um ha llegado"
        );

        let cyrillic = remove_filler_words(
            "хм я думаю ммм это работает",
            &OutputLanguageEvidence::Unknown,
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&cyrillic),
            "я думаю это работает"
        );
    }

    #[test]
    fn test_filter_german_gated_fillers_require_evidence() {
        let text = "äh ich glaube ähm das passt";

        let unknown = remove_filler_words(text, &OutputLanguageEvidence::Unknown, &None, true);
        assert_eq!(normalize_transcription_output(&unknown), text);

        let result = filter_transcription_output(text, "de", &None);
        assert_eq!(result, "ich glaube das passt");
    }

    #[test]
    fn test_filter_preserves_millimetre_unit() {
        // "mm" was removed from the filler lists because it eats units.
        let text = "the screw is 5 mm long";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "the screw is 5 mm long");
    }

    #[test]
    fn test_filter_detected_evidence_unlocks_gated_fillers() {
        let model = remove_filler_words(
            "um I think this works",
            &OutputLanguageEvidence::ModelDetected("en".to_string()),
            &None,
            true,
        );
        assert_eq!(normalize_transcription_output(&model), "I think this works");

        let text = remove_filler_words(
            "euh je pense que ça marche",
            &OutputLanguageEvidence::TextDetected("fr".to_string()),
            &None,
            true,
        );
        assert_eq!(
            normalize_transcription_output(&text),
            "je pense que ça marche"
        );
    }

    #[test]
    fn test_filter_master_toggle_disables_custom_and_builtin_removal() {
        let text = "um customword I think";
        let language = OutputLanguageEvidence::UserSelected("en".to_string());
        let custom = Some(vec!["customword".to_string()]);

        let result = remove_filler_words(text, &language, &custom, false);

        assert_eq!(result, text);
    }

    #[test]
    fn test_filter_custom_words_apply_without_language_evidence() {
        let custom = Some(vec!["customword".to_string()]);
        let text = "customword should be removed but um should remain";

        let filtered = remove_filler_words(text, &OutputLanguageEvidence::Unknown, &custom, true);
        let result = normalize_transcription_output(&filtered);

        assert_eq!(result, "should be removed but um should remain");
    }

    #[test]
    fn test_apply_custom_words_ngram_two_words() {
        let text = "il cui nome è Charge B, che permette";
        let custom_words = vec!["ChargeBee".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("ChargeBee,"), "unexpected result: {result}");
        assert!(!result.contains("Charge B"));
    }

    #[test]
    fn test_apply_custom_words_ngram_three_words() {
        let text = "use Chat G P T for this";
        let custom_words = vec!["ChatGPT".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("ChatGPT"));
    }

    #[test]
    fn test_apply_custom_words_prefers_longer_ngram() {
        let text = "Open AI GPT model";
        let custom_words = vec!["OpenAI".to_string(), "GPT".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "OpenAI GPT model");
    }

    #[test]
    fn test_apply_custom_words_ngram_preserves_case() {
        let text = "CHARGE B is great";
        let custom_words = vec!["ChargeBee".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("CHARGEBEE"));
    }

    #[test]
    fn test_apply_custom_words_ngram_with_spaces_in_custom() {
        // Custom word with space should also match against split words
        let text = "using Mac Book Pro";
        let custom_words = vec!["MacBook Pro".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "using MacBook Pro");
    }

    #[test]
    fn test_apply_custom_words_trailing_number_not_doubled() {
        // Verify that trailing non-alpha chars (like numbers) aren't double-counted
        // between build_ngram stripping them and extract_punctuation capturing them
        let text = "use GPT4 for this";
        let custom_words = vec!["GPT-4".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        // Should NOT produce "GPT-44" (double-counting the trailing 4)
        assert!(
            !result.contains("GPT-44"),
            "got double-counted result: {}",
            result
        );
    }

    #[test]
    fn test_apply_custom_words_matches_ampersand_word() {
        let text = "send it to RD for review";
        let custom_words = vec!["R&D".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.18);
        assert_eq!(result, "send it to R&D for review");
    }

    #[test]
    fn test_apply_custom_words_matches_spoken_ampersand_word() {
        let text = "send it to R and D for review";
        let custom_words = vec!["R&D".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.18);
        assert_eq!(result, "send it to R&D for review");
    }

    #[test]
    fn test_apply_custom_words_preserves_ampersand_word() {
        let text = "send it to R&D for review";
        let custom_words = vec!["R&D".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.18);
        assert_eq!(result, "send it to R&D for review");
    }

    #[test]
    fn ngram_matches_never_cross_a_line_break() {
        // A vocabulary entry must not eat the line break between two dictated
        // words (RD33-14).
        let text = "No lesion in the left\nupper lobe.";
        let custom_words = vec!["left upper lobe".to_string()];
        assert_eq!(
            apply_custom_words(text, &custom_words, 0.5),
            "No lesion in the left\nupper lobe."
        );
        // The same phrase on one line still corrects.
        assert_eq!(
            apply_custom_words("No lesion in the left upper lobe.", &custom_words, 0.5),
            "No lesion in the left upper lobe."
        );
    }

    #[test]
    fn test_apply_custom_words_handles_unicode_punctuation() {
        let text = "「RadDictatee。」";
        let custom_words = vec!["RadDictate".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "「RadDictate。」");
    }

    #[test]
    fn test_apply_custom_words_skips_cjk_fuzzy_matching() {
        let text = "你好。";
        let custom_words = vec!["你号".to_string()];
        let result = apply_custom_words(text, &custom_words, 1.0);
        assert_eq!(result, text);
    }

    // The corrections below use the default vocabulary threshold (0.18).

    #[test]
    fn short_abbreviations_are_only_matched_by_spelling() {
        // "cat", "cut" and "cot" share the Soundex code of "CT", so a phonetic
        // match would rewrite an ordinary word into an abbreviation.
        let custom_words = vec!["CT".to_string()];
        for text in [
            "Cat is seen near the lesion",
            "a cut is seen",
            "the cot is seen",
            "the cat scan",
        ] {
            assert_eq!(apply_custom_words(text, &custom_words, 0.18), text);
        }
        assert_eq!(apply_custom_words("the ct scan", &custom_words, 0.18), "the CT scan");
    }

    #[test]
    fn a_possessive_term_keeps_its_apostrophe() {
        let custom_words = vec!["Crohn's disease".to_string()];
        assert_eq!(apply_custom_words("Crohns disease is seen.", &custom_words, 0.18), "Crohn's disease is seen.");
        assert_eq!(apply_custom_words("the crohns disease pattern", &custom_words, 0.18), "the Crohn's disease pattern");
        assert_eq!(apply_custom_words("Crohn's disease is seen.", &custom_words, 0.18), "Crohn's disease is seen.");
    }

    #[test]
    fn vocabulary_correction_keeps_line_breaks_and_indentation() {
        let custom_words = vec!["Crohn's disease".to_string()];
        let text = "Findings:\n  crohns disease is seen.\n\n  Indented  line";
        assert_eq!(
            apply_custom_words(text, &custom_words, 0.18),
            "Findings:\n  Crohn's disease is seen.\n\n  Indented  line"
        );
    }

    #[test]
    fn vocabulary_terms_of_four_and_five_words_are_matched() {
        let four = vec!["left anterior descending artery".to_string()];
        assert_eq!(
            apply_custom_words("the left anterior descending arterie is diseased", &four, 0.18),
            "the left anterior descending artery is diseased"
        );
        let five = vec!["posterior inferior cerebellar artery aneurysm".to_string()];
        assert_eq!(
            apply_custom_words("a posterior inferior cerebellar artery aneurism is seen", &five, 0.18),
            "a posterior inferior cerebellar artery aneurysm is seen"
        );
    }

    #[test]
    fn vocabulary_correction_does_not_swallow_neighbouring_words() {
        let custom_words = vec!["left anterior descending artery".to_string()];
        for text in [
            "the left anterior descending artery is diseased",
            "a stent in left anterior descending artery and circumflex",
        ] {
            assert_eq!(apply_custom_words(text, &custom_words, 0.18), text);
        }
        // The term itself is still repaired where it starts; "the" is kept.
        assert_eq!(
            apply_custom_words("the left anterior descending arterie is diseased", &custom_words, 0.18),
            "the left anterior descending artery is diseased"
        );
    }

    #[test]
    fn phonetic_matching_needs_a_close_single_word() {
        let custom_words = vec!["Trabecular".to_string()];
        // Two edits in a ten-letter word share the Soundex code and pass.
        assert_eq!(
            apply_custom_words("the trabiculer pattern", &custom_words, 0.18),
            "the Trabecular pattern"
        );
        // Three edits are too far, whatever the Soundex code says.
        assert_eq!(
            apply_custom_words("the tribiculur pattern", &custom_words, 0.18),
            "the tribiculur pattern"
        );
        // A run of words is matched by spelling only. This one shares the
        // Soundex code of the term but lies past the threshold.
        let phrase = vec!["Tinel sign".to_string()];
        assert_eq!(
            apply_custom_words("a tynel sigm was present", &phrase, 0.18),
            "a tynel sigm was present"
        );
        assert_eq!(
            apply_custom_words("a tynel sign was present", &phrase, 0.18),
            "a Tinel sign was present"
        );
    }

    #[test]
    fn equally_close_vocabulary_terms_leave_the_word_alone() {
        // "adison" is one letter from both names; picking either would be a guess.
        let both = vec!["Addison".to_string(), "Edison".to_string()];
        assert_eq!(apply_custom_words("adison disease", &both, 0.18), "adison disease");

        let one = vec!["Addison".to_string()];
        assert_eq!(apply_custom_words("adison disease", &one, 0.18), "Addison disease");

        // An exact spelling is not a guess, even beside a near-identical entry.
        let similar = vec!["Tinel".to_string(), "Tinell".to_string()];
        assert_eq!(apply_custom_words("tinel sign", &similar, 0.18), "Tinel sign");
    }
}
