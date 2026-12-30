//! Platform-neutral input model → scrcpy control messages (PROTOCOL.md §6.3, D-020).
//!
//! The hosts pass *raw* platform events (key code, the characters the computer's layout
//! produced, modifier state; pointer positions normalised to the video picture). Everything
//! that must behave the same on macOS and Linux lives here and is unit-tested:
//! - key code → USB HID usage, per platform ([`keymap`]);
//! - modifier mapping (Mac ⌘ → Ctrl, …);
//! - character → (HID usage, modifiers) for the *phone-side* layout, which is how a Mac British
//!   keyboard types correctly against Android's PC-style "English (UK)" layout;
//! - the HID keyboard state (pressed keys, 8-byte reports, roll-over), Caps Lock sync;
//! - mouse button state → touch/hover/scroll messages.
//!
//! Nothing here does I/O: [`Keyboard`] and [`Mouse`] return the control messages to send, and
//! [`crate::session::Session`] writes them.

use crate::control::{ControlMessage, POINTER_ID_MOUSE};

/// Which table maps the host's key codes to HID usages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// `NSEvent.keyCode` (Carbon `kVK_*` virtual key codes).
    MacOs,
    /// Linux evdev key codes (`KEY_*`), for the GTK app (Phase 5).
    Linux,
    /// Windows keyboard scan codes (set 1), extended keys as `0xE0xx`, as
    /// `MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX)` returns them ([`windows_scan_code`]). By physical
    /// position, like the others (D-028).
    Windows,
}

/// Windows: the scan code of the key that gives virtual-key code `vk`, the positional code
/// [`Platform::Windows`] expects. GTK reports virtual-key codes on Windows
/// (`gdk/win32/gdkevents-win32.c:1750`), and those follow the layout (on AZERTY the key in Q's
/// place is `VK_A`), so most go through the current layout (`MapVirtualKeyW`). The navigation
/// and other extended keys don't depend on the layout, and `MapVirtualKeyW` can't tell them from
/// the keypad (it returns 0x4B, keypad 4's code, for `VK_LEFT`; measured on Windows CI): those
/// come from [`windows_fixed_scan_code`]. `None` off Windows for the others, and for keys
/// without a scan code.
pub fn windows_scan_code(vk: u32) -> Option<u16> {
    windows_fixed_scan_code(vk).or_else(|| crate::sys::scan_code_from_vk(vk))
}

/// The extended keys' scan codes by virtual-key code (`WinUser.h` `VK_*` values; scan codes as
/// in [`keymap`]'s extended table). GDK already gives right Ctrl and Alt as `VK_RCONTROL` and
/// `VK_RMENU` (`gdk/win32/gdkevents-win32.c:1782-1799`).
pub fn windows_fixed_scan_code(vk: u32) -> Option<u16> {
    Some(match vk {
        0x13 => 0xE11D, // VK_PAUSE
        0x21 => 0xE049, // VK_PRIOR (Page Up)
        0x22 => 0xE051, // VK_NEXT (Page Down)
        0x23 => 0xE04F, // VK_END
        0x24 => 0xE047, // VK_HOME
        0x25 => 0xE04B, // VK_LEFT
        0x26 => 0xE048, // VK_UP
        0x27 => 0xE04D, // VK_RIGHT
        0x28 => 0xE050, // VK_DOWN
        0x2C => 0xE037, // VK_SNAPSHOT (Print Screen)
        0x2D => 0xE052, // VK_INSERT
        0x2E => 0xE053, // VK_DELETE
        0x5B => 0xE05B, // VK_LWIN
        0x5C => 0xE05C, // VK_RWIN
        0x5D => 0xE05D, // VK_APPS (Menu)
        0x6F => 0xE035, // VK_DIVIDE (keypad /)
        0x90 => 0x0045, // VK_NUMLOCK
        0xA3 => 0xE01D, // VK_RCONTROL
        0xA5 => 0xE038, // VK_RMENU (right Alt, AltGr)
        _ => return None,
    })
}

/// Physical keyboard shape on the host (`KBGetLayoutType` on macOS). ISO keyboards have the
/// extra key left of Z and a different key left of Return; Apple also swaps two key codes there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardShape {
    Ansi,
    Iso,
    Jis,
}

/// The layout selected on the phone for "Phonestra Keyboard" (D-020). Determines which HID key
/// produces which character on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhoneLayout {
    /// Android "English (UK)" (a PC UK layout): Shift+2 = ", Shift+' = @, # has its own key.
    #[default]
    EnglishUk,
    /// Android "English (US)", the default for a new keyboard.
    EnglishUs,
}

impl PhoneLayout {
    /// Android's descriptor for this layout, as `IInputManager.getKeyboardLayouts()` lists it on
    /// the phone (Phase 3; the system's InputDevices package, same names as AOSP). The phone
    /// helper sets it for "Phonestra Keyboard" (SET_KEYBOARD_LAYOUT, PROTOCOL.md §8; D-020).
    pub fn android_descriptor(self) -> &'static str {
        match self {
            PhoneLayout::EnglishUk => "com.android.inputdevices/com.android.inputdevices.InputDeviceReceiver/keyboard_layout_english_uk",
            PhoneLayout::EnglishUs => "com.android.inputdevices/com.android.inputdevices.InputDeviceReceiver/keyboard_layout_english_us",
        }
    }
}

/// What a host modifier key becomes on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneModifier {
    Ctrl,
    Alt,
    Meta,
    /// The key is not forwarded.
    None,
}

/// Modifier mapping. Default for macOS: ⌘ → Ctrl, ⌃ → Ctrl, ⌥ → Alt (D-020; plan Architecture 6).
/// Linux default: identity (Super → Meta).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModifierMap {
    /// macOS ⌘ / Linux Super.
    pub command: PhoneModifier,
    pub control: PhoneModifier,
    pub option: PhoneModifier,
}

impl ModifierMap {
    pub fn default_for(platform: Platform) -> Self {
        match platform {
            Platform::MacOs => ModifierMap { command: PhoneModifier::Ctrl, control: PhoneModifier::Ctrl, option: PhoneModifier::Alt },
            // The Windows key plays ⌘'s part on Linux and Windows.
            Platform::Linux | Platform::Windows => ModifierMap { command: PhoneModifier::Meta, control: PhoneModifier::Ctrl, option: PhoneModifier::Alt },
        }
    }
}

/// Host modifier state at the time of a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    /// macOS ⌃ / Linux Ctrl.
    pub control: bool,
    /// macOS ⌥ / Linux Alt.
    pub option: bool,
    /// macOS ⌘ / Linux Super.
    pub command: bool,
    pub caps_lock: bool,
}

/// One raw key event from the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    /// Platform key code (see [`Platform`]). Modifier keys arrive as their own events.
    pub code: u16,
    pub down: bool,
    /// The host's auto-repeat. Dropped: Android repeats held keys itself (PROTOCOL.md §6.3).
    pub repeat: bool,
    /// What the host layout produced for this key (`NSEvent.characters`), empty for non-printing
    /// keys and key-ups. Used for printable characters typed without ⌘/⌃ (D-020).
    pub text: String,
    pub modifiers: Modifiers,
}

/// Key code and character tables. Pure data + lookups, unit-tested key by key.
pub mod keymap {
    use super::{KeyboardShape, PhoneLayout, Platform};

    /// HID modifier bits in byte 0 of the report (`C/hid/hid_keyboard.c:8-16`).
    pub const MOD_LCTRL: u8 = 0x01;
    pub const MOD_LSHIFT: u8 = 0x02;
    pub const MOD_LALT: u8 = 0x04;
    pub const MOD_LMETA: u8 = 0x08;
    pub const MOD_RCTRL: u8 = 0x10;
    pub const MOD_RSHIFT: u8 = 0x20;
    pub const MOD_RALT: u8 = 0x40; // AltGr on PC layouts
    pub const MOD_RMETA: u8 = 0x80;

    /// HID usages (USB HID Usage Tables, page 7). They are SDL's scancode numbers
    /// (`C/hid/hid_keyboard.h:12-14`); values from SDL3's `SDL_scancode.h`.
    pub const USAGE_ERROR_ROLL_OVER: u8 = 0x01; // C/hid/hid_keyboard.c:29
    pub const USAGE_V: u8 = 0x19; // SDL_SCANCODE_V = 25
    pub const USAGE_Q: u8 = 0x14; // USB HID usage tables, Keyboard page 0x07: Q
    pub const USAGE_TAB: u8 = 0x2B; // USB HID usage tables, Keyboard page 0x07: Tab
    pub const USAGE_F4: u8 = 0x3D; // USB HID usage tables, Keyboard page 0x07: F4
    pub const USAGE_CAPS_LOCK: u8 = 0x39; // SDL_SCANCODE_CAPSLOCK = 57
    pub const USAGE_NUM_LOCK: u8 = 0x53; // SDL_SCANCODE_NUMLOCKCLEAR = 83
    /// First and last modifier usage (LCtrl … RGUI; SDL_SCANCODE_LCTRL = 224 … RGUI = 231).
    pub const USAGE_FIRST_MODIFIER: u8 = 0xE0;
    pub const USAGE_LAST_MODIFIER: u8 = 0xE7;
    /// The descriptor's key array covers usages 0 to `SC_HID_KEYBOARD_KEYS - 1` = 0x65
    /// (`C/hid/hid_keyboard.h:16`, `C/hid/hid_keyboard.c:107-122`).
    pub const USAGE_MAX_KEY: u8 = 0x65;

    pub fn is_modifier(usage: u8) -> bool {
        (USAGE_FIRST_MODIFIER..=USAGE_LAST_MODIFIER).contains(&usage)
    }

    /// Platform key code → HID usage (page 7). Modifier keys map to 0xE0–0xE7. `None` for keys
    /// the HID keyboard doesn't carry (e.g. Fn, media keys beyond the descriptor's 0x65).
    pub fn to_hid(platform: Platform, shape: KeyboardShape, code: u16) -> Option<u8> {
        let usage = match platform {
            Platform::MacOs => mac_to_hid(shape, code),
            Platform::Linux => linux_to_hid(shape, code),
            Platform::Windows => linux_to_hid(shape, windows_to_evdev(code)?),
        }?;
        (usage <= USAGE_MAX_KEY || is_modifier(usage)).then_some(usage)
    }

