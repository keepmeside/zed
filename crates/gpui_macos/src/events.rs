use gpui::{
    Capslock, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MousePressureEvent, MouseUpEvent,
    NavigationDirection, PinchEvent, Pixels, PlatformInput, PressureStage, ScrollDelta,
    ScrollEvent, ScrollSource, TouchPhase, point, px,
};

use crate::{
    LMGetKbdType, NSStringExt, TISCopyCurrentKeyboardLayoutInputSource, TISGetInputSourceProperty,
    UCKeyTranslate, kTISPropertyUnicodeKeyLayoutData,
};
use core_foundation::data::{CFDataGetBytePtr, CFDataRef};
use core_graphics::event::CGKeyCode;
use objc2::{msg_send, runtime::AnyObject};
use objc2_app_kit::{
    NSDeleteFunctionKey, NSDownArrowFunctionKey, NSEndFunctionKey, NSEvent, NSEventModifierFlags,
    NSEventPhase, NSEventType, NSF1FunctionKey, NSF2FunctionKey, NSF3FunctionKey, NSF4FunctionKey,
    NSF5FunctionKey, NSF6FunctionKey, NSF7FunctionKey, NSF8FunctionKey, NSF9FunctionKey,
    NSF10FunctionKey, NSF11FunctionKey, NSF12FunctionKey, NSF13FunctionKey, NSF14FunctionKey,
    NSF15FunctionKey, NSF16FunctionKey, NSF17FunctionKey, NSF18FunctionKey, NSF19FunctionKey,
    NSF20FunctionKey, NSF21FunctionKey, NSF22FunctionKey, NSF23FunctionKey, NSF24FunctionKey,
    NSF25FunctionKey, NSF26FunctionKey, NSF27FunctionKey, NSF28FunctionKey, NSF29FunctionKey,
    NSF30FunctionKey, NSF31FunctionKey, NSF32FunctionKey, NSF33FunctionKey, NSF34FunctionKey,
    NSF35FunctionKey, NSHelpFunctionKey, NSHomeFunctionKey, NSLeftArrowFunctionKey,
    NSModeSwitchFunctionKey, NSPageDownFunctionKey, NSPageUpFunctionKey, NSRightArrowFunctionKey,
    NSUpArrowFunctionKey,
};
use std::{borrow::Cow, cell::RefCell, ffi::c_void};

pub(crate) const ESCAPE_KEY: u16 = 0x1b;

const BACKSPACE_KEY: u32 = 0x7f;
const SPACE_KEY: u32 = b' ' as u32;
const ENTER_KEY: u32 = 0x0d;
const NUMPAD_ENTER_KEY: u32 = 0x03;
const TAB_KEY: u32 = 0x09;
const SHIFT_TAB_KEY: u32 = 0x19;

// Menu key equivalents use different character values than the ones NSEvent
// reports for the same physical keys.
//
// See https://developer.apple.com/documentation/appkit/nsmenuitem/keyequivalent#Discussion
const BACKSPACE_KEY_EQUIVALENT: u32 = 0x08;
const DELETE_KEY_EQUIVALENT: u32 = 0x7f;

pub(crate) fn key_to_menu_equivalent(key: &str) -> Cow<'_, str> {
    let code = match key {
        "space" => SPACE_KEY,
        "backspace" => BACKSPACE_KEY_EQUIVALENT,
        "escape" => u32::from(ESCAPE_KEY),
        "up" => NSUpArrowFunctionKey,
        "down" => NSDownArrowFunctionKey,
        "left" => NSLeftArrowFunctionKey,
        "right" => NSRightArrowFunctionKey,
        "pageup" => NSPageUpFunctionKey,
        "pagedown" => NSPageDownFunctionKey,
        "home" => NSHomeFunctionKey,
        "end" => NSEndFunctionKey,
        "delete" => DELETE_KEY_EQUIVALENT,
        "insert" => NSHelpFunctionKey,
        "f1" => NSF1FunctionKey,
        "f2" => NSF2FunctionKey,
        "f3" => NSF3FunctionKey,
        "f4" => NSF4FunctionKey,
        "f5" => NSF5FunctionKey,
        "f6" => NSF6FunctionKey,
        "f7" => NSF7FunctionKey,
        "f8" => NSF8FunctionKey,
        "f9" => NSF9FunctionKey,
        "f10" => NSF10FunctionKey,
        "f11" => NSF11FunctionKey,
        "f12" => NSF12FunctionKey,
        "f13" => NSF13FunctionKey,
        "f14" => NSF14FunctionKey,
        "f15" => NSF15FunctionKey,
        "f16" => NSF16FunctionKey,
        "f17" => NSF17FunctionKey,
        "f18" => NSF18FunctionKey,
        "f19" => NSF19FunctionKey,
        "f20" => NSF20FunctionKey,
        "f21" => NSF21FunctionKey,
        "f22" => NSF22FunctionKey,
        "f23" => NSF23FunctionKey,
        "f24" => NSF24FunctionKey,
        "f25" => NSF25FunctionKey,
        "f26" => NSF26FunctionKey,
        "f27" => NSF27FunctionKey,
        "f28" => NSF28FunctionKey,
        "f29" => NSF29FunctionKey,
        "f30" => NSF30FunctionKey,
        "f31" => NSF31FunctionKey,
        "f32" => NSF32FunctionKey,
        "f33" => NSF33FunctionKey,
        "f34" => NSF34FunctionKey,
        "f35" => NSF35FunctionKey,
        _ => return Cow::Borrowed(key),
    };
    Cow::Owned(String::from_utf16(&[code as u16]).unwrap())
}

fn read_modifiers(native_event: &NSEvent) -> Modifiers {
    let modifiers = native_event.modifierFlags();
    let control = modifiers.contains(NSEventModifierFlags::Control);
    let alt = modifiers.contains(NSEventModifierFlags::Option);
    let shift = modifiers.contains(NSEventModifierFlags::Shift);
    let command = modifiers.contains(NSEventModifierFlags::Command);
    let function = modifiers.contains(NSEventModifierFlags::Function);

    Modifiers {
        control,
        alt,
        shift,
        platform: command,
        function,
    }
}

