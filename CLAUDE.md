# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

Lycoris is a macOS-only (14 Sonoma+, Apple Silicon and Intel) Tauri 2 desktop app for real-time speech recognition, transcription, translation and AI note-taking. It is aimed at Japanese users: UI strings and many error messages are in Japanese, and commit messages are usually written in Japanese.

## Commands

Package manager is **yarn** (CI runs `yarn install --frozen-lockfile`), and the Node version is pinned to 20 in `package.json`.

```bash
yarn install
yarn tauri dev          # run the app (starts Vite on :5173 and builds the Rust backend)
yarn debug:rs           # tauri dev with RUST_BACKTRACE=1 and verbose output
yarn build              # frontend only: tsc type-check + vite build -> dist/
yarn tauri build        # full signed/bundled app (add --target aarch64-apple-darwin or x86_64-apple-darwin)

# Rust (run from src-tauri/)
cargo check
cargo test                          # all unit tests
cargo test module::sqlite::tests    # one module's tests
cargo test <test_fn_name>           # a single test
```

There is no JS test suite or linter config. `tsc` (via `yarn build`) is the frontend check. Rust unit tests live inline (`#[cfg(test)]`) in `sqlite.rs`, `export.rs`, `chat_provider.rs` and `audio.rs`.

Releases are built by `.github/workflows/release.yml` when the `release` branch is pushed (one macOS runner per architecture, output is a draft GitHub release). When bumping the version, keep `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` in sync.

## Architecture

### Two halves sharing one SQLite DB
- **Frontend** (`src/`): React 18, Recoil (`src/store/atoms/`, one atom per file), Tailwind with daisyUI. Components follow atomic design (`components/{atoms,molecules,organisms}`).
- **Backend** (`src-tauri/src/`): `main.rs` defines every `#[tauri::command]` and registers them in `generate_handler!`. The logic lives in `src-tauri/src/module/`. A new module must be added to `module/mod.rs`, and a new command must be added to the `generate_handler!` list.
- **The database is `speeches.db`, and both halves write to it.** The frontend uses `@tauri-apps/plugin-sql` through the singleton in `src/lib/sqlite.ts`. The backend opens the same file directly with `rusqlite` in `module/sqlite.rs` (`<data_dir>/<BUNDLE_IDENTIFIER>/speeches.db`). Tables: `notes`, `speeches`, `agents`, `agent_speeches`, `agent_workspaces`, `models`, `settings`.
- **Migrations** are `src-tauri/migrations/NNN.sql` files. They are registered in `main.rs` (the `Migration { version, ... }` list on the sql plugin) and run by tauri-plugin-sql. To add one, create the next numbered file and add a matching `Migration` entry. Never edit an existing migration.
- **Settings** are rows in the `settings` key/value table (`setting_name`, `setting_status`). JSON-valued settings such as `settingChatProviders` and `settingHotkeys` are stored as strings. New settings get their default row in a migration.

### Backend to frontend events
Long-running work runs on background threads and reports progress to the UI with `app_handle.emit(...)`. React components subscribe with `listen(...)` from `@tauri-apps/api/event`. The main events are:
- `readyToRecognize`, `finalTextRecognized` (a new speech row from live recognition)
- `finalTextConverted` (a speech refined by Whisper or an online service), `traceCompletion` / `traceUnCompletion`
- `actionExecuted`, `agentHandled`, `agentWorkspaceHandled`, `screenshotTaken`, `note-hotkey`
- `download*Progress` events from `module/downloader/`

### Recording and transcription pipeline
1. `start_command` takes a `device_type` of `microphone`, `desktop` or `both`. It spawns `Record` (cpal mic input, `record.rs`), `RecordDesktop` (ScreenCaptureKit, `record_desktop.rs`) or both. Only one recording can run at a time: `RecordState` holds a crossbeam stop channel, and `stop_command` sends on it.
2. Audio goes to `Writer` (WAV clips via hound) and to `MyRecognizer` (Vosk) for fast interim text. Each finalized utterance is inserted as a `speeches` row and emitted.
3. `transcription_accuracy` picks the refinement path. The `transcription*.rs` / `transcription_hybrid_*.rs` modules re-transcribe the saved clips with local Whisper (`transcriber.rs`, whisper-rs with Metal), ReazonSpeech (sherpa-rs), OpenAI or amiVoice, or translate them (`translation_*.rs`: FuguMT via ct2rs, Honyaku-13B via mistral.rs). They then update the rows and emit `finalTextConverted`.
4. `start_trace_command` / `stop_trace_command` run that refinement pass over a note after recording.

### LLM, actions, agents, MCP
- `online_llm_client.rs`, `chat_online.rs` and `chat_provider.rs` handle OpenAI and user-defined OpenAI-compatible providers (`settingChatProviders`).
- `action.rs` runs actions on note content. Calls are serialized by `ACTION_QUEUE` in `main.rs`.
- `agents.rs` and `mcp_host.rs` provide user-defined agents and an MCP client host (via `mcp-sdk`) that runs configured tools. Command approvals are handled by `check_approve_cmds_command`.
- Other modules: `emotion.rs` (Kushinada emotion recognition, ONNX), `synthesizer.rs` (Style-Bert-VITS2 TTS), `slack_client.rs` / `discord_client.rs`, `hotkeys.rs` (global shortcuts that emit `note-hotkey`, which `src/components/NoteHotkeys.tsx` and `src/hooks/NoteControls.tsx` handle), and `export.rs`.

### Native libraries and models
- `src-tauri/lib/` contains prebuilt dylibs (Vosk, onnxruntime, sherpa-onnx). `build.rs` adds this folder to the link path and sets the rpath. Dev builds use `@executable_path/../../lib` and release builds use `Resources/lib`. If one of these libraries is missing, linking fails or the app crashes at runtime.
- Models are downloaded at runtime into `src-tauri/resources/` (e.g. `resources/whisper/ggml-<size>.bin`) and resolved with `BaseDirectory::Resource`. The `models` table records which ones are downloaded.
- `cpal` is pinned to 0.14.1 on purpose, because 0.15.3 crashes on macOS with coreaudio-rs. Several crates are pinned to git revisions (ct2rs, mistral.rs, sherpa-rs, mcp-sdk).
- Tauri permissions are defined in `src-tauri/capabilities/migrated.json`. A new plugin API used from the frontend needs a matching permission there.
