# CI build failure fix — 2026-10-23

## Diagnosis from the uploaded GitHub Actions log

The Windows x64 run failed during `cargo check --manifest-path src-tauri/Cargo.toml --locked`, while building `transcribe-cpp-sys v0.4.0` with `TRANSCRIBE_VULKAN=ON`.

CMake stopped in `ggml/src/ggml-vulkan/CMakeLists.txt` because it could not find `SPIRV-HeadersConfig.cmake` / `spirv-headers-config.cmake`. This is a build dependency/configuration failure, not a timer or dictation-runtime failure.

The workflow already contained a step to run `vcpkg install spirv-headers:x64-windows` and add `VCPKG_INSTALLATION_ROOT/installed/x64-windows` to `CMAKE_PREFIX_PATH`, but that step was placed *after* the Rust check/test steps. It therefore could not fix the configure invocation that had already failed.

## Change made

Moved the existing `Install SPIRV-Headers for transcribe-cpp Vulkan build (Windows x64)` step so it runs after the frontend build and before `cargo check` / `cargo test`. No feature flags, model behavior, app code, branding, identifiers, or updater behavior were changed.

## Verification status

- Workflow YAML parses successfully.
- Automated ordering assertion confirms the SPIRV-Headers install step precedes both Rust validation steps.
- This environment cannot execute a Windows GitHub Actions build. Re-run the workflow to confirm that vcpkg installation succeeds and CMake finds the package. If CI then fails later, use the *new* first failing log; it may expose another independent build issue.