    /// macOS virtual key codes (`kVK_*`, HIToolbox `Events.h` in the macOS SDK, lines 197-328)
    /// → HID usages (SDL3 `SDL_scancode.h`, lines 63-345). Keys are mapped by *physical
    /// position*: on ISO keyboards Apple reports the top-left key as `kVK_ISO_Section` and the
    /// key left of Z as `kVK_ANSI_Grave`, so those two swap meaning with the shape, and
    /// `kVK_ANSI_Backslash` is the key left of Return (HID Non-US #).
    fn mac_to_hid(shape: KeyboardShape, code: u16) -> Option<u8> {
        let iso = shape == KeyboardShape::Iso;
        Some(match code {
            0x00 => 0x04, // kVK_ANSI_A
            0x01 => 0x16, // kVK_ANSI_S
            0x02 => 0x07, // kVK_ANSI_D
            0x03 => 0x09, // kVK_ANSI_F
            0x04 => 0x0B, // kVK_ANSI_H
            0x05 => 0x0A, // kVK_ANSI_G
            0x06 => 0x1D, // kVK_ANSI_Z
            0x07 => 0x1B, // kVK_ANSI_X
            0x08 => 0x06, // kVK_ANSI_C
            0x09 => 0x19, // kVK_ANSI_V
            // kVK_ISO_Section: ISO top-left key → Grave (top-left, SDL_SCANCODE_GRAVE = 53);
            // on other shapes the key Apple calls Section is the one left of Z → Non-US \ (100).
            0x0A => {
                if iso {
                    0x35
                } else {
                    0x64
                }
            }
            0x0B => 0x05, // kVK_ANSI_B
            0x0C => 0x14, // kVK_ANSI_Q
            0x0D => 0x1A, // kVK_ANSI_W
            0x0E => 0x08, // kVK_ANSI_E
            0x0F => 0x15, // kVK_ANSI_R
            0x10 => 0x1C, // kVK_ANSI_Y
            0x11 => 0x17, // kVK_ANSI_T
            0x12 => 0x1E, // kVK_ANSI_1
            0x13 => 0x1F, // kVK_ANSI_2
            0x14 => 0x20, // kVK_ANSI_3
            0x15 => 0x21, // kVK_ANSI_4
            0x16 => 0x23, // kVK_ANSI_6
            0x17 => 0x22, // kVK_ANSI_5
            0x18 => 0x2E, // kVK_ANSI_Equal
            0x19 => 0x26, // kVK_ANSI_9
            0x1A => 0x24, // kVK_ANSI_7
            0x1B => 0x2D, // kVK_ANSI_Minus
            0x1C => 0x25, // kVK_ANSI_8
            0x1D => 0x27, // kVK_ANSI_0
            0x1E => 0x30, // kVK_ANSI_RightBracket
            0x1F => 0x12, // kVK_ANSI_O
            0x20 => 0x18, // kVK_ANSI_U
            0x21 => 0x2F, // kVK_ANSI_LeftBracket
            0x22 => 0x0C, // kVK_ANSI_I
            0x23 => 0x13, // kVK_ANSI_P
            0x24 => 0x28, // kVK_Return
            0x25 => 0x0F, // kVK_ANSI_L
            0x26 => 0x0D, // kVK_ANSI_J
            0x27 => 0x34, // kVK_ANSI_Quote
            0x28 => 0x0E, // kVK_ANSI_K
            0x29 => 0x33, // kVK_ANSI_Semicolon
            // kVK_ANSI_Backslash: ANSI Backslash (49); on ISO the key left of Return, Non-US # (50).
            0x2A => {
                if iso {
                    0x32
                } else {
                    0x31
                }
            }
            0x2B => 0x36, // kVK_ANSI_Comma
            0x2C => 0x38, // kVK_ANSI_Slash
            0x2D => 0x11, // kVK_ANSI_N
            0x2E => 0x10, // kVK_ANSI_M
            0x2F => 0x37, // kVK_ANSI_Period
            0x30 => 0x2B, // kVK_Tab
            0x31 => 0x2C, // kVK_Space
            // kVK_ANSI_Grave: top-left on ANSI/JIS → Grave (53); left of Z on ISO → Non-US \ (100).
            0x32 => {
                if iso {
                    0x64
                } else {
                    0x35
                }
            }
            0x33 => 0x2A, // kVK_Delete (Backspace)
            0x35 => 0x29, // kVK_Escape
            0x36 => 0xE7, // kVK_RightCommand → RGUI
            0x37 => 0xE3, // kVK_Command → LGUI
            0x38 => 0xE1, // kVK_Shift → LShift
            0x39 => 0x39, // kVK_CapsLock
            0x3A => 0xE2, // kVK_Option → LAlt
            0x3B => 0xE0, // kVK_Control → LCtrl
            0x3C => 0xE5, // kVK_RightShift
            0x3D => 0xE6, // kVK_RightOption → RAlt
            0x3E => 0xE4, // kVK_RightControl
            // 0x3F kVK_Function (Fn/🌐): no HID usage, never forwarded (D-020).
            0x41 => 0x63, // kVK_ANSI_KeypadDecimal → KP_PERIOD
            0x43 => 0x55, // kVK_ANSI_KeypadMultiply
            0x45 => 0x57, // kVK_ANSI_KeypadPlus
            0x47 => 0x53, // kVK_ANSI_KeypadClear → NUMLOCKCLEAR ("clear on Mac keyboards", SDL_scancode.h:190)
            0x4B => 0x54, // kVK_ANSI_KeypadDivide
            0x4C => 0x58, // kVK_ANSI_KeypadEnter
            0x4E => 0x56, // kVK_ANSI_KeypadMinus
            // 0x51 kVK_ANSI_KeypadEquals → KP_EQUALS (103): beyond the descriptor.
            0x52 => 0x62, // kVK_ANSI_Keypad0
            0x53 => 0x59, // kVK_ANSI_Keypad1
            0x54 => 0x5A, // kVK_ANSI_Keypad2
            0x55 => 0x5B, // kVK_ANSI_Keypad3
            0x56 => 0x5C, // kVK_ANSI_Keypad4
            0x57 => 0x5D, // kVK_ANSI_Keypad5
            0x58 => 0x5E, // kVK_ANSI_Keypad6
            0x59 => 0x5F, // kVK_ANSI_Keypad7
            0x5B => 0x60, // kVK_ANSI_Keypad8
            0x5C => 0x61, // kVK_ANSI_Keypad9
            0x60 => 0x3E, // kVK_F5
            0x61 => 0x3F, // kVK_F6
            0x62 => 0x40, // kVK_F7
            0x63 => 0x3C, // kVK_F3
            0x64 => 0x41, // kVK_F8
            0x65 => 0x42, // kVK_F9
            0x67 => 0x44, // kVK_F11
            0x6D => 0x43, // kVK_F10
            0x6E => 0x65, // kVK_ContextualMenu → APPLICATION
            0x6F => 0x45, // kVK_F12
            0x72 => 0x49, // kVK_Help → INSERT ("help on some Mac keyboards", SDL_scancode.h:178)
            0x73 => 0x4A, // kVK_Home
            0x74 => 0x4B, // kVK_PageUp
            0x75 => 0x4C, // kVK_ForwardDelete → DELETE
            0x76 => 0x3D, // kVK_F4
            0x77 => 0x4D, // kVK_End
            0x78 => 0x3B, // kVK_F2
            0x79 => 0x4E, // kVK_PageDown
            0x7A => 0x3A, // kVK_F1
            0x7B => 0x50, // kVK_LeftArrow
            0x7C => 0x4F, // kVK_RightArrow
            0x7D => 0x51, // kVK_DownArrow
            0x7E => 0x52, // kVK_UpArrow
            // F13–F20, volume keys, JIS Yen/Underscore/KeypadComma/Eisu/Kana: usages above 0x65.
            _ => return None,
        })
    }

    /// Linux's HID usage → evdev table for usages 0..=0x65: `hid_keyboard[]` in the kernel's
    /// `drivers/hid/hid-input.c` (lines 27-44 at the time of writing), 0 = no key. The evdev
    /// numbers are `KEY_*` from `linux/input-event-codes.h`. HID → evdev is what the kernel does
    /// for our UHID keyboard on the phone, so the host side simply inverts it.
    #[rustfmt::skip]
    pub(super) const LINUX_HID_TO_EVDEV: [u16; 0x66] = [
          0,  0,  0,  0, 30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38,
         50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44,  2,  3,
          4,  5,  6,  7,  8,  9, 10, 11, 28,  1, 14, 15, 57, 12, 13, 26,
         27, 43, 43, 39, 40, 41, 51, 52, 53, 58, 59, 60, 61, 62, 63, 64,
         65, 66, 67, 68, 87, 88, 99, 70,119,110,102,104,111,107,109,106,
        105,108,103, 69, 98, 55, 74, 78, 96, 79, 80, 81, 75, 76, 77, 71,
         72, 73, 82, 83, 86,127,
    ];
    /// The same table's entries for 0xE0–0xE7 (LCtrl, LShift, LAlt, LMeta, RCtrl, RShift, RAlt, RMeta).
    pub(super) const LINUX_MODIFIERS_TO_EVDEV: [u16; 8] = [29, 42, 56, 125, 97, 54, 100, 126];
    /// `KEY_BACKSLASH` (input-event-codes.h): the kernel maps both HID 0x31 (ANSI \) and 0x32
    /// (ISO Non-US #, left of Return) to it, so the shape decides.
    const KEY_BACKSLASH: u16 = 43;

    fn linux_to_hid(shape: KeyboardShape, code: u16) -> Option<u8> {
        if code == 0 {
            return None;
        }
        if code == KEY_BACKSLASH {
            return Some(if shape == KeyboardShape::Iso { 0x32 } else { 0x31 });
        }
        if let Some(i) = LINUX_MODIFIERS_TO_EVDEV.iter().position(|&c| c == code) {
            return Some(USAGE_FIRST_MODIFIER + i as u8);
        }
        LINUX_HID_TO_EVDEV.iter().position(|&c| c == code).map(|u| u as u8)
    }

    /// Windows scan codes (set 1) → Linux evdev codes. Linux numbered its keys after these scan
    /// codes, so a plain (one-byte) scan code *is* the evdev code: A = 0x1E = `KEY_A` 30, F12 =
    /// 0x58 = `KEY_F12` 88, the key left of Z = 0x56 = `KEY_102ND` 86. The extended (`0xE0xx`)
    /// keys have their own evdev codes: the pairs below are Microsoft's scan codes ("Keyboard Scan
    /// Code Specification", scan code set 1) with `input-event-codes.h`'s names. Pause sends
    /// `E1 1D 45`; `MapVirtualKeyW` reports it as `0xE11D`.
    const WINDOWS_EXTENDED_TO_EVDEV: [(u16, u16); 20] = [
        (0xE01C, 96),  // keypad Enter: KEY_KPENTER
        (0xE01D, 97),  // right Ctrl: KEY_RIGHTCTRL
        (0xE035, 98),  // keypad /: KEY_KPSLASH
        (0xE037, 99),  // Print Screen: KEY_SYSRQ
        (0xE038, 100), // right Alt (AltGr): KEY_RIGHTALT
        (0xE045, 69),  // Num Lock (reported extended): KEY_NUMLOCK
        (0xE047, 102), // Home: KEY_HOME
        (0xE048, 103), // Up: KEY_UP
        (0xE049, 104), // Page Up: KEY_PAGEUP
        (0xE04B, 105), // Left: KEY_LEFT
        (0xE04D, 106), // Right: KEY_RIGHT
        (0xE04F, 107), // End: KEY_END
        (0xE050, 108), // Down: KEY_DOWN
        (0xE051, 109), // Page Down: KEY_PAGEDOWN
        (0xE052, 110), // Insert: KEY_INSERT
        (0xE053, 111), // Delete: KEY_DELETE
        (0xE05B, 125), // left Windows: KEY_LEFTMETA
        (0xE05C, 126), // right Windows: KEY_RIGHTMETA
        (0xE05D, 127), // Menu: KEY_COMPOSE
        (0xE11D, 119), // Pause: KEY_PAUSE
    ];

    fn windows_to_evdev(code: u16) -> Option<u16> {
        match code {
            0 => None,
            1..=0x7F => Some(code),
            _ => WINDOWS_EXTENDED_TO_EVDEV.iter().find(|&&(sc, _)| sc == code).map(|&(_, evdev)| evdev),
        }
    }

    // ---- phone-side layouts ----------------------------------------------------------------
    //
    // Source: the phone's own `InputDevices.apk` (`/system/priv-app/InputDevices/`, Android 17,
    // One UI 9, build S928BXXU6EZJB), `res/raw/keyboard_layout_english_uk.kcm` and
    // `keyboard_layout_english_us.kcm`, both `type OVERLAY` on `/system/usr/keychars/Generic.kcm`.
    // The US file is identical to AOSP main's; the UK file is *older* than AOSP main's, which
    // has since turned GRAVE into a dead key and added AltGr accents, so a future Android
    // update may change this table.
    // Android key names → Linux scancodes: the phone's `/system/usr/keylayout/Generic.kl`
    // (`key 41 GRAVE`, `key 43 BACKSLASH`, `key 86 BACKSLASH`, `key 100 ALT_RIGHT`); Linux
    // scancodes → HID usages: the kernel table above. So:
    // - GRAVE = KEY_GRAVE 41 = HID 0x35;
    // - BACKSLASH = KEY_BACKSLASH 43 (HID 0x31 *and* 0x32) and KEY_102ND 86 (HID 0x64);
    // - the UK layout remaps scancode 43 to POUND (`map key 43 POUND`): on the phone HID
    //   0x31/0x32 type # and ~, and HID 0x64 types \ and |;
    // - AltGr is right Alt (`ralt`).
    // Dead keys (combining marks) are never typed; the tables reject them in case a layout has them.

    const N: char = '\0';
    /// (usage, [base, Shift, AltGr, Shift+AltGr]). Rows whose base is a lower-case letter follow
    /// Caps Lock (`shift, capslock` / `shift+capslock` in the .kcm files).
    type Row = (u8, [char; 4]);

    #[rustfmt::skip]
    const ENGLISH_US: &[Row] = &[
        (0x04, ['a', 'A', N, N]), (0x05, ['b', 'B', N, N]), (0x06, ['c', 'C', N, N]), (0x07, ['d', 'D', N, N]),
        (0x08, ['e', 'E', N, N]), (0x09, ['f', 'F', N, N]), (0x0A, ['g', 'G', N, N]), (0x0B, ['h', 'H', N, N]),
        (0x0C, ['i', 'I', N, N]), (0x0D, ['j', 'J', N, N]), (0x0E, ['k', 'K', N, N]), (0x0F, ['l', 'L', N, N]),
        (0x10, ['m', 'M', N, N]), (0x11, ['n', 'N', N, N]), (0x12, ['o', 'O', N, N]), (0x13, ['p', 'P', N, N]),
        (0x14, ['q', 'Q', N, N]), (0x15, ['r', 'R', N, N]), (0x16, ['s', 'S', N, N]), (0x17, ['t', 'T', N, N]),
        (0x18, ['u', 'U', N, N]), (0x19, ['v', 'V', N, N]), (0x1A, ['w', 'W', N, N]), (0x1B, ['x', 'X', N, N]),
        (0x1C, ['y', 'Y', N, N]), (0x1D, ['z', 'Z', N, N]),
        (0x1E, ['1', '!', N, N]), (0x1F, ['2', '@', N, N]), (0x20, ['3', '#', N, N]), (0x21, ['4', '$', N, N]),
        (0x22, ['5', '%', N, N]), (0x23, ['6', '^', N, N]), (0x24, ['7', '&', N, N]), (0x25, ['8', '*', N, N]),
        (0x26, ['9', '(', N, N]), (0x27, ['0', ')', N, N]),
        (0x2C, [' ', N, N, N]), // Generic.kcm SPACE: base only
        (0x2D, ['-', '_', N, N]), (0x2E, ['=', '+', N, N]), (0x2F, ['[', '{', N, N]), (0x30, [']', '}', N, N]),
        (0x31, ['\\', '|', N, N]), (0x32, ['\\', '|', N, N]),
        (0x33, [';', ':', N, N]), (0x34, ['\'', '"', N, N]), (0x35, ['`', '~', N, N]),
        (0x36, [',', '<', N, N]), (0x37, ['.', '>', N, N]), (0x38, ['/', '?', N, N]),
        (0x64, ['\\', '|', N, N]),
    ];

