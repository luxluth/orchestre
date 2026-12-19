use mtk::{
    Overflow, Size, Style, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, EventKind, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{column, container, scroll_view, text},
    },
};

use super::{
    Body, Room, StageData,
    common::{note, player, style_text},
};
use crate::pages::{
    player::{FLIGHT, PlayerUiMsg},
    stage::{StageMsg, StageState},
};

/// Space between two lyric lines.
const LYRIC_GAP: f32 = 12.;

pub(super) fn meta(data: &StageData) -> String {
    match data.lyrics {
        Some(l) if l.synced => "synced".into(),
        _ => String::new(),
    }
}

/// Synced lyrics scroll on their own: the line being sung sits a third of
/// the way down, lit, the others fading with their distance from it. A
/// line can be clicked to go to it.
pub(super) fn body(room: Room, state: &StageState, data: &StageData) -> Body {
    let fg = room.fg;
    if data.player.song_id().is_none() {
        return note("Nothing playing", None, fg);
    }
    let Some(lyrics) = data.lyrics else {
        return note("No lyrics", Some("Put an .lrc file next to the track"), fg);
    };
    let size = if room.expanded {
        (room.w / 22.).clamp(24., 44.)
    } else {
        (room.w / 16.).clamp(16., 28.)
    };

    if !lyrics.synced {
        let lines = keyed_sequence(lyrics.lines.iter().enumerate().map(|(i, l)| {
            keyed(
                i,
                text(&l.text).style(Style::new().width(Size::Fill).set_text_style(
                    style_text(size * 0.7, FontWeight::MEDIUM, fg.with_alpha(200)).wrap(true),
                )),
            )
        }));
        return scroll_view(column(lines).style(Style::new().width(Size::Fill).gap(6.)))
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .boxed();
    }

    let song = lyrics.song;
    let current = data.lyric_line;
    let heights = state
        .lyric_heights
        .as_ref()
        .filter(|(id, _)| *id == song)
        .map(|(_, h)| h.as_slice())
        .unwrap_or(&[]);
    let above: f32 = current.map_or(0., |c| {
        (0..c)
            .map(|i| heights.get(i).copied().unwrap_or(0.) + LYRIC_GAP)
            .sum()
    });
    let shift = room.h * 0.32 - above;

    let lines = keyed_sequence(lyrics.lines.iter().enumerate().map(|(i, l)| {
        let distance = current.map_or(i + 1, |c| i.abs_diff(c));
        let past = current.is_some_and(|c| i < c);
        let opacity = match distance {
            0 => 1.,
            _ if past => 0.28,
            1 => 0.5,
            2 => 0.38,
            _ => 0.28,
        };
        let at = l.at.unwrap_or_default();
        let (s, weight) = if l.text.is_empty() {
            ("♪", size * 0.8)
        } else {
            (l.text.as_str(), size)
        };
        keyed(
            (song, i),
            text(s)
                .style(
                    Style::new()
                        .width(Size::Fill)
                        .flex_shrink(0.)
                        .set_text_style(style_text(weight, FontWeight::BOLD, fg).wrap(true))
                        .opacity(opacity)
                        .on_hover(|s| s.opacity(opacity.max(0.75)))
                        .transition(TransitionProperty::Opacity, 320., Curve::ease_out()),
                )
                .on_resize(move |_, c| Some(StageMsg::LyricHeight(song, i, c.h)))
                .on_event(EventKind::Click, move |_| {
                    Some(player(PlayerUiMsg::Seek(at.as_secs_f32())))
                }),
        )
    }));

    container((column(lines).style(
        Style::new()
            .width(Size::Fill)
            .gap(LYRIC_GAP)
            .translate(0., shift)
            .transition(TransitionProperty::Transform, 700., Curve::spring(FLIGHT)),
    ),))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .overflow(Overflow::Hidden),
    )
    .boxed()
}
