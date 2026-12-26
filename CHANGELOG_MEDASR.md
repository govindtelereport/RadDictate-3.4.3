# RadDictate product milestone — 2026-11-01

## User-facing identity and interface

- Set the Tauri product name, main-window title, About panel, sidebar wordmark, SmartCapture title, and Windows x64 workflow title to **RadDictate by Dr Govind Indani**.
- Retained the upstream RadDictate Rust package/binary identifiers, bundle identifier, updater settings, portable-mode marker, and model catalogue paths to avoid breaking existing data and compatibility. The tray icon artwork and some internal diagnostics still use upstream RadDictate assets/names.
- Added the RadDictate wordmark to the sidebar and clearer About attribution to the upstream RadDictate project.

## Dictation and medical text

- Added a first-character mode selector: Smart, Always uppercase, or Always lowercase. The medical capitalisation master switch OFF forces the initial ordinary word to lowercase and disables sentence/new-line auto-capitalisation.
- Smart mode uses a best-effort Windows caret-context probe before showing the recording overlay; explicit spoken line breaks and sentence punctuation within the transcript take precedence. On non-Windows or unsupported clipboard/editor contexts it safely falls back to sentence-start uppercase.
- Removed the special `Rest of the` capitalization rewrite. Normal sentence capitalization still applies; there is no special phrase rule.
- Kept the constrained number grammar and added/retained ordinal and contextual Roman-numeral rules for `segment(s)`, `level(s)`, and `type(s)`. The code protects `A few`, line boundaries, decimal values, numeric IDs, and digit-led ordinals.
- Added editable plain-spoken command profiles for MedASR, Whisper, Parakeet, Voxtral, ElevenLabs, Omi and Custom. Profile selection can follow the active model/provider automatically; the user can also choose which profile to edit while automatic matching remains enabled.
- The custom vocabulary list now supports add, edit, save, cancel, and remove. Provider adapters pass vocabulary using their provider-specific request fields where supported.

## SmartCapture

- Added a floating, resizable, always-on-top SmartCapture window with adjustable opacity, live transcript preview for local streaming/chunked models, a final transcript update, manual edits, copy, and clear.
- SmartCapture is optional and defaults OFF. It prevents auto-paste into the PACS/report window; use its Copy action to transfer the reviewed transcript. For cloud STT, text appears after the batch upload finishes, not during recording.

## Optional cloud speech-to-text

- Added native-backend batch adapters for Groq Whisper Large v3, Mistral Voxtral, ElevenLabs Scribe v2 Medical, Omi Medical, and a configurable custom multipart endpoint.
- Provider selection, model, endpoint, API key header/prefix, language, request fields, response text path, and vocabulary field are configurable in Advanced Settings.
- API keys are kept in the native settings store and are redacted from frontend settings responses. They are **not encrypted at rest** in the settings file. Audio is sent to the selected provider when cloud STT is enabled; review the provider's terms, retention, residency, and applicable PHI requirements before use.
- Omi asynchronous 202 responses are polled and the result-deletion endpoint is requested after retrieval. Cloud mode is batch (not streaming); local models remain unchanged when the switch is OFF.

## Verification boundaries

- Python reference-model regression checks: **36/36 passed** (15 baseline, 11 residual, 10 latest bug-hunt cases). These exercise a Python reference model, not Rust binaries.
- TypeScript/TSX syntax transpilation, locale JSON parsing/key parity, `Cargo.toml` parsing, and GitHub workflow YAML parsing were checked.
- Full frontend type-check/build and Rust `cargo check`/`cargo test` were not run here because project dependencies and the Rust toolchain are not installed in this environment. Windows WebView2/Tauri packaging, microphone capture, Word/PACS insertion, clipboard/caret probing, and actual provider requests still require CI and Windows testing.
- Do not use clinically until the Windows CI workflow passes, the generated app is tested in Word/PACS using fictional content, and reports are manually reviewed.

---

# MedASR source fixes after Claude review

## Correctness and regression fixes

- Replaced permissive number-word summing with a bounded cardinal/decimal grammar. Unrelated sequences such as `three and four`, `two three`, `twenty twenty`, and the phrase `point of tenderness` are not fabricated into new values; valid forms such as `one hundred and twenty`, `twenty five`, and `two point five` convert.
- Kept `Rest of the` capitalization consistent, retained its separating whitespace, preserved all-uppercase acronyms such as CT/MRI/CNS, and preserved capitalization state across decoded chunks.
- Prevented capitalization logic from changing characters inside digit-led tokens such as `1st`, `2nd`, and `3x2`.
- Restricted segment/level suffix letters to uppercase A/B/C in the source text, added digit and range support, and protected the ambiguous lowercase phrase `level two a few nodes`.
- Removed per-chunk trailing spaces from incremental paste. The chunker inserts a separator only between compatible word-like chunk boundaries and applies the configured trailing space once when the recording ends.
- Normalized duplicate horizontal spacing around the spoken hyphen marker without changing unspaced compounds such as `two-third`.
- Fixed the `Cow` temporary lifetime in linebreak-preserving text normalization and the likely borrowed-string lifetime issue in numeric Roman-numeral conversion.
- Restored the legacy whole-transcript marker-test expectations while keeping boundary-newline preservation in MedASR's incremental marker path.
- Switched MedASR pause-based capture to bypass the duplicate capture-time VAD; its chunker owns pause scoring and requires the original audio including silence.
- Set the default pause threshold to 1,000 ms and kept minimum speech/max segment durations configurable and persisted.