    #[rustfmt::skip]
    const ENGLISH_UK: &[Row] = &[
        (0x04, ['a', 'A', 'á', 'Á']), (0x05, ['b', 'B', N, N]), (0x06, ['c', 'C', N, N]), (0x07, ['d', 'D', N, N]),
        (0x08, ['e', 'E', 'é', 'É']), (0x09, ['f', 'F', N, N]), (0x0A, ['g', 'G', N, N]), (0x0B, ['h', 'H', N, N]),
        (0x0C, ['i', 'I', 'í', 'Í']), (0x0D, ['j', 'J', N, N]), (0x0E, ['k', 'K', N, N]), (0x0F, ['l', 'L', N, N]),
        (0x10, ['m', 'M', N, N]), (0x11, ['n', 'N', N, N]), (0x12, ['o', 'O', 'ó', 'Ó']), (0x13, ['p', 'P', N, N]),
        (0x14, ['q', 'Q', N, N]), (0x15, ['r', 'R', N, N]), (0x16, ['s', 'S', N, N]), (0x17, ['t', 'T', N, N]),
        (0x18, ['u', 'U', 'ú', 'Ú']), (0x19, ['v', 'V', N, N]), (0x1A, ['w', 'W', N, N]), (0x1B, ['x', 'X', N, N]),
        (0x1C, ['y', 'Y', N, N]), (0x1D, ['z', 'Z', N, N]),
        (0x1E, ['1', '!', N, N]), (0x1F, ['2', '"', N, N]), (0x20, ['3', '£', N, N]), (0x21, ['4', '$', '€', N]),
        (0x22, ['5', '%', N, N]), (0x23, ['6', '^', N, N]), (0x24, ['7', '&', N, N]), (0x25, ['8', '*', N, N]),
        (0x26, ['9', '(', N, N]), (0x27, ['0', ')', N, N]),
        (0x2C, [' ', N, N, N]),
        (0x2D, ['-', '_', N, N]), (0x2E, ['=', '+', N, N]), (0x2F, ['[', '{', N, N]), (0x30, [']', '}', N, N]),
        // POUND (scancode 43 = HID 0x31 and 0x32); 0x32 first: it is the key's ISO position.
        (0x32, ['#', '~', '\\', '|']), (0x31, ['#', '~', '\\', '|']),
        (0x33, [';', ':', N, N]), (0x34, ['\'', '@', N, N]), (0x35, ['`', '¬', '¦', N]),
        (0x36, [',', '<', N, N]), (0x37, ['.', '>', N, N]), (0x38, ['/', '?', N, N]),
        // BACKSLASH (KEY_102ND 86 = HID 0x64, left of Z)
        (0x64, ['\\', '|', N, N]),
    ];

    fn table(layout: PhoneLayout) -> &'static [Row] {
        match layout {
            PhoneLayout::EnglishUk => ENGLISH_UK,
            PhoneLayout::EnglishUs => ENGLISH_US,
        }
    }

    /// Modifier bits for each column of a [`Row`].
    const LEVEL_MODS: [u8; 4] = [0, MOD_LSHIFT, MOD_RALT, MOD_LSHIFT | MOD_RALT];

    fn is_letter_row(row: &Row) -> bool {
        row.1[0].is_lowercase()
    }

    /// Combining marks are dead keys on Android: they never type a character by themselves.
    fn is_dead(c: char) -> bool {
        ('\u{300}'..='\u{36F}').contains(&c)
    }

    /// The HID key + modifier bits that type `c` on the phone with `layout`, or `None`.
    pub fn char_to_hid(layout: PhoneLayout, c: char) -> Option<(u8, u8)> {
        char_to_hid_caps(layout, c, false)
    }

    /// [`char_to_hid`] with the phone's Caps Lock state: for letters Caps Lock inverts Shift.
    pub fn char_to_hid_caps(layout: PhoneLayout, c: char, caps_lock: bool) -> Option<(u8, u8)> {
        if c == N || is_dead(c) {
            return None;
        }
        // Prefer the plainest combination: all keys' base level first, then Shift, AltGr, Shift+AltGr.
        let rows = table(layout);
        for (level, &mods) in LEVEL_MODS.iter().enumerate() {
            if let Some(row) = rows.iter().find(|r| r.1[level] == c) {
                let flip = caps_lock && is_letter_row(row);
                return Some((row.0, if flip { mods ^ MOD_LSHIFT } else { mods }));
            }
        }
        None
    }

    /// What pressing `usage` with the report modifiers `mods` types on the phone, or `None`
    /// (no character, a dead key, or Ctrl/Alt/Meta held).
    pub fn phone_char(layout: PhoneLayout, usage: u8, mods: u8, caps_lock: bool) -> Option<char> {
        if mods & !(MOD_LSHIFT | MOD_RSHIFT | MOD_RALT) != 0 {
            return None;
        }
        let row = table(layout).iter().find(|r| r.0 == usage)?;
        let mut shift = mods & (MOD_LSHIFT | MOD_RSHIFT) != 0;
        if caps_lock && is_letter_row(row) {
            shift = !shift;
        }
        let level = usize::from(shift) + 2 * usize::from(mods & MOD_RALT != 0);
        let c = row.1[level];
        (c != N && !is_dead(c)).then_some(c)
    }

    #[cfg(test)]
    pub(super) fn rows(layout: PhoneLayout) -> &'static [(u8, [char; 4])] {
        table(layout)
    }
}

/// scrcpy's boot-keyboard report descriptor (`C/hid/hid_keyboard.c:54-125`, with
/// `SC_HID_KEYBOARD_KEYS` = 0x66 and 6 key slots).
pub const KEYBOARD_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01,
    0x95, 0x08, 0x81, 0x02, 0x75, 0x08, 0x95, 0x01, 0x81, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x75, 0x01,
    0x95, 0x05, 0x91, 0x02, 0x75, 0x03, 0x95, 0x01, 0x91, 0x01, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x15, 0x00,
    0x25, 0x65, 0x75, 0x08, 0x95, 0x06, 0x81, 0x00, 0xC0,
];
/// UHID id of the keyboard (`C/hid/hid_keyboard.h:18`).
pub const KEYBOARD_UHID_ID: u16 = 1;
/// Device name shown in the phone's physical-keyboard settings (D-020).
pub const KEYBOARD_NAME: &str = "Phonestra Keyboard";
/// Key slots in a report (`SC_HID_KEYBOARD_MAX_KEYS`, `C/hid/hid_keyboard.c:24`).
const MAX_KEYS: usize = 6;
/// Report size: modifiers, reserved, 6 keys (`C/hid/hid_keyboard.c:18-26`).
const REPORT_SIZE: usize = 2 + MAX_KEYS;
/// LED output report bits (`C/uhid/keyboard_uhid.c:91-100`).
const LED_NUM_LOCK: u8 = 0x01;
const LED_CAPS_LOCK: u8 = 0x02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardConfig {
    pub platform: Platform,
    pub shape: KeyboardShape,
    pub phone_layout: PhoneLayout,
    pub modifiers: ModifierMap,
}

impl KeyboardConfig {
    /// ANSI shape, English (UK) on the phone, the platform's default modifier map.
    pub fn default_for(platform: Platform) -> Self {
        KeyboardConfig { platform, shape: KeyboardShape::Ansi, phone_layout: PhoneLayout::default(), modifiers: ModifierMap::default_for(platform) }
    }
}

/// How a key-down is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeyAction {
    /// The key's own HID usage, with the host's (mapped) modifiers.
    Positional(u8),
    /// A character typed by another key and modifiers on the phone (D-020).
    Translated(u8, u8),
    /// Several characters at once (e.g. a dead key's accent plus a letter): press and release each.
    Taps(Vec<(u8, u8)>),
    /// INJECT_TEXT: the phone layout can't type it.
    Text(String),
    Ignore,
}



/// HID keyboard state machine. Feed it host key events; it returns the control messages to send
/// (UHID_INPUT reports, or INJECT_TEXT for characters the phone layout can't type).
pub struct Keyboard {
    config: KeyboardConfig,
    /// Host modifier keys held: bit `n` = host usage `0xE0 + n` (before mapping).
    host_mods: u8,
    /// Non-modifier keys held, in press order: (host key code, HID usage pressed for it). The
    /// key-up releases exactly this usage, whatever the modifiers are by then.
    held: Vec<(u16, u8)>,
    /// While the latest key-down was a translated character and is still held: (its host code,
    /// the modifier byte its combination needs). Replaces the host's modifiers in reports.
    override_mods: Option<(u16, u8)>,
    /// The phone's Caps Lock / Num Lock as last reported by its LED output report, or as set by
    /// our own toggles since.
    phone_caps: bool,
    phone_num: bool,
    /// The last report sent; identical reports are not repeated.
    last_report: [u8; REPORT_SIZE],
    /// ⌘ went down with nothing else held and nothing else has happened since: on its key-up,
    /// send a Meta tap (opens the DeX app drawer, as Phase 0's ⌘ → Meta did).
    command_alone: bool,
}

impl Keyboard {
    pub fn new(config: KeyboardConfig) -> Self {
        Keyboard { config, host_mods: 0, held: Vec::new(), override_mods: None, phone_caps: false, phone_num: false, last_report: [0; REPORT_SIZE], command_alone: false }
    }

    pub fn config(&self) -> KeyboardConfig {
        self.config
    }

    /// Change the configuration (phone layout, modifier map, shape). Returns the messages that
    /// release everything held under the old one; Caps/Num Lock knowledge is kept.
    pub fn set_config(&mut self, config: KeyboardConfig) -> Vec<ControlMessage> {
        let out = self.release_all();
        self.config = config;
        out
    }

    /// UHID_CREATE for this keyboard (name, descriptor). Vendor and product stay 0, as in scrcpy
    /// (`C/uhid/keyboard_uhid.c:148-152`); the name is what the phone shows and remembers.
    pub fn create_message(&self) -> ControlMessage {
        ControlMessage::UhidCreate {
            id: KEYBOARD_UHID_ID,
            vendor: 0,
            product: 0,
            name: KEYBOARD_NAME.to_string(),
            report_descriptor: KEYBOARD_REPORT_DESCRIPTOR.to_vec(),
        }
    }

    /// UHID_DESTROY.
    pub fn destroy_message(&self) -> ControlMessage {
        ControlMessage::UhidDestroy { id: KEYBOARD_UHID_ID }
    }

    /// Rules (D-020):
    /// - `repeat` events → nothing;
    /// - a printable character (`text` non-empty, no ⌘/⌃ held) whose positional key would give a
    ///   different character on the phone → press/release the [`keymap::char_to_hid`] combo
    ///   instead; if the phone layout can't type it → [`ControlMessage::InjectText`] (with ⌥ held:
    ///   the key goes positionally, as Alt+key);
    /// - everything else → positional HID usage, modifiers through the [`ModifierMap`];
    /// - more than 6 keys → ErrorRollOver (0x01) in all slots (`C/hid/hid_keyboard.c:28-29`).
    ///
    /// Caps Lock is never forwarded as a key: before every event the phone's Caps Lock is
    /// toggled to match `event.modifiers.caps_lock` ([`Self::sync_caps_lock`]), so it doesn't
    /// matter how the host reports the Caps Lock key itself. Unknown keys (Fn, F13+) are ignored.
    pub fn handle(&mut self, event: &KeyEvent) -> Vec<ControlMessage> {
        let mut out = Vec::new();
        if event.repeat {
            return out;
        }
        let usage = keymap::to_hid(self.config.platform, self.config.shape, event.code);
        out.extend(self.sync_caps_lock(event.modifiers.caps_lock));
        if usage == Some(keymap::USAGE_CAPS_LOCK) {
            return out;
        }
        if let Some(u) = usage.filter(|&u| keymap::is_modifier(u)) {
            let bit = 1u8 << (u - keymap::USAGE_FIRST_MODIFIER);
            // Host ⌘ = left/right GUI (0xE3 / 0xE7).
            let is_command = u == keymap::USAGE_FIRST_MODIFIER + 3 || u == keymap::USAGE_FIRST_MODIFIER + 7;
            if event.down {
                self.command_alone = is_command && self.held.is_empty() && self.host_mods & !bit == 0;
                self.host_mods |= bit;
                self.override_mods = None;
            } else {
                self.host_mods &= !bit;
            }
            self.push_report(&mut out);
            if !event.down && is_command && std::mem::take(&mut self.command_alone) && self.config.modifiers.command != PhoneModifier::Meta {
                // Lone ⌘ tap → Meta tap: Android's "all apps" gesture (FINDINGS §12).
                let keys = self.held_usages();
                let mods = self.phone_mods() | keymap::MOD_LMETA;
                self.emit(&mut out, Self::build_report(mods, &keys));
                self.push_report(&mut out);
            }
            return out;
        }
        if event.down {
            self.command_alone = false;
        }
        // The modifier flags on the event are the truth: a modifier pressed before the window
        // had focus (or a lost flagsChanged) must still apply, and one released elsewhere must
        // not stick.
        self.reconcile_mods(&event.modifiers);
        if !event.down {
            if let Some(i) = self.held.iter().position(|&(code, _)| code == event.code) {
                self.held.remove(i);
                if self.override_mods.is_some_and(|(code, _)| code == event.code) {
                    self.override_mods = None;
                }
                self.push_report(&mut out);
            }
            return out;
        }
        // Key down. A second down without an up (lost key-up) replaces the first.
        self.held.retain(|&(code, _)| code != event.code);
        self.override_mods = None;
        match self.classify(event, usage) {
            KeyAction::Positional(u) => {
                self.held.push((event.code, u));
                self.push_report(&mut out);
            }
            KeyAction::Translated(u, mods) => {
                self.held.push((event.code, u));
                self.override_mods = Some((event.code, mods));
                self.push_report(&mut out);
            }
            KeyAction::Taps(combos) => {
                for (u, mods) in combos {
                    let mut keys = self.held_usages();
                    keys.push(u);
                    self.emit(&mut out, Self::build_report(mods, &keys));
                    self.push_report(&mut out);
                }
            }
            KeyAction::Text(text) => out.push(ControlMessage::InjectText(text)),
            KeyAction::Ignore => {}
        }
        out
    }

