//! Shared colours, fonts and glass. Widgets name them instead of choosing their own, so every
//! widget follows the theme and its tint, whether that was picked by hand or from the wallpaper.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

const WHITE: Rgba = Rgba::new(255, 255, 255);
const INK: Rgba = Rgba::new(18, 20, 24);

impl Rgba {
    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue, alpha: 255 }
    }

    /// Reads `#rrggbb` or `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let part = |at: usize| digits.get(at..at + 2).and_then(|two| u8::from_str_radix(two, 16).ok());
        Some(Self { red: part(0)?, green: part(2)?, blue: part(4)?, alpha: part(6).unwrap_or(255) })
    }

    /// See-through by this much: 0 is invisible, 1 is solid.
    pub fn with_strength(self, strength: f32) -> Self {
        Self { alpha: (strength.clamp(0.0, 1.0) * 255.0).round() as u8, ..self }
    }

    /// Part of the way to another colour. Keeps its own strength.
    fn toward(self, other: Self, part: f32) -> Self {
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part).round() as u8;
        Self {
            red: mix(self.red, other.red),
            green: mix(self.green, other.green),
            blue: mix(self.blue, other.blue),
            alpha: self.alpha,
        }
    }

    /// How bright it looks, from 0 to 1, as defined for web accessibility.
    fn brightness(self) -> f32 {
        let part = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(self.red) + 0.7152 * part(self.green) + 0.0722 * part(self.blue)
    }

    /// From 1, no difference, to 21, black on white.
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.brightness(), other.brightness());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// White or near black, whichever is easier to read on this colour.
    pub fn readable(self) -> Self {
        if self.contrast(WHITE) >= self.contrast(INK) { WHITE } else { INK }
    }

    /// Shifts toward `text` until it stands out enough on `on`.
    fn standing_out(self, on: Self, text: Self) -> Self {
        let steps = (0..=10).map(|step| self.toward(text, step as f32 / 10.0));
        steps.into_iter().find(|color| color.contrast(on) >= 3.0).unwrap_or(text)
    }
}

/// The glass colour that was picked from the wallpaper or by hand.
impl From<crate::tint::Color> for Rgba {
    fn from(color: crate::tint::Color) -> Self {
        Self::new(color.r, color.g, color.b)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Text,
    Soft,
    Faint,
    Line,
    Accent,
    /// Text on top of the accent colour.
    OnAccent,
    /// The see-through background of a widget.
    Glass,
    /// A slightly lighter or darker area on the glass.
    Panel,
    /// The card of a printed photo or a note.
    Paper,
    Ink,
    Shadow,
    Warm,
    Cool,
}

impl Token {
    pub const ALL: [Self; 13] = [
        Self::Text,
        Self::Soft,
        Self::Faint,
        Self::Line,
        Self::Accent,
        Self::OnAccent,
        Self::Glass,
        Self::Panel,
        Self::Paper,
        Self::Ink,
        Self::Shadow,
        Self::Warm,
        Self::Cool,
    ];

    /// How a layout file names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Soft => "soft",
            Self::Faint => "faint",
            Self::Line => "line",
            Self::Accent => "accent",
            Self::OnAccent => "on_accent",
            Self::Glass => "glass",
            Self::Panel => "panel",
            Self::Paper => "paper",
            Self::Ink => "ink",
            Self::Shadow => "shadow",
            Self::Warm => "warm",
            Self::Cool => "cool",
        }
    }

    pub fn named(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|token| token.name() == text)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontToken {
    /// Large words and numbers.
    Display,
    Body,
    /// Every digit is equally wide.
    Mono,
}

impl FontToken {
    pub const ALL: [(&str, Self); 3] =
        [("display", Self::Display), ("body", Self::Body), ("mono", Self::Mono)];
}

/// What the person chose, or what was worked out from the wallpaper. All other colours follow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub glass: Rgba,
    /// 0 is clear glass, 1 is solid.
    pub strength: f32,
    pub accent: Rgba,
    /// Leave this out to get white or near black, whichever reads best on the glass.
    pub text: Option<Rgba>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// In the order of `Token::ALL`.
    colors: [Rgba; 13],
    pub display_font: String,
    pub body_font: String,
    pub mono_font: String,
    /// The corners of a widget whose look says `radius = "theme"`.
    pub radius: f32,
}

