# Internal Debug / Static Test Report

Date: 2026-10-21
Baseline: `RadDictate-Radiology-Residual-Bugfixes-Source.zip` extracted source tree; current updates are based on the uploaded `RadDictate-Radiology-Bug-Hunt-Report.md` and the earlier integration prompt. The source archive has no `.git` metadata, so this report compares against the supplied ZIP rather than a remote Git commit. The remote repository's latest commit was not verified.

## Checks performed

| Check | Result | Detail |
|---|---|---|
| Frontend TypeScript/TSX syntax | PASS | Global TypeScript `transpileModule` accepted all 154 `.ts`/`.tsx` source files under `src/` without syntax diagnostics. This is a syntax-only check, not full type checking. |
| Locale JSON syntax | PASS | All 26 locale `translation.json` files parsed. |
| Locale key parity | PASS | Compared nested leaf keys with English: 513 keys, no missing/extra-key differences in the other 25 locales. Non-English values may still fall back to English for newly added labels. |
| TSV encode/decode smoke test | PASS | Escaped physical newlines, literal `\\n`, tabs, backslashes, and combinations round-tripped in the frontend's escape scheme. |
| Workflow YAML syntax | PASS | Both `.github/workflows/build.yml` and `.github/workflows/radiology-windows-build.yml` parsed successfully. |
| Phrase/setting command consistency | PASS (static) | Confirmed the new frontend command names are registered in Tauri and correspond to Rust command function names, and each new persisted setting is represented in the settings type/updater path. |
| Non-MedASR newline behavior | FIXED BY REVIEW | Compared with the supplied baseline and restored the previous trimming behavior for the legacy non-incremental marker path. New boundary-newline preservation remains on the incremental path used by MedASR. |
| Segment/level regex boundary | FIXED BY REVIEW | Added a word boundary after the optional one-letter suffix, retained uppercase-only A/B/C suffix recognition, and added regression assertions for `segment six of the liver`, numeric segments, ranges, and the ambiguous lowercase-article phrase `level two a few nodes`. |
| Spaced `{hyphen}` formatting | FIXED BY REVIEW | Default rules remain `-` globally; MedASR processing turns the unchanged default into ` - ` locally and collapses duplicate adjacent horizontal spaces without changing unspaced compounds such as `two-third`. |
| Exact auto-period + hyphen example | Python reference PASS; Rust regression assertion present | The MedASR path normalizes duplicate spaces around the spoken dash, so `may represent infection {hyphen} to rule out cox.` should become `May represent infection - to rule out Koch's` (automatic terminal period omitted). The Rust test itself could not be executed here. |
| R1 segment/level partial match | Python reference PASS; Rust regression assertions present | Rejects partial word, multi-digit number and decimal matches: `level tenderness`, `segment 100 mm`, `level 3.5 cm`. |
| R2 trailing spoken hyphen | Python reference PASS; Rust regression assertion present | `infection {hyphen}` becomes `Infection -`, not `Infection  -`. |
| R3 thoracic level shorthand | Python reference PASS; Rust regression assertions present | `T two` and `T one` become `T2` and `T1`. |
| R4 numeric ranges/conjunctions | Python reference PASS; Rust regression assertions present | `one or two nodules` and `one to two nodules` remain as spoken, rather than partially converting one side. |
| R6 first heading blank line | Python reference PASS; Rust regression assertions present | Removes the synthetic initial newline before the first section heading only when no report text has yet been emitted; preserves a separator after preceding text. |
| MedASR target-window lock | Static source review only | Captures the foreground HWND before the recording overlay appears. Incremental text is checked on the UI thread before paste; when focus changes, chunks are queued rather than pasted to the newly focused app. Non-Windows behavior is unchanged. Real Windows UI test is required. |

## Checks blocked by this environment