## Build-gate changes

The Windows x64 workflow now runs the frontend TypeScript/Vite build, `cargo check --locked`, and `cargo test --lib --locked` before the final Tauri build. A failing check stops the workflow.

## Verification status

Frontend TypeScript/TSX syntax transpilation, locale JSON parsing/key parity, workflow YAML parsing, and static settings/command wiring checks passed in the current environment. Full type-checking and Rust/Windows compilation were not run because this environment has no project `node_modules`, Cargo, or Rust compiler. Source-level Rust regression tests are included but not executed here. Target-window locking, Windows look-ahead decapitalization, capitalization reset on window changes/idle timeout, and live Word/microphone tests remain outside this patch and must be addressed/tested separately before clinical use.


## Residual test-report fixes (2026-10-21)

- Fixed segment/level partial-token conversion by checking the character after each regex match; letters/digits/underscore and decimal points followed by a digit now reject the conversion.
- Normalized duplicate horizontal spaces before a trailing spoken hyphen, including when `{hyphen}` is the final marker in a pause chunk.
- Added `T one`/`T two` normalization to `T1`/`T2`.
- Preserved `one or two` and `one to two` as ranges instead of converting only one side.
- Removed the synthetic leading newline before the first heading in a new report; a heading after existing report text still begins on a new line.
- Added a Windows MedASR insertion target lock. The foreground HWND is captured before the recording overlay appears. Paste is checked again on the UI thread; when the target loses focus, text is buffered rather than inserted into the newly focused application. The normal non-MedASR path and non-Windows insertion behavior are unchanged.
- Updated the pure-Python reference pipeline and regression cases. Group 1: 15/15; group 2: 11/11 passed. These are reference simulations, not executed Rust tests.


## Latest bug-hunt report fixes (2026-10-21)

- Replaced the unstable `str::as_str` call on `&str` with a stable direct comparison (`word == token`), removing the confirmed E0658 stable-Rust compile blocker.
- Changed anatomical suffix spacing to horizontal whitespace only, preventing a spoken newline from being consumed as an A/B/C level suffix.
- Made the “A few nodes” article protection case-insensitive so both `a few` and `A few` remain prose rather than becoming a level suffix.
- Added a persisted “Always capitalize ‘Rest of the’” setting (enabled by default); in sentence-start-only mode, newline is correctly treated as a start boundary.
- Removed hardcoded UI labels identified by `i18next/no-literal-string` in marker rules, phrase replacements and the progress bar, and added matching keys to all locale files.
- Made dictated-text log redaction unconditional in debug and release builds.
- Expanded first-heading cleanup to skip multiple initial blank lines only when the first nonblank line is a recognized heading.
- Added focused reference cases for newline boundaries, uppercase article disambiguation, duplicated periods/dashes, and the stable-Rust comparison.
- Added frontend lint to the Windows x64 build gate. The lint command is wired into CI but could not be run locally because Bun and installed project dependencies are absent.

### Known limitation

The text inserted incrementally into the target document is accumulated with chunk-carried MedASR state. The final transcription/history/clipboard path may re-process the joined raw transcript from a fresh state. A phrase split across a pause (for example, `three` then `point five`) can therefore appear differently in the inserted document than in copied/history text. This needs a state/commit-model change; it is not claimed fixed in this patch.

## 2026-11-01 — Independent verification report fix set

Applied D1-D8 from the RadDictate 0.9.9 Source Verification and Debugging Report:

- Updated `Cargo.lock` for the `reqwest` multipart dependency chain (`mime_guess 2.0.5`, `unicase 2.10.0`).
- Removed duplicate `preserve_leading_capital`; exposed the legacy marker normalizer to crate sibling modules; supplied `None` for saved-history reprocessing where there is no live caret.
- Exempted the untranslated RadDictate product/creator brand literals from the translation-literal lint.
- Protected `{...}` marker tokens and `[...]` spans from spoken-command profile substitutions, preserving the original marker-normalization order.
- Lowercased the first token following a spoken newline when medical capitalization is disabled.
- Limited ElevenLabs Scribe keyterms to 100 per request.

This section supersedes any earlier implementation notes that suggested the special `Rest of the` capitalization rule should be enabled: the user explicitly does not require that rule, and no such special rewrite is applied by the current processing pipeline. The deprecated setting field remains only for settings-file compatibility.

The current environment re-ran the Python reference tests (36/36), TypeScript/TSX syntax parsing (160 files, zero diagnostics), TOML/lock dependency-reference checks, source assertions, and workflow YAML parsing. It did not run Rust compilation/tests, ESLint, a full frontend build, or Windows packaging; see `VERIFICATION_FIXES_2026-11-01.md`.

