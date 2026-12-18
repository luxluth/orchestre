use std::time::Duration;

use mtk::{Color, Style, clr, hsl, text_property::FontWeight};

use crate::{fonts::Font::InterVariable, orchestra::track::Id};

pub mod album;
pub mod landing;
pub mod library;
pub mod player;
pub mod stage;

/// Height of the bar at the top of the library and album pages, so their
/// back button, title and controls sit at the same place.
pub const BAR_HEIGHT: f32 = 44.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ArtistLink {
    Separator,
    Link(Id),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

macro_rules! colored {
    ($name:ident, $dark:expr, $light:expr) => {
        fn $name(&self) -> Color {
            match self {
                Theme::Dark => $dark,
                Theme::Light => $light,
            }
        }
    };
}

impl Theme {
    colored!(bg, clr!(0x181818FF), clr!(white));
    colored!(fg, clr!(white), clr!(black));
    colored!(border, clr!(0x222222FF), clr!(0xe8e8e8FF));
    colored!(border_accent, clr!(0x2a2a2aFF), clr!(0xf0f0f0FF));
    // Behind the isles, a step darker than them.
    colored!(stage, clr!(0x101010FF), clr!(0xF0F0F0FF));
    // Where a moved isle will land. Opaque: mtk blends translucent colors
    // in linear light, so a faint white over the stage comes out far
    // brighter than it would in a browser.
    colored!(slot, clr!(0x151515FF), clr!(0xE9E9E9FF));
    colored!(slot_edge, clr!(0x3A3A3AFF), clr!(0xC4C4C4FF));
    // The played part of the song behind the mini player: opaque, since
    // a translucent fg reads very differently on dark and light.
    colored!(played_wash, clr!(0x262626FF), clr!(0xEDEDEDFF));
    colored!(
        error,
        hsl!(0, 58.6 / 100.0, 49.2 / 100.0),
        hsl!(360, 79.0 / 100.0, 49.2 / 100.0)
    );
    colored!(teal_gray, clr!(0x2f2f2fff), clr!(0xddddddff));
    colored!(teal_gray_accent, clr!(0x222222ff), clr!(0x9a9a9aff));

    pub fn heading(&self, color: Option<Color>) -> impl Fn(Style) -> Style + '_ {
        return move |s| {
            s.update_text_style(|t| {
                t.font_size = 48.0.into();
                t.color = color.unwrap_or(clr!(ll_blue));
                t.font_family = InterVariable.name();
                t.font_weight = FontWeight::BOLD;
                t.wrap = true;
            })
        };
    }

    pub fn h2(&self, color: Option<Color>) -> impl Fn(Style) -> Style + '_ {
        return move |s| {
            s.update_text_style(|t| {
                t.font_size = 32.0.into();
                t.color = color.unwrap_or(self.fg());
                t.font_family = InterVariable.name();
                t.font_weight = FontWeight::BOLD;
                t.wrap = true;
            })
        };
    }

    pub fn subtitle(&self, color: Option<Color>) -> impl Fn(Style) -> Style + '_ {
        return move |s| {
            s.update_text_style(|t| {
                t.font_size = 14.0.into();
                t.color = color.unwrap_or(self.fg());
                t.font_family = InterVariable.name();
            })
            .opacity(0.7)
        };
    }
}

pub trait TimeFormat {
    fn format_into_2_digit_seconds_multiple_part(&self) -> String;
}

impl TimeFormat for Duration {
    fn format_into_2_digit_seconds_multiple_part(&self) -> String {
        let total_secs = self.as_secs();
        let hours = total_secs / 3600;
        let mins = (total_secs / 60) % 60;
        let secs = total_secs % 60;

        if hours > 0 {
            format!("{hours}:{mins:02}:{secs:02}")
        } else {
            format!("{mins}:{secs:02}")
        }
    }
}