pub(crate) unsafe fn platform_input_from_native(
    native_event: *mut AnyObject,
    window_height: Option<Pixels>,
) -> Option<PlatformInput> {
    unsafe {
        let native_event = native_event.cast::<NSEvent>().as_ref()?;
        let event_type = native_event.r#type();

        // Filter out event types that aren't in the NSEventType enum.
        // See https://github.com/servo/cocoa-rs/issues/155#issuecomment-323482792 for details.
        match event_type.0 {
            0 | 21 | 32 | 33 | 35 | 36 | 37 => {
                return None;
            }
            _ => {}
        }

        match event_type {
            NSEventType::FlagsChanged => {
                Some(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                    modifiers: read_modifiers(native_event),
                    capslock: Capslock {
                        on: native_event
                            .modifierFlags()
                            .contains(NSEventModifierFlags::CapsLock),
                    },
                }))
            }
            NSEventType::KeyDown => Some(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: parse_keystroke(native_event),
                is_held: native_event.isARepeat(),
                prefer_character_input: false,
            })),
            NSEventType::KeyUp => Some(PlatformInput::KeyUp(KeyUpEvent {
                keystroke: parse_keystroke(native_event),
            })),
            NSEventType::LeftMouseDown
            | NSEventType::RightMouseDown
            | NSEventType::OtherMouseDown => {
                let button = match native_event.buttonNumber() {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Navigate(NavigationDirection::Back),
                    4 => MouseButton::Navigate(NavigationDirection::Forward),
                    // Other mouse buttons aren't tracked currently
                    _ => return None,
                };
                window_height.map(|window_height| {
                    PlatformInput::MouseDown(MouseDownEvent {
                        button,
                        position: point(
                            px(native_event.locationInWindow().x as f32),
                            // MacOS screen coordinates are relative to bottom left
                            window_height - px(native_event.locationInWindow().y as f32),
                        ),
                        modifiers: read_modifiers(native_event),
                        click_count: native_event.clickCount() as usize,
                        first_mouse: false,
                    })
                })
            }
            NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp => {
                let button = match native_event.buttonNumber() {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Navigate(NavigationDirection::Back),
                    4 => MouseButton::Navigate(NavigationDirection::Forward),
                    // Other mouse buttons aren't tracked currently
                    _ => return None,
                };

                window_height.map(|window_height| {
                    PlatformInput::MouseUp(MouseUpEvent {
                        button,
                        position: point(
                            px(native_event.locationInWindow().x as f32),
                            window_height - px(native_event.locationInWindow().y as f32),
                        ),
                        modifiers: read_modifiers(native_event),
                        click_count: native_event.clickCount() as usize,
                    })
                })
            }
            NSEventType::Pressure => {
                let stage = native_event.stage();
                let pressure = native_event.pressure();

                window_height.map(|window_height| {
                    PlatformInput::MousePressure(MousePressureEvent {
                        stage: match stage {
                            1 => PressureStage::Normal,
                            2 => PressureStage::Force,
                            _ => PressureStage::Zero,
                        },
                        pressure,
                        modifiers: read_modifiers(native_event),
                        position: point(
                            px(native_event.locationInWindow().x as f32),
                            window_height - px(native_event.locationInWindow().y as f32),
                        ),
                    })
                })
            }
            // Some mice (like Logitech MX Master) send navigation buttons as swipe events
            NSEventType::Swipe => {
                let navigation_direction = match native_event.phase() {
                    NSEventPhase::Ended => match native_event.deltaX() {
                        x if x > 0.0 => Some(NavigationDirection::Back),
                        x if x < 0.0 => Some(NavigationDirection::Forward),
                        _ => return None,
                    },
                    _ => return None,
                };

                match navigation_direction {
                    Some(direction) => window_height.map(|window_height| {
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Navigate(direction),
                            position: point(
                                px(native_event.locationInWindow().x as f32),
                                window_height - px(native_event.locationInWindow().y as f32),
                            ),
                            modifiers: read_modifiers(native_event),
                            click_count: 1,
                            first_mouse: false,
                        })
                    }),
                    _ => None,
                }
            }
            NSEventType::Magnify => window_height.map(|window_height| {
                let phase = match native_event.phase() {
                    NSEventPhase::MayBegin | NSEventPhase::Began => TouchPhase::Started,
                    NSEventPhase::Ended => TouchPhase::Ended,
                    _ => TouchPhase::Moved,
                };

                let magnification = native_event.magnification() as f32;

                PlatformInput::Pinch(PinchEvent {
                    position: point(
                        px(native_event.locationInWindow().x as f32),
                        window_height - px(native_event.locationInWindow().y as f32),
                    ),
                    delta: magnification,
                    modifiers: read_modifiers(native_event),
                    phase,
                })
            }),
            NSEventType::ScrollWheel => window_height.map(|window_height| {
                let phase = match native_event.phase() {
                    NSEventPhase::MayBegin | NSEventPhase::Began => TouchPhase::Started,
                    NSEventPhase::Ended => TouchPhase::Ended,
                    _ => TouchPhase::Moved,
                };

                let raw_data = point(
                    native_event.scrollingDeltaX() as f32,
                    native_event.scrollingDeltaY() as f32,
                );

                let delta = if native_event.hasPreciseScrollingDeltas() {
                    ScrollDelta::Pixels(raw_data.map(px))
                } else {
                    ScrollDelta::Lines(raw_data)
                };

                PlatformInput::Scroll(ScrollEvent {
                    position: point(
                        px(native_event.locationInWindow().x as f32),
                        window_height - px(native_event.locationInWindow().y as f32),
                    ),
                    delta,
                    touch_phase: phase,
                    modifiers: read_modifiers(native_event),
                    source: ScrollSource::Pointer,
                })
            }),
            NSEventType::LeftMouseDragged
            | NSEventType::RightMouseDragged
            | NSEventType::OtherMouseDragged => {
                let pressed_button = match native_event.buttonNumber() {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Navigate(NavigationDirection::Back),
                    4 => MouseButton::Navigate(NavigationDirection::Forward),
                    // Other mouse buttons aren't tracked currently
                    _ => return None,
                };

                window_height.map(|window_height| {
                    PlatformInput::MouseMove(MouseMoveEvent {
                        pressed_button: Some(pressed_button),
                        position: point(
                            px(native_event.locationInWindow().x as f32),
                            window_height - px(native_event.locationInWindow().y as f32),
                        ),
                        modifiers: read_modifiers(native_event),
                    })
                })
            }
            NSEventType::MouseMoved => window_height.map(|window_height| {
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(
                        px(native_event.locationInWindow().x as f32),
                        window_height - px(native_event.locationInWindow().y as f32),
                    ),
                    pressed_button: None,
                    modifiers: read_modifiers(native_event),
                })
            }),
            NSEventType::MouseExited => window_height.map(|window_height| {
                PlatformInput::MouseExited(MouseExitEvent {
                    position: point(
                        px(native_event.locationInWindow().x as f32),
                        window_height - px(native_event.locationInWindow().y as f32),
                    ),

                    pressed_button: None,
                    modifiers: read_modifiers(native_event),
                })
            }),
            _ => None,
        }
    }
}

