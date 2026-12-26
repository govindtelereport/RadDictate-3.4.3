# Radiology Dictation — MedASR Incremental Dictation and Cleanup Update

This source update extends the existing v0.9.9 codebase. It does **not** change the app version number. It is a source archive, not a Windows installer.

## Included in this source update

- **Configurable MedASR pause segmentation:** settings are persisted under *Settings → Advanced → Medical Dictation*. Defaults are 1,000 ms of silence, 800 ms minimum speech, and a 20-second maximum segment. Settings are validated and consumed by the chunker; allowed ranges are 100–3000 ms, 100–5000 ms, and 5–120 seconds respectively.
- **Silence-preserving capture for MedASR pause segmentation:** MedASR pause capture bypasses the duplicate capture-time VAD pass. The chunker owns pause scoring and receives the original audio including silence. The standard long-form path is retained for other models.
- **Maximum-duration fallback:** when no qualifying pause appears before the user-configured cap, the MedASR segmenter cuts near the lowest-energy 100 ms window in the final two seconds before that cap. The new path does not use the existing five-second look-ahead.
- **Incremental caret insertion:** complete pause chunks are inserted while recording continues, with an independent transcript preview. On Windows, the foreground target HWND is captured before the recording overlay appears and checked again immediately before each paste. If focus changes, text is buffered and is never intentionally pasted into the new foreground application. Pending marker fragments are held across chunks.
- **MedASR cleanup controls:** independent toggles for marker processing, phrase replacements, capitalization, spoken-number conversion, and stripping an automatic terminal full stop. The existing custom-word list also has its own enable toggle.
- **Marker rules:** recognized punctuation, newline/paragraph commands, brackets, and section markers use editable rules. Replacement text supports up to 2,000 characters. The UI shows why adding a marker is disabled and backend validation failures are surfaced through the settings error toast.
- **Phrase replacements:** case-insensitive whole-phrase matching, longer phrases first, multiline replacement values, leading-capital preservation, editable rows, and TSV import/export. TSV uses escaped `\\n`, `\\t`, and `\\\\` for embedded newlines, tabs, and literal backslashes.
- **Medical-specific number/capitalization handling:** ordinals, a validated cardinal/decimal grammar that avoids summing unrelated numbers, level/segment Roman numerals, default medical phrase corrections, and the narrowly scoped `HU value plus/minus number` format. Lowercase `a few` after a level/segment number is protected from suffix conversion. Processing is isolated to the MedASR path.
- **Newline and chunk-spacing safeguards:** MedASR incremental normalization and transcript joining preserve intentional boundary newlines; punctuation and newline chunks no longer receive per-chunk trailing spaces; a single separator is inserted before the next word-like chunk when needed. Final trailing space is added once at stop only when enabled. The legacy whole-transcript marker path retains its previous outer-trimming semantics for non-MedASR models.
- **Settings migration:** new fields have defaults; older stores retain user-edited marker rules and receive missing default phrase rules without replacing existing entries.

## Important scope boundaries

This update does **not** yet include the full product rebrand/hiding all RadDictate identifiers, a translucent Augnito-style floating microeditor, the planned HTML/cloud report-generator and editable RTF integration, generic automatic discovery of future medical models, or capitalization-session resets triggered by a target-window change / idle timeout. The phrase-replacement manager is implemented; these larger UI/integration items remain separate work.

## Debug/test status

See `DEBUG_TEST_REPORT.md` for the exact checks run and environmental blockers. A TypeScript syntax transpilation and locale JSON/key-parity checks passed. The Python reference-model regression run passed (group 1: 15/15; group 2: 11/11). Full TypeScript type-check/build and Rust tests were **not** run: this environment has no project `node_modules`, `@types/node`, Cargo, or Rust compiler. The new Windows target-window guard has not been validated in a Windows/Tauri/Word runtime. Treat this as a source review build and do not use it for clinical reporting until the Rust CI build and the manual Windows tests below pass.

## Windows test plan after CI compilation succeeds

Use a separate portable folder, not the official RadDictate installation. Use fictional test text only.

1. Build the project through the repository's Windows CI workflow and inspect the compiler output. Do not install the artifact if CI fails.
2. In MedASR settings, test 600 ms versus 1,000 ms pause thresholds (1,000 ms is the default); change minimum speech duration and maximum segment duration, restart the app, and verify the values persist.
3. With VAD enabled, dictate a sentence, pause, and verify the chunk is inserted while recording continues. Verify continuous dictation also works with VAD disabled. Test the maximum-duration fallback without pauses.
4. In Word, select a whole template line including its paragraph mark, dictate `Normal. {new line}`, and check that the blank paragraph below remains. Also test a line ending at the caret and verify the clipboard insertion does not append a trailing space after a newline.
5. Verify spoken marker, heading, number, segment/level, phrase-replacement, and automatic-final-period cases listed in `DEBUG_TEST_REPORT.md`. Test both toggled-on and toggled-off behavior.
6. Run the baseline non-MedASR model and compare its full-transcript output with the prior build; its normal long-form chunking and text cleanup should remain unchanged.
7. Switch away from Word to a harmless application during a MedASR pause chunk. Confirm no text is inserted into the new foreground app, then return to Word and confirm queued text resumes there. Repeat by leaving the target unfocused until recording stops; verify the final transcript is available on the clipboard instead of being pasted to the wrong app.
8. Before any real clinical use, proofread every report and confirm failures/cancellation do not duplicate or silently discard text.
