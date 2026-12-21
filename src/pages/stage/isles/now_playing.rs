use mtk::{
    AlignItems, BoxShadow, Color, Edges, JustifyContent, ObjectFit, Overflow, PositionStrategy,
    Size, Style, TextStyle, TransitionProperty,
    animation::{Curve, Keyframes},
    text_property::{Alignment, FontWeight},
    ui::{
        BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        widgets::{async_image, column, container, row, spacer, text},
    },
};

use super::{
    Body, Room, StageData,
    common::{artist_links, glyph, line, link, links, note, player, style_text},
    lyrics,
};
use crate::{
    fonts::Font::Iosevka,
    icons,
    orchestra::{Orchestra, audio::LoopMode},
    pages::{
        TimeFormat,
        player::{
            FLIGHT, NowPlaying, PlayerState, PlayerUiMsg, play_pause_icon, progress, volume_icon,
        },
        stage::{IsleKind, StageMsg, StageState, layout::IsleId},
    },
    widgets::scrubber::scrubber,
};

const TIMELINE_H: f32 = 22.;
const CONTROLS_H: f32 = 40.;

/// Cover, credits, timeline and controls. Beside the cover when the isle is
/// wide, under it otherwise; without it when there is no room for one.
/// Grown over the stage with lyrics to show, it is the full player: the
/// track in a column, the lyrics beside it.
pub(super) fn body(room: Room, stage: &StageState, data: &StageData) -> Body {
    let Some(np) = data.now_playing() else {
        return note(
            "Nothing playing",
            Some("Pick something in Albums or Tracks"),
            room.fg,
        );
    };
    let state = data.player;
    let Room {
        w, h, fg, expanded, ..
    } = room;
    let title = if expanded {
        30.
    } else {
        (w / 20.).clamp(15., 20.)
    };
    let credits_h = title * 1.25 + title * 0.68 * 1.3 + 16. + 6.;
    let info_h = credits_h + 10. + TIMELINE_H + 4. + CONTROLS_H;

    if expanded && data.lyrics.is_some() {
        let col = (h - info_h - 20.).min(w * 0.4).max(0.);
        let lyrics_room = Room {
            w: w - col - 48.,
            ..room
        };
        return row((
            column((
                cover(&np, col),
                column((
                    credits(&np, fg, title, room.id, data.orchestra),
                    timeline(state, &np, fg),
                    controls(state, fg, data, col),
                ))
                .style(Style::new().width(Size::Fill).gap(4.)),
            ))
            .style(
                Style::new()
                    .width(Size::px(col))
                    .height(Size::Fill)
                    .flex_shrink(0.)
                    .gap(20.)
                    .justify_content(JustifyContent::Center),
            ),
            container((lyrics::lines(lyrics_room, stage, data),))
                .style(Style::new().width(Size::Fill).height(Size::Fill))
                .animate_keyframes(
                    Keyframes::new()
                        .keyframe(
                            0.0,
                            Style::new()
                                .width(Size::Fill)
                                .height(Size::Fill)
                                .opacity(0.),
                        )
                        .keyframe(
                            1.0,
                            Style::new()
                                .width(Size::Fill)
                                .height(Size::Fill)
                                .opacity(1.),
                        )
                        .duration_ms(260.)
                        .curve(Curve::ease_out()),
                ),
        ))
        .style(Style::new().width(Size::Fill).height(Size::Fill).gap(48.))
        .boxed();
    }

    // Grown, with no lyrics beside it: the cover large in the middle, the
    // track under it.
    if expanded {
        let side = (h - info_h - 28.).min(w * 0.6).clamp(0., 560.);
        return container((column((
            cover(&np, side),
            column((
                credits(&np, fg, title, room.id, data.orchestra),
                timeline(state, &np, fg),
                controls(state, fg, data, side),
            ))
            .style(Style::new().width(Size::Fill).gap(4.)),
        ))
        .style(Style::new().width(Size::px(side)).gap(24.)),))
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::Fill)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::Center),
        )
        .boxed();
    }

    if w >= h * 1.5 && h >= 96. {
        let side = h.min(w * 0.45);
        return row((
            cover(&np, side),
            column((
                credits(&np, fg, title, room.id, data.orchestra),
                spacer().style(Style::new().height(Size::Fill)),
                timeline(state, &np, fg),
                controls(state, fg, data, w - side - 18.),
            ))
            .style(Style::new().width(Size::Fill).height(Size::Fill)),
        ))
        .style(Style::new().width(Size::Fill).height(Size::Fill).gap(18.))
        .boxed();
    }

    let side = (h - info_h - 14.).min(w);
    let art = (side >= 56.).then(|| {
        container((cover(&np, side),)).style(
            Style::new()
                .width(Size::Fill)
                .height(Size::Fill)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::Center),
        )
    });
    column((
        art,
        column((
            credits(&np, fg, title, room.id, data.orchestra),
            timeline(state, &np, fg),
            controls(state, fg, data, w),
        ))
        .style(Style::new().width(Size::Fill).gap(4.).flex_shrink(0.)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .gap(14.)
            .justify_content(JustifyContent::End),
    )
    .boxed()
}

/// The volume, for the whole app: the speaker, and a slider to drag or
/// click.
pub fn volume(
    player_state: &PlayerState,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let volume = player_state.snapshot.as_ref().map_or(1.0, |s| s.volume);
    row((
        glyph(volume_icon(volume), fg.with_alpha(170), 15., true),
        container((scrubber(volume)
            .thickness(4., 7.)
            .colors(fg.with_alpha(200), fg.with_alpha(40))
            .on_scrub(|v| player(PlayerUiMsg::SetVolume(v)))
            .on_seek(|v| player(PlayerUiMsg::SetVolume(v))),))
        .style(Style::new().width(Size::px(84.))),
    ))
    .style(
        Style::new()
            .gap(8.)
            .flex_shrink(0.)
            .align_items(AlignItems::Center),
    )
}

/// A control: faint unless `on`, brighter under the pointer.
fn control(
    view: impl View<StageState, Message = StageMsg>,
    on: bool,
    msg: PlayerUiMsg,
) -> impl View<StageState, Message = StageMsg> {
    container((view,))
        .style(
            Style::new()
                .opacity(if on { 0.95 } else { 0.45 })
                .on_hover(|s| s.opacity(1.))
                .on_active(|s| s.scale(0.9))
                .transition(TransitionProperty::Opacity, 150., Curve::ease_in_out())
                .transition(TransitionProperty::Transform, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(player(msg.clone())))
}

fn timeline(
    state: &PlayerState,
    np: &NowPlaying,
    fg: Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let total = np.duration.as_secs_f32().max(1.0);
    let time = |label: String, alignment: Alignment| {
        text(&label).style(
            Style::new()
                .width(Size::px(40.))
                .flex_shrink(0.)
                .set_text_style(
                    TextStyle::new()
                        .font_size(11.)
                        .font_family(Iosevka.name())
                        .alignment(alignment)
                        .color(fg.with_alpha(150)),
                ),
        )
    };
    let at = state.scrub.unwrap_or(state.elapsed);
    let left = np.duration.saturating_sub(at);
    row((
        time(
            at.format_into_2_digit_seconds_multiple_part(),
            Alignment::Start,
        ),
        scrubber(progress(state, np))
            .thickness(5., 8.)
            .colors(fg, fg.with_alpha(40))
            .on_scrub(move |at| player(PlayerUiMsg::Scrub(at * total)))
            .on_seek(move |at| player(PlayerUiMsg::Seek(at * total))),
        // Time left rather than the length: what you glance at.
        time(
            format!("-{}", left.format_into_2_digit_seconds_multiple_part()),
            Alignment::End,
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(TIMELINE_H))
            .flex_shrink(0.)
            .gap(8.)
            .align_items(AlignItems::Center),
    )
}

/// The transport, centred, and the heart on the left. Where the width is
/// short, the transport closes up to leave the heart room; shorter still,
/// the heart joins the row.
fn controls(
    state: &PlayerState,
    fg: Color,
    data: &StageData,
    width: f32,
) -> impl View<StageState, Message = StageMsg> + use<> {
    // The transport's icons, and the heart's room on either side of it.
    const ICONS: f32 = 16. + 18. + 26. + 18. + 16.;
    const HEART: f32 = 25. + 8.;
    let gap = ((width - 2. * HEART - ICONS) / 4.).clamp(8., 18.);
    let inline = ICONS + 4. * gap + 2. * HEART > width;
    let snapshot = state.snapshot.as_ref();
    let shuffled = snapshot.is_some_and(|s| s.is_shuffled);
    let looping = snapshot.map_or(LoopMode::Off, |s| s.loop_mode);

    let transport = row((
        control(
            glyph(icons::SHUFFLE, fg, 16., false),
            shuffled,
            PlayerUiMsg::ToggleShuffle,
        ),
        control(
            glyph(icons::SKIP_BACK, fg, 18., true),
            true,
            PlayerUiMsg::Previous,
        ),
        control(
            glyph(play_pause_icon(state), fg, 26., true),
            true,
            PlayerUiMsg::TogglePlay,
        ),
        control(
            glyph(icons::SKIP_FORWARD, fg, 18., true),
            true,
            PlayerUiMsg::Next,
        ),
        control(
            glyph(
                if looping == LoopMode::Track {
                    icons::REPEAT_ONE
                } else {
                    icons::REPEAT
                },
                fg,
                16.,
                false,
            ),
            looping != LoopMode::Off,
            PlayerUiMsg::CycleLoop,
        ),
    ))
    .style(Style::new().gap(gap).align_items(AlignItems::Center));

    let heart = state.song_id().map(|song| {
        let liked = data.listening.liked(&song);
        let style = if inline {
            Style::new()
        } else {
            Style::new().position(PositionStrategy::absolute().left(0.))
        };
        container((glyph(icons::HEART, fg, 17., liked),))
            .style(
                style
                    .padding(Edges::all(4.))
                    .opacity(if liked { 0.95 } else { 0.45 })
                    .on_hover(|s| s.opacity(1.))
                    .on_active(|s| s.scale(0.85))
                    .transition(TransitionProperty::Opacity, 150., Curve::ease_in_out())
                    .transition(TransitionProperty::Transform, 160., Curve::spring(FLIGHT)),
            )
            .on_event(EventKind::Click, move |_| Some(StageMsg::ToggleLike(song)))
    });

    let row_style = Style::new()
        .width(Size::Fill)
        .height(Size::px(CONTROLS_H))
        .flex_shrink(0.)
        .align_items(AlignItems::Center)
        .justify_content(JustifyContent::Center);
    if inline {
        row((heart, transport)).style(row_style.gap(gap)).boxed()
    } else {
        container((transport, heart)).style(row_style).boxed()
    }
}

/// Title, artists and album, and the file's format.
fn credits(
    np: &NowPlaying,
    fg: Color,
    size: f32,
    from: IsleId,
    orch: &Orchestra,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let by = style_text(size * 0.68, FontWeight::NORMAL, fg.with_alpha(170));
    let artists = artist_links(&np.artist_ids, orch, from);
    let artist = (!artists.is_empty()).then(|| links(artists, by.clone()));
    let album = np.album.as_ref().zip(np.album_id).map(|(name, id)| {
        link(
            name,
            by.clone(),
            StageMsg::Open {
                kind: IsleKind::Album(id),
                from,
            },
        )
    });
    let dot = (artist.is_some() && album.is_some())
        .then(|| text("·").style(Style::new().set_text_style(by.clone()).flex_shrink(0.)));
    column((
        line(&np.title, style_text(size, FontWeight::BOLD, fg)),
        row((artist, dot, album)).style(
            Style::new()
                .width(Size::Fill)
                .gap(6.)
                .overflow(Overflow::Hidden),
        ),
        line(
            &np.format,
            TextStyle::new()
                .font_size(11.)
                .font_family(Iosevka.name())
                .color(fg.with_alpha(100))
                .wrap(false),
        ),
    ))
    .style(Style::new().width(Size::Fill).gap(3.).flex_shrink(0.))
}

/// The cover, lifted off the isle: a hairline edge keeps a pale cover from
/// melting into a pale isle, and a soft shadow, growing with it, sets it
/// above.
fn cover(np: &NowPlaying, side: f32) -> impl View<StageState, Message = StageMsg> + use<> {
    async_image(np.cover.clone()).fit(ObjectFit::Cover).style(
        Style::new()
            .width(Size::px(side))
            .height(Size::px(side))
            .flex_shrink(0.)
            .corner_radius((side * 0.05).clamp(6., 14.))
            .bg_color(np.bg)
            .border(1., mtk::rgba!(128, 128, 128, 56))
            .box_shadow(
                // Soft: light, wide and barely lifted, so the cover rests
                // on the isle rather than floating over it.
                BoxShadow::drop(mtk::rgba!(0, 0, 0, 45))
                    .offset(0., (side * 0.02).clamp(2., 8.))
                    .blur((side * 0.14).clamp(14., 56.)),
            ),
    )
}