/// The keystroke of a key event. Text that another app sends as a key event (a Vietnamese input
/// app, a text expander) is not what its key types: it arrives with no key and no modifiers, and
/// `key_char` holds it as written. Every other key is read by [`parse_pressed_key`].
fn parse_keystroke(native_event: &NSEvent) -> Keystroke {
    let characters = unsafe {
        let characters: *mut AnyObject = msg_send![native_event, characters];
        characters.to_str().to_string()
    };
    let flags = native_event.modifierFlags();
    let code = native_event.keyCode();
    let chord = flags.intersects(
        NSEventModifierFlags::Control
            | NSEventModifierFlags::Command
            | NSEventModifierFlags::Function,
    );
    let layout_modifiers = key_char_layout_modifiers(
        flags.contains(NSEventModifierFlags::Shift),
        flags.contains(NSEventModifierFlags::Option),
        flags.contains(NSEventModifierFlags::CapsLock),
    );
    let key_up = native_event.r#type() == NSEventType::KeyUp;
    let press = Press {
        timestamp: native_event.timestamp(),
        code,
        characters: characters.clone(),
    };
    let composed = !chord
        && DEAD_KEY.with_borrow_mut(|state| {
            state.takes(key_up, press, |dead_key| {
                with_current_layout(|layout| unsafe {
                    translate_key(layout, code, layout_modifiers, dead_key)
                })
                .flatten()
            })
        });
    if composed {
        return parse_pressed_key(native_event);
    }
    if !chord
        && is_injected_text(
            &characters,
            code,
            layout_modifiers,
            |code, modifiers| {
                with_current_layout(|layout| unsafe { key_text(layout, code, modifiers) }).flatten()
            },
            || unsafe { crate::window::is_ime_input_source_active() },
        )
    {
        return Keystroke {
            modifiers: Modifiers::default(),
            key: String::new(),
            key_char: Some(characters),
        };
    }
    // Any other pressed key ends a dead key that was waiting; text from another app does not.
    if !key_up {
        forget_dead_key();
    }

    // A pressed Return is "\r" and is read below.
    if !chord && characters.starts_with('\n') && is_line_breaks(&characters) {
        return Keystroke {
            modifiers: read_modifiers(native_event),
            key: "enter".to_string(),
            key_char: Some("\n".to_string()),
        };
    }

    parse_pressed_key(native_event)
}

/// The most UTF-16 units UCKeyTranslate gives for one key, by its documentation.
const LONGEST_KEY_TEXT: usize = 255;

fn is_line_breaks(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| matches!(c, '\n' | '\r'))
}

/// Whether `characters` cannot come from pressing the key `code` with these modifiers: they are
/// more than one letter, or one printable letter, and `layout` gives that key something else.
/// A space stays the space key, which types the same. `layout` gives `None` when it can't be read,
/// and an empty text for a key that types nothing.
fn is_injected_text(
    characters: &str,
    code: CGKeyCode,
    layout_modifiers: u32,
    layout: impl FnOnce(CGKeyCode, u32) -> Option<String>,
    ime_is_active: impl FnOnce() -> bool,
) -> bool {
    if characters.is_empty() || characters == " " || is_line_breaks(characters) {
        return false;
    }
    // Arrows and function keys report codes from AppKit's private range.
    if characters.chars().any(|c| {
        ('\u{F700}'..='\u{F747}').contains(&c)
            || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }) {
        return false;
    }
    let one_letter = characters.chars().nth(1).is_none();
    if one_letter && characters.chars().all(char::is_control) {
        return false;
    }
    match layout(code, layout_modifiers) {
        Some(typed) if typed == characters => false,
        // One letter says nothing where an input method such as Korean reports its own letters for
        // the keys, or where the layout can't be read.
        Some(_) => !one_letter || !ime_is_active(),
        None => !one_letter,
    }
}

/// One key event, by what stays the same when macOS hands it over twice, as a key equivalent and as
/// a key down.
#[derive(Clone, Debug, PartialEq)]
struct Press {
    timestamp: f64,
    code: CGKeyCode,
    characters: String,
}

/// The key after a dead key reports the composed letter ("\u{e9}"), or both letters when they do not
/// compose ("\u{b4}q"). The layout gives that key neither, yet it was pressed.
#[derive(Default)]
struct DeadKeyState {
    /// What UCKeyTranslate keeps of the dead key that went down, 0 when none waits for its letter.
    waiting: u32,
    /// For each key, its last press when that was a dead key or ended one: the release belongs to it.
    presses: Vec<Press>,
}

thread_local! {
    static DEAD_KEY: RefCell<DeadKeyState> = RefCell::default();
}

/// A dead key waits for its letter only in the window and the layout it was pressed in.
pub(crate) fn forget_dead_key() {
    DEAD_KEY.with_borrow_mut(|state| state.waiting = 0);
}

impl DeadKeyState {
    /// Whether `press` is a dead key, or the key that ends one: the layout gives exactly its text
    /// after the dead key that waits. `translate` is given that dead key and answers with the text and
    /// the dead key that waits afterwards.
    fn takes(
        &mut self,
        key_up: bool,
        press: Press,
        translate: impl FnOnce(u32) -> Option<(String, u32)>,
    ) -> bool {
        if key_up {
            return self.presses.iter().any(|pressed| {
                pressed.code == press.code && pressed.characters == press.characters
            });
        }
        if self.presses.contains(&press) {
            return true;
        }
        // The key goes down anew: the release that follows is this press's.
        self.presses.retain(|pressed| pressed.code != press.code);
        if self.waiting == 0 && !press.characters.is_empty() {
            return false;
        }
        let Some((text, waiting)) = translate(self.waiting) else {
            return false;
        };
        if text != press.characters || (text.is_empty() && waiting == 0) {
            return false;
        }
        self.waiting = waiting;
        self.presses.push(press);
        true
    }
}

