# Prompt: bring RadDictate's features and cloud STT providers into the RadDictate Radiology fork

Give the agent this file **plus** the current RadDictate source and these RadDictate files:
`dictate.py`, `Settings.py`, `dictate.ahk`, `config.json` (remove the API keys from config.json first).

```
ROLE
You are extending a Windows build of RadDictate (Rust/Tauri + React/TypeScript) that already has a local MedASR
pipeline (src-tauri/src/medical_dictation.rs, pause-based continuous dictation in managers/transcription/
chunked.rs, marker rules, phrase replacements). Goal: make this app replace a Python/AutoHotkey tool called
RadDictate, and add optional CLOUD speech-to-text providers next to the local MedASR engine.

HARD RULES
- With engine = local MedASR the behaviour must stay identical to today. Add golden tests before refactoring.
- CI must pass: `cargo check --locked`, `cargo test --lib --locked`, `tsc`. Never claim a test passed that you
  did not run; say what you could not run.
- Dictated text, audio, API keys and HTTP headers must never be logged or shown in error toasts.
- Dictation contains patient information. Cloud use is opt-in per profile, with a first-use warning, and a
  master "offline only" switch that disables every cloud call.
- Work in small phases (below). One phase = one change set + tests + CHANGELOG entry.

PHASE 0 - prerequisites (from the v3 test report)
Fix: (R1) segment/level regex must not match inside words or numbers ("level tenderness", "segment 100 mm",
"level 3.5 cm"); (R2) collapse double space before a spoken hyphen at a chunk end; (R3) "T two" -> "T2";
(R4) "one or two nodules" consistent. Add an insert-target lock: insert only into the window that was active
when recording started, otherwise hold the text (see Phase 4).

PHASE 1 - engine abstraction + generic cloud STT
- Introduce `trait SttEngine { fn transcribe(&self, pcm16k_mono: &[f32], opts: &SttOptions) -> Result<SttResult>; }`
  with `LocalEngine` (existing transcribe-rs path) and `CloudEngine`. The chunked decoder and the batch path
  must call the selected engine per chunk; pause chunking, trimming and incremental insertion stay unchanged.
- New module `src-tauri/src/cloud_stt/`. In-memory WAV encoder (16 kHz, mono, PCM16). reqwest multipart,
  connect timeout 3 s, total 30 s, retry 429/5xx with backoff honouring Retry-After, cancellable.
- STT PROFILES (settings): id, label, provider, base_url, model, language, auth header name/prefix,
  extra form fields (key/value), timeout, vocabulary mode (see below), enabled, `allow_cloud` consent flag.
  One ACTIVE profile plus an ordered FALLBACK CHAIN (e.g. Groq -> local MedASR on timeout/429/5xx/offline).
  Port RadDictate's `_activate_whisper_fallback` behaviour: on HTTP 429 use the fallback model for 60 s.
- Secrets: store API keys in Windows Credential Manager (keyring crate), never in settings_store.json;
  exports/backups exclude keys. Reject non-HTTPS URLs except localhost.
- Generic provider "OpenAI-compatible": POST {base_url}{path} (default /audio/transcriptions), multipart
  `file`, `model`, optional `prompt`, `language`, `response_format=json`, `temperature=0`; reads `text`.

PHASE 2 - named providers (verified against provider docs, Oct 2026)
- Groq: POST https://api.groq.com/openai/v1/audio/transcriptions, Authorization: Bearer; models
  whisper-large-v3 and whisper-large-v3-turbo; fields as RadDictate's `_post_whisper_payload` (file, model,
  prompt, response_format=json, temperature=0). Keep the 429 turbo fallback.
- Mistral Voxtral: POST https://api.mistral.ai/v1/audio/transcriptions, Bearer; model `voxtral-mini-latest`;
  optional `language`; `context_bias` = up to 100 words/phrases (check the docs for the exact multipart
  encoding of multiple values and cover it with a test).
- ElevenLabs Scribe: POST https://api.elevenlabs.io/v1/speech-to-text, header `xi-api-key`, multipart `file` +
  `model_id` = `scribe_v2` or `scribe_v2_medical` (batch models). Optional `keyterms` (batch: up to 1000
  terms, 50 chars each, extra cost), language, no-verbatim mode. Use the BATCH endpoint per pause chunk;
  do not use the realtime WebSocket model. Response field `text`. Expose a "zero retention" reminder in the UI.
- Omi Health: model id `omi-health/omi-med-stt-v1`. Do NOT hard-code an endpoint: ship it as a preset of the
  generic OpenAI-compatible profile with editable base URL, path, auth header and model, and require the user
  to paste the values from their Omi Health console (it is also offered through Telnyx's REST STT API).
- "Custom": any OpenAI-compatible server (LocalAI, faster-whisper-server, vLLM, Telnyx, self-hosted).
- Each provider declares capabilities: supports_prompt, supports_keyterms(max), supports_language,
  max_audio_seconds, returns_punctuation. The UI hides unsupported options.
- Tests: mock HTTP server (wiremock/httpmock) asserting exact multipart field names, headers, error mapping
  (401, 422, 429, 5xx, timeout), fallback chain, key never present in logs.

PHASE 3 - dictation profiles, vocabulary biasing, text pipeline for cloud engines
- RadDictate "Initial Prompts" (General, Brain, Chest, Abdomen, MSK, user-defined) become DICTATION PROFILES:
  name, engine profile, prompt text / term list, optional hotkey (defaults Ctrl+Alt+G/B/C/A/M), shown in the
  overlay. One shared "Medical terms" list feeds: Whisper-style `prompt`, Voxtral `context_bias`, ElevenLabs
  `keyterms`, and RadDictate's Custom Words. MedASR ignores prompts (use custom words + phrase replacements).
- Pipeline: refactor `process_medasr_text` into `process_medical_text(engine_kind, ...)` with two command
  modes. TOKEN mode (MedASR `{full stop}` markers, unchanged) and PLAIN-WORD mode for cloud engines that
  write normal punctuation: convert spoken "full stop", "new line", "new paragraph", "comma", "question mark"
  etc. (port RadDictate `clean_radiology_text`). Words that are also anatomy or ordinary English
  ("colon", "period", "dash", "slash", "bracket") are OFF by default in plain-word mode and enabled per word
  in settings, because "sigmoid colon" must never become "sigmoid :". Keep the same later stages
  (replacements, numbers, Roman numerals, capitalisation, final-period handling).
- Import RadDictate `vocabulary` into phrase replacements (button + preview), keep longest-first matching.

PHASE 4 - MicroEditor, target lock, hotkeys
- MicroEditor: an always-on-top Tauri window with a text area that keeps keyboard focus while dictating,
  transparency slider, open/close hotkey (default Ctrl+Shift+M, user-editable with key capture), accumulates
  dictations without using the clipboard (internal event), Copy all / Paste to active app / Clear / Undo last,
  autosave to disk, "fallback to MicroEditor when no valid target window" (RadDictate `FallbackOn`).
- Insert target modes: at cursor / MicroEditor / auto (MicroEditor when the active program is in a list, e.g.
  the DICOM viewer). Hold text instead of pasting into the wrong window.
- Hotkeys from RadDictate: dictation toggle (Ctrl+Numpad0), AI polish toggle (Ctrl+Numpad1), send to AI
  (Ctrl+Numpad2), continuous mode (Ctrl+Numpad3), MicroEditor (Ctrl+Shift+M), force-capital modifier
  (hold Shift/Alt while starting). All editable via RadDictate's existing shortcut capture UI.

PHASE 5 - macros, templates, snippets
- Macros: trigger phrase -> text, with dynamic placeholders ([Value], [Side], [] ...) that open a small form
  before inserting (port `process_dynamic_macro` and `show_macro_popup`); matching is case-insensitive and
  tolerant of trailing punctuation.
- Templates: folder of .docx/.doc/.txt/.html/.rtf; browse window, voice command "show templates" / "open
  template <name>" with fuzzy match (port `check_and_open_template`, `read_template_doc`); save a report back to
  .docx keeping formatting (`save_report_docx`).
- Snippets: system / pathology / keywords / findings / impression records; retrieve the top 2 by keyword overlap
  (`retrieve_snippets`).

PHASE 6 - AI features
- AI polish and Report Builder use RadDictate's existing post-process provider system. Add provider presets that
  RadDictate had (Groq, OpenRouter, Gemini, a custom OpenAI-compatible URL), a "refresh models" action
  (port `fetch_latest_models` filters), strip <think>...</think> output, honour separate "Builder rules" and
  "Polish rules" instruction texts.
- Report Builder window: pick a template, paste/dictate findings, merge snippets, call the LLM, show the
  result for editing, save to .docx.
- AI Usage page: per call provider, model, token counts, estimated cost, timestamp - never content.
- Do NOT port the old browser "bridge" server and the DeepSeek handoff; offer a generic "Send to external AI"
  that copies text and opens a configurable URL.

PHASE 7 - import + migration
- "Import RadDictate settings" wizard reading config.json: vocabulary, macros, prompts/hotkeys, snippets,
  widget label, polish settings. Show a preview; never import API keys without explicit confirmation.
- Settings schema migration with defaults so existing installs keep working; i18n keys for every new string
  (en first, keep key parity with other locales).

ACCEPTANCE (examples)
- Cloud engine, continuous mode: three pause chunks reach Word as correct text with no space before
  punctuation, correct line breaks, capitalisation across chunks.
- Switching the active profile changes engine without restart; killing the network triggers the fallback chain
  to local MedASR and shows a non-blocking notice.
- "sigmoid colon" is never altered in plain-word mode with default settings.
- No key, text or audio appears in logs; keys absent from exported settings.
- Local MedASR golden tests still produce byte-identical output.

DELIVERABLES per phase: changed files, tests, CHANGELOG, and a manual Windows test list (Word, DICOM-viewer
target lock, offline fallback, key-capture hotkeys).
```

## Notes for you (not part of the prompt)
- **Omi Health:** I could confirm the model name (`omi-health/omi-med-stt-v1`) but not Omi Health's own REST endpoint, so the prompt makes it a configurable preset. Copy the base URL and header format from your Omi console. In your own test it was less accurate than MedASR, so treat it as optional.
- **ElevenLabs:** `scribe_v2_medical` is a real batch model (released September 2026). Keyterms cost extra.
- **Privacy:** cloud STT sends audio containing patient information to a third party. Check your institution's rules and each vendor's retention options before enabling it.
- Run the phases in order. Ask the agent to build and show you `cargo check` and `cargo test` output after Phase 0 and Phase 1 before continuing.
