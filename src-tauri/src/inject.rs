//! Put dictated text into whichever application has keyboard focus.

use arboard::{Clipboard, ImageData};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

const MODIFIER_TIMEOUT: Duration = Duration::from_secs(1);
const CLIPBOARD_SETTLE: Duration = Duration::from_millis(50);

/// Kept alive between pastes: on Linux the clipboard is emptied when its owner is dropped.
/// The lock also keeps two injections from interleaving.
static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub use_clipboard: bool,
    pub restore_clipboard: bool,
    pub append_space: bool,
    /// Wait before inserting, once the hotkey is released.
    pub delay: Duration,
    /// Time the target gets to read the clipboard before it is restored.
    pub restore_delay: Duration,
}

impl Options {
    fn restore_after(&self) -> Option<Duration> {
        self.restore_clipboard.then_some(self.restore_delay)
    }
}

enum Saved {
    Text(String),
    Image(ImageData<'static>),
    /// Empty, or a format that cannot be read back (such as copied files).
    Nothing,
}

fn prepare(text: &str, append_space: bool) -> String {
    let mut out = text.to_string();
    if append_space && !out.is_empty() && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
    out
}

/// A held Ctrl/Alt/Shift from the hotkey would turn the paste into another shortcut.
fn wait_for_modifiers() {
    let deadline = Instant::now() + MODIFIER_TIMEOUT;
    while modifiers_held() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(windows)]
fn modifiers_held() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

#[cfg(target_os = "macos")]
fn modifiers_held() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceFlagsState(state_id: i32) -> u64;
    }
    /// `kCGEventSourceStateHIDSystemState`: the physical keyboard.
    const HID_STATE: i32 = 1;
    /// Shift, Control, Option and Command.
    const MODIFIERS: u64 = 0b1111 << 17;
    unsafe { CGEventSourceFlagsState(HID_STATE) & MODIFIERS != 0 }
}

/// X11 only; a Wayland client cannot see keys pressed in other windows.
#[cfg(target_os = "linux")]
fn modifiers_held() -> bool {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
    let mask = || {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let pointer = connection.query_pointer(root).ok()?.reply().ok()?;
        Some(pointer.mask)
    };
    // Mod1 is Alt and Mod4 is Super; Caps Lock and Num Lock do not matter.
    let modifiers =
        KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
    mask().is_some_and(|held| u16::from(held) & u16::from(modifiers) != 0)
}

/// Physical key codes, so pasting works on any keyboard layout.
#[cfg(windows)]
const PASTE_KEY: Key = Key::V;
#[cfg(target_os = "macos")]
const PASTE_KEY: Key = Key::Other(9);
#[cfg(all(unix, not(target_os = "macos")))]
const PASTE_KEY: Key = Key::Unicode('v');

#[cfg(target_os = "macos")]
const PASTE_MODIFIER: Key = Key::Meta;
#[cfg(not(target_os = "macos"))]
const PASTE_MODIFIER: Key = Key::Control;

fn open_keyboard() -> Result<Enigo, String> {
    Enigo::new(&Settings::default()).map_err(|e| {
        if cfg!(target_os = "macos") {
            "Allow carbonstt in System Settings > Privacy & Security > Accessibility".to_string()
        } else {
            format!("Cannot send keystrokes: {e}")
        }
    })
}

fn send_paste(enigo: &mut Enigo) -> Result<(), String> {
    enigo
        .key(PASTE_MODIFIER, Direction::Press)
        .map_err(|e| e.to_string())?;
    let pressed = enigo.key(PASTE_KEY, Direction::Click);
    let released = enigo.key(PASTE_MODIFIER, Direction::Release);
    pressed.and(released).map_err(|e| e.to_string())
}

fn set_clipboard(clipboard: &mut Clipboard, text: &str, private: bool) -> Result<(), String> {
    let set = clipboard.set();
    // A temporary copy should not linger in Windows clipboard history or sync.
    #[cfg(windows)]
    let set = {
        use arboard::SetExtWindows;
        if private {
            set.exclude_from_history().exclude_from_cloud()
        } else {
            set
        }
    };
    #[cfg(not(windows))]
    let _ = private;
    set.text(text).map_err(|e| format!("Clipboard error: {e}"))
}

fn with_clipboard<T>(
    action: impl FnOnce(&mut Clipboard) -> Result<T, String>,
) -> Result<T, String> {
    let mut slot = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(Clipboard::new().map_err(|e| format!("Clipboard unavailable: {e}"))?);
    }
    action(slot.as_mut().expect("clipboard was just opened"))
}

pub fn copy(text: &str) -> Result<(), String> {
    with_clipboard(|clipboard| set_clipboard(clipboard, text, false))
}

/// Applications and remote desktops may rewrite line endings.
fn same_text(a: &str, b: &str) -> bool {
    let chars = |s| str::chars(s).filter(|c| *c != '\r');
    chars(a).eq(chars(b))
}