    /// Align `host_mods` with the event's modifier flags: set the left key's bit for a flag that
    /// is on with neither side held, clear both sides for a flag that is off.
    fn reconcile_mods(&mut self, m: &Modifiers) {
        // Bit order of the HID modifier byte: Ctrl, Shift, Alt, Meta (left = n, right = n + 4).
        for (on, n) in [(m.control, 0u8), (m.shift, 1), (m.option, 2), (m.command, 3)] {
            let both = (1u8 << n) | (1u8 << (n + 4));
            if on && self.host_mods & both == 0 {
                self.host_mods |= 1 << n;
            } else if !on {
                self.host_mods &= !both;
            }
        }
    }

    /// Host shortcuts that mean something else on the phone (FINDINGS §12):
    /// - Mac ⌘⌥Q → **Alt+F4**, which closes the focused app on DeX (measured; ⌘Q itself quits
    ///   Phonestra, and Ctrl+Alt+Q does nothing on the phone).
    fn remap(&self, event: &KeyEvent, usage: Option<u8>) -> Option<(u8, u8)> {
        let m = &event.modifiers;
        if self.config.platform == Platform::MacOs
            && usage == Some(keymap::USAGE_Q)
            && m.command
            && m.option
            && !m.control
            && !m.shift
        {
            return Some((keymap::USAGE_F4, keymap::MOD_LALT));
        }
        None
    }

    fn classify(&self, event: &KeyEvent, usage: Option<u8>) -> KeyAction {
        if let Some((u, mods)) = self.remap(event, usage) {
            return KeyAction::Translated(u, mods);
        }
        let layout = self.config.phone_layout;
        let printable = !event.text.is_empty() && event.text.chars().all(is_printable);
        if printable && !event.modifiers.command && !event.modifiers.control {
            let mut chars = event.text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if let Some(u) = usage
                    && keymap::phone_char(layout, u, self.phone_mods(), self.phone_caps) == Some(c)
                {
                    return KeyAction::Positional(u);
                }
                if let Some((u, mods)) = keymap::char_to_hid_caps(layout, c, self.phone_caps) {
                    return KeyAction::Translated(u, mods);
                }
                // ⌥ + key the phone can't type: keep Android's Alt shortcuts working (D-020).
                if event.modifiers.option
                    && let Some(u) = usage
                {
                    return KeyAction::Positional(u);
                }
                return KeyAction::Text(event.text.clone());
            }
            let combos: Option<Vec<(u8, u8)>> = event.text.chars().map(|c| keymap::char_to_hid_caps(layout, c, self.phone_caps)).collect();
            return match combos {
                Some(combos) => KeyAction::Taps(combos),
                None => KeyAction::Text(event.text.clone()),
            };
        }
        match usage {
            Some(u) => KeyAction::Positional(u),
            None => KeyAction::Ignore,
        }
    }

    /// The host's held modifier keys, mapped to phone modifier bits. Alt always becomes *left*
    /// Alt: right Alt is AltGr on the phone's PC layouts and would type characters.
    fn phone_mods(&self) -> u8 {
        fn bits(m: PhoneModifier, right: bool) -> u8 {
            match (m, right) {
                (PhoneModifier::Ctrl, false) => keymap::MOD_LCTRL,
                (PhoneModifier::Ctrl, true) => keymap::MOD_RCTRL,
                (PhoneModifier::Alt, _) => keymap::MOD_LALT,
                (PhoneModifier::Meta, false) => keymap::MOD_LMETA,
                (PhoneModifier::Meta, true) => keymap::MOD_RMETA,
                (PhoneModifier::None, _) => 0,
            }
        }
        let map = self.config.modifiers;
        let mut m = 0;
        for n in 0..8u8 {
            if self.host_mods & (1 << n) == 0 {
                continue;
            }
            let right = n >= 4;
            m |= match n % 4 {
                0 => bits(map.control, right),
                1 => {
                    if right {
                        keymap::MOD_RSHIFT
                    } else {
                        keymap::MOD_LSHIFT
                    }
                }
                2 => bits(map.option, right),
                _ => bits(map.command, right),
            };
        }
        m
    }

    fn held_usages(&self) -> Vec<u8> {
        let mut keys: Vec<u8> = Vec::with_capacity(self.held.len());
        for &(_, u) in &self.held {
            if !keys.contains(&u) {
                keys.push(u);
            }
        }
        keys
    }

    /// `[modifiers, 0, k1 … k6]`; more than 6 keys → ErrorRollOver in every slot
    /// (`C/hid/hid_keyboard.c:280-302`).
    fn build_report(mods: u8, keys: &[u8]) -> [u8; REPORT_SIZE] {
        let mut r = [0u8; REPORT_SIZE];
        r[0] = mods;
        if keys.len() > MAX_KEYS {
            r[2..].fill(keymap::USAGE_ERROR_ROLL_OVER);
        } else {
            r[2..2 + keys.len()].copy_from_slice(keys);
        }
        r
    }

    fn current_report(&self) -> [u8; REPORT_SIZE] {
        let mods = match self.override_mods {
            Some((code, mods)) if self.held.iter().any(|&(c, _)| c == code) => mods,
            _ => self.phone_mods(),
        };
        Self::build_report(mods, &self.held_usages())
    }

    fn emit(&mut self, out: &mut Vec<ControlMessage>, report: [u8; REPORT_SIZE]) {
        if report != self.last_report {
            self.last_report = report;
            out.push(ControlMessage::UhidInput { id: KEYBOARD_UHID_ID, data: report.to_vec() });
        }
    }

    fn push_report(&mut self, out: &mut Vec<ControlMessage>) {
        let report = self.current_report();
        self.emit(out, report);
    }

    /// A mouse click or scroll happened: a ⌘ held now is a ⌘-click, not a lone tap.
    pub fn note_pointer_input(&mut self) {
        self.command_alone = false;
    }

    /// Forget a pending lone-⌘ tap: the ⌘ now held was used for something the host handled itself
    /// (e.g. ⌘Tab running the Mac app's own switcher, whose Tab never reaches the core), so its
    /// key-up must not send a Meta tap (the DeX app drawer). Sends nothing.
    pub fn cancel_command_tap(&mut self) {
        self.command_alone = false;
    }

    /// Release everything (window lost focus, session stopping).
    pub fn release_all(&mut self) -> Vec<ControlMessage> {
        self.command_alone = false;
        self.held.clear();
        self.host_mods = 0;
        self.override_mods = None;
        let mut out = Vec::new();
        self.emit(&mut out, [0; REPORT_SIZE]);
        out
    }

    /// Android's LED output report (UHID_OUTPUT byte 0: 0x01 Num Lock, 0x02 Caps Lock;
    /// `C/uhid/keyboard_uhid.c:91-100`). Records the phone's Caps Lock state.
    pub fn on_led_report(&mut self, data: &[u8]) {
        // An empty report is a server bug; ignore it, as scrcpy does (:111-115).
        if let Some(&leds) = data.first() {
            self.phone_caps = leds & LED_CAPS_LOCK != 0;
            self.phone_num = leds & LED_NUM_LOCK != 0;
        }
    }

    /// The phone's Caps Lock as last known (LED report or our own toggle).
    pub fn phone_caps_lock(&self) -> bool {
        self.phone_caps
    }

    /// The phone's Num Lock as last reported.
    pub fn phone_num_lock(&self) -> bool {
        self.phone_num
    }

    /// If the host's Caps Lock differs from the phone's, the report(s) that toggle it on the
    /// phone (`C/uhid/keyboard_uhid.c:40-51`). Called before forwarding a key. Like scrcpy, the
    /// phone's state is assumed to follow at once; its next LED report confirms or corrects it.
    pub fn sync_caps_lock(&mut self, host_caps_lock: bool) -> Vec<ControlMessage> {
        let mut out = Vec::new();
        if host_caps_lock != self.phone_caps {
            self.phone_caps = host_caps_lock;
            let mut report = self.current_report();
            // Press Caps Lock alongside whatever is held (roll-over aside), then release it.
            if let Some(slot) = report[2..].iter().position(|&k| k == 0) {
                report[2 + slot] = keymap::USAGE_CAPS_LOCK;
            }
            self.emit(&mut out, report);
            self.push_report(&mut out);
        }
        out
    }
}

/// True for a UHID_INPUT report of our keyboard holding Ctrl+V (the paste the session holds back
/// until a SET_CLIPBOARD in flight is acknowledged, D-020).
pub fn is_paste_report(msg: &ControlMessage) -> bool {
    match msg {
        ControlMessage::UhidInput { id, data } if *id == KEYBOARD_UHID_ID && data.len() == REPORT_SIZE => {
            data[0] & (keymap::MOD_LCTRL | keymap::MOD_RCTRL) != 0 && data[2..].contains(&keymap::USAGE_V)
        }
        _ => false,
    }
}

/// Text the char path handles: no control characters, and not the private-use code points
/// AppKit uses for function keys (`NSUpArrowFunctionKey` = U+F700 … U+F8FF).
fn is_printable(c: char) -> bool {
    !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Android `MotionEvent` actions (`C/android/input.h:211`, `:217`, `:224`, `:256`).
const ACTION_DOWN: u8 = 0;
const ACTION_UP: u8 = 1;
const ACTION_MOVE: u8 = 2;
const ACTION_HOVER_MOVE: u8 = 7;

impl MouseButton {
    /// Android button bits: PRIMARY 1, SECONDARY 2, TERTIARY 4, BACK 8, FORWARD 16
    /// (`C/android/input.h:693-701`; mapping `C/mouse_sdk.c:15-34`).
    pub fn android_bit(self) -> u32 {
        match self {
            MouseButton::Left => 1 << 0,
            MouseButton::Right => 1 << 1,
            MouseButton::Middle => 1 << 2,
            MouseButton::Back => 1 << 3,
            MouseButton::Forward => 1 << 4,
        }
    }

    const ALL: [MouseButton; 5] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::Back, MouseButton::Forward];
}

/// A normalised position (clamped to 0..1) in video pixels: `round(x * (w - 1))`, plus the size
/// it refers to (the server drops events for any other size, PROTOCOL.md §6.3).
pub fn video_position(x: f32, y: f32, video: (u32, u32)) -> (u32, u32, u16, u16) {
    fn axis(v: f32, size: u32) -> u32 {
        let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        (f64::from(v) * f64::from(size.saturating_sub(1))).round() as u32
    }
    let (w, h) = video;
    let to_u16 = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
    (axis(x, w), axis(y, h), to_u16(w), to_u16(h))
}

/// Mouse state machine → INJECT_TOUCH_EVENT / INJECT_SCROLL_EVENT (PROTOCOL.md §6.3). Positions
/// are normalised (0..1 across the video picture); the caller supplies the current video size.
pub struct Mouse {
    /// Android button bits held.
    buttons: u32,
    /// Last position seen (normalised), for releases without a position.
    last: (f32, f32),
}

impl Mouse {
    pub fn new() -> Self {
        Mouse { buttons: 0, last: (0.0, 0.0) }
    }

    /// Android button state (bits of [`MouseButton::android_bit`]).
    pub fn buttons(&self) -> u32 {
        self.buttons
    }

    fn touch(&self, action: u8, x: f32, y: f32, video: (u32, u32), pressure: f32, action_button: u32) -> ControlMessage {
        let (x, y, width, height) = video_position(x, y, video);
        ControlMessage::InjectTouch { action, pointer_id: POINTER_ID_MOUSE, x, y, width, height, pressure, action_button, buttons: self.buttons }
    }

    /// Hover (no button) or drag (button held). `ACTION_HOVER_MOVE` = 7 / `ACTION_MOVE` = 2.
    /// Pressure 1.0, `buttons` = the current state (`C/mouse_sdk.c:58-83`; hover is always on).
    pub fn moved(&mut self, x: f32, y: f32, video: (u32, u32)) -> Option<ControlMessage> {
        self.last = (x, y);
        let action = if self.buttons != 0 { ACTION_MOVE } else { ACTION_HOVER_MOVE };
        Some(self.touch(action, x, y, video, 1.0, 0))
    }

    /// `ACTION_DOWN` / `ACTION_UP` with `action_button` and the new `buttons` state; pressure 1.0
    /// on down, 0.0 on up (`C/mouse_sdk.c:85-105`).
    pub fn button(&mut self, button: MouseButton, down: bool, x: f32, y: f32, video: (u32, u32)) -> ControlMessage {
        self.last = (x, y);
        let bit = button.android_bit();
        if down {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        if down { self.touch(ACTION_DOWN, x, y, video, 1.0, bit) } else { self.touch(ACTION_UP, x, y, video, 0.0, bit) }
    }

    /// `dx`, `dy` in notches (positive `dy` = up, positive `dx` = right), clamped to [-16, 16].
    pub fn scroll(&mut self, x: f32, y: f32, dx: f32, dy: f32, video: (u32, u32)) -> ControlMessage {
        self.last = (x, y);
        let (px, py, width, height) = video_position(x, y, video);
        let notches = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(-16.0, 16.0) };
        ControlMessage::InjectScroll { x: px, y: py, width, height, hscroll: notches(dx), vscroll: notches(dy), buttons: self.buttons }
    }

