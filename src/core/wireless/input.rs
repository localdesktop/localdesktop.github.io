use serde::Deserialize;

use super::{ClientResolution, RemoteInputEvent};

/// Parsed message received from the browser over the WebRTC `"input"` DataChannel.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    Input(RemoteInputEvent),
    Resize(ClientResolution),
    RequestKeyframe,
    Ping(f64),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "t")]
enum WireMessage {
    /// Absolute pointer position normalized to `[0.0, 1.0]` with button mask.
    #[serde(rename = "m")]
    PointerAbs {
        x: f64,
        y: f64,
        #[serde(default)]
        b: i32,
    },
    /// Relative pointer delta (Pointer Lock mode) with button mask.
    #[serde(rename = "mr")]
    PointerRel {
        dx: f64,
        dy: f64,
        #[serde(default)]
        b: i32,
    },
    /// Mouse wheel scroll in wheel notches.
    #[serde(rename = "w")]
    Wheel {
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
    },
    /// Keyboard event identified by W3C `KeyboardEvent.code`.
    #[serde(rename = "k")]
    Key { c: String, d: bool },
    /// Browser window lost focus; release all held keys and buttons.
    #[serde(rename = "blur")]
    Blur,
    /// Client requested a desktop resolution change.
    #[serde(rename = "r")]
    Resize {
        w: u32,
        h: u32,
        #[serde(default = "default_dpr")]
        dpr: f32,
    },
    /// Client requested an IDR keyframe.
    #[serde(rename = "kf")]
    Keyframe,
    /// RTT latency probe / keepalive.
    #[serde(rename = "ping")]
    Ping { ts: f64 },
}

fn default_dpr() -> f32 {
    1.0
}

pub fn parse_client_message(raw: &str) -> Option<ClientMessage> {
    let msg: WireMessage = serde_json::from_str(raw).ok()?;
    match msg {
        WireMessage::PointerAbs { x, y, b } => Some(ClientMessage::Input(
            RemoteInputEvent::PointerMoveAbs {
                x_norm: x.clamp(0.0, 1.0),
                y_norm: y.clamp(0.0, 1.0),
                buttons: b & 0x7,
            },
        )),
        WireMessage::PointerRel { dx, dy, b } => Some(ClientMessage::Input(
            RemoteInputEvent::PointerMoveRel {
                dx: dx.clamp(-2000.0, 2000.0),
                dy: dy.clamp(-2000.0, 2000.0),
                buttons: b & 0x7,
            },
        )),
        WireMessage::Wheel { dx, dy } => Some(ClientMessage::Input(
            RemoteInputEvent::PointerWheel {
                scroll_x: dx.clamp(-50.0, 50.0),
                scroll_y: dy.clamp(-50.0, 50.0),
            },
        )),
        WireMessage::Key { c, d } => {
            let scancode = dom_code_to_scancode(&c)?;
            Some(ClientMessage::Input(RemoteInputEvent::Key {
                scancode,
                pressed: d,
            }))
        }
        WireMessage::Blur => Some(ClientMessage::Input(RemoteInputEvent::ReleaseAll)),
        WireMessage::Resize { w, h, dpr } => Some(ClientMessage::Resize(ClientResolution::sanitized(
            w, h, dpr,
        ))),
        WireMessage::Keyframe => Some(ClientMessage::RequestKeyframe),
        WireMessage::Ping { ts } => Some(ClientMessage::Ping(ts)),
    }
}