fn parse_pressed_key(native_event: &NSEvent) -> Keystroke {
    let characters = unsafe {
        let characters: *mut AnyObject = msg_send![native_event, charactersIgnoringModifiers];
        characters.to_str().to_string()
    };
    let mut key_char = None;
    let first_char = characters.chars().next().map(|ch| u32::from(ch as u16));
    let modifiers = native_event.modifierFlags();

    let control = modifiers.contains(NSEventModifierFlags::Control);
    let alt = modifiers.contains(NSEventModifierFlags::Option);
    let mut shift = modifiers.contains(NSEventModifierFlags::Shift);
    let command = modifiers.contains(NSEventModifierFlags::Command);
    let caps_lock = modifiers.contains(NSEventModifierFlags::CapsLock);
    let function = modifiers.contains(NSEventModifierFlags::Function)
        && first_char
            .is_none_or(|ch| !(NSUpArrowFunctionKey..=NSModeSwitchFunctionKey).contains(&ch));

    #[allow(non_upper_case_globals)]
    let key = match first_char {
        Some(SPACE_KEY) => {
            key_char = Some(" ".to_string());
            "space".to_string()
        }
        Some(TAB_KEY) => {
            key_char = Some("\t".to_string());
            "tab".to_string()
        }
        Some(ENTER_KEY) | Some(NUMPAD_ENTER_KEY) => {
            key_char = Some("\n".to_string());
            "enter".to_string()
        }
        Some(BACKSPACE_KEY) => "backspace".to_string(),
        Some(key) if key == u32::from(ESCAPE_KEY) => "escape".to_string(),
        Some(SHIFT_TAB_KEY) => "tab".to_string(),
        Some(NSUpArrowFunctionKey) => "up".to_string(),
        Some(NSDownArrowFunctionKey) => "down".to_string(),
        Some(NSLeftArrowFunctionKey) => "left".to_string(),
        Some(NSRightArrowFunctionKey) => "right".to_string(),
        Some(NSPageUpFunctionKey) => "pageup".to_string(),
        Some(NSPageDownFunctionKey) => "pagedown".to_string(),
        Some(NSHomeFunctionKey) => "home".to_string(),
        Some(NSEndFunctionKey) => "end".to_string(),
        Some(NSDeleteFunctionKey) => "delete".to_string(),
        // Observed Insert==NSHelpFunctionKey not NSInsertFunctionKey.
        Some(NSHelpFunctionKey) => "insert".to_string(),
        Some(NSF1FunctionKey) => "f1".to_string(),
        Some(NSF2FunctionKey) => "f2".to_string(),
        Some(NSF3FunctionKey) => "f3".to_string(),
        Some(NSF4FunctionKey) => "f4".to_string(),
        Some(NSF5FunctionKey) => "f5".to_string(),
        Some(NSF6FunctionKey) => "f6".to_string(),
        Some(NSF7FunctionKey) => "f7".to_string(),
        Some(NSF8FunctionKey) => "f8".to_string(),
        Some(NSF9FunctionKey) => "f9".to_string(),
        Some(NSF10FunctionKey) => "f10".to_string(),
        Some(NSF11FunctionKey) => "f11".to_string(),
        Some(NSF12FunctionKey) => "f12".to_string(),
        Some(NSF13FunctionKey) => "f13".to_string(),
        Some(NSF14FunctionKey) => "f14".to_string(),
        Some(NSF15FunctionKey) => "f15".to_string(),
        Some(NSF16FunctionKey) => "f16".to_string(),
        Some(NSF17FunctionKey) => "f17".to_string(),
        Some(NSF18FunctionKey) => "f18".to_string(),
        Some(NSF19FunctionKey) => "f19".to_string(),
        Some(NSF20FunctionKey) => "f20".to_string(),
        Some(NSF21FunctionKey) => "f21".to_string(),
        Some(NSF22FunctionKey) => "f22".to_string(),
        Some(NSF23FunctionKey) => "f23".to_string(),
        Some(NSF24FunctionKey) => "f24".to_string(),
        Some(NSF25FunctionKey) => "f25".to_string(),
        Some(NSF26FunctionKey) => "f26".to_string(),
        Some(NSF27FunctionKey) => "f27".to_string(),
        Some(NSF28FunctionKey) => "f28".to_string(),
        Some(NSF29FunctionKey) => "f29".to_string(),
        Some(NSF30FunctionKey) => "f30".to_string(),
        Some(NSF31FunctionKey) => "f31".to_string(),
        Some(NSF32FunctionKey) => "f32".to_string(),
        Some(NSF33FunctionKey) => "f33".to_string(),
        Some(NSF34FunctionKey) => "f34".to_string(),
        Some(NSF35FunctionKey) => "f35".to_string(),
        _ => {
            // Cases to test when modifying this:
            //
            //           qwerty key | none | cmd   | cmd-shift
            // * Armenian         s | ս    | cmd-s | cmd-shift-s  (layout is non-ASCII, so we use cmd layout)
            // * Dvorak+QWERTY    s | o    | cmd-s | cmd-shift-s  (layout switches on cmd)
            // * Ukrainian+QWERTY s | с    | cmd-s | cmd-shift-s  (macOS reports cmd-s instead of cmd-S)
            // * Czech            7 | ý    | cmd-ý | cmd-7        (layout has shifted numbers)
            // * Norwegian        7 | 7    | cmd-7 | cmd-/        (macOS reports cmd-shift-7 instead of cmd-/)
            // * Russian          7 | 7    | cmd-7 | cmd-&        (shift-7 is . but when cmd is down, should use cmd layout)
            // * German QWERTZ    ; | ö    | cmd-ö | cmd-Ö        (Zed's shift special case only applies to a-z)
            //
            let mut chars_ignoring_modifiers =
                chars_for_modified_key(native_event.keyCode(), NO_MOD);
            let mut chars_with_shift = chars_for_modified_key(native_event.keyCode(), SHIFT_MOD);
            let always_use_cmd_layout = always_use_command_layout();

            // Handle Dvorak+QWERTY / Russian / Armenian
            if command || always_use_cmd_layout {
                let chars_with_cmd = chars_for_modified_key(native_event.keyCode(), CMD_MOD);
                let chars_with_both =
                    chars_for_modified_key(native_event.keyCode(), CMD_MOD | SHIFT_MOD);

                // We don't do this in the case that the shifted command key generates
                // the same character as the unshifted command key (Norwegian, e.g.)
                if chars_with_both != chars_with_cmd {
                    chars_with_shift = chars_with_both;

                // Handle edge-case where cmd-shift-s reports cmd-s instead of
                // cmd-shift-s (Ukrainian, etc.)
                } else if chars_with_cmd.to_ascii_uppercase() != chars_with_cmd {
                    chars_with_shift = chars_with_cmd.to_ascii_uppercase();
                }
                chars_ignoring_modifiers = chars_with_cmd;
            }

            if !control && !command && !function {
                key_char = Some(chars_for_modified_key(
                    native_event.keyCode(),
                    key_char_layout_modifiers(shift, alt, caps_lock),
                ));
            }

            if shift
                && chars_ignoring_modifiers
                    .chars()
                    .all(|c| c.is_ascii_lowercase())
            {
                chars_ignoring_modifiers
            } else if shift {
                shift = false;
                chars_with_shift
            } else {
                chars_ignoring_modifiers
            }
        }
    };

    Keystroke {
        modifiers: Modifiers {
            control,
            alt,
            shift,
            platform: command,
            function,
        },
        key,
        key_char,
    }
}