    /// Release held buttons (focus lost / mouse left the window while dragging), at the last
    /// position seen.
    pub fn release_all(&mut self, video: (u32, u32)) -> Vec<ControlMessage> {
        let (x, y) = self.last;
        let mut out = Vec::new();
        for b in MouseButton::ALL {
            if self.buttons & b.android_bit() != 0 {
                out.push(self.button(b, false, x, y, video));
            }
        }
        out
    }
}

impl Default for Mouse {
    fn default() -> Self {
        Mouse::new()
    }
}

/// Synthetic host events for tests and the CLI's `--type-at` / `--key-at`: what a Mac with the
/// **U.S.** input source on an ANSI keyboard sends, so the real translation code runs.
pub mod synth {
    use super::{KeyEvent, Modifiers};

    /// kVK codes of the Mac modifier keys (HIToolbox `Events.h`).
    const KVK_COMMAND: u16 = 0x37;
    const KVK_SHIFT: u16 = 0x38;
    const KVK_OPTION: u16 = 0x3A;
    const KVK_CONTROL: u16 = 0x3B;

    /// (kVK code, Shift, Option) that types `c` with the Mac U.S. layout (ANSI).
    fn mac_us_key(c: char) -> Option<(u16, bool, bool)> {
        const LETTERS: &str = "asdfhgzxcv\0bqweryt";
        // Letters by kVK code (kVK_ANSI_A = 0x00 …); the rest are listed one by one.
        let lower = c.to_ascii_lowercase();
        if lower.is_ascii_lowercase() {
            let code = match lower {
                'o' => 0x1F,
                'u' => 0x20,
                'i' => 0x22,
                'p' => 0x23,
                'l' => 0x25,
                'j' => 0x26,
                'k' => 0x28,
                'n' => 0x2D,
                'm' => 0x2E,
                _ => LETTERS.find(lower)? as u16,
            };
            return Some((code, c.is_ascii_uppercase(), false));
        }
        Some(match c {
            '1' => (0x12, false, false),
            '2' => (0x13, false, false),
            '3' => (0x14, false, false),
            '4' => (0x15, false, false),
            '5' => (0x17, false, false),
            '6' => (0x16, false, false),
            '7' => (0x1A, false, false),
            '8' => (0x1C, false, false),
            '9' => (0x19, false, false),
            '0' => (0x1D, false, false),
            '!' => (0x12, true, false),
            '@' => (0x13, true, false),
            '#' => (0x14, true, false),
            '$' => (0x15, true, false),
            '%' => (0x17, true, false),
            '^' => (0x16, true, false),
            '&' => (0x1A, true, false),
            '*' => (0x1C, true, false),
            '(' => (0x19, true, false),
            ')' => (0x1D, true, false),
            '-' => (0x1B, false, false),
            '_' => (0x1B, true, false),
            '=' => (0x18, false, false),
            '+' => (0x18, true, false),
            '[' => (0x21, false, false),
            '{' => (0x21, true, false),
            ']' => (0x1E, false, false),
            '}' => (0x1E, true, false),
            '\\' => (0x2A, false, false),
            '|' => (0x2A, true, false),
            ';' => (0x29, false, false),
            ':' => (0x29, true, false),
            '\'' => (0x27, false, false),
            '"' => (0x27, true, false),
            ',' => (0x2B, false, false),
            '<' => (0x2B, true, false),
            '.' => (0x2F, false, false),
            '>' => (0x2F, true, false),
            '/' => (0x2C, false, false),
            '?' => (0x2C, true, false),
            '`' => (0x32, false, false),
            '~' => (0x32, true, false),
            ' ' => (0x31, false, false),
            // Option characters of the U.S. layout.
            '£' => (0x14, false, true), // ⌥3
            '€' => (0x13, true, true),  // ⌥⇧2
            '¬' => (0x25, false, true), // ⌥L
            '§' => (0x16, false, true), // ⌥6
            '±' => (0x18, true, true),  // ⌥⇧=
            _ => return None,
        })
    }

    fn event(code: u16, down: bool, text: &str, modifiers: Modifiers) -> KeyEvent {
        KeyEvent { code, down, repeat: false, text: text.to_string(), modifiers }
    }

    /// Modifier key-downs, the key down (with `text`) and up, then the modifier key-ups.
    fn chord(code: u16, text: &str, want: Modifiers) -> Vec<KeyEvent> {
        let order = [(want.control, KVK_CONTROL), (want.option, KVK_OPTION), (want.shift, KVK_SHIFT), (want.command, KVK_COMMAND)];
        let mut mods = Modifiers::default();
        let mut out = Vec::new();
        let set = |m: &mut Modifiers, code: u16, on: bool| match code {
            KVK_CONTROL => m.control = on,
            KVK_OPTION => m.option = on,
            KVK_SHIFT => m.shift = on,
            _ => m.command = on,
        };
        for &(on, kvk) in &order {
            if on {
                set(&mut mods, kvk, true);
                out.push(event(kvk, true, "", mods));
            }
        }
        out.push(event(code, true, text, mods));
        out.push(event(code, false, "", mods));
        for &(on, kvk) in order.iter().rev() {
            if on {
                set(&mut mods, kvk, false);
                out.push(event(kvk, false, "", mods));
            }
        }
        out
    }

    /// The events a Mac (U.S. input source, ANSI) sends for typing `c`. `\n` is Return and `\t`
    /// is Tab. `None` if the layout has no such character.
    pub fn mac_us_char_events(c: char) -> Option<Vec<KeyEvent>> {
        match c {
            '\n' => return Some(chord(0x24, "\r", Modifiers::default())),
            '\t' => return Some(chord(0x30, "\t", Modifiers::default())),
            _ => {}
        }
        let (code, shift, option) = mac_us_key(c)?;
        Some(chord(code, &c.to_string(), Modifiers { shift, option, ..Modifiers::default() }))
    }

    /// A shortcut such as `cmd+v`, `ctrl+shift+a`, `alt+tab`, `return`: modifiers `cmd`, `ctrl`,
    /// `alt`/`opt`, `shift`, then one key: a character of the U.S. layout or one of `return`,
    /// `tab`, `esc`, `backspace`, `delete`, `left`, `right`, `up`, `down`, `home`, `end`.
    pub fn mac_shortcut_events(spec: &str) -> Option<Vec<KeyEvent>> {
        let mut mods = Modifiers::default();
        let parts: Vec<&str> = spec.split('+').collect();
        let (key, modifiers) = parts.split_last()?;
        for m in modifiers {
            match m.to_ascii_lowercase().as_str() {
                "cmd" | "command" => mods.command = true,
                "ctrl" | "control" => mods.control = true,
                "alt" | "opt" | "option" => mods.option = true,
                "shift" => mods.shift = true,
                _ => return None,
            }
        }
        // AppKit's characters for the named keys (NSEvent.characters; arrows are private-use).
        let (code, text): (u16, String) = match key.to_ascii_lowercase().as_str() {
            "return" | "enter" => (0x24, "\r".into()),
            "tab" => (0x30, "\t".into()),
            "esc" | "escape" => (0x35, "\u{1b}".into()),
            "backspace" => (0x33, "\u{7f}".into()),
            "delete" => (0x75, "\u{F728}".into()),
            "left" => (0x7B, "\u{F702}".into()),
            "right" => (0x7C, "\u{F703}".into()),
            "up" => (0x7E, "\u{F700}".into()),
            "down" => (0x7D, "\u{F701}".into()),
            "home" => (0x73, "\u{F729}".into()),
            "end" => (0x77, "\u{F72B}".into()),
            "space" => (0x31, " ".into()),
            k => {
                let mut chars = k.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else { return None };
                let (code, shift, option) = mac_us_key(c)?;
                mods.shift |= shift;
                mods.option |= option;
                (code, c.to_string())
            }
        };
        Some(chord(code, &text, mods))
    }
}

#[cfg(test)]
mod tests {
    use super::keymap::*;
    use super::*;

    const MAC: Platform = Platform::MacOs;

    fn kb(layout: PhoneLayout, shape: KeyboardShape) -> Keyboard {
        Keyboard::new(KeyboardConfig { platform: MAC, shape, phone_layout: layout, modifiers: ModifierMap::default_for(MAC) })
    }

    fn report(mods: u8, keys: &[u8]) -> ControlMessage {
        let mut data = vec![mods, 0, 0, 0, 0, 0, 0, 0];
        data[2..2 + keys.len()].copy_from_slice(keys);
        ControlMessage::UhidInput { id: 1, data }
    }

    fn ev(code: u16, down: bool, text: &str, modifiers: Modifiers) -> KeyEvent {
        KeyEvent { code, down, repeat: false, text: text.into(), modifiers }
    }

    const SHIFT: Modifiers = Modifiers { shift: true, control: false, option: false, command: false, caps_lock: false };
    const OPTION: Modifiers = Modifiers { shift: false, control: false, option: true, command: false, caps_lock: false };
    const COMMAND: Modifiers = Modifiers { shift: false, control: false, option: false, command: true, caps_lock: false };
    const NONE: Modifiers = Modifiers { shift: false, control: false, option: false, command: false, caps_lock: false };

    /// Feed events, collect every message.
    fn run(k: &mut Keyboard, events: &[KeyEvent]) -> Vec<ControlMessage> {
        events.iter().flat_map(|e| k.handle(e)).collect()
    }

    // ---- key codes ------------------------------------------------------------------------

    #[test]
    fn mac_key_codes() {
        let hid = |shape, code| to_hid(MAC, shape, code);
        use KeyboardShape::*;
        assert_eq!(hid(Ansi, 0x00), Some(0x04)); // A
        assert_eq!(hid(Ansi, 0x06), Some(0x1D)); // Z
        assert_eq!(hid(Ansi, 0x13), Some(0x1F)); // 2
        assert_eq!(hid(Ansi, 0x1D), Some(0x27)); // 0
        assert_eq!(hid(Ansi, 0x24), Some(0x28)); // Return
        assert_eq!(hid(Ansi, 0x33), Some(0x2A)); // Delete = Backspace
        assert_eq!(hid(Ansi, 0x75), Some(0x4C)); // Forward delete
        assert_eq!(hid(Ansi, 0x7A), Some(0x3A)); // F1
        assert_eq!(hid(Ansi, 0x6F), Some(0x45)); // F12
        assert_eq!(hid(Ansi, 0x69), None); // F13: beyond the descriptor
        assert_eq!(hid(Ansi, 0x7E), Some(0x52)); // Up
        assert_eq!(hid(Ansi, 0x4C), Some(0x58)); // Keypad Enter
        assert_eq!(hid(Ansi, 0x51), None); // Keypad = (0x67)
        assert_eq!(hid(Ansi, 0x3F), None); // Fn / 🌐
        assert_eq!(hid(Ansi, 0x48), None); // Volume up
        // Modifiers by physical identity (mapping to the phone comes later).
        assert_eq!(hid(Ansi, 0x37), Some(0xE3)); // ⌘
        assert_eq!(hid(Ansi, 0x36), Some(0xE7)); // right ⌘
        assert_eq!(hid(Ansi, 0x38), Some(0xE1)); // ⇧
        assert_eq!(hid(Ansi, 0x3C), Some(0xE5));
        assert_eq!(hid(Ansi, 0x3A), Some(0xE2)); // ⌥
        assert_eq!(hid(Ansi, 0x3D), Some(0xE6));
        assert_eq!(hid(Ansi, 0x3B), Some(0xE0)); // ⌃
        assert_eq!(hid(Ansi, 0x3E), Some(0xE4));
        assert_eq!(hid(Ansi, 0x39), Some(0x39)); // Caps Lock
        // By position: ISO top-left / left of Z / left of Return.
        assert_eq!(hid(Iso, 0x0A), Some(0x35)); // kVK_ISO_Section, top-left → Grave
        assert_eq!(hid(Iso, 0x32), Some(0x64)); // kVK_ANSI_Grave, left of Z → Non-US \
        assert_eq!(hid(Ansi, 0x32), Some(0x35)); // ANSI top-left → Grave
        assert_eq!(hid(Jis, 0x32), Some(0x35));
        assert_eq!(hid(Ansi, 0x2A), Some(0x31)); // Backslash
        assert_eq!(hid(Iso, 0x2A), Some(0x32)); // ISO: Non-US #
    }

    #[test]
    fn mac_table_covers_every_descriptor_key_a_mac_has() {
        let mut seen = std::collections::BTreeSet::new();
        for shape in [KeyboardShape::Ansi, KeyboardShape::Iso] {
            for code in 0..=0x7Fu16 {
                if let Some(u) = to_hid(MAC, shape, code) {
                    seen.insert(u);
                }
            }
        }
        // PrintScreen, ScrollLock and Pause have no Mac key (F13–F15 sit there).
        let want: std::collections::BTreeSet<u8> = (0x04..=0x65).filter(|u| ![0x46, 0x47, 0x48].contains(u)).chain(0xE0..=0xE7).collect();
        assert_eq!(seen, want);
        // No two keys of one shape share a usage.
        for shape in [KeyboardShape::Ansi, KeyboardShape::Iso] {
            let mut all: Vec<u8> = (0..=0x7Fu16).filter_map(|c| to_hid(MAC, shape, c)).collect();
            let n = all.len();
            all.sort();
            all.dedup();
            assert_eq!(all.len(), n, "{shape:?}");
        }
    }

