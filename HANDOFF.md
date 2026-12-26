# RadDictate — hand-off (updated 2026-12-24, source baseline v3.4.2)

Tauri 2 + Rust + React app, forked from RadDictate v0.9.10 (upstream is now v0.10.2).
Target: Windows 10/11, MedASR (GGUF via transcribe.cpp, **transcribe-cpp 0.6.0**), radiology dictation, Direct paste mode preferred.

> Status refresh (v3.4.2): everything in "Implemented" below is present in
> this source and covered by the Rust test suite (487+ tests, run on every
> change). The "pending" items listed further down are partly stale:
> SmartCapture (caret-aware insertion, X/Escape/hotkey close, opacity),
> the template manager/report generator, and the transcribe-cpp 0.4.0 →
> 0.6.0 upgrade are DONE; treat the remaining backlog below as candidates,
> not ground truth.

## Implemented

### Earlier rounds
- Branding: About page rewritten (developer bio), RadDictate credit removed (MIT `LICENSE` kept), teal theme, mic+ECG tray icons (`scripts/gen_tray_icons.py`), CI artifacts named `RadDictate`.
- Default transcribe accelerator = CPU (new installs only; existing installs keep their saved value).
- CI: test step puts `src-tauri\transcribe-libs` on `PATH` (fixes 0xc0000135) — `.github/workflows/build.yml`.
- Ordinals before "ventricle(s)" stay as words (`ORDINAL_SKIP_NEXT_WORDS`).
- Follow-focus insertion (`follow_focus_insertion`): text goes to the window active when ready; caret re-read for each new window.
- Caret context read lazily before the first insertion (not at mic start); reads 8 chars per the acceptance spec (decision C; was 24 until v3.4.2); handles NBSP/zero-width; abbreviations (e.g., vs.) don't end sentences (`analyze_caret_context`, `clipboard.rs`). SmartCapture sessions probe at recording start instead (the floating window holds focus, so the lazy probe cannot run).
- Smart leading space (`smart_leading_space`): no stray leading space; one space only after a word char / closing punctuation.
- Direct mode: single spoken new line = Shift+Enter (`direct_soft_line_break`); runs of 2+ = Enter each.
- SmartCapture: hotkey `smart_capture_toggle` (default Ctrl+M), closing inserts its edited text at the cursor, compact header, Copy button removed, drag fixed (`core:window:allow-start-dragging`).
- Spoken-command profiles: "Restore defaults" button.

### This round
- **Range rule**: "1 to 2 mm" -> "1-2 mm" (also "one to two mm", decimals, %, HU). Skipped after "from"/"between" and for non-listed units. Setting `medical_range_conversion_enabled` (default on). `convert_measurement_ranges`, `RANGE_UNITS` in `medical_dictation.rs`.
- **Capitalisation redesign**:
  - New first-letter mode **Leave to the application** (`leave_to_app`): first letter untouched so Word can capitalise while typing (Direct mode only; pasted text bypasses AutoCorrect).
  - Master switch OFF now means *no case changes at all* (previously forced lowercase after every new line).
  - **Protected terms** (`medical_protected_terms`, editable in Advanced): casing kept in every mode and restored when recognised in lowercase ("ct" -> "CT", "ct-guided" -> "CT-guided"). Replaces the hard-coded acronym list.
  - Log line per dictation: `First letter of dictation: mode=…, caret_sentence_start=…, uppercase=…` (use it to diagnose Ctrl+V vs Direct and Nandico).
- **`{end of dictation}` voice stop**: `{end of dictation}`, `{end dictation}` or `{stop dictation}` in MedASR text types the text before it, drops the rest, never types the marker, then toggles the recording off using the binding that started it. To use a plain spoken phrase, add a Spoken-commands rule: phrase `end dictation` -> replacement `{end of dictation}`.

