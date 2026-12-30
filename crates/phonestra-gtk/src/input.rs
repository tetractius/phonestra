//! Keyboard and mouse from the GTK window to the phone (D-028 step 1).
//!
//! Keys go to the core as the platform's own key codes, which the core maps to HID (D-020).
//! GDK's hardware keycode is:
//! - macOS: the virtual key code (`kVK_*`), positional;
//! - Linux (X11 and Wayland): the evdev code + 8;
//! - Windows: the virtual-key code (`gdk/win32/gdkevents-win32.c:1750`, right Ctrl/Shift/Alt as
//!   their own `VK_R*`), which follows the layout, so it becomes the key's scan code first
//!   ([`phonestra_core::input::windows_scan_code`]).
//!
//! Mouse positions are fractions of the picture as shown (letterboxed, `ContentFit::Contain`).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gtk::prelude::*;
use gtk::{gdk, glib};

use phonestra_core::input::{KeyEvent, Modifiers, MouseButton, Platform};
use phonestra_core::session::Session;

/// One trackpad "notch" in GDK surface pixels (smooth scrolling); a wheel step is 1.0 already.
pub const SURFACE_PIXELS_PER_NOTCH: f64 = 20.0;

/// Whose key codes GDK reports on this system, if the core knows them.
pub fn platform() -> Option<Platform> {
    if cfg!(target_os = "macos") {
        Some(Platform::MacOs)
    } else if cfg!(target_os = "linux") {
        Some(Platform::Linux)
    } else if cfg!(windows) {
        Some(Platform::Windows)
    } else {
        None
    }
}

/// GDK's hardware keycode as the core's platform key code.
pub fn platform_code(platform: Platform, gdk_keycode: u32) -> Option<u16> {
    match platform {
        Platform::MacOs => u16::try_from(gdk_keycode).ok(),
        // X11 and Wayland keycodes are evdev codes + 8.
        Platform::Linux => gdk_keycode.checked_sub(8).and_then(|c| u16::try_from(c).ok()),
        // A virtual-key code: its scan code in the current layout.
        Platform::Windows => phonestra_core::input::windows_scan_code(gdk_keycode),
    }
}

/// The left and right Windows keys' scan codes ([`Platform::Windows`]).
pub const WINDOWS_KEYS: [u16; 2] = [0xE05B, 0xE05C];

/// GDK's modifier state as the core's [`Modifiers`]. ⌘ is GDK's Meta on macOS and Super on
/// Linux. GDK on Windows reports only Shift, Ctrl and Alt (`gdk/win32/gdkkeys-win32.c:560-571`),
/// so there `windows_key_held` (from the key events seen) says whether a Windows key is down.
pub fn modifiers(state: gdk::ModifierType, platform: Platform, windows_key_held: bool) -> Modifiers {
    let command = match platform {
        Platform::MacOs => state.contains(gdk::ModifierType::META_MASK),
        Platform::Linux => state.contains(gdk::ModifierType::SUPER_MASK),
        Platform::Windows => windows_key_held,
    };
    Modifiers {
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        control: state.contains(gdk::ModifierType::CONTROL_MASK),
        option: state.contains(gdk::ModifierType::ALT_MASK),
        command,
        caps_lock: state.contains(gdk::ModifierType::LOCK_MASK),
    }
}

/// Windows types AltGr characters (`@`, `#`, `€` on many layouts) with Ctrl and Alt held. The core
/// treats a character typed with Ctrl as a shortcut, so on Windows Ctrl+Alt with a printable
/// character counts as AltGr: neither modifier, and the character is sent.
pub fn altgr(platform: Platform, mut modifiers: Modifiers, ch: Option<char>) -> Modifiers {
    if platform == Platform::Windows && modifiers.control && modifiers.option && ch.is_some_and(|c| !c.is_control()) {
        modifiers.control = false;
        modifiers.option = false;
    }
    modifiers
}

