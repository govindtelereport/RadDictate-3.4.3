<!-- HISTORICAL (v3.4.2): this is the 0.9.10 Phase 1 acceptance brief, kept
     as a record of that review. It is NOT the manifest for the current
     archive (RadDictate-v3.4.2, app version 3.4.2). Items marked pending in
     the 0.9.10 changelog below were implemented in later rounds. -->

# GLM 5.3 Max — Independent review request for RadDictate 0.9.10 Phase 1

You are reviewing a modified Rust/Tauri 2 + React/TypeScript Windows desktop application. Perform an independent source audit and run real build/tests wherever your environment supports them. Do not assume the changelog or the prior agent's claims are correct.

## Exact baseline and target

- Product: RadDictate by Dr Govind Indani.
- Target archive: `RadDictate-0.9.10-Phase1-Source.zip` (the ZIP containing this prompt).
- Baseline: the D3-corrected `RadDictate-0.9.9-CI-Fixes-PATCHED-actions-brace.zip`, not upstream RadDictate 0.9.8.
- Existing architecture: Tauri 2 + React 18/TypeScript + Rust; local MedASR; Windows x64; Silero VAD/pause chunking; incremental paste at the foreground target caret.
- Preserve updater/product identity, crate/package identifiers, licences, model catalog, model files and model download URLs.

## Main task

Audit the P0 bug fixes described below. Look for compile errors, borrow/lifetime errors, Tauri permission/capability errors, incorrect concurrency/session logic, target-window focus races, incorrect event payloads, tests that do not actually test the behavior, and regressions to non-MedASR paths.

## Required bug acceptance

1. **SmartCapture close:** X and Escape hide immediately; toggling the setting off hides a visible window; a window dismissed during dictation must not reappear at stop. If dismissed while recording, completed/pending dictation must resume insertion into the original target or be safely copied to clipboard if target focus is lost. No duplicate paste.
2. **Selected line terminator:** with `preserve_line_break_when_replacing_selected_text` ON, detect selected text ending in LF/CRLF and retain one terminal line break when replacing it. Ensure the line break survives paste failure/held queue, SmartCapture dismissal just before stop, and clipboard fallback. Confirm no duplicate newline when dictated text already ends in one. Review the known false-positive risk for editors that copy the current line when Ctrl+C is sent without a selection.
3. **Caret probe:** no leftover Shift+Left selection. The implementation should use an 8-character context probe, poll clipboard sequence up to 150 ms, and collapse the temporary selection unconditionally immediately after the copy sequence was sent. Review document-start Right-arrow drift and all early-error/focus-loss paths. The clipboard and its formats must be restored.
4. **Trailing newline:** Windows clipboard writes—including the delayed-render reliable-paste implementation—must convert LF to CRLF idempotently. A final held-tail/focus-loss clipboard fallback should emit `transcription-copied-to-clipboard` and must not inject text into a newly foregrounded window.
5. **Live preview:** normalized `display` is used by both RecordingOverlay and SmartCapture; raw transcript payloads remain available for internal/final processing. Verify `{new line}` / `{full stop}` render as actual line breaks/punctuation while recording.
6. **History:** save `processed.final_text`, not raw MedASR markers.
7. **Capabilities:** SmartCapture window permissions are valid for the Tauri version in use; `desktop.json` has only one `autostart:default` entry.
8. **UI:** SmartCapture uses a light/white translucent surface, thin bezel, readable dark text, working opacity slider, X and Escape dismissal.
9. **Branding:** Windows x64 icon/tiles are RadDictate; macOS/iOS assets are intentionally unchanged. Do not alter identifiers/updater identity.

## Commands to run

From project root:

```bash
bun install
bun run lint
bun run build
bun run check:translations
python test-tools/medical_pipeline_reference.py
```

Rust:

```bash
cd src-tauri
cargo check --locked
cargo test --lib --locked
```

Windows x64 cross/target check and Tauri packaging should be tested on the actual GitHub Actions Windows runner. If you only have Linux, distinguish host tests, Windows-target type-check and Windows packaging; do not imply one is equivalent to another.

## Important review points

- Read `src-tauri/src/clipboard.rs`, `src-tauri/src/managers/transcription/chunked.rs`, `src-tauri/src/actions.rs`, `src-tauri/src/smart_capture.rs`, `src-tauri/src/paste_tx/windows.rs`, `src-tauri/src/managers/transcription.rs`, `src-tauri/src/settings.rs`, `src-tauri/src/lib.rs`, `src/smartcapture/SmartCapture.tsx`, `src/overlay/RecordingOverlay.tsx`, `src/bindings.ts` and `src/stores/settingsStore.ts`.
- Specifically inspect the branch that queues chunks while SmartCapture is visible and the transition after `smart_capture_dismiss`.
- Inspect that the line-break flag is applied exactly once whether the first paste succeeds, is held, is buffered by SmartCapture, or is flushed at stop.
- Inspect `last_inserted_char` after adding the preserved newline. It must be `\n`/`\r` so the following chunk does not get a leading space.
- Check whether `StreamTextEvent.display` serialization matches the frontend TypeScript contract.
- Confirm every Tauri command is registered and the capability permissions exist.
- Check Cargo.lock root package version is consistent with package/Cargo/Tauri version 0.9.10 and the reqwest multipart dependencies are locked.
- Do not change model downloads/catalogs or implement the separate voice-command feature addendum in this bug-fix pass.

## Required output

Report:
1. Exact commands run and full pass/fail counts.
2. Each confirmed defect with file/line, root cause and minimal patch.
3. New defects discovered, ranked by severity.
4. Whether the exact ZIP passes lint, TypeScript build, Rust check, Rust tests, Windows target check and packaging (state unavailable checks honestly).
5. If code changes are needed, deliver a minimal patch/diff against this archive and explain how to apply it without replacing `.git`.

Do not just produce a checklist based on text searches. Parse/compile the Rust code and run unit tests where possible. Keep clinical use out of scope until the Windows runtime acceptance matrix passes.