## Pending (suggested order)
1. **Dependency bump** transcribe-cpp 0.4.0 -> 0.5.2, handy-recorder 0.1 -> 0.1.2, handy-keys 0.3.5 (TLS advisory CVE-2026-41677). Blocked offline: CI builds with `--locked`, so `Cargo.lock` must be regenerated (`cargo update -p transcribe-cpp -p handy-recorder -p handy-keys` locally and commit, or temporarily drop `--locked`). Re-check `build.rs` DLL staging and the CI test step afterwards.
2. **User-input hook** (fixes: space after pressing Enter mid-session): low-level keyboard/mouse hook that ignores injected events (LLKHF_INJECTED / LLMHF_INJECTED) and bumps an epoch counter; chunk decoder re-probes the caret when the epoch changed since the last insertion. Count key-downs and mouse clicks, not mouse moves.
3. **Upstream notices worth porting**: elevated-window detection (#2502, `utils.rs`/`notices.rs`) and silent-microphone notice (#2486, `sink.rs` `input_silent`); period-only transcript skip (#2434, write own guard).
4. **Settings backup**: single Export/Import file and automatic backup before upgrade. Today: portable settings live in `<exe folder>\Data\settings_store.json`; TSV exports are browser downloads (Windows Downloads folder). To move to a new version copy that file (and `Data\models`) with the app closed.
5. **SmartCapture caret-aware insertion** (bug: new dictations always append at the end): backend emits per-chunk events; the window inserts at the textarea caret and does spacing/capitalisation from the text around the caret (no probe needed); live preview kept separate; never overwrite edits.
6. **Per-app profiles** (e.g. Word = Leave to application, PACS = Smart), keyed by window title/process.
7. **v2 features from the AHK app / Android app**: template manager + macros; fuzzy template search inside SmartCapture; "Generate report" sending dictation + template (+ matched snippets) to an API; separate provider/model per role (STT, polish, report); few-shot Tier 1 (deterministic trigger scoring, see `FewShotEngine.kt`); RAG Tier 2 (Gemini embeddings, cosine, min score 0.25, max 2 refs). PACS bridge / web-chat path is dropped; API only.
8. **Branding clean-up**: bundle id `com.pais.handy.radiology` (author's name + "handy"), delete `sponsor-images/`, rename `handy` binary/crate/log names (changing the bundle id moves the data folder).
9. Optional: capital/small start hotkeys; lower-case the next existing word when inserting before a sentence (needs a forward probe).

## Open bugs / hypotheses
- **Ctrl+V capitalisation stays capital**: cause unknown; read the new "First letter" log line in both paste modes.
- **Nandico PACS always lowercase**: try Paste method = Clipboard once; if capitals appear the cause is Direct typing in that app, not caret logic. Also check the log line.
- **Gmail: mic turns off in empty reply/chat box**: cause not found. Test by setting first-letter mode to Uppercase and turning off "preserve line break" and "smart space" (disables the caret probe); if it persists, send the log (Settings > About > Log directory).
- **Blank space after Enter** (inconsistent): explained by pending item 2 (state doesn't know you pressed Enter between chunks).
- **Omi Med STT GGUF will not load**: its GGUFs need a patched parakeet.cpp runtime (`parakeet-cpp-omi-adapter.patch`); stock transcribe.cpp rejects them (status 4). Not planned.

## Test checklist after CI is green
1. Dictate in Word (Direct): start after a full stop + Enter; mid-sentence; after pressing Enter between pauses.
2. Same in a browser PACS editor and Gmail reply.
3. Start the mic in a DICOM viewer, click into Word, dictate; then switch to the PACS editor in the same session.
4. "few 1 to 2 mm nonobstructive calculi" -> "few 1-2 mm …"; "from 5 to 8 mm" unchanged.
5. Say "… end of dictation" (via the `{end of dictation}` token or a spoken-command rule): text before it appears, mic turns off, marker not typed.
6. Protected terms: "ct" -> "CT" at sentence start and mid-sentence with first-letter mode Lowercase.
7. Ctrl+M opens SmartCapture; edit; Ctrl+M/Esc/X inserts at the cursor.

## Prompt to resume in a new chat
> I'm continuing RadDictate (Tauri/Rust/React fork of RadDictate 0.9.10, Windows, MedASR, Direct paste). Read `HANDOFF.md` in the attached repo zip first. CI is the only compiler, so keep changes small and add Rust unit tests. Start with pending item 1 (dependency bump + regenerate Cargo.lock), then item 2 (user-input hook). The PACS bridge/web-chat path is dropped; API only. Do not code unless I ask in that message.
