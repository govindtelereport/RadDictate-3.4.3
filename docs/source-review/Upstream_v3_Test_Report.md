# RadDictate Radiology "Final-Compile" build – test report

## What could and could not be tested
No Rust toolchain, Windows, Word or microphone were available, so **the program itself was not compiled or run**.
What was done instead:

1. Read every file that changed since the previous version (Rust, TypeScript, workflow, settings).
2. Wrote a faithful Python model of the text pipeline (`medical_pipeline_reference.py`) and ran all the
   assertions from the author's Rust tests against it, plus your real MedASR output and extra edge cases.
3. Simulated whole continuous sessions (text pipeline + the new chunk-spacing rule) as they would reach Word.
4. Checked the build workflow, lock-file/version consistency and the translation keys.

## Results

| Check | Result |
|---|---|
| Author's Rust test assertions (50) reproduced in the model | **50 / 50 pass** |
| Real MedASR samples from your log (hem-icircumferential, ulcerroproliferative, onehour, hypperdense, excredted, …) | Correct |
| Previous serious bugs: "three and four mm" → 7, "point" → 0, "Rest of thevisualised", "1St"/"3X2", level "a few" | **All fixed** |
| Chunk spacing: "No free fluid" + `{full stop}` + `{newline}` + "Multiple…" | `No free fluid.\nMultiple…` – correct |
| Line breaks: trailing `{new line}` / `{new paragraph}` kept | Correct |
| E0716 borrow error in `text.rs` | Fixed (`.into_owned()` before trim) |
| Legacy marker tests contradicting the code | Fixed (v1 expectations restored) |
| CI gates | `build.yml` now runs `cargo check --locked` and `cargo test --lib --locked`; Cargo.lock matches version 0.9.9 |
| i18n keys used by the new screens | All present in English |
| VAD / pause chunking | Capture now bypasses the duplicate detector; default pause 1000 ms |

**Not verifiable here:** that the Rust compiles (the first CI run will show), `tsc`, the real-time behaviour of the
pause chunker, the Windows clipboard/paste timing, and behaviour inside Word.

## Residual defects found (all small; reference tests in `medical_pipeline_reference.py`, group 2)

| # | Defect | Example | Suggested fix |
|---|---|---|---|
| R1 | Segment/level pattern has no boundary after the number | "level tenderness" → "Level Xderness"; "segment 100 mm" → "Segment X0 mm"; "level 3.5 cm" → "Level III.5 cm" | In the closure, skip the match if the next character is a letter, digit, or `.` followed by a digit (the regex crate has no look-ahead). |
| R2 | A spoken hyphen at the end of a chunk leaves two spaces | chunk "infection {hyphen}" → "Infection  -" | Collapse `[ \t]{2,}-` to `" -"` after the line-trim step. |
| R3 | "T two" becomes "T 2" | "T two weighted" | Add a rule `T one/two` → `T1/T2` (MedASR usually writes "T2" itself). |
| R4 | "one or two nodules" → "one or 2 nodules" | inconsistent | Leave both words when "one" is next to "or/to" and a number word. |
| R5 | By design, as you asked | "in the rest of the liver" → "in the Rest of the liver" | Switch exists conceptually; consider a setting. |
| R6 | A heading at the very start of a report adds a blank first line | "[TECHNIQUE]: …" → "\nTechnique:\n…" | Drop a leading "\n" when nothing has been inserted yet in the session. |

Compile warning only: `VadPolicy::PreserveSilence` is no longer constructed (dead-code warning, harmless).

## Still missing (not bugs, features)
- Look-ahead decapitalisation of text that already exists in Word after the cursor.
- Insert-target lock / floating collector window (text goes to whichever window has focus).
- Capitalisation reset after idle time or window change.

## How to verify on your side
1. Push the code and run the Windows workflow. A red `cargo check` or `cargo test` step shows the exact line; send me that output.
2. In Word (fictional text only): selected-line overwrite ending in `{new line}`; "Rest of the" before an existing capitalised word; "three and four mm"; "no point of tenderness"; a sentence followed by a separate "full stop" chunk; dictation with VAD on and off.
3. Run `python medical_pipeline_reference.py` to see the expected outputs; after fixing R1–R4 the group 2 tests should pass.
