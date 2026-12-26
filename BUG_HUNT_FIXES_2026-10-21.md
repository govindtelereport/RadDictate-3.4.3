# Bug-hunt follow-up — 2026-10-21

## Defects fixed

1. Stable-Rust compile blocker: `word == token.as_str()` → `word == token`.
2. Segment/level suffix regexes no longer match across newline boundaries.
3. `A few` / `a few` is guarded as ordinary prose, not a level suffix.
4. Added persisted `medical_rest_of_always_capitalized` setting (default `true`); sentence-start-only mode now recognizes newline boundaries.
5. Localized the new unsaved-change and disabled-reason labels plus `ProgressBar` download text; key parity is kept in all 26 locale files.
6. Dictation redaction is unconditional in debug and release builds.
7. Multiple synthetic leading blank lines are removed before a first section heading, but separator newlines after already-emitted report text remain.
8. `bun run lint` is included in the Windows x64 CI build path.

## Validation actually performed

- Python reference regressions: baseline 15/15; residual defects 11/11; latest bug-hunt 10/10.
- TypeScript/TSX syntax-only transpilation: 154 implementation files, 0 diagnostics (declaration files excluded).
- Locale JSON parse and nested-key parity: 26/26 locale files, 513 leaf keys, 0 parity failures.
- Both workflow YAML files parse.
- Archive integrity checked after packaging.

## Not verified

Rust compiler/tests, full frontend type-check, frontend lint, Vite production build, Windows/Tauri compile, microphone/VAD timing, clipboard/Word behavior, and target-window-lock runtime behavior were not executed in this environment. The source includes tests and CI gates, but no passing build is claimed.

## Known limitation

Inserted document text is processed per chunk with carried state, while history/clipboard may re-process joined raw text with a fresh state. Phrases split by a pause (for example `three` then `point five`) can differ between the document and copied/history transcript. A state/commit-model change is required; this is intentionally documented rather than claimed fixed.
