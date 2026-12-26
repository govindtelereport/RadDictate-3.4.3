# RadDictate 0.9.9 - CI verification fixes

**Baseline:** `RadDictate-0.9.9-SmartCapture-Source.zip`  
**Baseline SHA-256:** `09c7cacb868bda975920de0a3fd528aaa6f7cf9faa1a08303818464860eb8883`  
**Purpose:** Apply the eight defects listed in `RadDictate-0.9.9-Verification-Report.pdf`.

## Fixes applied

| ID | File(s) | Change |
|---|---|---|
| D1 | `src-tauri/Cargo.lock` | Added `mime_guess 2.0.5` and `unicase 2.10.0`; added `mime_guess` to the locked `reqwest 0.12.28` dependency list for the `multipart` feature. |
| D2 | `src-tauri/src/medical_dictation.rs` | Removed the duplicate second `preserve_leading_capital` definition. |
| D3 | `src-tauri/src/actions.rs` | Changed `normalize_medical_markers` to `pub(crate)` for its sibling-module caller. |
| D4 | `src-tauri/src/commands/history.rs` | Passed `None` as the caret-context parameter when reprocessing a saved recording. |
| D5 | `RadDictateLogo.tsx`, `AboutSettings.tsx` | Added scoped ESLint exemptions for intentional, untranslated product-name/creator-brand literals. |
| D6 | `src-tauri/src/medical_dictation.rs` | Command-profile substitutions now skip matches whose start offset is inside a braced `{...}` marker or square-bracket `[...]` span. Plain spoken commands outside those spans still map normally. Added a regression test. |
| D7 | `src-tauri/src/medical_dictation.rs` | When medical capitalization is OFF, the first token after a spoken newline is lowercased within the processed chunk. |
| D8 | `src-tauri/src/stt_api.rs` | Limited ElevenLabs Scribe keyterms to 100 per request. Omi's separate 1,000-term allowance remains unchanged. |

## Checks run in this environment

- `python test-tools/medical_pipeline_reference.py`: **36/36 passed** (15 baseline, 11 residual, 10 latest bug-hunt reference cases).
- TypeScript/TSX syntax transpilation: **160 files, 0 syntax diagnostics**.
- `Cargo.toml` and `Cargo.lock` parsed as TOML; all 849 locked package entries parse and every dependency name resolves to a package entry.
- Confirmed the `reqwest 0.12.28 -> mime_guess 2.0.5 -> unicase 2.10.0` lockfile chain is present.
- All GitHub Actions workflow YAML files parse.
- Source assertions confirm one `preserve_leading_capital` definition, the `pub(crate)` marker normalizer, the history call with `None`, the D6 marker-span guard, the D7 lowercase state, and the D8 `take(100)` cap.
- ZIP integrity checked after packaging.

## Important verification boundary

This environment does not have Cargo/Rust, Bun, `node_modules`, or the Windows MSVC/Tauri toolchain. Therefore **this archive has not been independently run through** `cargo check --locked`, `cargo test --lib --locked`, `bun run lint`, `bun run build`, or the Windows Tauri packaging step.

The supplied independent verification report states that its separate local copy, after applying the D1-D7 fixes, passed the Windows-target Rust type-check and **325/325** Rust unit tests; D8 was a runtime API-limit correction. This archive contains the corresponding fix set, but that result is not represented here as a new run against this exact ZIP.

## GitHub CI steps

1. Extract this ZIP and copy the contents of `RadDictate-main` into the existing private repository, preserving `.git`.
2. Commit and push to a separate verification branch.
3. Run the Windows x64 GitHub Actions workflow.
4. Require green `bun run lint`, `bun run build`, `cargo check --locked`, `cargo test --lib --locked`, and Tauri packaging before replacing the current working build.

Do not use the application for clinical reporting until the Windows workflow passes and runtime tests in Word/PACS have been completed with fictional text.
