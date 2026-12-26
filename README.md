# RadDictate

RadDictate is a radiology-focused desktop dictation application for Windows.
Press a shortcut, speak, and your words appear in any text field — locally,
offline, with your own models.

## Features

- **Continuous dictation** with pause chunking and a live overlay preview
- **Local speech-to-text** (MedASR and other Whisper-family models) plus
  optional cloud speech-to-text providers on a second hotkey
- **Medical dictation pipeline**: spoken numbers and markers, phrase
  replacement, capitalisation, target-window locking
- **SmartCapture**: a floating microeditor that accumulates dictated
  findings, inserts them at the cursor, and generates structured reports
  from report templates through your own chat-completion API
- **Report templates**: .txt / .docx / .html / .rtf templates with
  fill-in macro fields, a voice template picker, and fuzzy matching
- **Post-processing**: clean up transcripts with your own LLM prompts
- **History** with recordings, and a portable data folder

## Building from source

Requirements: Rust (see `rust-toolchain.toml`), Node.js or Bun, and the
Tauri 2 prerequisites for your platform.

```bash
bun install
bun tauri dev      # run in development
bun tauri build    # produce the installer
```

## Notes

- The UI is English-only; the spoken-language settings for recognition are
  independent of that.
- Update checks are off by default; there is no upstream update endpoint.