## 2026-11-03 — RadDictate 0.9.10 Phase 1 stability pass

- Fixed SmartCapture dismissal/visibility state: X/Escape and setting toggle dismiss; final transcript delivery no longer re-shows a user-dismissed window; buffered MedASR chunks resume target insertion on dismiss.
- Added configurable preservation of selected line terminators when replacing a line, sharing one clipboard probe with the caret-context read.
- Hardened the Windows caret probe (8-character selection, 150 ms clipboard polling, unconditional collapse after the temporary copy sequence).
- Normalized LF to CRLF for Windows clipboard writes, including delayed-render reliable paste.
- Added a separate normalized live-preview field for MedASR marker/number conversion; raw fields remain unchanged.
- History now stores the final processed transcript; clipboard fallback notification remains visible when target focus is lost.
- Updated the SmartCapture editor to a white/translucent, thin-bezel light surface and replaced Windows app/tile icons with the selected RadDictate mark.
- Added P0 test notes and a GLM 5.3 Max independent review prompt. No model/catalog/download changes; Augnito-style voice actions remain a separate follow-up.

## 2026-12-04 — About, tray icons and ordinal skip list

- About page: removed the upstream-project link and credit line; added an "About Developer" section with the developer bio and feedback address. The unused `sourceCode` and `productIdentity.credit` strings were removed from all locales.
- Tray icons replaced with a microphone + ECG set (`scripts/gen_tray_icons.py` regenerates them). `handy.png` is now `tray_colored.png`; the unused `handy_warning.png` was deleted. Unused `HandyHand`/`HandyTextLogo` components removed.
- Ordinals followed by `ventricle`/`ventricles` stay spelled out ("third ventricle"). The skip list is `ORDINAL_SKIP_NEXT_WORDS` in `medical_dictation.rs`; a Rust unit test was added.
- Not compiled or run in the editing environment (no Rust/Bun toolchain): run CI before use.
- The MIT `LICENSE` file is kept in the repository; internal identifiers (crate name, bundle id) are unchanged.

## 2026-12-04 — CI: lib tests could not start (0xc0000135)

- `cargo test --lib` compiled but the test exe exited with STATUS_DLL_NOT_FOUND: it links transcribe-cpp/ggml dynamically, and `build.rs` stages those DLLs in `src-tauri/transcribe-libs/`, not beside the test exe. The Windows test step in `.github/workflows/build.yml` now puts that folder on `PATH`, lists the DLLs, and runs the tests with `--nocapture`.

## 2026-12-05 — Follow-focus insertion, caret context, SmartCapture hotkey

- **Follow focus** (`follow_focus_insertion`, default on): text goes to whichever window is active when it is ready. Starting the mic in a DICOM viewer, then clicking into Word or a PACS editor, now works, and switching apps mid-session no longer holds or accumulates text. Each new window gets a fresh caret read and fresh capitalisation/spacing state.
- **Caret context is read lazily**, right before the first text is typed, instead of when the mic starts (no keys are sent to the viewer). The probe now reads about 24 characters (2-3 words), treats no-break and zero-width characters correctly (a likely cause of lowercase starts in browser editors), and ignores abbreviations such as "e.g." and "vs.".
- **Spacing:** nothing is typed before the first word except one space after a word character or closing punctuation (`smart_leading_space`).
- **New line** in Direct mode is typed as Shift+Enter (`direct_soft_line_break`, default on); runs of two or more breaks still press Enter. Each break is an explicit key press.
- **SmartCapture:** new hotkey `smart_capture_toggle` (default Ctrl+M) opens it at any time; closing it (hotkey, Esc, X) inserts its edited text at the cursor. Copy button removed, header made compact, window dragging fixed (`core:window:allow-start-dragging`).
- Spoken-command profile editor: added Restore defaults.
- Default transcribe accelerator is now CPU (existing installs keep their saved choice).
- Theme changed to teal; CI artifacts are named RadDictate.
- Not compiled in the editing environment; run CI before use.

## 2026-12-05 (b) — Ranges, capitalisation modes, protected terms, voice stop
- Range rule "1 to 2 mm" -> "1-2 mm" (`medical_range_conversion_enabled`).
- First-letter mode "Leave to the application"; master capitalisation OFF now changes no casing; editable protected terms list; per-dictation log line.
- `{end of dictation}` / `{end dictation}` / `{stop dictation}` stops the recording; never typed.
- See HANDOFF.md for pending work. Not compiled in the editing environment.

## 2026-12-06 — CI lint fix and cheaper CI
- Removed an ESLint directive for a rule this project does not define (it failed the lint step) and an unused file-level disable.
- CI: Rust cache now saves even when a later step fails (`cache-on-failure`), and the redundant `cargo check` step was removed (the test step compiles the same code).

## 2026-12-06 (b) — Test compile fix
- Fixed a borrow error (E0716) in the `end_of_dictation_marker_becomes_a_stop_sentinel_that_is_never_text` test. All application code compiled in the test profile; the Rust cache was saved on that failed run.
