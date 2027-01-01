# f-whisper

Local dictation with a private whisper.cpp server. Press **Pause** on Linux
(X11) or **F8** on macOS to start recording. Press it again to stop. By
default, the CLI shows live previews on stderr and writes the full transcript
once to stdout. Linux users can enable clipboard paste with `--type`.

## Quick start

Use stable Rust (1.89 or newer), a C++17 compiler, CMake, curl and tar.
On Ubuntu install the build dependencies with

```sh
sudo apt install build-essential pkg-config libasound2-dev cmake curl
```

On macOS install the Xcode command line tools and CMake. Allow microphone
access for the host application when prompted. Run the daemon in a logged-in
graphical session as your regular user.

```sh
make install                        # copy the release CLI to ~/bin
~/bin/f-whisper                     # install assets if needed and listen
~/bin/f-whisper --type              # paste final text on Linux X11
~/bin/f-whisper --hotkey Ctrl+Alt+R # choose a different shortcut
~/bin/f-whisper --mode sentence     # preview phrases at pauses
~/bin/f-whisper --mode final        # only transcribe after stopping
~/bin/f-whisper install             # prepare assets without recording
~/bin/f-whisper transcribe speech.wav
~/bin/f-whisper --model small --language auto transcribe speech.wav
```

The default command stays in the foreground. Use Ctrl+C or SIGTERM to quit.
You can stop during a preview. Further presses during final inference are ignored. The CLI keeps each recording
in memory until stopped. No microphone access is required for WAV files.
Use 16 kHz mono PCM WAV for best compatibility.

## Live transcription

| Daemon mode | What you see during recording |
| --- | --- |
| `stream` (default) | A rolling five-second preview refreshed roughly every 500 ms when inference keeps up |
| `sentence` | Phrases after about 600 ms of quiet, using a fixed audio-level threshold |
| `final` | No live transcript |

Previews can change as more speech arrives. Every mode runs a final pass over
the entire recording. Redirect stdout to capture just the final transcript.
Redirected stderr and service logs may contain preview text. Use `--mode final`
to keep previews out of logs.

## Paste into an application on Linux X11

Start dictation and keyboard playback together with one command.

```sh
f-whisper --type
```

Focus a text field in a uniquely titled window, press Pause, speak, then
press Pause again. The CLI **replaces the clipboard** with the final transcript
and sends Ctrl+V. It leaves the transcript on the clipboard and suppresses
normal stdout output. Previews are never pasted. The target must support
Ctrl+V for paste.