fn always_use_command_layout() -> bool {
    if chars_for_modified_key(0, NO_MOD).is_ascii() {
        return false;
    }

    chars_for_modified_key(0, CMD_MOD).is_ascii()
}

const NO_MOD: u32 = 0;
const CMD_MOD: u32 = 1;
const SHIFT_MOD: u32 = 2;
const ALPHA_LOCK_MOD: u32 = 4;
const OPTION_MOD: u32 = 8;

/// UCKeyTranslate modifier state for `key_char`, the text the key types.
/// Caps Lock (Carbon's alphaLock) is part of it so the typed text matches
/// what AppKit's insertText would produce: with Caps Lock on, `a` types `A`,
/// Shift+`a` still types `A` (macOS does not invert Caps Lock with Shift),
/// and digits and symbols are left to the layout. `key` stays lowercase, so
/// key bindings match the same with Caps Lock on or off.
fn key_char_layout_modifiers(shift: bool, alt: bool, caps_lock: bool) -> u32 {
    let mut mods = NO_MOD;
    if shift {
        mods |= SHIFT_MOD;
    }
    if caps_lock {
        mods |= ALPHA_LOCK_MOD;
    }
    if alt {
        mods |= OPTION_MOD;
    }
    mods
}

fn chars_for_modified_key(code: CGKeyCode, modifiers: u32) -> String {
    with_current_layout(|layout| unsafe { chars_in_layout(layout, code, modifiers) })
        .unwrap_or_default()
}

/// Hands over the key layout data of the current layout; `None` when it has none.
fn with_current_layout<R>(read: impl FnOnce(*const u8) -> R) -> Option<R> {
    let keyboard = unsafe { TISCopyCurrentKeyboardLayoutInputSource() };
    if keyboard.is_null() {
        return None;
    }
    let layout_data = unsafe {
        TISGetInputSourceProperty(keyboard, kTISPropertyUnicodeKeyLayoutData as *const c_void)
            as CFDataRef
    };
    let answer = (!layout_data.is_null()).then(|| read(unsafe { CFDataGetBytePtr(layout_data) }));
    unsafe {
        let _: () = msg_send![keyboard, release];
    }
    answer
}

/// What a key types after `dead_key` (0 for none), and the dead key that waits afterwards. `None` when
/// the layout can't say.
///
/// # Safety
/// As for [`chars_in_layout`].
unsafe fn translate_key(
    keyboard_layout: *const u8,
    code: CGKeyCode,
    modifiers: u32,
    mut dead_key: u32,
) -> Option<(String, u32)> {
    let mut buffer = [0u16; LONGEST_KEY_TEXT];
    let mut length = 0usize;
    let status = unsafe {
        UCKeyTranslate(
            keyboard_layout as *const c_void,
            code,
            0, // kUCKeyActionDown
            modifiers,
            LMGetKbdType() as u32,
            0, // dead keys are wanted
            &mut dead_key,
            LONGEST_KEY_TEXT,
            &mut length,
            buffer.as_mut_ptr(),
        )
    };
    if status != 0 {
        return None;
    }
    let text = String::from_utf16(buffer.get(..length)?).ok()?;
    Some((text, dead_key))
}

/// What a key types by itself; a dead key gives its own accent.
///
/// # Safety
/// As for [`chars_in_layout`].
unsafe fn key_text(keyboard_layout: *const u8, code: CGKeyCode, modifiers: u32) -> Option<String> {
    const SPACE: CGKeyCode = 49;
    let (text, dead_key) = unsafe { translate_key(keyboard_layout, code, modifiers, 0) }?;
    if dead_key == 0 {
        return Some(text);
    }
    unsafe { translate_key(keyboard_layout, SPACE, modifiers, dead_key) }.map(|(text, _)| text)
}

/// # Safety
/// `keyboard_layout` points to the Unicode key layout data of an input source that is still held.
unsafe fn chars_in_layout(keyboard_layout: *const u8, code: CGKeyCode, modifiers: u32) -> String {
    // Values from: https://github.com/phracker/MacOSX-SDKs/blob/master/MacOSX10.6.sdk/System/Library/Frameworks/Carbon.framework/Versions/A/Frameworks/HIToolbox.framework/Versions/A/Headers/Events.h#L126
    // shifted >> 8 for UCKeyTranslate
    const CG_SPACE_KEY: u16 = 49;
    const BUFFER_SIZE: usize = 4;
    // https://github.com/phracker/MacOSX-SDKs/blob/master/MacOSX10.6.sdk/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/CarbonCore.framework/Versions/A/Headers/UnicodeUtilities.h#L278
    #[allow(non_upper_case_globals)]
    const kUCKeyActionDown: u16 = 0;
    #[allow(non_upper_case_globals)]
    const kUCKeyTranslateNoDeadKeysMask: u32 = 0;

    let keyboard_type = unsafe { LMGetKbdType() as u32 };
    let mut dead_key_state = 0;
    let mut buffer: [u16; BUFFER_SIZE] = [0; BUFFER_SIZE];
    let mut buffer_size: usize = 0;

    unsafe {
        UCKeyTranslate(
            keyboard_layout as *const c_void,
            code,
            kUCKeyActionDown,
            modifiers,
            keyboard_type,
            kUCKeyTranslateNoDeadKeysMask,
            &mut dead_key_state,
            BUFFER_SIZE,
            &mut buffer_size as *mut usize,
            &mut buffer as *mut u16,
        );
        if dead_key_state != 0 {
            UCKeyTranslate(
                keyboard_layout as *const c_void,
                CG_SPACE_KEY,
                kUCKeyActionDown,
                modifiers,
                keyboard_type,
                kUCKeyTranslateNoDeadKeysMask,
                &mut dead_key_state,
                BUFFER_SIZE,
                &mut buffer_size as *mut usize,
                &mut buffer as *mut u16,
            );
        }
    }
    String::from_utf16(&buffer[..buffer_size.min(BUFFER_SIZE)]).unwrap_or_default()
}