/// The text a key down typed, for printable characters without ⌘/⌃ (the core's rule, D-020).
pub fn typed_text(ch: Option<char>, modifiers: &Modifiers) -> String {
    match ch {
        Some(c) if !c.is_control() && !modifiers.control && !modifiers.command => c.to_string(),
        _ => String::new(),
    }
}

/// GDK's button number as the core's button.
pub fn mouse_button(button: u32) -> Option<MouseButton> {
    match button {
        1 => Some(MouseButton::Left),
        2 => Some(MouseButton::Middle),
        3 => Some(MouseButton::Right),
        8 => Some(MouseButton::Back),
        9 => Some(MouseButton::Forward),
        _ => None,
    }
}

/// A point in the picture widget as a fraction of the video, which the widget shows centred and
/// scaled to fit. `None` outside the video (in the bars) unless `clamp`.
pub fn to_video(x: f64, y: f64, widget: (f64, f64), video: (u32, u32), clamp: bool) -> Option<(f32, f32)> {
    let (ww, wh) = widget;
    let (vw, vh) = (f64::from(video.0), f64::from(video.1));
    if ww <= 0.0 || wh <= 0.0 || vw <= 0.0 || vh <= 0.0 {
        return None;
    }
    let scale = (ww / vw).min(wh / vh);
    let (dw, dh) = (vw * scale, vh * scale);
    let (fx, fy) = ((x - (ww - dw) / 2.0) / dw, (y - (wh - dh) / 2.0) / dh);
    // A point on the picture's edge must count as inside despite rounding.
    const EDGE: f64 = 1e-6;
    let inside = |v: f64| (-EDGE..=1.0 + EDGE).contains(&v);
    if clamp || (inside(fx) && inside(fy)) {
        Some((fx.clamp(0.0, 1.0) as f32, fy.clamp(0.0, 1.0) as f32))
    } else {
        None
    }
}

/// GTK's scroll deltas as the core's notches: GTK's positive `dy` scrolls down, the core's up.
pub fn scroll_notches(dx: f64, dy: f64, unit: gdk::ScrollUnit) -> (f32, f32) {
    let per = if unit == gdk::ScrollUnit::Surface { SURFACE_PIXELS_PER_NOTCH } else { 1.0 };
    ((dx / per) as f32, (-dy / per) as f32)
}

/// What the controllers need from the app.
pub trait Target: 'static {
    fn session(&self) -> Option<Arc<Session>>;
    fn video_size(&self) -> Option<(u32, u32)>;
}