    #[test]
    fn linux_key_codes() {
        use KeyboardShape::*;
        let hid = |shape, code| to_hid(Platform::Linux, shape, code);
        // input-event-codes.h: KEY_ESC 1, KEY_A 30, KEY_Z 44, KEY_GRAVE 41, KEY_BACKSLASH 43,
        // KEY_102ND 86, KEY_ENTER 28, KEY_LEFTMETA 125, KEY_RIGHTALT 100, KEY_F12 88, KEY_COMPOSE 127.
        assert_eq!(hid(Ansi, 1), Some(0x29));
        assert_eq!(hid(Ansi, 30), Some(0x04));
        assert_eq!(hid(Ansi, 44), Some(0x1D));
        assert_eq!(hid(Ansi, 41), Some(0x35));
        assert_eq!(hid(Ansi, 43), Some(0x31));
        assert_eq!(hid(Iso, 43), Some(0x32));
        assert_eq!(hid(Ansi, 86), Some(0x64));
        assert_eq!(hid(Ansi, 28), Some(0x28));
        assert_eq!(hid(Ansi, 125), Some(0xE3));
        assert_eq!(hid(Ansi, 100), Some(0xE6));
        assert_eq!(hid(Ansi, 88), Some(0x45));
        assert_eq!(hid(Ansi, 127), Some(0x65));
        assert_eq!(hid(Ansi, 0), None);
        assert_eq!(hid(Ansi, 113), None); // KEY_MUTE
        // Every descriptor usage with a Linux key is reachable, and maps back to it.
        for u in 0x04..=0x65u8 {
            let code = LINUX_HID_TO_EVDEV[u as usize];
            let shape = if u == 0x32 { Iso } else { Ansi };
            assert_eq!(hid(shape, code), Some(u), "usage {u:#x} (KEY {code})");
        }
        for (i, &code) in LINUX_MODIFIERS_TO_EVDEV.iter().enumerate() {
            assert_eq!(hid(Ansi, code), Some(0xE0 + i as u8));
        }
    }

    #[test]
    fn windows_scan_codes() {
        use KeyboardShape::*;
        let hid = |shape, code| to_hid(Platform::Windows, shape, code);
        // Plain scan codes: Esc 0x01, A 0x1E, Z 0x2C, ` 0x29, \ 0x2B, the key left of Z 0x56,
        // Enter 0x1C, left Ctrl 0x1D, left Shift 0x2A, left Alt 0x38, Space 0x39, F1 0x3B,
        // F12 0x58, keypad 7 0x47.
        assert_eq!(hid(Ansi, 0x01), Some(0x29));
        assert_eq!(hid(Ansi, 0x1E), Some(0x04));
        assert_eq!(hid(Ansi, 0x2C), Some(0x1D));
        assert_eq!(hid(Ansi, 0x29), Some(0x35));
        assert_eq!(hid(Ansi, 0x2B), Some(0x31));
        assert_eq!(hid(Iso, 0x2B), Some(0x32));
        assert_eq!(hid(Ansi, 0x56), Some(0x64));
        assert_eq!(hid(Ansi, 0x1C), Some(0x28));
        assert_eq!(hid(Ansi, 0x1D), Some(0xE0));
        assert_eq!(hid(Ansi, 0x2A), Some(0xE1));
        assert_eq!(hid(Ansi, 0x38), Some(0xE2));
        assert_eq!(hid(Ansi, 0x39), Some(0x2C));
        assert_eq!(hid(Ansi, 0x3B), Some(0x3A));
        assert_eq!(hid(Ansi, 0x58), Some(0x45));
        assert_eq!(hid(Ansi, 0x47), Some(0x5F));
        // Extended: arrows, the navigation block, right-hand modifiers, Windows and Menu keys.
        assert_eq!(hid(Ansi, 0xE04B), Some(0x50));
        assert_eq!(hid(Ansi, 0xE04D), Some(0x4F));
        assert_eq!(hid(Ansi, 0xE048), Some(0x52));
        assert_eq!(hid(Ansi, 0xE050), Some(0x51));
        assert_eq!(hid(Ansi, 0xE053), Some(0x4C));
        assert_eq!(hid(Ansi, 0xE047), Some(0x4A));
        assert_eq!(hid(Ansi, 0xE01D), Some(0xE4));
        assert_eq!(hid(Ansi, 0xE038), Some(0xE6));
        assert_eq!(hid(Ansi, 0xE05B), Some(0xE3));
        assert_eq!(hid(Ansi, 0xE05C), Some(0xE7));
        assert_eq!(hid(Ansi, 0xE05D), Some(0x65));
        assert_eq!(hid(Ansi, 0xE01C), Some(0x58));
        assert_eq!(hid(Ansi, 0xE035), Some(0x54));
        assert_eq!(hid(Ansi, 0xE11D), Some(0x48));
        assert_eq!(hid(Ansi, 0), None);
        assert_eq!(hid(Ansi, 0xE020), None, "an extended code we don't know (media keys)");
        // The plain scan codes reach every descriptor usage the Linux table does.
        for u in 0x04..=0x65u8 {
            let code = LINUX_HID_TO_EVDEV[u as usize];
            if (1..=0x7F).contains(&code) {
                let shape = if u == 0x32 { Iso } else { Ansi };
                assert_eq!(hid(shape, code), Some(u), "usage {u:#x} (scan code {code:#x})");
            }
        }
        assert_eq!(ModifierMap::default_for(Platform::Windows), ModifierMap::default_for(Platform::Linux));
    }

    #[test]
    fn windows_extended_keys_by_virtual_key_on_any_os() {
        use KeyboardShape::*;
        // The arrows are arrows (HID 0x50 Left), never the keypad's 4 (0x5C).
        let via_vk = |vk| windows_scan_code(vk).and_then(|sc| to_hid(Platform::Windows, Ansi, sc));
        assert_eq!(via_vk(0x25), Some(0x50), "VK_LEFT");
        assert_eq!(via_vk(0x26), Some(0x52), "VK_UP");
        assert_eq!(via_vk(0x2E), Some(0x4C), "VK_DELETE");
        assert_eq!(via_vk(0x24), Some(0x4A), "VK_HOME");
        assert_eq!(via_vk(0xA3), Some(0xE4), "VK_RCONTROL");
        assert_eq!(via_vk(0xA5), Some(0xE6), "VK_RMENU");
        assert_eq!(via_vk(0x5B), Some(0xE3), "VK_LWIN");
        assert_eq!(via_vk(0x6F), Some(0x54), "VK_DIVIDE");
        assert_eq!(via_vk(0x13), Some(0x48), "VK_PAUSE");
        assert_eq!(via_vk(0x90), Some(0x53), "VK_NUMLOCK");
        assert_eq!(windows_fixed_scan_code(0x41), None, "VK_A depends on the layout");
    }

    // ---- phone layouts ---------------------------------------------------------------------

    #[test]
    fn english_uk_table() {
        let uk = |c| char_to_hid(PhoneLayout::EnglishUk, c);
        assert_eq!(uk('@'), Some((0x34, MOD_LSHIFT)));
        assert_eq!(uk('"'), Some((0x1F, MOD_LSHIFT)));
        assert_eq!(uk('£'), Some((0x20, MOD_LSHIFT)));
        assert_eq!(uk('#'), Some((0x32, 0)));
        assert_eq!(uk('~'), Some((0x32, MOD_LSHIFT)));
        assert_eq!(uk('\\'), Some((0x64, 0)));
        assert_eq!(uk('|'), Some((0x64, MOD_LSHIFT)));
        assert_eq!(uk('¬'), Some((0x35, MOD_LSHIFT)));
        assert_eq!(uk('€'), Some((0x21, MOD_RALT)));
        assert_eq!(uk('`'), Some((0x35, 0)));
        assert_eq!(uk('¦'), Some((0x35, MOD_RALT)));
        assert_eq!(uk('é'), Some((0x08, MOD_RALT)));
        assert_eq!(uk('É'), Some((0x08, MOD_LSHIFT | MOD_RALT)));
        assert_eq!(uk('a'), Some((0x04, 0)));
        assert_eq!(uk('A'), Some((0x04, MOD_LSHIFT)));
        assert_eq!(uk(' '), Some((0x2C, 0)));
        assert_eq!(uk('§'), None);
        assert_eq!(uk('\u{300}'), None); // dead keys are never typed
        assert_eq!(uk('ç'), None); // AOSP main has AltGr+C; the phone's build doesn't
        assert_eq!(phone_char(PhoneLayout::EnglishUk, 0x32, MOD_RALT, false), Some('\\'));
        assert_eq!(phone_char(PhoneLayout::EnglishUk, 0x31, 0, false), Some('#')); // ANSI \ position is POUND too
    }

    #[test]
    fn english_us_table() {
        let us = |c| char_to_hid(PhoneLayout::EnglishUs, c);
        assert_eq!(us('@'), Some((0x1F, MOD_LSHIFT)));
        assert_eq!(us('"'), Some((0x34, MOD_LSHIFT)));
        assert_eq!(us('#'), Some((0x20, MOD_LSHIFT)));
        assert_eq!(us('\\'), Some((0x31, 0)));
        assert_eq!(us('|'), Some((0x31, MOD_LSHIFT)));
        assert_eq!(us('`'), Some((0x35, 0)));
        assert_eq!(us('~'), Some((0x35, MOD_LSHIFT)));
        assert_eq!(us('£'), None);
        assert_eq!(us('€'), None);
    }

    #[test]
    fn every_printable_ascii_is_typeable_and_round_trips() {
        for layout in [PhoneLayout::EnglishUk, PhoneLayout::EnglishUs] {
            for c in (0x20u8..=0x7E).map(char::from) {
                let (u, m) = char_to_hid(layout, c).unwrap_or_else(|| panic!("{layout:?} can't type {c:?}"));
                assert_eq!(phone_char(layout, u, m, false), Some(c), "{layout:?} {c:?}");
            }
            for &(usage, levels) in rows(layout) {
                for (level, &c) in levels.iter().enumerate() {
                    if let Some((u, m)) = char_to_hid(layout, c) {
                        assert_eq!(phone_char(layout, u, m, false), Some(c));
                        // With Caps Lock, letters swap case and the lookup compensates.
                        let (u2, m2) = char_to_hid_caps(layout, c, true).unwrap();
                        assert_eq!(phone_char(layout, u2, m2, true), Some(c), "{layout:?} {c:?} caps");
                    } else {
                        assert!(c == '\0' || ('\u{300}'..='\u{36f}').contains(&c), "{layout:?} {usage:#x} level {level}: {c:?}");
                    }
                }
            }
        }
        assert_eq!(char_to_hid(PhoneLayout::EnglishUk, '£'), Some((0x20, MOD_LSHIFT)));
    }

    #[test]
    fn phone_char_rules() {
        let uk = PhoneLayout::EnglishUk;
        assert_eq!(phone_char(uk, 0x04, 0, false), Some('a'));
        assert_eq!(phone_char(uk, 0x04, MOD_RSHIFT, false), Some('A'));
        assert_eq!(phone_char(uk, 0x04, 0, true), Some('A'));
        assert_eq!(phone_char(uk, 0x04, MOD_LSHIFT, true), Some('a'));
        assert_eq!(phone_char(uk, 0x1E, MOD_LSHIFT, true), Some('!')); // caps doesn't touch digits
        assert_eq!(phone_char(uk, 0x04, MOD_LCTRL, false), None);
        assert_eq!(phone_char(uk, 0x04, MOD_LALT, false), None);
        assert_eq!(phone_char(uk, 0x28, 0, false), None); // Enter: not a character key
    }

    // ---- keyboard state machine ---------------------------------------------------------------

    #[test]
    fn create_and_destroy_messages() {
        let k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let create = k.create_message();
        assert_eq!(
            create,
            ControlMessage::UhidCreate { id: 1, vendor: 0, product: 0, name: "Phonestra Keyboard".into(), report_descriptor: KEYBOARD_REPORT_DESCRIPTOR.to_vec() }
        );
        let bytes = create.serialize();
        assert_eq!(bytes[..8], [12, 0, 1, 0, 0, 0, 0, 18]);
        assert_eq!(&bytes[8..26], b"Phonestra Keyboard");
        assert_eq!(bytes[26..28], [0, 63]);
        assert_eq!(bytes.len(), 28 + 63);
        assert_eq!(k.destroy_message().serialize(), vec![14, 0, 1]);
    }

