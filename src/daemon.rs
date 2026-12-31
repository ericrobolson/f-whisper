use crate::{Result, keyboard::Output};
use f_whisper::{Config, blocking::Client};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::{
    io::{self, IsTerminal},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const TICK: Duration = Duration::from_millis(30);

pub fn run(config: Config, shortcut: &str, typing: bool, mode: f_whisper::Mode) -> Result<()> {
    let key = shortcut.parse::<HotKey>()?;
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_none()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s == "wayland")
    {
        return Err("global shortcuts require an X11 session on Linux".into());
    }
    #[cfg(target_os = "macos")]
    let mut events = {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        winit::event_loop::EventLoop::builder()
            .with_activation_policy(ActivationPolicy::Accessory)
            .with_activate_ignoring_other_apps(false)
            .with_default_menu(false)
            .build()?
    };
    let exit = Arc::new(AtomicBool::new(false));
    let signal = exit.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))?;
    let mut output = Output::new(typing)?;
    let mut client = Some(Client::new(config)?);
    let manager = GlobalHotKeyManager::new()?;
    manager.register(key)?;
    let rx = GlobalHotKeyEvent::receiver();
    let mut worker: Option<thread::JoinHandle<(Client, f_whisper::Result<f_whisper::Transcript>)>> =
        None;
    eprintln!("Ready. Press {shortcut} to start and again to stop.");
    while !exit.load(Ordering::Relaxed) {
        #[cfg(target_os = "macos")]
        {
            use winit::platform::pump_events::EventLoopExtPumpEvents;
            #[allow(deprecated)]
            events.pump_events(Some(TICK), |_, _| {});
        }
        #[cfg(not(target_os = "macos"))]
        thread::sleep(TICK);
        // global-hotkey suppresses key repeats. Discard presses during inference.
        for event in rx.try_iter() {
            if event.id != key.id() || event.state != HotKeyState::Pressed {
                continue;
            }
            let Some(mut active) = client.take() else {
                continue;
            };
            if active.is_recording() {
                if mode == f_whisper::Mode::Stream && io::stderr().is_terminal() {
                    eprint!("\r\x1b[2K");
                }
                eprintln!("Transcribing...");
                worker = Some(thread::spawn(move || {
                    let result = active.stop_recording();
                    (active, result)
                }));
            } else {
                if let Err(error) = output.prepare() {
                    eprintln!("Cannot start recording: {error}");
                    client = Some(active);
                    continue;
                }
                match active.start_recording_with_events(mode, move |event| preview(mode, event)) {
                    Ok(()) => eprintln!("Recording..."),
                    Err(e) => eprintln!("{e}"),
                }
                client = Some(active);
            }
        }
        if worker.as_ref().is_some_and(|w| w.is_finished()) {
            let (active, result) = worker
                .take()
                .unwrap()
                .join()
                .map_err(|_| "transcription worker panicked")?;
            client = Some(active);
            match result {
                Ok(transcript) => {
                    if let Err(error) = output.send(&transcript.text) {
                        eprintln!("{error}")
                    }
                }
                Err(e) => eprintln!("{e}"),
            }
            eprintln!("Ready.");
        }
    }
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    Ok(())
}

fn preview(mode: f_whisper::Mode, event: f_whisper::TranscriptEvent) {
    use f_whisper::{Mode, TranscriptEvent::*};
    match event {
        Partial(text) if io::stderr().is_terminal() => eprint!("\r\x1b[2KLive: {text}"),
        Partial(text) => eprintln!("Live: {text}"),
        Committed(text) if mode == Mode::Sentence => eprintln!("Phrase: {text}"),
        PreviewError(error) => eprintln!("Preview failed: {error}"),
        _ => {}
    }
}