/// `restore` is how long to wait before putting the previous clipboard back, if at all.
/// `send` presses the paste shortcut.
fn paste(
    clipboard: &mut Clipboard,
    text: &str,
    restore: Option<Duration>,
    send: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let saved = if restore.is_none() {
        Saved::Nothing
    } else if let Ok(previous) = clipboard.get_text() {
        Saved::Text(previous)
    } else if let Ok(image) = clipboard.get_image() {
        Saved::Image(image)
    } else {
        Saved::Nothing
    };

    set_clipboard(clipboard, text, restore.is_some())?;
    thread::sleep(CLIPBOARD_SETTLE);
    // On failure the text stays on the clipboard so it can be pasted by hand.
    send()?;
    let Some(delay) = restore else {
        return Ok(());
    };
    thread::sleep(delay);
    // Something copied in the meantime is newer than what was saved.
    if !clipboard.get_text().is_ok_and(|now| same_text(&now, text)) {
        return Ok(());
    }

    let restored = match saved {
        Saved::Text(previous) => clipboard.set_text(previous),
        Saved::Image(image) => clipboard.set_image(image),
        Saved::Nothing => Ok(()),
    };
    if let Err(err) = restored {
        tracing::warn!("Could not restore the clipboard: {err}");
    }
    Ok(())
}

/// Wayland has no common way to send keys to another application, so this relies on a helper
/// tool and otherwise leaves the text on the clipboard.
#[cfg(target_os = "linux")]
mod wayland {
    use super::{paste, with_clipboard, Options};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    fn run(program: &str, args: &[&str]) -> bool {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// ydotool 1.x needs its daemon; the older version takes different arguments.
    fn ydotool_ready() -> bool {
        std::env::var_os("YDOTOOL_SOCKET").is_some()
            || std::env::var_os("XDG_RUNTIME_DIR")
                .is_some_and(|dir| PathBuf::from(dir).join(".ydotool_socket").exists())
    }

    fn send_paste() -> Result<(), String> {
        // 29 and 47 are the kernel codes for Left Ctrl and V.
        if ydotool_ready() && run("ydotool", &["key", "29:1", "47:1", "47:0", "29:0"]) {
            return Ok(());
        }
        Err("Text copied, press Ctrl+V. For automatic paste install wtype or ydotool".into())
    }

    pub fn inject(text: &str, options: Options) -> Result<(), String> {
        // Typed even when pasting is preferred: GTK applications ignore wtype's Ctrl+V.
        if run("wtype", &["--", text]) {
            return Ok(());
        }
        with_clipboard(|clipboard| paste(clipboard, text, options.restore_after(), send_paste))
    }
}

/// Blocks while typing, so call it off the async runtime.
pub fn inject(text: &str, options: Options) -> Result<(), String> {
    let text = prepare(text, options.append_space);
    if text.is_empty() {
        return Ok(());
    }
    wait_for_modifiers();
    thread::sleep(options.delay);
    #[cfg(target_os = "linux")]
    if crate::platform::is_wayland() {
        return wayland::inject(&text, options);
    }
    let mut enigo = open_keyboard()?;
    if options.use_clipboard {
        with_clipboard(|clipboard| {
            paste(clipboard, &text, options.restore_after(), || {
                send_paste(&mut enigo)
            })
        })
    } else {
        enigo.text(&text).map_err(|e| format!("Typing failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inserts text into the focused window after 3 seconds, by paste and then by typing.
    /// Run with `cargo test --lib live_injection -- --ignored`.
    #[test]
    #[ignore = "sends keystrokes to the focused window"]
    fn live_injection() {
        thread::sleep(Duration::from_secs(3));
        copy("before").unwrap();
        for use_clipboard in [true, false] {
            let options = Options {
                use_clipboard,
                restore_clipboard: true,
                append_space: true,
                delay: Duration::from_millis(80),
                restore_delay: Duration::from_millis(200),
            };
            inject("Plau\u{10d}iai \u{17e}ali", options).unwrap();
        }
        let after = with_clipboard(|c| c.get_text().map_err(|e| e.to_string()));
        assert_eq!(after.as_deref(), Ok("before"));
    }

    /// Run with `cargo test --lib clipboard_restore -- --ignored`.
    #[test]
    #[ignore = "uses the real clipboard"]
    fn clipboard_restore_yields_to_a_newer_copy() {
        with_clipboard(|c| {
            let read = |c: &mut Clipboard| c.get_text().map_err(|e| e.to_string());
            // Fails here, before changing anything, if the clipboard holds something else.
            let previous = read(c)?;
            let delay = Some(Duration::from_millis(100));
            set_clipboard(c, "before", false)?;
            paste(c, "dictated\nline", delay, || Ok(()))?;
            assert_eq!(read(c)?, "before");
            // Copied by the user while the target was still reading.
            let copy = thread::spawn(|| {
                thread::sleep(Duration::from_millis(100));
                Clipboard::new().unwrap().set_text("newer").unwrap();
            });
            paste(c, "dictated", Some(Duration::from_millis(400)), || Ok(()))?;
            copy.join().unwrap();
            let result = read(c)?;
            set_clipboard(c, &previous, true)?;
            assert_eq!(result, "newer");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn line_endings_do_not_count_as_a_change() {
        assert!(same_text("a\r\nb", "a\nb"));
        assert!(!same_text("a", "b"));
    }

    #[test]
    fn appends_one_space_when_asked() {
        assert_eq!(prepare("a.", true), "a. ");
        assert_eq!(prepare("a\n", true), "a\n");
        assert_eq!(prepare("a.", false), "a.");
        assert_eq!(prepare("", true), "");
    }
}