| Check | Status | Reason |
|---|---|---|
| `npm run build` / TypeScript type-check | BLOCKED (attempted) | Build stopped at `tsc` with `TS2688: Cannot find type definition file for 'node'`; `node_modules` / `@types/node` are unavailable, so Vite was not reached. |
| `cargo check --locked` | BLOCKED (attempted) | Shell returned `cargo: command not found`; Rust compilation could not run. |
| `cargo test --lib --locked` | BLOCKED | `cargo` and `rustc` are not installed. Rust unit tests therefore remain unexecuted. |
| `cargo fmt -- --check` / Rust lint | BLOCKED | Rust formatter/toolchain is absent. |
| Tauri Windows build, VAD with a real microphone, clipboard behavior, and Microsoft Word line-selection behavior | NOT RUN | Requires Windows runtime, app permissions, a microphone, and Word. These are release gates, not assumed passing tests. |

## Python reference-model regression run

`medical_pipeline_reference.py` was updated to mirror the residual fixes and run in this environment. Result: group 1, 15/15 passed; group 2, 11/11 passed; group 3, 10/10 passed. The Python reference model is not compiled Rust and is not a substitute for `cargo test`. This verifies the reference-model logic only. It does not compile or execute `medical_dictation.rs` or the target-window guard.

## Regression assertions included in the Rust source

The source now contains unit tests for configured pause/minimum/max-segment behavior, VAD preserving silence, chunk joining and boundary newlines, clipboard trailing-space behavior, split markers across chunks, edge-silence trimming, medical headings, explicit versus automatic final periods, default phrase corrections, HU plus/minus formatting, spoken ordinals, level/segment Roman numerals, two-third preservation, `one hour` versus `a larger one`, avoiding conversion of `the two lesions`, and capitalization state carried across chunks.

A source review also caught a lifetime mismatch in the digit-to-Roman fallback; this now uses an owned `String`, avoiding the likely compile error. These are **tests present in source**, not tests executed by this report. A CI Rust build/test run and the Windows manual test matrix in `RADIOLOGY_DICTATION_PATCH.md` are required before treating the update as verified.

## Latest bug-hunt review (2026-10-21)

The new `RadDictate-Radiology-Bug-Hunt-Report.md` findings were checked against the current source. Changes included: replace `word == token.as_str()` with the stable comparison `word == token`; use horizontal whitespace rather than `\s` for anatomical A/B/C suffix parsing; protect both lowercase and uppercase “a few”; add a persisted toggle for always-capitalized “Rest of the” (default enabled) and correct newline-start handling when that toggle is off; localize the three new marker/replacement UI messages and the two progress-bar labels; and redact dictated text even in debug builds. The Windows x64 build workflow now invokes `bun run lint`.

Additional local checks after these changes: syntax-only TS/TSX transpilation accepted 154 source files; all 26 locale JSON files parsed and the 513 nested leaf keys match; both workflow YAML files parsed; and the Python reference regressions pass 15/15 baseline, 11/11 residual, and 10/10 latest bug-hunt cases. An initial validation attempt accidentally included TypeScript declaration files (`.d.ts`) in `transpileModule`, causing an internal TypeScript debug exception; the check was corrected to exclude declaration files and then passed all 154 `.ts`/`.tsx` implementation files. This was a validator-harness issue, not a reported source diagnostic.

Local `npm run lint`, full `tsc --noEmit`, `vite build`, `cargo check`, `cargo test`, and Windows runtime behavior are not verified: Bun, installed frontend dependencies, Cargo, and Rust are unavailable here. The CI gates are configured to run these checks on Windows.

### Known residual limitation

Per-chunk document insertion carries MedASR processing state, while final history/clipboard processing can normalize the combined transcript from a fresh state. A number/decimal phrase split by a pause may consequently differ between inserted text and the history/clipboard copy. This is documented, not fixed.

## Explicitly not claimed as complete

The app rebrand, floating translucent microeditor, cloud API/report-generator and RTF integration, generic future-model auto-discovery, look-ahead decapitalization, capitalization-state reset after window change/idle timeout, real Windows runtime tests, and clinical validation are not included or verified in this update. Target-window paste protection is implemented for Windows incremental MedASR insertion, but is not runtime-verified.