    #[test]
    fn mac_us_shift_2_at_types_at_on_phone_uk() {
        // Mac U.S. ⇧2 = '@'; on the phone's English (UK) that is Shift+'.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let out = run(&mut k, &synth::mac_us_char_events('@').unwrap());
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(MOD_LSHIFT, &[0x34]), report(MOD_LSHIFT, &[]), report(0, &[])]);
    }

    #[test]
    fn mac_us_shift_quote_types_double_quote_on_phone_uk() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let out = run(&mut k, &synth::mac_us_char_events('"').unwrap());
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(MOD_LSHIFT, &[0x1F]), report(MOD_LSHIFT, &[]), report(0, &[])]);
        // '#' (Mac U.S. ⇧3) has its own key on the phone: Shift is lifted for it.
        let out = run(&mut k, &synth::mac_us_char_events('#').unwrap());
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(0, &[0x32]), report(MOD_LSHIFT, &[]), report(0, &[])]);
    }

    #[test]
    fn mac_british_shift_3_pound_is_positional() {
        // Mac British ⇧3 = '£' = phone UK Shift+3: the key goes as it is.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Iso);
        let out = run(&mut k, &[ev(0x38, true, "", SHIFT), ev(0x14, true, "£", SHIFT), ev(0x14, false, "", SHIFT), ev(0x38, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(MOD_LSHIFT, &[0x20]), report(MOD_LSHIFT, &[]), report(0, &[])]);
    }

    #[test]
    fn mac_british_option_3_hash() {
        // Mac British ⌥3 = '#': its own key on the phone, Alt lifted.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Iso);
        let out = run(&mut k, &[ev(0x3A, true, "", OPTION), ev(0x14, true, "#", OPTION), ev(0x14, false, "", OPTION), ev(0x3A, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LALT, &[]), report(0, &[0x32]), report(MOD_LALT, &[]), report(0, &[])]);
    }

    #[test]
    fn mac_iso_left_of_z_backtick() {
        // ISO key left of Z (kVK_ANSI_Grave) types '`' with the U.S./British input source; the
        // phone's key there is \, so the character is translated.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Iso);
        let out = run(&mut k, &[ev(0x32, true, "`", NONE), ev(0x32, false, "", NONE)]);
        assert_eq!(out, vec![report(0, &[0x35]), report(0, &[])]);
        // The same on a U.S. phone layout.
        let mut k = kb(PhoneLayout::EnglishUs, KeyboardShape::Iso);
        let out = run(&mut k, &[ev(0x32, true, "`", NONE), ev(0x32, false, "", NONE)]);
        assert_eq!(out, vec![report(0, &[0x35]), report(0, &[])]);
    }

    #[test]
    fn command_c_is_ctrl_c_positional() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let out = run(&mut k, &synth::mac_shortcut_events("cmd+c").unwrap());
        assert_eq!(out, vec![report(MOD_LCTRL, &[]), report(MOD_LCTRL, &[0x06]), report(MOD_LCTRL, &[]), report(0, &[])]);
        // ⌘⇧2 stays positional (no translation with ⌘ held): Ctrl+Shift+2.
        let out = run(&mut k, &synth::mac_shortcut_events("cmd+shift+2").unwrap());
        assert_eq!(out[2], report(MOD_LCTRL | MOD_LSHIFT, &[0x1F]));
        // Right ⌘ → right Ctrl; ⌃ → Ctrl too.
        // (A lone ⌘ tap also sends a Meta tap afterwards: the DeX app drawer.)
        let out = run(&mut k, &[ev(0x36, true, "", COMMAND), ev(0x36, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_RCTRL, &[]), report(0, &[]), report(MOD_LMETA, &[]), report(0, &[])]);
        let out = run(&mut k, &synth::mac_shortcut_events("ctrl+a").unwrap());
        assert_eq!(out[1], report(MOD_LCTRL, &[0x04]));
    }

    #[test]
    fn option_3_pound_on_us_mac_is_shift_3() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let out = run(&mut k, &synth::mac_us_char_events('£').unwrap());
        assert_eq!(out, vec![report(MOD_LALT, &[]), report(MOD_LSHIFT, &[0x20]), report(MOD_LALT, &[]), report(0, &[])]);
        // € (⌥⇧2) → AltGr+4.
        let out = run(&mut k, &synth::mac_us_char_events('€').unwrap());
        assert_eq!(out[2], report(MOD_RALT, &[0x21]));
        // ¬ (⌥L) → Shift+`.
        let out = run(&mut k, &synth::mac_us_char_events('¬').unwrap());
        assert_eq!(out[1], report(MOD_LSHIFT, &[0x35]));
    }

    #[test]
    fn unmappable_text_and_option_fallback() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        // '§' (no ⌥): INJECT_TEXT, and its key-up sends nothing.
        let out = run(&mut k, &[ev(0x0A, true, "§", NONE), ev(0x0A, false, "", NONE)]);
        assert_eq!(out, vec![ControlMessage::InjectText("§".into())]);
        // ⌥2 = '™' on a U.S. Mac: the phone can't type it → positional Alt+2.
        let out = run(&mut k, &[ev(0x3A, true, "", OPTION), ev(0x13, true, "™", OPTION), ev(0x13, false, "", OPTION), ev(0x3A, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LALT, &[]), report(MOD_LALT, &[0x1F]), report(MOD_LALT, &[]), report(0, &[])]);
        // ⌥E is a dead key on the Mac: no text → positional Alt+E.
        let out = run(&mut k, &[ev(0x3A, true, "", OPTION), ev(0x0E, true, "", OPTION)]);
        assert_eq!(out[1], report(MOD_LALT, &[0x08]));
    }

    #[test]
    fn fn_key_is_ignored() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        assert!(run(&mut k, &[ev(0x3F, true, "", NONE), ev(0x3F, false, "", NONE)]).is_empty());
        // F13 and volume keys too.
        assert!(run(&mut k, &[ev(0x69, true, "\u{F710}", NONE), ev(0x48, true, "", NONE)]).is_empty());
    }

    #[test]
    fn repeats_are_dropped() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let mut down = ev(0x00, true, "a", NONE);
        assert_eq!(k.handle(&down), vec![report(0, &[0x04])]);
        down.repeat = true;
        assert!(k.handle(&down).is_empty());
        assert_eq!(k.handle(&ev(0x00, false, "", NONE)), vec![report(0, &[])]);
    }

    #[test]
    fn control_characters_and_function_keys_are_positional() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        assert_eq!(run(&mut k, &synth::mac_shortcut_events("return").unwrap()), vec![report(0, &[0x28]), report(0, &[])]);
        assert_eq!(run(&mut k, &synth::mac_shortcut_events("tab").unwrap()), vec![report(0, &[0x2B]), report(0, &[])]);
        assert_eq!(run(&mut k, &synth::mac_shortcut_events("backspace").unwrap()), vec![report(0, &[0x2A]), report(0, &[])]);
        assert_eq!(run(&mut k, &synth::mac_shortcut_events("esc").unwrap()), vec![report(0, &[0x29]), report(0, &[])]);
        // Shift+arrow keeps Shift (selection).
        let out = run(&mut k, &synth::mac_shortcut_events("shift+left").unwrap());
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(MOD_LSHIFT, &[0x50]), report(MOD_LSHIFT, &[]), report(0, &[])]);
        // Keypad Enter (U+0003).
        assert_eq!(run(&mut k, &[ev(0x4C, true, "\u{3}", NONE)]), vec![report(0, &[0x58])]);
    }

    #[test]
    fn keypad_digits_type_their_characters() {
        // The phone's keypad depends on its Num Lock; the character path doesn't.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        assert_eq!(run(&mut k, &[ev(0x53, true, "1", NONE), ev(0x53, false, "", NONE)]), vec![report(0, &[0x1E]), report(0, &[])]);
    }

    #[test]
    fn modifier_sequences() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let both = Modifiers { shift: true, ..NONE };
        let out = run(&mut k, &[ev(0x38, true, "", both), ev(0x3C, true, "", both), ev(0x38, false, "", both), ev(0x3C, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(MOD_LSHIFT | MOD_RSHIFT, &[]), report(MOD_RSHIFT, &[]), report(0, &[])]);
        // ⌥ maps to left Alt from either side (right Alt would be AltGr on the phone).
        let out = run(&mut k, &[ev(0x3D, true, "", OPTION), ev(0x3D, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LALT, &[]), report(0, &[])]);
        // A modifier mapped to None is not forwarded.
        let mut k = Keyboard::new(KeyboardConfig {
            modifiers: ModifierMap { command: PhoneModifier::None, control: PhoneModifier::Ctrl, option: PhoneModifier::Alt },
            ..KeyboardConfig::default_for(MAC)
        });
        assert!(run(&mut k, &[ev(0x37, true, "", COMMAND)]).is_empty());
        // Linux: Super → Meta.
        let mut k = Keyboard::new(KeyboardConfig::default_for(Platform::Linux));
        assert_eq!(k.handle(&ev(125, true, "", COMMAND)), vec![report(MOD_LMETA, &[])]);
    }

    #[test]
    fn key_up_after_modifier_release_releases_what_was_pressed() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        // ⇧ down, 2 down ('@' → Shift+'), ⇧ up while 2 is still held, then 2 up.
        let out = run(&mut k, &[ev(0x38, true, "", SHIFT), ev(0x13, true, "@", SHIFT)]);
        assert_eq!(out, vec![report(MOD_LSHIFT, &[]), report(MOD_LSHIFT, &[0x34])]);
        // The translated combination keeps its modifiers while held: nothing changes on the phone.
        assert!(k.handle(&ev(0x38, false, "", NONE)).is_empty());
        assert_eq!(k.handle(&ev(0x13, false, "", NONE)), vec![report(0, &[])]);
        // ⌥3 '£' (Shift+3 on the phone), ⌥ released first: the key-up releases 3, not ⌥3's text.
        let out = run(&mut k, &[ev(0x3A, true, "", OPTION), ev(0x14, true, "£", OPTION), ev(0x3A, false, "", NONE), ev(0x14, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LALT, &[]), report(MOD_LSHIFT, &[0x20]), report(0, &[])]);
    }

    #[test]
    fn rolling_keys_and_rollover() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        // a down, b down, a up, b up.
        let out = run(&mut k, &[ev(0x00, true, "a", NONE), ev(0x0B, true, "b", NONE), ev(0x00, false, "", NONE), ev(0x0B, false, "", NONE)]);
        assert_eq!(out, vec![report(0, &[0x04]), report(0, &[0x04, 0x05]), report(0, &[0x05]), report(0, &[])]);
        // Seven keys: ErrorRollOver in every slot, modifiers still reported.
        k.handle(&ev(0x38, true, "", SHIFT));
        // kVK A, B, C, D, E, F, G → usages 0x04 … 0x0A.
        let letters = [(0x00u16, "A"), (0x0B, "B"), (0x08, "C"), (0x02, "D"), (0x0E, "E"), (0x03, "F"), (0x05, "G")];
        let mut last = Vec::new();
        for &(c, text) in &letters {
            last = k.handle(&ev(c, true, text, SHIFT));
        }
        assert_eq!(last, vec![ControlMessage::UhidInput { id: 1, data: vec![MOD_LSHIFT, 0, 1, 1, 1, 1, 1, 1] }]);
        // Back to six: a real report again.
        let out = k.handle(&ev(0x05, false, "", SHIFT));
        assert_eq!(out, vec![report(MOD_LSHIFT, &[0x04, 0x05, 0x06, 0x07, 0x08, 0x09])]);
        assert_eq!(k.release_all(), vec![report(0, &[])]);
        assert!(k.release_all().is_empty(), "nothing left to release");
    }

    #[test]
    fn several_characters_at_once_are_tapped() {
        // A dead key followed by a character it can't combine with gives both at once.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let out = run(&mut k, &[ev(0x07, true, "^x", NONE), ev(0x07, false, "", NONE)]);
        assert_eq!(out, vec![report(MOD_LSHIFT, &[0x23]), report(0, &[]), report(0, &[0x1B]), report(0, &[])]);
        let out = run(&mut k, &[ev(0x07, true, "§x", NONE)]);
        assert_eq!(out, vec![ControlMessage::InjectText("§x".into())]);
    }

    #[test]
    fn caps_lock_sync_and_led_reports() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let caps = Modifiers { caps_lock: true, ..NONE };
        // The Caps Lock key's own event: never forwarded as a key, but the state is synced.
        let out = k.handle(&ev(0x39, true, "", caps));
        assert_eq!(out, vec![report(0, &[0x39]), report(0, &[])]);
        assert!(k.phone_caps_lock());
        assert!(k.handle(&ev(0x39, false, "", caps)).is_empty());
        // With Caps Lock on both sides, 'A' (from the a key) is the plain key on the phone.
        assert_eq!(k.handle(&ev(0x00, true, "A", caps)), vec![report(0, &[0x04])]);
        k.handle(&ev(0x00, false, "", caps));
        // ⇧A with Caps Lock gives 'a' on the Mac → Shift+A on the phone (still positional).
        let caps_shift = Modifiers { shift: true, caps_lock: true, ..NONE };
        k.handle(&ev(0x38, true, "", caps_shift));
        assert_eq!(k.handle(&ev(0x00, true, "a", caps_shift)), vec![report(MOD_LSHIFT, &[0x04])]);
        k.release_all();
        // The phone reports Caps Lock off (toggled elsewhere): the next key toggles it back on.
        k.on_led_report(&[0x00]);
        assert!(!k.phone_caps_lock());
        let out = k.handle(&ev(0x0B, true, "B", caps));
        assert_eq!(out, vec![report(0, &[0x39]), report(0, &[]), report(0, &[0x05])]);
        k.handle(&ev(0x0B, false, "", caps));
        // The host turns Caps Lock off: synced before the next key.
        let out = k.handle(&ev(0x00, true, "a", NONE));
        assert_eq!(out, vec![report(0, &[0x39]), report(0, &[]), report(0, &[0x04])]);
        // LED bits: Num Lock 0x01, Caps Lock 0x02; an empty report is ignored.
        k.on_led_report(&[0x03]);
        assert!(k.phone_caps_lock() && k.phone_num_lock());
        k.on_led_report(&[]);
        assert!(k.phone_caps_lock());
    }

    #[test]
    fn translation_respects_phone_caps_lock() {
        // Host Caps Lock off but the phone's on (LED report just arrived, no key since): a
        // translated letter compensates. Typing 'é' with Caps Lock on the phone → AltGr+Shift+E.
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        k.on_led_report(&[0x02]);
        let caps = Modifiers { caps_lock: true, ..NONE };
        let out = k.handle(&ev(0x0E, true, "é", caps));
        assert_eq!(out, vec![report(MOD_LSHIFT | MOD_RALT, &[0x08])]);
    }

    #[test]
    fn set_config_releases_held_keys() {
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        k.handle(&ev(0x00, true, "a", NONE));
        let out = k.set_config(KeyboardConfig { phone_layout: PhoneLayout::EnglishUs, ..k.config() });
        assert_eq!(out, vec![report(0, &[])]);
        assert_eq!(k.config().phone_layout, PhoneLayout::EnglishUs);
        // US phone layout: Mac U.S. '@' is positional.
        assert_eq!(run(&mut k, &synth::mac_us_char_events('@').unwrap())[1], report(MOD_LSHIFT, &[0x1F]));
    }

    #[test]
    fn paste_report_detection() {
        assert!(is_paste_report(&report(MOD_LCTRL, &[0x19])));
        assert!(is_paste_report(&report(MOD_RCTRL | MOD_LSHIFT, &[0x04, 0x19])));
        assert!(!is_paste_report(&report(MOD_LCTRL, &[0x06])));
        assert!(!is_paste_report(&report(0, &[0x19])));
        assert!(!is_paste_report(&ControlMessage::InjectText("v".into())));
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        let out = run(&mut k, &synth::mac_shortcut_events("cmd+v").unwrap());
        assert_eq!(out.iter().filter(|m| is_paste_report(m)).count(), 1);
    }

    #[test]
    fn whole_test_string_translates_for_uk() {
        // The phone test string (Mac U.S. input source, English (UK) phone): no INJECT_TEXT needed.
        let text = "Hello, World! @ # £ \" ~ | \\ ` ¬ €";
        let mut k = kb(PhoneLayout::EnglishUk, KeyboardShape::Ansi);
        for c in text.chars() {
            let events = synth::mac_us_char_events(c).unwrap_or_else(|| panic!("no Mac event for {c:?}"));
            let out = run(&mut k, &events);
            assert!(out.iter().all(|m| matches!(m, ControlMessage::UhidInput { .. })), "{c:?}: {out:?}");
            // Exactly one report carries a non-modifier key, and it types `c` on the phone.
            let typed: Vec<char> = out
                .iter()
                .filter_map(|m| match m {
                    ControlMessage::UhidInput { data, .. } if data[2] != 0 => phone_char(PhoneLayout::EnglishUk, data[2], data[0], false),
                    _ => None,
                })
                .collect();
            assert_eq!(typed, vec![c]);
        }
        assert_eq!(k.release_all(), vec![]);
    }

    // ---- mouse ----------------------------------------------------------------------------

    fn touch(action: u8, x: u32, y: u32, pressure: f32, action_button: u32, buttons: u32) -> ControlMessage {
        ControlMessage::InjectTouch { action, pointer_id: u64::MAX, x, y, width: 1920, height: 1200, pressure, action_button, buttons }
    }

    #[test]
    fn positions() {
        assert_eq!(video_position(0.0, 0.0, (1920, 1200)), (0, 0, 1920, 1200));
        assert_eq!(video_position(1.0, 1.0, (1920, 1200)), (1919, 1199, 1920, 1200));
        assert_eq!(video_position(0.5, 0.5, (1920, 1200)), (960, 600, 1920, 1200)); // 959.5 → 960, 599.5 → 600
        assert_eq!(video_position(-0.2, 1.7, (1920, 1200)), (0, 1199, 1920, 1200));
        assert_eq!(video_position(f32::NAN, 0.25, (1921, 1201)), (0, 300, 1921, 1201));
        assert_eq!(video_position(0.5, 0.5, (0, 0)), (0, 0, 0, 0));
    }

    #[test]
    fn hover_click_drag() {
        let mut m = Mouse::new();
        let v = (1920, 1200);
        assert_eq!(m.moved(0.5, 0.5, v), Some(touch(7, 960, 600, 1.0, 0, 0)));
        assert_eq!(m.button(MouseButton::Left, true, 0.5, 0.5, v), touch(0, 960, 600, 1.0, 1, 1));
        assert_eq!(m.moved(1.0, 0.5, v), Some(touch(2, 1919, 600, 1.0, 0, 1)));
        assert_eq!(m.button(MouseButton::Right, true, 1.0, 0.5, v), touch(0, 1919, 600, 1.0, 2, 3));
        assert_eq!(m.button(MouseButton::Left, false, 1.0, 0.5, v), touch(1, 1919, 600, 0.0, 1, 2));
        assert_eq!(m.button(MouseButton::Right, false, 1.0, 0.5, v), touch(1, 1919, 600, 0.0, 2, 0));
        assert_eq!(m.moved(0.0, 0.0, v), Some(touch(7, 0, 0, 1.0, 0, 0)));
        // Bits: Middle 4, Back 8, Forward 16.
        assert_eq!(m.button(MouseButton::Middle, true, 0.0, 0.0, v), touch(0, 0, 0, 1.0, 4, 4));
        assert_eq!(m.button(MouseButton::Back, true, 0.0, 0.0, v), touch(0, 0, 0, 1.0, 8, 12));
        assert_eq!(m.button(MouseButton::Forward, true, 0.0, 0.0, v), touch(0, 0, 0, 1.0, 16, 28));
        assert_eq!(m.buttons(), 28);
        // Release all at the last position.
        let out = m.release_all(v);
        assert_eq!(out, vec![touch(1, 0, 0, 0.0, 4, 24), touch(1, 0, 0, 0.0, 8, 16), touch(1, 0, 0, 0.0, 16, 0)]);
        assert!(m.release_all(v).is_empty());
        // The serialised form uses pointer id -1.
        assert_eq!(touch(7, 0, 0, 1.0, 0, 0).serialize()[2..10], [0xff; 8]);
    }

    #[test]
    fn scroll() {
        let mut m = Mouse::new();
        let v = (1920, 1200);
        assert_eq!(m.scroll(0.5, 0.5, 0.0, 1.0, v), ControlMessage::InjectScroll { x: 960, y: 600, width: 1920, height: 1200, hscroll: 0.0, vscroll: 1.0, buttons: 0 });
        assert_eq!(m.scroll(0.5, 0.5, -40.0, 20.0, v), ControlMessage::InjectScroll { x: 960, y: 600, width: 1920, height: 1200, hscroll: -16.0, vscroll: 16.0, buttons: 0 });
        // One notch up on the wire: vscroll 1/16 → 0x0800.
        assert_eq!(m.scroll(0.0, 0.0, 0.0, 1.0, v).serialize()[13..17], [0, 0, 0x08, 0x00]);
    }
}

