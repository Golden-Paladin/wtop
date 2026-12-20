//! Keyboard and mouse event types translated from Win32 window messages.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mouse {
    Click,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Up,
    Down,
    Left,
    Right,
    PgUp,
    PgDn,
    Home,
    End,
    Delete,
    F1,
    Enter,
    Esc,
    Backspace,
    Tab,
    ShiftTab,
    CtrlC,
    Mouse(Mouse, i32, i32),
}

impl Key {
    pub fn is(&self, chars: &str) -> bool {
        matches!(self, Key::Char(c) if chars.contains(*c))
    }
}
