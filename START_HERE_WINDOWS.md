# RadDictate by Dr Govind Indani — build this source on Windows CI

This ZIP is a **source archive**, not a compiled application or installer. The current environment could not run Rust compilation because `cargo`/`rustc` are unavailable, and `npm run build` stops because this environment has no installed `node_modules` / `@types/node`. Do not treat the source as build-verified until the included Windows workflow passes.

## Recommended route: GitHub's hosted Windows runner

1. Extract this ZIP. The project folder is `RadDictate-main`; keep the hidden `.github` folder and all files inside it.
2. In GitHub Desktop, open your existing private repository **`govindtelereport/RadDictate-Radiology-Test`**. Create a backup branch first. Copy the *contents* of `RadDictate-main` into the repository root (including the hidden `.github` folder, `src`, `src-tauri`, `package.json`, `bun.lock`, and the documentation). Do not delete or replace the repository's existing `.git` folder.
3. Review the file list in GitHub Desktop. The product branding is RadDictate by Dr Govind Indani; the internal Cargo/binary name, bundle identifier and updater identity are intentionally retained for compatibility.
4. Commit and push the source to `origin` on your working branch.
5. On GitHub.com, open **Actions** and select **Build RadDictate (Windows x64)**.
6. Click **Run workflow** on the branch you just pushed. This workflow runs frontend lint, the TypeScript/Vite build, `cargo check --locked`, `cargo test --lib --locked`, then the Windows Tauri packaging job. A failing check should stop the workflow before packaging completes.
7. If the workflow succeeds, download the generated artifact from that run. If any check fails, open the failed step and save/send the complete error log; do not guess at code edits based on a partial error line.

## Local build route

Use the exact prerequisite versions documented in `BUILD.md`. From the project root, install the JavaScript dependencies with `bun install`, then run:

```powershell
bun run build
cargo check --manifest-path src-tauri/Cargo.toml --locked
cargo test --manifest-path src-tauri/Cargo.toml --lib --locked
bun run tauri build
```

The source includes a Python reference-model test that can run before the compiler is available. It has passed 36/36 reference cases in this environment; that does not replace the Rust test suite:

```powershell
python test-tools/medical_pipeline_reference.py
```

That test is a simulation of the text pipeline, **not** a Rust test or a Windows clipboard/Word integration test.

## Release caution

Use fictional text while validating punctuation, newlines, chunk insertion, focus changes, and selected-line overwrite in Word. Do not use the build for clinical reporting until the Windows build, Rust tests, and manual dictation tests all pass and reports are reviewed before finalization.