impl Theme {
    pub fn new(tint: Tint) -> Self {
        let glass = tint.glass.with_strength(1.0);
        // A chosen text colour that cannot be read on this tint is moved until it can.
        let best = glass.readable();
        let text = tint.text.map_or(best, |text| text.with_strength(1.0).standing_out(glass, best));
        let accent = tint.accent.with_strength(1.0).standing_out(glass, text);
        let paper = WHITE.toward(glass, 0.06);
        let colors = Token::ALL.map(|token| match token {
            Token::Text => text,
            Token::Soft => text.with_strength(0.75),
            Token::Faint => text.with_strength(0.45),
            Token::Line => text.with_strength(0.15),
            Token::Accent => accent,
            Token::OnAccent => accent.readable(),
            Token::Glass => glass.with_strength(tint.strength),
            Token::Panel => text.with_strength(0.08),
            Token::Paper => paper,
            Token::Ink => INK,
            Token::Shadow => INK.with_strength(0.4),
            Token::Warm => Rgba::new(255, 168, 76).standing_out(glass, text),
            Token::Cool => Rgba::new(96, 180, 255).standing_out(glass, text),
        });
        Self {
            colors,
            display_font: "Segoe UI Variable Display".into(),
            body_font: "Segoe UI Variable Text".into(),
            mono_font: "Cascadia Mono".into(),
            radius: 20.0,
        }
    }

    pub fn color(&self, token: Token) -> Rgba {
        self.colors[token as usize]
    }

    pub fn font(&self, token: FontToken) -> &str {
        match token {
            FontToken::Display => &self.display_font,
            FontToken::Body => &self.body_font,
            FontToken::Mono => &self.mono_font,
        }
    }

    /// A colour by name or as `#rrggbb`.
    pub fn named(&self, text: &str) -> Option<Rgba> {
        Token::named(text).map(|token| self.color(token)).or_else(|| Rgba::parse(text))
    }
}

impl Default for Theme {
    fn default() -> Self {
        let (glass, accent) = (Rgba::new(24, 28, 36), Rgba::new(122, 184, 255));
        Self::new(Tint { glass, strength: 0.6, accent, text: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_order_agree() {
        for (at, token) in Token::ALL.into_iter().enumerate() {
            assert_eq!(token as usize, at);
            assert_eq!(Token::named(token.name()), Some(token));
        }
    }

    #[test]
    fn text_can_be_read_on_any_tint() {
        let steps = [0, 50, 100, 128, 150, 200, 255];
        for at in 0..steps.len().pow(3) {
            let [red, green, blue] = [at / 49, at / 7 % 7, at % 7].map(|step| steps[step]);
            let glass = Rgba::new(red, green, blue);
            for text in [None, Some(glass), Some(WHITE)] {
                let theme = Theme::new(Tint { glass, strength: 0.5, accent: glass, text });
                let needed: f32 = if text.is_none() { 4.2 } else { 2.99 };
                assert!(theme.color(Token::Text).contrast(glass) >= needed, "{glass:?}");
                assert!(theme.color(Token::Accent).contrast(glass) >= 2.99, "{glass:?}");
                assert!(theme.color(Token::OnAccent).contrast(theme.color(Token::Accent)) >= 4.2);
                assert!(theme.color(Token::Ink).contrast(theme.color(Token::Paper)) >= 7.0);
            }
        }
    }

    #[test]
    fn the_tint_reaches_the_glass() {
        let glass = Rgba::new(200, 40, 90);
        let theme = Theme::new(Tint { glass, strength: 0.25, accent: WHITE, text: None });
        assert_eq!(theme.color(Token::Glass), Rgba { alpha: 64, ..glass });
        assert_eq!(theme.color(Token::Accent), WHITE);
    }

    #[test]
    fn colours_by_number() {
        assert_eq!(Rgba::parse("#ff800040"), Some(Rgba { red: 255, green: 128, blue: 0, alpha: 64 }));
        for bad in ["ff8000", "#ff80", "#gggggg", "#+1+1+1", "#\u{e9}\u{e9}\u{e9}"] {
            assert_eq!(Rgba::parse(bad), None, "{bad}");
        }
    }
}
