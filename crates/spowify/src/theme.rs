//! Reads the themes that users paste in as JSON.

use serde_json::{Map, Value};
use slint::Color;

use crate::ThemeColors;

/// What a new theme starts as: every colour, with the dark values.
pub const TEMPLATE: &str = r##"{
  "base": "dark",
  "colors": {
    "background": "#111316",
    "surface": "#191c21",
    "raised": "#23272e",
    "selected": "#2b3038",
    "text": "#f1f3f5",
    "muted": "#a9b1bb",
    "border": "#343a43",
    "accent": "#28c760",
    "on-accent": "#05200f",
    "accent-text": "#28c760",
    "highlight": "#9cc3ff",
    "danger": "#ff9b8f"
  }
}"##;

/// A theme the user wrote. Colours they left out are transparent, so the base's are used.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomTheme {
    pub dark: bool,
    pub colors: ThemeColors,
}

/// Reads a theme, or says what is wrong with it.
pub fn parse(json: &str) -> Result<CustomTheme, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|error| format!("That isn't valid JSON (line {}).", error.line()))?;
    let Value::Object(mut theme) = value else {
        return Err("A theme is a JSON object, inside { and }.".to_owned());
    };
    // The profile has its own name, so one in the JSON is only allowed.
    theme.remove("name");
    let dark = match theme.remove("base").as_ref().and_then(Value::as_str) {
        Some("dark") => true,
        Some("light") => false,
        _ => return Err("\"base\" must be \"dark\" or \"light\".".to_owned()),
    };
    let colors = match theme.remove("colors") {
        Some(Value::Object(colors)) => read_colors(&colors)?,
        None => ThemeColors::default(),
        Some(_) => return Err("\"colors\" must be a JSON object.".to_owned()),
    };
    if let Some(key) = theme.keys().next() {
        return Err(format!("\"{key}\" isn't part of a theme."));
    }
    Ok(CustomTheme { dark, colors })
}

fn read_colors(colors: &Map<String, Value>) -> Result<ThemeColors, String> {
    let mut read = ThemeColors::default();
    for (key, value) in colors {
        let slot = match key.as_str() {
            "background" => &mut read.background,
            "surface" => &mut read.surface,
            "raised" => &mut read.raised,
            "selected" => &mut read.selected,
            "text" => &mut read.text,
            "muted" => &mut read.muted,
            "border" => &mut read.border,
            "accent" => &mut read.accent,
            "on-accent" => &mut read.on_accent,
            "accent-text" => &mut read.accent_text,
            "highlight" => &mut read.highlight,
            "danger" => &mut read.danger,
            _ => return Err(format!("\"{key}\" isn't a colour of the app.")),
        };
        *slot = value
            .as_str()
            .and_then(read_color)
            .ok_or_else(|| format!("\"{key}\" must be a colour like \"#1a2b3c\"."))?;
    }
    Ok(read)
}

/// Reads `#rrggbb`.
fn read_color(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let number = u32::from_str_radix(digits, 16).ok()?;
    let [_, red, green, blue] = number.to_be_bytes();
    Some(Color::from_rgb_u8(red, green, blue))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(json: &str) -> String {
        parse(json).expect_err("refused")
    }

    #[test]
    fn reads_colours_and_leaves_the_rest_to_the_base() {
        let theme = parse(
            r##"{"name": " Sunset ", "base": "light", "colors": {"accent": "#FF8800", "on-accent": "#000000"}}"##,
        )
        .expect("valid");

        assert!(!theme.dark);
        assert_eq!(theme.colors.accent, Color::from_rgb_u8(255, 136, 0));
        assert_eq!(theme.colors.on_accent, Color::from_rgb_u8(0, 0, 0));
        assert_eq!(theme.colors.background.alpha(), 0);
    }

    #[test]
    fn a_new_theme_sets_every_colour() {
        let theme = parse(TEMPLATE).expect("valid");

        assert!(theme.dark);
        let colors = theme.colors;
        for color in [
            colors.background,
            colors.surface,
            colors.raised,
            colors.selected,
            colors.text,
            colors.muted,
            colors.border,
            colors.accent,
            colors.on_accent,
            colors.accent_text,
            colors.highlight,
            colors.danger,
        ] {
            assert_eq!(color.alpha(), 255);
        }
    }

    #[test]
    fn says_what_is_wrong() {
        assert!(error("{\n\"base\": ").contains("line 2"));
        assert!(error("[]").contains("JSON object"));
        assert!(error("{}").contains("\"base\""));
        assert!(error(r#"{"base": "dim"}"#).contains("\"base\""));
        assert!(error(r#"{"base": "dark", "font": "x"}"#).contains("\"font\""));
        assert!(error(r#"{"base": "dark", "colors": []}"#).contains("\"colors\""));
        let unknown = r##"{"base": "dark", "colors": {"sky": "#000000"}}"##;
        assert!(error(unknown).contains("\"sky\""));
        for bad in ["\"red\"", "\"#fff\"", "\"#12345g\"", "\"#+12345\"", "7"] {
            let json = format!(r#"{{"base": "dark", "colors": {{"text": {bad}}}}}"#);
            assert!(error(&json).contains("\"text\""), "{bad}");
        }
    }
}