#[cfg(test)]
mod reconcile_tests {
    use super::*;

    fn cfg() -> KeyboardConfig {
        KeyboardConfig { platform: Platform::MacOs, shape: KeyboardShape::Ansi, phone_layout: PhoneLayout::EnglishUk, modifiers: ModifierMap::default_for(Platform::MacOs) }
    }

    fn reports(msgs: &[ControlMessage]) -> Vec<Vec<u8>> {
        msgs.iter().filter_map(|m| match m { ControlMessage::UhidInput { data, .. } => Some(data.clone()), _ => None }).collect()
    }

    #[test]
    fn command_flag_without_a_modifier_event_still_makes_ctrl() {
        // ⌘ was held before the window got focus: no flagsChanged, only the flag on the V event.
        let mut k = Keyboard::new(cfg());
        let v = KeyEvent { code: 9, down: true, repeat: false, text: "v".into(), modifiers: Modifiers { command: true, ..Default::default() } };
        let r = reports(&k.handle(&v));
        assert_eq!(r.last().unwrap()[0], keymap::MOD_LCTRL, "{r:?}");
        assert_eq!(r.last().unwrap()[2], 0x19, "{r:?}");
        // Released elsewhere: the next event without the flag drops it.
        let up = KeyEvent { code: 9, down: false, repeat: false, text: String::new(), modifiers: Modifiers::default() };
        let r = reports(&k.handle(&up));
        assert_eq!(r.last().unwrap()[0], 0, "{r:?}");
    }
}

#[cfg(test)]
mod remap_tests {
    use super::*;

    #[test]
    fn command_option_q_closes_the_phone_app_with_alt_f4() {
        let mut k = Keyboard::new(KeyboardConfig { platform: Platform::MacOs, shape: KeyboardShape::Ansi, phone_layout: PhoneLayout::EnglishUk, modifiers: ModifierMap::default_for(Platform::MacOs) });
        let mods = Modifiers { command: true, option: true, ..Default::default() };
        // kVK_ANSI_Q = 0x0C; ⌘⌥Q produces "œ" on a Mac layout, which must not matter.
        let down = KeyEvent { code: 0x0C, down: true, repeat: false, text: "œ".into(), modifiers: mods };
        let msgs = k.handle(&down);
        let last = msgs.iter().rev().find_map(|m| match m { ControlMessage::UhidInput { data, .. } => Some(data.clone()), _ => None }).unwrap();
        assert_eq!(last[0], keymap::MOD_LALT, "{last:?}");
        assert_eq!(last[2], keymap::USAGE_F4, "{last:?}");
        let up = KeyEvent { code: 0x0C, down: false, repeat: false, text: String::new(), modifiers: mods };
        let msgs = k.handle(&up);
        let last = msgs.iter().rev().find_map(|m| match m { ControlMessage::UhidInput { data, .. } => Some(data.clone()), _ => None }).unwrap();
        assert!(!last[2..].contains(&keymap::USAGE_F4), "F4 released: {last:?}");
    }
}

#[cfg(test)]
mod meta_and_switch_tests {
    use super::*;

    fn kb() -> Keyboard {
        Keyboard::new(KeyboardConfig { platform: Platform::MacOs, shape: KeyboardShape::Ansi, phone_layout: PhoneLayout::EnglishUk, modifiers: ModifierMap::default_for(Platform::MacOs) })
    }
    fn ev(code: u16, down: bool, m: Modifiers) -> KeyEvent {
        KeyEvent { code, down, repeat: false, text: String::new(), modifiers: m }
    }
    fn reports(msgs: &[ControlMessage]) -> Vec<Vec<u8>> {
        msgs.iter().filter_map(|m| match m { ControlMessage::UhidInput { data, .. } => Some(data.clone()), _ => None }).collect()
    }
    const CMD: u16 = 0x37; // kVK_Command

    #[test]
    fn lone_command_tap_sends_a_meta_tap() {
        let mut k = kb();
        let cmd = Modifiers { command: true, ..Default::default() };
        k.handle(&ev(CMD, true, cmd));
        let r = reports(&k.handle(&ev(CMD, false, Modifiers::default())));
        assert!(r.iter().any(|r| r[0] & keymap::MOD_LMETA != 0), "Meta pressed: {r:?}");
        assert_eq!(r.last().unwrap()[0], 0, "and released: {r:?}");
    }

    #[test]
    fn command_with_a_key_or_a_click_is_not_a_tap() {
        let mut k = kb();
        let cmd = Modifiers { command: true, ..Default::default() };
        k.handle(&ev(CMD, true, cmd));
        k.handle(&KeyEvent { code: 8, down: true, repeat: false, text: "c".into(), modifiers: cmd }); // ⌘C
        k.handle(&ev(8, false, cmd));
        let r = reports(&k.handle(&ev(CMD, false, Modifiers::default())));
        assert!(r.iter().all(|r| r[0] & keymap::MOD_LMETA == 0), "{r:?}");
        k.handle(&ev(CMD, true, cmd));
        k.note_pointer_input(); // ⌘-click
        let r = reports(&k.handle(&ev(CMD, false, Modifiers::default())));
        assert!(r.iter().all(|r| r[0] & keymap::MOD_LMETA == 0), "{r:?}");
    }

    #[test]
    fn a_cancelled_command_tap_sends_no_meta() {
        // ⌘Tab handled by the Mac app: the core sees ⌘ down, the cancel, ⌘ up.
        let mut k = kb();
        let cmd = Modifiers { command: true, ..Default::default() };
        let down = reports(&k.handle(&ev(CMD, true, cmd)));
        assert_eq!(down.last().unwrap()[0], keymap::MOD_LCTRL, "⌘ is still Ctrl while held: {down:?}");
        k.cancel_command_tap();
        let r = reports(&k.handle(&ev(CMD, false, Modifiers::default())));
        assert!(r.iter().all(|r| r[0] & keymap::MOD_LMETA == 0), "no Meta: {r:?}");
        assert_eq!(r.last().unwrap()[0], 0, "Ctrl released: {r:?}");
        // Cancelling sends nothing and only affects that one press: the next lone tap works.
        k.cancel_command_tap();
        k.handle(&ev(CMD, true, cmd));
        let r = reports(&k.handle(&ev(CMD, false, Modifiers::default())));
        assert!(r.iter().any(|r| r[0] & keymap::MOD_LMETA != 0), "{r:?}");
    }

}
