use crate::Color;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub bg: Color,
    pub ink: Color,
    pub pop: Color,
    pub on_ink: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub danger: Color,
    pub on_danger: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            bg: Color::hex(0x08090B),
            ink: Color::hex(0xF2F3F5),
            pop: Color::hex(0x17191E),
            on_ink: Color::hex(0x0C0D10),
            accent: Color::hex(0xFF8A3D),
            on_accent: Color::hex(0x2A1205),
            danger: Color::hex(0xFF6A55),
            on_danger: Color::hex(0x2A0905),
        }
    }
}

impl Theme {
    // the ink colour at a given opacity, like rgba(var(--ink-rgb), alpha)
    pub fn ink(&self, alpha: f32) -> Color {
        self.ink.with_alpha(alpha)
    }
}