#[cfg(test)]
// Run with `-- --test-threads=1`: macOS ends a program that asks for the keyboard layout outside its
// main thread.
mod tests {
    use super::*;
    use crate::kTISPropertyInputSourceID;
    use core_foundation::{
        array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef},
        base::{Boolean, CFRelease, TCFType},
        dictionary::{CFDictionary, CFDictionaryRef},
        string::CFString,
    };
    use objc2::{class, rc::Retained};
    use objc2_foundation::{NSPoint, NSString};

    // kVK_ANSI_A, kVK_ANSI_1, kVK_ANSI_LeftBracket, kVK_ANSI_Semicolon.
    const KEY_A: CGKeyCode = 0x00;
    const KEY_1: CGKeyCode = 0x12;
    const KEY_LEFT_BRACKET: CGKeyCode = 0x21;
    const KEY_SEMICOLON: CGKeyCode = 0x29;

    #[test]
    fn key_char_layout_modifiers_include_caps_lock() {
        assert_eq!(key_char_layout_modifiers(false, false, false), NO_MOD);
        assert_eq!(key_char_layout_modifiers(true, false, false), SHIFT_MOD);
        assert_eq!(
            key_char_layout_modifiers(false, false, true),
            ALPHA_LOCK_MOD
        );
        assert_eq!(
            key_char_layout_modifiers(true, false, true),
            SHIFT_MOD | ALPHA_LOCK_MOD
        );
        assert_eq!(
            key_char_layout_modifiers(false, true, true),
            OPTION_MOD | ALPHA_LOCK_MOD
        );
    }

    /// Runs the real UCKeyTranslate against the current layout. The
    /// expectations are those of the US/ABC layouts, so other layouts skip.
    #[test]
    fn caps_lock_uppercases_letters_in_key_char_on_us_layouts() {
        if chars_for_modified_key(KEY_A, NO_MOD) != "a"
            || chars_for_modified_key(KEY_1, NO_MOD) != "1"
            || chars_for_modified_key(KEY_LEFT_BRACKET, NO_MOD) != "["
        {
            eprintln!("skipped: the current keyboard layout is not US/ABC");
            return;
        }
        let typed = |code, shift, alt, caps_lock| {
            chars_for_modified_key(code, key_char_layout_modifiers(shift, alt, caps_lock))
        };
        assert_eq!(typed(KEY_A, false, false, false), "a");
        assert_eq!(typed(KEY_A, false, false, true), "A");
        assert_eq!(typed(KEY_A, true, false, false), "A");
        assert_eq!(typed(KEY_A, true, false, true), "A");
        assert_eq!(typed(KEY_A, false, true, false), "\u{e5}");
        assert_eq!(typed(KEY_A, false, true, true), "\u{c5}");
        assert_eq!(typed(KEY_1, false, false, true), "1");
        assert_eq!(typed(KEY_1, true, false, true), "!");
        assert_eq!(typed(KEY_LEFT_BRACKET, false, false, true), "[");
        assert_eq!(typed(KEY_SEMICOLON, false, false, true), ";");
        // Key bindings read the unmodified layout, which Caps Lock never changes.
        assert_eq!(chars_for_modified_key(KEY_A, NO_MOD), "a");
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn TISCreateInputSourceList(
            properties: CFDictionaryRef,
            include_all_installed: Boolean,
        ) -> CFArrayRef;
    }

    // kVK_ANSI_E, kVK_Delete.
    const KEY_E: CGKeyCode = 0x0e;
    const KEY_BACKSPACE: CGKeyCode = 0x33;
    const LAST_KEY: CGKeyCode = 0x7f;

    /// Every mix of Shift, Option and Caps Lock.
    const TYPING_MODIFIERS: [(bool, bool, bool); 8] = [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (false, false, true),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ];

    fn flags(shift: bool, alt: bool, caps_lock: bool) -> NSEventModifierFlags {
        let mut flags = NSEventModifierFlags::empty();
        flags.set(NSEventModifierFlags::Shift, shift);
        flags.set(NSEventModifierFlags::Option, alt);
        flags.set(NSEventModifierFlags::CapsLock, caps_lock);
        flags
    }

    /// An event made here and read here; it is never posted to the system.
    fn key_event(
        event_type: NSEventType,
        flags: NSEventModifierFlags,
        timestamp: f64,
        code: CGKeyCode,
        characters: &str,
        ignoring_modifiers: &str,
    ) -> Retained<NSEvent> {
        let characters = NSString::from_str(characters);
        let ignoring_modifiers = NSString::from_str(ignoring_modifiers);
        let event: Option<Retained<NSEvent>> = unsafe {
            msg_send![
                class!(NSEvent),
                keyEventWithType: event_type,
                location: NSPoint::new(0.0, 0.0),
                modifierFlags: flags,
                timestamp: timestamp,
                windowNumber: 0isize,
                context: std::ptr::null_mut::<AnyObject>(),
                characters: &*characters,
                charactersIgnoringModifiers: &*ignoring_modifiers,
                isARepeat: false,
                keyCode: code
            ]
        };
        event.expect("a key event")
    }

    /// How another app sends `text`: one key down that carries it, with the key code 0.
    fn sent(text: &str, flags: NSEventModifierFlags) -> Keystroke {
        parse_keystroke(&key_event(
            NSEventType::KeyDown,
            flags,
            1.0,
            KEY_A,
            text,
            text,
        ))
    }

    /// One letter is told apart only while no input method such as macOS's own Telex is chosen.
    fn input_method_is_chosen() -> bool {
        let chosen = unsafe { crate::window::is_ime_input_source_active() };
        if chosen {
            eprintln!("one letter is not checked: an input method is the current input source");
        }
        chosen
    }

    fn as_written(text: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: String::new(),
            key_char: Some(text.to_string()),
        }
    }

    /// What a key press reports in this layout: nothing for a dead key.
    unsafe fn reported(layout: *const u8, code: CGKeyCode, modifiers: u32) -> String {
        unsafe { translate_key(layout, code, modifiers, 0) }
            .unwrap()
            .0
    }

    fn current_key_text(code: CGKeyCode, modifiers: u32) -> String {
        with_current_layout(|layout| unsafe { key_text(layout, code, modifiers) })
            .flatten()
            .unwrap_or_default()
    }

    /// Hands over the layout data of an installed layout, which does not become the current one.
    fn with_layout(id: &str, check: impl FnOnce(*const u8)) {
        unsafe {
            let key = CFString::wrap_under_get_rule(kTISPropertyInputSourceID);
            let filter = CFDictionary::from_CFType_pairs(&[(key, CFString::new(id))]);
            let sources = TISCreateInputSourceList(filter.as_concrete_TypeRef(), 1);
            assert!(!sources.is_null(), "{id} is not installed");
            assert!(CFArrayGetCount(sources) > 0, "{id} is not installed");
            let source = CFArrayGetValueAtIndex(sources, 0) as *mut AnyObject;
            let data = TISGetInputSourceProperty(
                source,
                kTISPropertyUnicodeKeyLayoutData as *const c_void,
            ) as CFDataRef;
            assert!(!data.is_null(), "{id} has no layout data");
            check(CFDataGetBytePtr(data));
            CFRelease(sources as *const c_void);
        }
    }

    #[test]
    fn injected_text_arrives_as_written() {
        for text in [
            "xin ch\u{e0}o",
            "\u{111}",
            // A US keyboard can compose these with the key 0 as well, after a dead key.
            "\u{e1}",
            "\u{e0}",
            "\u{e2}",
            "\u{1ec7}",
            "e\u{323}\u{302}",
            "\u{1f642}",
            " hello",
            "\nhello",
            "one\ntwo",
            // Words that are also names of keys.
            "enter",
            "space",
        ] {
            if text.chars().count() == 1 && input_method_is_chosen() {
                continue;
            }
            for flags in [
                NSEventModifierFlags::empty(),
                // The user still holds Shift, or Caps Lock is on.
                NSEventModifierFlags::Shift,
                NSEventModifierFlags::CapsLock,
            ] {
                assert_eq!(sent(text, flags), as_written(text), "{text:?} {flags:?}");
            }
        }
    }

    #[test]
    fn injected_line_breaks_alone_stay_an_enter() {
        for text in ["\n", "\r", "\r\n", "\n\n"] {
            let keystroke = sent(text, NSEventModifierFlags::empty());
            assert_eq!(keystroke.key, "enter", "{text:?}");
            assert_eq!(keystroke.key_char.as_deref(), Some("\n"), "{text:?}");
        }
    }

    #[test]
    fn injected_text_keeps_its_place_after_a_backspace() {
        if input_method_is_chosen() {
            return;
        }
        let none = NSEventModifierFlags::empty();
        let down = NSEventType::KeyDown;
        let events = [
            key_event(down, none, 1.0, KEY_BACKSPACE, "\u{7f}", "\u{7f}"),
            key_event(down, none, 1.0, KEY_A, "\u{1ec7}", "\u{1ec7}"),
        ];
        let keys = events.map(|event| parse_keystroke(&event));
        assert_eq!(keys[0].key, "backspace");
        assert_eq!(keys[0].key_char, None);
        assert_eq!(keys[1], as_written("\u{1ec7}"));
    }

    #[test]
    fn injected_text_with_command_or_control_is_a_key() {
        for flags in [NSEventModifierFlags::Command, NSEventModifierFlags::Control] {
            for text in ["xin", "\u{111}", "\n"] {
                let event = key_event(NSEventType::KeyDown, flags, 1.0, KEY_A, text, text);
                assert_eq!(
                    parse_keystroke(&event),
                    parse_pressed_key(&event),
                    "{text:?}"
                );
            }
        }
    }

    /// The old reading of every key stays the reference, in the layout this computer uses now.
    #[test]
    fn injected_text_check_leaves_every_pressed_key_alone() {
        for event_type in [NSEventType::KeyDown, NSEventType::KeyUp] {
            for code in 0..=LAST_KEY {
                for (shift, alt, caps_lock) in TYPING_MODIFIERS {
                    let shift_mod = if shift { SHIFT_MOD } else { NO_MOD };
                    let characters =
                        current_key_text(code, key_char_layout_modifiers(shift, alt, caps_lock));
                    let ignoring_modifiers = current_key_text(code, shift_mod);
                    for chord in [
                        NSEventModifierFlags::empty(),
                        NSEventModifierFlags::Command,
                        NSEventModifierFlags::Control,
                        NSEventModifierFlags::Function,
                    ] {
                        DEAD_KEY.set(DeadKeyState::default());
                        let flags = flags(shift, alt, caps_lock) | chord;
                        let event = key_event(
                            event_type,
                            flags,
                            1.0,
                            code,
                            &characters,
                            &ignoring_modifiers,
                        );
                        assert_eq!(
                            parse_keystroke(&event),
                            parse_pressed_key(&event),
                            "key {code:#x} with {flags:?}"
                        );
                    }
                }
            }
        }
        // Arrows and function keys report codes of AppKit's own.
        for key in NSUpArrowFunctionKey..=NSModeSwitchFunctionKey {
            let text = char::from_u32(key).unwrap().to_string();
            let none = NSEventModifierFlags::empty();
            let event = key_event(NSEventType::KeyDown, none, 1.0, 0x7e, &text, &text);
            assert_eq!(
                parse_keystroke(&event),
                parse_pressed_key(&event),
                "{key:#x}"
            );
        }
    }

    #[test]
    fn injected_text_is_no_key_of_the_us_and_vietnamese_layouts() {
        for id in ["com.apple.keylayout.US", "com.apple.keylayout.Vietnamese"] {
            with_layout(id, |layout| {
                let typed = |code, modifiers| unsafe { key_text(layout, code, modifiers) };
                for code in 0..=LAST_KEY {
                    for (shift, alt, caps_lock) in TYPING_MODIFIERS {
                        let modifiers = key_char_layout_modifiers(shift, alt, caps_lock);
                        let characters = unsafe { reported(layout, code, modifiers) };
                        assert!(
                            !is_injected_text(&characters, code, modifiers, typed, || false),
                            "{id}: key {code:#x} with {modifiers} reports {characters:?}"
                        );
                    }
                }
                assert!(is_injected_text("xin", KEY_A, NO_MOD, typed, || false));
                assert!(is_injected_text("\u{1ec7}", KEY_A, NO_MOD, typed, || false));
                // Under an input method one letter may be that of the key.
                assert!(!is_injected_text("\u{3141}", KEY_A, NO_MOD, typed, || true));
            });
        }
        // A layout that cannot be read tells nothing about one letter.
        let unknown = |_, _| None;
        assert!(!is_injected_text("\u{111}", KEY_A, NO_MOD, unknown, || {
            false
        }));
        assert!(is_injected_text("xin", KEY_A, NO_MOD, unknown, || false));
        // One that can be read and gives this key, or its first key, nothing does tell.
        let silent = |_, _| Some(String::new());
        assert!(is_injected_text("\u{111}", KEY_A, NO_MOD, silent, || false));
        // A key may type as much as macOS allows.
        let long = "a".repeat(LONGEST_KEY_TEXT);
        let types_it = |_, _| Some(long.clone());
        assert!(!is_injected_text(&long, KEY_A, NO_MOD, types_it, || false));
    }

    /// Every key after every dead key of a layout is that key, whatever it reports, and text from
    /// another app in between is not.
    #[test]
    fn injected_text_is_told_from_every_key_after_a_dead_key() {
        for id in ["com.apple.keylayout.US", "com.apple.keylayout.Vietnamese"] {
            with_layout(id, |layout| {
                let all = || {
                    (0..=LAST_KEY).flat_map(|code| {
                        TYPING_MODIFIERS.map(|(shift, alt, caps_lock)| {
                            (code, key_char_layout_modifiers(shift, alt, caps_lock))
                        })
                    })
                };
                let press = |timestamp, code, characters: &str| Press {
                    timestamp,
                    code,
                    characters: characters.to_string(),
                };
                let mut dead_keys = 0;
                for (dead, dead_modifiers) in all() {
                    let (text, waiting) =
                        unsafe { translate_key(layout, dead, dead_modifiers, 0) }.unwrap();
                    if waiting == 0 {
                        continue;
                    }
                    assert_eq!(text, "", "a dead key types nothing");
                    dead_keys += 1;
                    for (code, modifiers) in all() {
                        let translate =
                            |state| unsafe { translate_key(layout, code, modifiers, state) };
                        let (text, _) = translate(waiting).unwrap();
                        let mut state = DeadKeyState::default();
                        assert!(state.takes(false, press(1.0, dead, ""), |state| unsafe {
                            translate_key(layout, dead, dead_modifiers, state)
                        }));
                        for other in ["xin ch\u{e0}o", "\rhello", "\u{111}\u{111}"] {
                            assert!(!state.takes(false, press(2.0, code, other), translate));
                        }
                        if text.is_empty() && translate(waiting).unwrap().1 == 0 {
                            continue;
                        }
                        assert!(
                            state.takes(false, press(3.0, code, &text), translate),
                            "{id}: key {code:#x} with {modifiers} after {dead:#x}: {text:?}"
                        );
                    }
                }
                eprintln!("{id}: {dead_keys} dead keys");
                assert!(dead_keys > 0 || id.ends_with("Vietnamese"));
            });
        }
    }

    #[test]
    fn injected_text_is_not_the_letter_after_a_dead_key() {
        let translate = |code, modifiers, state| {
            with_current_layout(|layout| unsafe { translate_key(layout, code, modifiers, state) })
                .flatten()
                .unwrap_or_default()
        };
        let (_, accent) = translate(KEY_E, OPTION_MOD, 0);
        if accent == 0 {
            eprintln!("skipped: Option+E is no dead key in the current layout");
            return;
        }
        let none = NSEventModifierFlags::empty();
        let alt = NSEventModifierFlags::Option;
        let (down, up) = (NSEventType::KeyDown, NSEventType::KeyUp);
        // The one composes, the other does not: both letters are reported.
        for (code, letter) in [(KEY_E, "e"), (0x0c, "q")] {
            DEAD_KEY.set(DeadKeyState::default());
            let (composed, _) = translate(code, NO_MOD, accent);
            assert_ne!(composed, letter);
            let same = |event: Retained<NSEvent>| {
                assert_eq!(
                    parse_keystroke(&event),
                    parse_pressed_key(&event),
                    "{event:?}"
                );
            };
            same(key_event(down, alt, 1.0, KEY_E, "", "e"));
            // The same key press, handed over a second time.
            same(key_event(down, alt, 1.0, KEY_E, "", "e"));
            same(key_event(up, alt, 1.1, KEY_E, "", "e"));
            // Another app sends text before the letter comes.
            for text in ["xin ch\u{e0}o", "\rhello"] {
                assert_eq!(sent(text, none), as_written(text), "{text:?}");
            }
            if !input_method_is_chosen() {
                assert_eq!(sent("\u{111}", none), as_written("\u{111}"));
            }
            same(key_event(down, none, 1.2, code, &composed, letter));
            same(key_event(down, none, 1.2, code, &composed, letter));
            same(key_event(up, none, 1.3, code, &composed, letter));
            if input_method_is_chosen() {
                continue;
            }
            // The next one is another app's again.
            let next = key_event(down, none, 1.4, KEY_A, "\u{e1}", "\u{e1}");
            assert_eq!(parse_keystroke(&next), as_written("\u{e1}"));
            // Another app's letter with the very key and text of the press that composed: its
            // release goes with it, and the release of another key that is still held does not.
            same(key_event(down, alt, 1.5, KEY_E, "", "e"));
            same(key_event(down, none, 1.6, code, &composed, letter));
            same(key_event(down, none, 1.65, 0x07, "x", "x"));
            same(key_event(up, none, 1.7, code, &composed, letter));
            for kind in [down, up] {
                let next = key_event(kind, none, 1.8, code, &composed, &composed);
                assert_eq!(parse_keystroke(&next), as_written(&composed), "{kind:?}");
            }
            // So is one after a dead key that was given up, by another key or another window.
            let escape = || same(key_event(down, none, 2.1, 0x35, "\u{1b}", "\u{1b}"));
            let ways: [&dyn Fn(); 2] = [&escape, &forget_dead_key];
            for give_up in ways {
                same(key_event(down, alt, 2.0, KEY_E, "", "e"));
                give_up();
                let next = key_event(down, none, 2.2, KEY_A, "\u{e1}", "\u{e1}");
                assert_eq!(parse_keystroke(&next), as_written("\u{e1}"));
                DEAD_KEY.set(DeadKeyState::default());
            }
        }
    }
}