/// Keyboard on the window (capture phase, so GTK's own keys such as Tab reach the phone while
/// connected), mouse and scroll on the picture.
pub fn attach(window: &gtk::ApplicationWindow, picture: &gtk::Picture, target: Rc<dyn Target>) {
    let platform = platform();
    if platform.is_none() {
        phonestra_core::warn!("keyboard: this system's key codes aren't mapped yet (D-028 step 3); mouse only");
    }

    // ---- keyboard ----
    let down: Rc<RefCell<HashSet<u16>>> = Rc::default();
    let last_key: Rc<std::cell::Cell<Option<std::time::Instant>>> = Rc::default();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let key = {
        let target = target.clone();
        let down = down.clone();
        move |keyval: gdk::Key, keycode: u32, state: gdk::ModifierType, pressed: bool| -> glib::Propagation {
            let (Some(platform), Some(session)) = (platform, target.session()) else { return glib::Propagation::Proceed };
            let Some(code) = platform_code(platform, keycode) else { return glib::Propagation::Proceed };
            let windows_key_held = WINDOWS_KEYS.iter().any(|k| down.borrow().contains(k)) || (pressed && WINDOWS_KEYS.contains(&code));
            let modifiers = altgr(platform, modifiers(state, platform, windows_key_held), keyval.to_unicode());
            // GTK repeats key-pressed for a held key without saying so: a second press is a repeat.
            let repeat = if pressed {
                !down.borrow_mut().insert(code)
            } else {
                down.borrow_mut().remove(&code);
                false
            };
            let text = if pressed { typed_text(keyval.to_unicode(), &modifiers) } else { String::new() };
            let event = KeyEvent { code, down: pressed, repeat, text, modifiers };
            let t = std::time::Instant::now();
            if let Err(e) = session.key(&event) {
                phonestra_core::debug!("keyboard: {e}");
            }
            if phonestra_core::log::enabled(phonestra_core::log::Level::Debug) {
                let since = last_key.replace(Some(t)).map(|p| t.duration_since(p).as_millis());
                phonestra_core::debug!("key {code} {} (repeat={repeat}): core {} µs, {since:?} ms after the previous key event", if pressed { "down" } else { "up" }, t.elapsed().as_micros());
            }
            glib::Propagation::Stop
        }
    };
    let key_down = key.clone();
    keys.connect_key_pressed(move |_, keyval, keycode, state| key_down(keyval, keycode, state, true));
    keys.connect_key_released(move |_, keyval, keycode, state| {
        key(keyval, keycode, state, false);
    });
    window.add_controller(keys);

    // Let go of everything when the window loses focus (no stuck keys or buttons on the phone).
    {
        let target = target.clone();
        window.connect_is_active_notify(move |w| {
            if !w.is_active() {
                down.borrow_mut().clear();
                if let Some(session) = target.session() {
                    let _ = session.release_input();
                }
            }
        });
    }

    // ---- mouse ----
    let last: Rc<RefCell<(f32, f32)>> = Rc::new(RefCell::new((0.5, 0.5)));
    let size = |p: &gtk::Picture| (f64::from(p.width()), f64::from(p.height()));

    let motion = gtk::EventControllerMotion::new();
    {
        let target = target.clone();
        let last = last.clone();
        let picture = picture.clone();
        motion.connect_motion(move |_, x, y| {
            let (Some(session), Some(video)) = (target.session(), target.video_size()) else { return };
            if let Some((fx, fy)) = to_video(x, y, size(&picture), video, false) {
                *last.borrow_mut() = (fx, fy);
                let _ = session.mouse_move(fx, fy);
            }
        });
    }
    picture.add_controller(motion);

    let click = gtk::GestureClick::new();
    click.set_button(0); // every button
    let button = {
        let target = target.clone();
        let last = last.clone();
        let picture = picture.clone();
        move |gesture: &gtk::GestureClick, x: f64, y: f64, pressed: bool| {
            let (Some(session), Some(video)) = (target.session(), target.video_size()) else { return };
            let Some(button) = mouse_button(gesture.current_button()) else { return };
            // A press must land on the picture; a release counts wherever it is.
            let Some((fx, fy)) = to_video(x, y, size(&picture), video, !pressed) else { return };
            if pressed {
                picture.grab_focus();
            }
            *last.borrow_mut() = (fx, fy);
            let _ = session.mouse_button(button, pressed, fx, fy);
        }
    };
    let button_down = button.clone();
    click.connect_pressed(move |g, _, x, y| button_down(g, x, y, true));
    click.connect_released(move |g, _, x, y| button(g, x, y, false));
    picture.add_controller(click);

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    scroll.connect_scroll(move |controller, dx, dy| {
        let Some(session) = target.session() else { return glib::Propagation::Proceed };
        let (nx, ny) = scroll_notches(dx, dy, controller.unit());
        let (fx, fy) = *last.borrow();
        let _ = session.scroll(fx, fy, nx, ny);
        glib::Propagation::Stop
    });
    picture.add_controller(scroll);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdk_keycodes_become_platform_codes() {
        // kVK_ANSI_A is 0 on macOS; KEY_A is 30 in evdev, 38 as an X11/Wayland keycode.
        assert_eq!(platform_code(Platform::MacOs, 0), Some(0));
        assert_eq!(platform_code(Platform::Linux, 38), Some(30));
        assert_eq!(platform_code(Platform::Linux, 3), None);
    }

    #[test]
    fn command_is_meta_on_macos_super_on_linux_and_the_windows_key_on_windows() {
        let state = gdk::ModifierType::META_MASK | gdk::ModifierType::SHIFT_MASK;
        let m = modifiers(state, Platform::MacOs, false);
        assert!(m.command && m.shift && !m.control && !m.option);
        assert!(!modifiers(state, Platform::Linux, false).command);
        assert!(modifiers(gdk::ModifierType::SUPER_MASK, Platform::Linux, false).command);
        assert!(modifiers(gdk::ModifierType::ALT_MASK | gdk::ModifierType::LOCK_MASK, Platform::Linux, false).option);
        // GDK on Windows never sets Super: the held Windows key decides.
        assert!(!modifiers(gdk::ModifierType::SUPER_MASK, Platform::Windows, false).command);
        assert!(modifiers(gdk::ModifierType::empty(), Platform::Windows, true).command);
    }

    #[test]
    fn altgr_on_windows_types_the_character() {
        let ctrl_alt = Modifiers { shift: false, control: true, option: true, command: false, caps_lock: false };
        let m = altgr(Platform::Windows, ctrl_alt, Some('@'));
        assert!(!m.control && !m.option);
        assert_eq!(typed_text(Some('@'), &m), "@");
        // A real Ctrl+Alt shortcut (no character), and other systems, keep their modifiers.
        assert!(altgr(Platform::Windows, ctrl_alt, None).control);
        assert!(altgr(Platform::Linux, ctrl_alt, Some('@')).control);
        assert!(altgr(Platform::Windows, Modifiers { option: false, ..ctrl_alt }, Some('c')).control, "Ctrl alone");
    }

    #[test]
    fn windows_virtual_keys_become_scan_codes_only_on_windows() {
        // VK_A: scan code 0x1E on a US layout; off Windows there is no layout to ask.
        assert_eq!(platform_code(Platform::Windows, 0x41), if cfg!(windows) { Some(0x1E) } else { None });
    }

    #[test]
    fn text_only_for_printable_keys_without_command_or_control() {
        let plain = Modifiers { shift: false, control: false, option: false, command: false, caps_lock: false };
        assert_eq!(typed_text(Some('é'), &plain), "é");
        assert_eq!(typed_text(Some('\r'), &plain), "");
        assert_eq!(typed_text(None, &plain), "");
        assert_eq!(typed_text(Some('c'), &Modifiers { command: true, ..plain }), "");
        assert_eq!(typed_text(Some('c'), &Modifiers { control: true, ..plain }), "");
    }

    #[test]
    fn positions_are_fractions_of_the_letterboxed_video() {
        // 1920x1200 video in a 1000x1000 widget: 1000x625, bars of 187.5 above and below.
        let v = (1920, 1200);
        let at = |x, y, clamp| to_video(x, y, (1000.0, 1000.0), v, clamp);
        let near = |p: Option<(f32, f32)>, x: f32, y: f32| p.is_some_and(|(a, b)| (a - x).abs() < 1e-5 && (b - y).abs() < 1e-5);
        assert!(near(at(0.0, 187.5, false), 0.0, 0.0), "top-left corner: {:?}", at(0.0, 187.5, false));
        assert!(near(at(500.0, 500.0, false), 0.5, 0.5));
        assert!(near(at(1000.0, 812.5, false), 1.0, 1.0), "bottom-right corner");
        assert_eq!(at(500.0, 100.0, false), None, "in the bar");
        assert!(near(at(500.0, 100.0, true), 0.5, 0.0), "clamped");
        assert_eq!(to_video(1.0, 1.0, (0.0, 0.0), v, true), None);
    }

    #[test]
    fn scrolling_up_is_positive_for_the_core() {
        assert_eq!(scroll_notches(0.0, -1.0, gdk::ScrollUnit::Wheel), (0.0, 1.0));
        assert_eq!(scroll_notches(40.0, 20.0, gdk::ScrollUnit::Surface), (2.0, -1.0));
    }

    #[test]
    fn gdk_buttons() {
        assert_eq!(mouse_button(1), Some(MouseButton::Left));
        assert_eq!(mouse_button(3), Some(MouseButton::Right));
        assert_eq!(mouse_button(9), Some(MouseButton::Forward));
        assert_eq!(mouse_button(4), None);
    }
}