The CLI embeds [f-gamepad-sim](https://github.com/ericrobolson/f-gamepad-sim).
No separate simulator installation, process or listening port is needed.
Your user needs write access to `/dev/uinput` for `--type`. Check with
`test -w /dev/uinput`. The embedded worker creates virtual keyboard, mouse
and gamepad devices for its lifetime. Physical controller merging is disabled.
Plain transcription uses no virtual devices. macOS supports stdout output only.

If focus is elsewhere when transcription finishes, the CLI skips the paste.
The embedded worker also checks focus during playback. Input is system-wide,
so keep focus on the intended field. The guard cannot distinguish fields in
the same window.

## First launch

The CLI and both Rust clients share the same installer. It downloads verified
[whisper.cpp v1.9.6](https://github.com/ggml-org/whisper.cpp/releases/tag/v1.9.6)
source and a [GGML model](https://huggingface.co/ggerganov/whisper.cpp).
The first build can take several minutes. It tries CUDA when nvcc and
nvidia-smi are available, Metal on macOS, and CPU if the accelerated build fails.
The installer serializes updates, checks SHA-256 before publishing downloads
and reuses existing files offline. To rebuild or redownload a damaged managed
asset, remove that file and run `f-whisper install` again.

Set `F_MODELS_DIR` to change the shared model directory. An explicit
`--root`, `F_WHISPER_ROOT`, or Rust `Config.root` takes precedence.

```text
~/local-models/
├── whisper.cpp/v1.9.6/bin/whisper-server
└── whisper-models/ggml-base.en.bin
```

| CLI | Environment | Default |
| --- | --- | --- |
| `--root` | `F_WHISPER_ROOT` | `~/local-models` |
| `--model` | `F_WHISPER_MODEL` | `base.en` |
| `--model-path` | `F_WHISPER_MODEL_PATH` | Overrides the named model |
| `--server-path` | `F_WHISPER_SERVER` | Overrides the managed executable |
| `--language` | `F_WHISPER_LANGUAGE` | `en` |
| `--hotkey` | `F_WHISPER_HOTKEY` | `Pause` (Linux), `F8` (macOS) |
| `--mode` | `F_WHISPER_MODE` | `stream` |

Supported names are `tiny`, `base`, `small`, `medium` (also available with
the `.en` suffix), `large-v1`, `large-v2`, `large-v3` and `large-v3-turbo`.
Choose a multilingual model for languages other than English. Explicit paths
let you use a compatible local server and model without network or build tools.
The server must support a Unix socket, `/health` and `/inference`.

## Rust library

Add the GitHub dependency to your app's `Cargo.toml`. To pin a specific commit,
replace `branch = "main"` with `rev = "<commit SHA>"`.
Disable default features to exclude the CLI and desktop hotkey dependencies.
Use `sync` for `blocking::Client`, `async` for the Tokio-based `Client`, or both.

```toml
[dependencies]
f-whisper = { git = "https://github.com/ericrobolson/f-whisper", branch = "main", default-features = false, features = ["sync"] }
```

```rust
use f_whisper::{Config, blocking::Client};

fn main() -> f_whisper::Result<()> {
    let mut client = Client::new(Config::default())?;
    client.start_recording()?;
    std::thread::sleep(std::time::Duration::from_secs(5));
    let transcript = client.stop_recording()?;
    println!("{}", transcript.text.trim());
    client.shutdown()
}
```

For a Tokio application use these dependencies instead.

```toml
[dependencies]
f-whisper = { git = "https://github.com/ericrobolson/f-whisper", branch = "main", default-features = false, features = ["async"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "time"] }
```

```rust
use f_whisper::{Client, Config, Mode, TranscriptEvent};

#[tokio::main]
async fn main() -> f_whisper::Result<()> {
    let mut client = Client::new(Config::default()).await?;
    client.start_recording_with_events(Mode::Stream, |event| {
        if let TranscriptEvent::Partial(text) = event {
            eprintln!("Live: {text}");
        }
    }).await?;
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    let transcript = client.stop_recording().await?;
    println!("{}", transcript.text.trim());
    client.shutdown().await
}
```

Both clients expose `start_recording_with_events(mode, callback)`. The blocking
version returns immediately after startup without requiring Tokio. Keep callbacks
short. `Partial` replaces the rolling preview. `Committed` reports newly matching
words across decodes or a phrase after a pause in `Mode::Sentence`. Treat both
as provisional. `Final` replaces the whole draft and contains the same text as
`stop_recording()`. `PreviewError` leaves recording active. Cancellation skips the
final event.

Each client owns a server and private Unix socket. Reuse the client across
requests. No shortcuts are registered, no text is typed and the microphone
opens only when you explicitly start recording. Check `is_recording()` or call
`cancel_recording()` to discard audio. Use `transcribe_bytes()` for an in-memory
WAV. Dropping a client stops its recorder and server. Use the async client
inside Tokio. Pass options directly in `Config` as CLI variables are parsed
only by the binary.

```sh
cargo run --example blocking -- speech.wav
cargo run --no-default-features --features async --example async -- speech.wav
```

Omit the file to capture five seconds from the default input.

## Start at login

Run `f-whisper install` first. The examples below assume `make install`.
Redirect stdout to a private destination if you want to retain transcripts.
The systemd example sends transcripts to the user journal. View them with
`journalctl --user -fu f-whisper`.

For X11, save this as `~/.config/systemd/user/f-whisper.service` and run
`systemctl --user enable --now f-whisper.service` in your desktop session.
The user manager needs the session's DISPLAY and XAUTHORITY settings.

```ini
[Unit]
Description=Local dictation
PartOf=graphical-session.target
After=graphical-session-pre.target

[Service]
ExecStart=%h/bin/f-whisper

[Install]
WantedBy=graphical-session.target
```

On macOS, replace USER with your account name. Save this as
`~/Library/LaunchAgents/com.ericrobolson.f-whisper.plist` and log in again.
The transcript file contains dictated text. Grant microphone permission
to the running process if prompted.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
  <key>Label</key><string>com.ericrobolson.f-whisper</string>
  <key>ProgramArguments</key><array><string>/Users/USER/bin/f-whisper</string></array>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>/Users/USER/Library/Logs/f-whisper.log</string>
  <key>StandardErrorPath</key><string>/Users/USER/Library/Logs/f-whisper-error.log</string>
</dict>
</plist>
```

## Tests

`make test-once` runs offline tests with a Python 3 fixture server. For the
Linux smoke tests, install xvfb, xauth and libxtst6, then run

```sh
cargo build
timeout 25 xvfb-run -a python3 tests/daemon.py
xvfb-run -a cargo test --bin f-whisper embedded_paste -- --ignored
```

The daemon test uses a FIFO in place of the microphone to exercise Pause and
all three modes. The paste test uses an isolated clipboard and records the
embedded worker’s key events in memory without opening `/dev/uinput`.
Native Wayland global shortcuts and Windows are outside v1.
