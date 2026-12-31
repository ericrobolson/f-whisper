//! Only the CLI opts in to keyboard output. The simulator sees a fixed
//! shortcut and a focus guard, never the text of the transcript.
use crate::Result;

#[cfg(target_os = "linux")]
mod linux {
    use super::Result;
    use arboard::Clipboard;
    use f_gamepad_sim::{Simulator, Window};
    use x11rb::{connection::Connection, protocol::xproto::*};

    // Press Ctrl before V and release it last. End with a neutral tick.
    const PASTE: &str = "1,KEY_LEFTCTRL\n2,KEY_LEFTCTRL,KEY_V\n1,KEY_LEFTCTRL\n1";

    pub struct Paste {
        clipboard: Clipboard,
        simulator: Simulator,
        target: Option<Window>,
    }

    impl Paste {
        pub fn new() -> Result<Self> {
            if std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland") {
                return Err("--type requires X11".into());
            }
            let clipboard = Clipboard::new()?;
            // Drop joins the worker and releases the virtual devices.
            let simulator = Simulator::builder().merge(false).start()
                .map_err(|e| format!("cannot start embedded keyboard playback (check /dev/uinput write access): {e:#}"))?;
            Ok(Self {
                clipboard,
                simulator,
                target: None,
            })
        }

        pub fn prepare(&mut self) -> Result<()> {
            self.target = None;
            let (conn, screen) = x11rb::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let mut id = conn.get_input_focus()?.reply()?.focus;
            let name = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
            // Toolkit widgets may own focus below the titled client window.
            while id > 1 && id != root {
                for property in [name, AtomEnum::WM_NAME.into()] {
                    let reply = conn
                        .get_property(false, id, property, AtomEnum::ANY, 0, 4096)?
                        .reply()?;
                    if reply.value.is_empty() {
                        continue;
                    }
                    if let Ok(title) = std::str::from_utf8(&reply.value)
                        && let Ok(window) = Window::find(title)
                        && window.id() == id
                        && window.is_focused().map_err(|e| e.to_string())?
                    {
                        self.target = Some(window);
                        return Ok(());
                    }
                    break;
                }
                id = conn.query_tree(id)?.reply()?.parent;
            }
            Err("focus a uniquely titled X11 window before starting dictation".into())
        }

        pub fn send(&mut self, text: &str) -> Result<()> {
            let window = self.target.take().ok_or("no paste target")?;
            if !window.is_focused().map_err(|e| e.to_string())? {
                return Err("focus changed, skipping paste".into());
            }
            self.clipboard.set_text(text)?;
            self.simulator
                .play_guarded(&window, PASTE)
                .and_then(|job| job.wait())
                .map_err(|e| format!("paste failed: {e:#}"))?;
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use f_gamepad_sim::{KeyCode, engine, linux::Physical, script::State};
        use std::sync::mpsc;

        struct Record(mpsc::Sender<Vec<KeyCode>>);
        impl engine::Output for Record {
            fn write(&mut self, state: &State) -> anyhow::Result<()> {
                self.0.send(state.desktop.keys.iter().copied().collect())?;
                Ok(())
            }
        }

        #[test]
        #[ignore = "requires xvfb-run and an isolated clipboard"]
        fn embedded_paste() -> anyhow::Result<()> {
            assert!(std::env::var("XAUTHORITY")?.contains("xvfb-run"));
            let (conn, screen) = x11rb::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let editor = conn.generate_id()?;
            conn.create_window(
                0,
                editor,
                root,
                0,
                0,
                200,
                100,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &Default::default(),
            )?
            .check()?;
            let title = b"Dictation test";
            conn.change_property(
                PropMode::REPLACE,
                editor,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                8,
                title.len() as u32,
                title,
            )?
            .check()?;
            conn.map_window(editor)?.check()?;
            conn.set_input_focus(InputFocus::PARENT, editor, x11rb::CURRENT_TIME)?
                .check()?;

            // Exercise the actual scheduler and window guard without opening uinput.
            let (tx, rx) = mpsc::channel();
            let simulator = Simulator::builder().start_with(Physical::new(false), Record(tx))?;
            let paste = Paste {
                simulator,
                clipboard: Clipboard::new()?,
                target: None,
            };
            let mut output = super::super::Output { paste: Some(paste) };
            output.prepare().unwrap();
            output.send(" hello 世界 ").unwrap();
            assert_eq!(Clipboard::new()?.get_text()?, "hello 世界");
            let ctrl = KeyCode::KEY_LEFTCTRL;
            let v = KeyCode::KEY_V;
            let frames: Vec<_> = rx.try_iter().filter(|keys| !keys.is_empty()).collect();
            assert_eq!(
                frames,
                [vec![ctrl], vec![ctrl, v], vec![ctrl, v], vec![ctrl]]
            );

            output.prepare().unwrap();
            conn.set_input_focus(InputFocus::PARENT, root, x11rb::CURRENT_TIME)?
                .check()?;
            assert!(
                output
                    .send("wrong window")
                    .unwrap_err()
                    .to_string()
                    .contains("focus changed")
            );
            assert_eq!(Clipboard::new()?.get_text()?, "hello 世界");
            drop(output);
            let release: Vec<_> = rx.try_iter().collect();
            assert!(!release.is_empty() && release.iter().all(Vec::is_empty));
            Ok(())
        }
    }

    #[test]
    fn valid_paste_chord() {
        assert!(f_gamepad_sim::script::parse(PASTE).is_ok());
    }
}

#[cfg(target_os = "linux")]
use linux::Paste;

pub struct Output {
    #[cfg(target_os = "linux")]
    paste: Option<Paste>,
}

impl Output {
    pub fn new(typing: bool) -> Result<Self> {
        #[cfg(not(target_os = "linux"))]
        if typing {
            return Err("--type is available only on Linux X11".into());
        }
        Ok(Self {
            #[cfg(target_os = "linux")]
            paste: typing.then(Paste::new).transpose()?,
        })
    }

    pub fn prepare(&mut self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(paste) = &mut self.paste {
            return paste.prepare();
        }
        Ok(())
    }

    pub fn send(&mut self, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if let Some(paste) = &mut self.paste {
            return paste.send(text);
        }
        println!("{text}");
        Ok(())
    }
}