/// Map a W3C `KeyboardEvent.code` string to a Linux evdev scancode (matching `keymap.rs`).
pub fn dom_code_to_scancode(code: &str) -> Option<u32> {
    match code {
        "Escape" => Some(1),
        "Digit1" => Some(2),
        "Digit2" => Some(3),
        "Digit3" => Some(4),
        "Digit4" => Some(5),
        "Digit5" => Some(6),
        "Digit6" => Some(7),
        "Digit7" => Some(8),
        "Digit8" => Some(9),
        "Digit9" => Some(10),
        "Digit0" => Some(11),
        "Minus" => Some(12),
        "Equal" => Some(13),
        "Backspace" => Some(14),
        "Tab" => Some(15),
        "KeyQ" => Some(16),
        "KeyW" => Some(17),
        "KeyE" => Some(18),
        "KeyR" => Some(19),
        "KeyT" => Some(20),
        "KeyY" => Some(21),
        "KeyU" => Some(22),
        "KeyI" => Some(23),
        "KeyO" => Some(24),
        "KeyP" => Some(25),
        "BracketLeft" => Some(26),
        "BracketRight" => Some(27),
        "Enter" => Some(28),
        "ControlLeft" => Some(29),
        "KeyA" => Some(30),
        "KeyS" => Some(31),
        "KeyD" => Some(32),
        "KeyF" => Some(33),
        "KeyG" => Some(34),
        "KeyH" => Some(35),
        "KeyJ" => Some(36),
        "KeyK" => Some(37),
        "KeyL" => Some(38),
        "Semicolon" => Some(39),
        "Quote" => Some(40),
        "Backquote" => Some(41),
        "ShiftLeft" => Some(42),
        "Backslash" => Some(43),
        "KeyZ" => Some(44),
        "KeyX" => Some(45),
        "KeyC" => Some(46),
        "KeyV" => Some(47),
        "KeyB" => Some(48),
        "KeyN" => Some(49),
        "KeyM" => Some(50),
        "Comma" => Some(51),
        "Period" => Some(52),
        "Slash" => Some(53),
        "ShiftRight" => Some(54),
        "NumpadMultiply" => Some(55),
        "AltLeft" => Some(56),
        "Space" => Some(57),
        "CapsLock" => Some(58),
        "F1" => Some(59),
        "F2" => Some(60),
        "F3" => Some(61),
        "F4" => Some(62),
        "F5" => Some(63),
        "F6" => Some(64),
        "F7" => Some(65),
        "F8" => Some(66),
        "F9" => Some(67),
        "F10" => Some(68),
        "NumLock" => Some(69),
        "ScrollLock" => Some(70),
        "Numpad7" => Some(71),
        "Numpad8" => Some(72),
        "Numpad9" => Some(73),
        "NumpadSubtract" => Some(74),
        "Numpad4" => Some(75),
        "Numpad5" => Some(76),
        "Numpad6" => Some(77),
        "NumpadAdd" => Some(78),
        "Numpad1" => Some(79),
        "Numpad2" => Some(80),
        "Numpad3" => Some(81),
        "Numpad0" => Some(82),
        "NumpadDecimal" => Some(83),
        "IntlBackslash" => Some(86),
        "F11" => Some(87),
        "F12" => Some(88),
        "IntlRo" => Some(89),
        "Convert" => Some(92),
        "KanaMode" => Some(93),
        "NonConvert" => Some(94),
        "NumpadEnter" => Some(96),
        "ControlRight" => Some(97),
        "NumpadDivide" => Some(98),
        "PrintScreen" => Some(99),
        "AltRight" => Some(100),
        "Home" => Some(102),
        "ArrowUp" => Some(103),
        "PageUp" => Some(104),
        "ArrowLeft" => Some(105),
        "ArrowRight" => Some(106),
        "End" => Some(107),
        "ArrowDown" => Some(108),
        "PageDown" => Some(109),
        "Insert" => Some(110),
        "Delete" => Some(111),
        "AudioVolumeMute" => Some(113),
        "AudioVolumeDown" => Some(114),
        "AudioVolumeUp" => Some(115),
        "NumpadEqual" => Some(117),
        "Pause" => Some(119),
        "NumpadComma" => Some(121),
        "Lang1" => Some(122),
        "Lang2" => Some(123),
        "IntlYen" => Some(124),
        "MetaLeft" | "OSLeft" => Some(125),
        "MetaRight" | "OSRight" => Some(126),
        "ContextMenu" => Some(127),
        "MediaTrackNext" => Some(163),
        "MediaPlayPause" => Some(164),
        "MediaTrackPrevious" => Some(165),
        "MediaStop" => Some(166),
        "F13" => Some(183),
        "F14" => Some(184),
        "F15" => Some(185),
        "F16" => Some(186),
        "F17" => Some(187),
        "F18" => Some(188),
        "F19" => Some(189),
        "F20" => Some(190),
        "F21" => Some(191),
        "F22" => Some(192),
        "F23" => Some(193),
        "F24" => Some(194),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pointer_key_wheel_and_resize_messages() {
        assert_eq!(
            parse_client_message(r#"{"t":"m","x":0.25,"y":0.75,"b":1}"#),
            Some(ClientMessage::Input(RemoteInputEvent::PointerMoveAbs {
                x_norm: 0.25,
                y_norm: 0.75,
                buttons: 1
            }))
        );
        assert_eq!(
            parse_client_message(r#"{"t":"mr","dx":12.5,"dy":-4.0,"b":2}"#),
            Some(ClientMessage::Input(RemoteInputEvent::PointerMoveRel {
                dx: 12.5,
                dy: -4.0,
                buttons: 2
            }))
        );
        assert_eq!(
            parse_client_message(r#"{"t":"w","dx":0,"dy":-1.5}"#),
            Some(ClientMessage::Input(RemoteInputEvent::PointerWheel {
                scroll_x: 0.0,
                scroll_y: -1.5
            }))
        );
        assert_eq!(
            parse_client_message(r#"{"t":"k","c":"KeyA","d":true}"#),
            Some(ClientMessage::Input(RemoteInputEvent::Key {
                scancode: 30,
                pressed: true
            }))
        );
        assert_eq!(
            parse_client_message(r#"{"t":"r","w":1923,"h":1082,"dpr":2.0}"#),
            Some(ClientMessage::Resize(ClientResolution {
                width: 1920,
                height: 1080,
                dpr: 2.0
            }))
        );
        assert_eq!(
            parse_client_message(r#"{"t":"blur"}"#),
            Some(ClientMessage::Input(RemoteInputEvent::ReleaseAll))
        );
        assert_eq!(
            parse_client_message(r#"{"t":"kf"}"#),
            Some(ClientMessage::RequestKeyframe)
        );
    }
}
