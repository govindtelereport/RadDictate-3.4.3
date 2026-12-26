<!-- HISTORICAL (v3.4.2): this changelog describes the 0.9.10 Phase 1
     release, not the current source (RadDictate-v3.4.2, app version 3.4.2).
     Kept as release history. -->

# RadDictate 0.9.10 — Phase 1 stability update

**Baseline:** RadDictate 0.9.9 D3-corrected source (`RadDictate-0.9.9-CI-Fixes-PATCHED-actions-brace.zip`).

**Scope:** P0 bug fixes from `RadDictate-0.9.10-bugfix-handoff-prompt.md`, SmartDictate visual refinement, and the selected RadDictate Windows icon set. This is one continuous update to the existing RadDictate + MedASR Tauri application.

## Fixes

### BUG-1 — SmartCapture close/visibility
- Added required Tauri window permissions for hide/show/focus.
- X and Escape use a native `smart_capture_dismiss` command; failures are logged rather than silently discarded.
- Disabling SmartCapture hides an already-visible window and clears the session's SmartCapture deferral flag.
- Final transcript delivery checks whether the window is still visible and never re-shows a window the user dismissed.
- While SmartCapture remains visible, completed MedASR chunks are queued rather than pasted behind the editor. Dismissing it resumes insertion into the original target on the next chunk or stop-time flush.

### BUG-2 — preserve selected line terminator
- Added `preserve_line_break_when_replacing_selected_text`, default ON, with a Settings toggle and a documented false-positive caveat for editors that copy a current line without an explicit selection.
- A single start-of-dictation clipboard probe detects whether the selected text ends in LF/CRLF.
- The line terminator is appended once when the first insertion payload is assembled, including the held-queue/stop-time flush and clipboard fallback paths.
- The insertion queue retains the complete payload if a paste is held or fails; it also tracks the actual last character so a preserved newline does not cause an unwanted leading space on the next chunk.

### BUG-3 — caret probe selecting text
- Combined caret context and selection-boundary detection into one clipboard snapshot/restore cycle.
- Reduced the temporary left-selection probe from 32 characters to 8.
- Clipboard sequence changes are polled every 15 ms for up to 150 ms.
- The temporary probe selection is collapsed immediately after the copy chord, regardless of whether the clipboard update arrives within the polling window. At document start, a one-character Right-arrow drift remains an explicitly documented best-effort trade-off.
- Probe text is never logged.

### BUG-4 — trailing newline dropped by Windows target editors
- Windows clipboard writes convert LF to CRLF idempotently.
- The delayed-render Windows reliable-paste path uses the same CRLF conversion.
- A clipboard fallback emits the existing `transcription-copied-to-clipboard` event/toast when target focus is lost at stop.
- Paste diagnostics log payload length and a sanitized trailing-character class only; transcript contents remain redacted.

### BUG-4a / BUG-5 — raw control tokens in live preview
- `StreamTextEvent` gained an optional normalized `display` field; raw committed/tentative transcript fields remain unchanged.
- MedASR cumulative preview is processed through a fresh scratch medical-text state, sharing the recording-start caret context but never mutating the incremental insertion state.
- RecordingOverlay and SmartCapture use `display` when present, so punctuation, headings and converted numbers are visible during dictation rather than raw marker tokens.

### Additional audit fixes
- History now stores `processed.final_text`, not the raw transcript with MedASR markers.
- Removed duplicate `autostart:default` capability entries.
- SmartCapture's light editor surface now has a white/translucent background, dark readable text, thin neutral border, compact controls and adjustable opacity.
- Windows application/taskbar/tile icons now use the selected RadDictate R + microphone + waveform artwork. The full wordmark is included as a project brand asset. macOS ICNS and iOS icon assets were left unchanged because this build target is Windows x64.

## Version

- Frontend package: 0.9.10
- Rust crate: 0.9.10
- Tauri bundle: 0.9.10
- Cargo.lock root package version: 0.9.10

## Verification performed in this environment

- Python medical reference regression suite: **36/36 passed** (15 baseline, 11 residual, 10 latest bug-hunt cases).
- TypeScript/TSX syntax transpilation: **160 files, 0 syntax diagnostics**.
- Locale JSON: **26 files, 609 leaf keys, 0 parity mismatches**.
- Cargo.toml and Cargo.lock parsed; lockfile contains 849 package entries, including `mime_guess` and `unicase` required by reqwest multipart.
- Tauri capability JSON and both GitHub Actions workflow YAML files parsed.
- Baseline comparison: only the documented bug-fix/branding files changed; no model catalog, model files, download URLs, updater identity, package identifier or licence files were intentionally changed.
- ZIP integrity check is to be performed after packaging.

## Not verified here

This environment has no Cargo/Rust toolchain, Bun, project `node_modules`, Windows MSVC linker or running Windows target applications. Therefore the following remain required on GitHub Actions/Windows:

- `bun install`, `bun run lint`, `bun run build`, and `bun run check:translations`.
- `cargo check --locked` and `cargo test --lib --locked`.
- Windows Tauri NSIS/MSI packaging.
- Runtime microphone, SmartCapture close/toggle, RIS caret selection, selected-line replacement, trailing-newline, Notepad/Word/RIS clipboard and focus-loss acceptance tests.

This archive is a source candidate for GLM review and Windows CI, not a claim of a locally compiled/clinically validated release.

## Explicitly deferred

The Augnito-like voice command addendum (`{end}`, stop dictation, select last line, undo that, copy that, delete that, field navigation) is not included in this P0 stability pass. It should be implemented as a separate feature commit after this bug-fix source passes CI and the manual runtime matrix.

**Branding asset scope:** Windows application, installer, taskbar and tile icons were updated. The theme-specific system-tray icons, macOS ICNS and iOS icon catalog remain unchanged in this Windows-focused bug-fix pass; these can be rebranded separately after the first verified Windows build.
