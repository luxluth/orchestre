use std::{sync::Arc, time::Duration};

use mtk::{
    AlignItems, BackgroundClip, Color, ColorStop, Edges, FlexWrap, Length, LinearGradient,
    Overflow, PointerEvents, PositionStrategy, Size, Style, TransitionProperty,
    animation::{Curve, Spring},
    text_property::FontWeight,
    ui::{
        BoxedViewExt, EventKind, View, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        memoize::memoize,
        scope,
        widgets::{column, container, row, scroll_view, spacer, text},
    },
};

use super::{
    ArcPtrEq, Body, Room, StageData, color_bits,
    common::{note, player, style_text},
};
use crate::{
    orchestra::{
        lyrics::{HELD_WORD_MIN, LyricLine, LyricWord, Lyrics},
        track::Id,
    },
    pages::{
        player::{FLIGHT, PlayerUiMsg, progress},
        stage::{LyricMotion, MOVE_MS, StageMsg, StageState, layout::IsleId},
    },
};

/// Space between two lyric lines.
const LYRIC_GAP: f32 = 14.;

/// Width of the soft edge sweeping across a word, as a share of the word's width.
const SWEEP_FADE: f32 = 0.35;

/// Barely-underdamped spring for word lift and active line emphasis.
const WORD_LIFT: Spring = Spring::new(1.0, 140.0, 21.0);

/// Livelier spring for the three interlude dots.
const DOT_SPRING: Spring = Spring::new(1.0, 120.0, 14.0);

/// Height of the expanded isle's header: title, artist and progress.
const HEADER_H: f32 = 84.;

pub(super) fn meta(data: &StageData) -> String {
    match data.lyrics {
        Some(l) if l.synced => "synced".into(),
        _ => String::new(),
    }
}

/// The isle: its lyrics, under a header saying what plays once expanded.
pub(super) fn body(room: Room, state: &StageState, data: &StageData) -> Body {
    let np = data.now_playing().filter(|_| room.expanded);
    let header = np.map(|np| {
        let fg = room.fg;
        let elapsed = data.player.elapsed.clone();
        let scrub = data.player.scrub.clone();
        let duration = np.duration;
        let byline = match &np.album {
            Some(album) => format!("{} · {album}", np.artists),
            None => np.artists.clone(),
        };
        column((
            text(&np.title).style(Style::new().width(Size::Fill).set_text_style(style_text(
                22.,
                FontWeight::BOLD,
                fg,
            ))),
            text(byline).style(Style::new().width(Size::Fill).set_text_style(style_text(
                14.,
                FontWeight::MEDIUM,
                fg.with_alpha(170),
            ))),
            container((scope(move || {
                let at = scrub.get().unwrap_or(elapsed.get());
                spacer().style(
                    Style::new()
                        .width(Size::percent(progress(at, duration)))
                        .height(Size::Fill)
                        .corner_radius(1.)
                        .bg_color(fg.with_alpha(220))
                        // The player reports every 500 ms: in between, it glides.
                        .transition(TransitionProperty::Width, 500., Curve::linear()),
                )
            }),))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .height(Size::px(2.))
                    .margin(Edges::all(0.).top(12.))
                    .corner_radius(1.)
                    .bg_color(fg.with_alpha(40)),
            ),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(HEADER_H))
                .flex_shrink(0.)
                .gap(3.),
        )
    });
    let rest = if header.is_some() {
        Room {
            h: (room.h - HEADER_H).max(0.),
            ..room
        }
    } else {
        room
    };
    column((
        header,
        container((lines(rest, state, data),))
            .style(Style::new().width(Size::Fill).height(Size::Fill)),
    ))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}

#[derive(Clone, PartialEq)]
enum LyricsKey {
    Hidden,
    Live {
        song: Option<Id>,
        lyrics: Option<ArcPtrEq<Lyrics>>,
        current: Option<usize>,
        pos: Duration,
        playing: bool,
        room_w: u32,
        room_h: u32,
        fg: [u32; 4],
        bg: [u32; 4],
        expanded: bool,
        id: IsleId,
        heights_rev: u64,
        reading: bool,
        snaps: bool,
    },
}

/// Synced lyrics scroll on their own: the line being sung sits a third of
/// the way down, lit, the others fading with their distance from it. Word-
/// synced lines sweep a soft highlight across each word with a spring lift,
/// and `>= 5s` intros or gaps render as three animated dots. Toward the top
/// and bottom, synced lines fade into the isle.
pub(super) fn lines(room: Room, state: &StageState, data: &StageData) -> Body {
    let playing_song = data.player.song_id();
    let lyrics = data.lyrics.cloned();
    let current = data.lyric_line;
    let playing = data.player.is_playing();
    let pos = match (lyrics.as_ref(), current) {
        (Some(l), Some(idx)) if l.synced => l
            .lines
            .get(idx)
            .filter(|line| line.interlude || !line.words.is_empty())
            .map_or(Duration::ZERO, |_| data.lyric_pos),
        _ => Duration::ZERO,
    };
    let (heights, is_reading, snaps) = match playing_song {
        Some(song) => (
            state
                .lyric_heights
                .get(&room.id)
                .filter(|(id, _)| *id == song)
                .map(|(_, h)| Arc::clone(h)),
            state.reading_song() == Some(song),
            state.lyric_snaps(room.id),
        ),
        None => (None, false, false),
    };
    let reading = state.lyric_reading.clone();

    let key = if room.hidden {
        LyricsKey::Hidden
    } else {
        LyricsKey::Live {
            song: playing_song,
            lyrics: lyrics.clone().map(ArcPtrEq),
            current,
            pos,
            playing,
            room_w: room.w.to_bits(),
            room_h: room.h.to_bits(),
            fg: color_bits(room.fg),
            bg: color_bits(room.bg),
            expanded: room.expanded,
            id: room.id,
            heights_rev: state.lyric_heights_rev,
            reading: is_reading,
            snaps,
        }
    };

    memoize(key, move |key| {
        let fg = room.fg;
        if playing_song.is_none() {
            return note("Nothing playing", None, fg);
        }
        let Some(lyrics) = lyrics.as_ref() else {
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
            let lines = scroll_view(column(lines).style(Style::new().width(Size::Fill).gap(6.)))
                .style(Style::new().width(Size::Fill).height(Size::Fill));
            // A page to read, scrolled by hand: no fades, which would hide its
            // first lines.
            return lines.boxed();
        }

        let song = lyrics.song;
        let isle = room.id;
        let heights = heights.as_deref().map_or(&[][..], |h| h.as_slice());
        let above: f32 = current.map_or(0., |c| {
            (0..c)
                .map(|i| heights.get(i).copied().unwrap_or(0.) + LYRIC_GAP)
                .sum()
        });
        // The sung line sits a third of the way down. Moved by hand, the
        // lyrics go no further than their first or last line at that third.
        let third = room.h * 0.32;
        let shift = third - above;
        let below: f32 = heights.iter().map(|h| h + LYRIC_GAP).sum::<f32>()
            - heights.last().map_or(0., |h| h + LYRIC_GAP);
        let (min, max) = (third - below - shift, third - shift);
        // Following the song, a spring to the sung line, unless the lines were
        // just measured (on showing, or rewrapped): then at once.
        let follow = if snaps {
            (0., Curve::linear())
        } else {
            (700., Curve::spring(FLIGHT))
        };

        // The wheel moves the column alone: its lines are kept while the key
        // of the whole is the same.
        let (key, lyrics, reading) = (key.clone(), Arc::clone(lyrics), reading.clone());
        let moving = scope(move || {
            let by_hand = reading.get().filter(|r| r.song == song);
            // Read by hand, as the wheel or the fingers move them.
            let (motion_ms, motion_curve) = match by_hand.map(|r| r.motion) {
                Some(LyricMotion::Direct) => (0., Curve::linear()),
                Some(LyricMotion::Glide(ms)) => (ms, Curve::ease_out()),
                None => follow,
            };
            let lyrics = Arc::clone(&lyrics);
            container((memoize(key.clone(), move |_| {
                let lines = keyed_sequence(lyrics.lines.iter().enumerate().map(|(i, line)| {
                    let distance = current.map_or(i + 1, |c| i.abs_diff(c));
                    let past = current.is_some_and(|c| i < c);
                    let active = current == Some(i);
                    let next_up = current.map_or(i == 0, |c| i == c + 1);
                    // Nothing to focus on while reading by hand, or before the first
                    // line is sung.
                    let blur = if is_reading || current.is_none() {
                        0.
                    } else {
                        line_blur(distance, size)
                    };
                    let view = if line.interlude {
                        interlude_line(line, active, past, pos, playing, size, fg)
                    } else if !line.words.is_empty() {
                        word_line(
                            line, active, next_up, distance, past, is_reading, pos, playing, size,
                            fg,
                        )
                    } else {
                        plain_synced_line(line, active, distance, past, is_reading, size, fg)
                    };
                    let view = container((view,))
                        .style(
                            Style::new()
                                .width(Size::Fill)
                                .flex_shrink(0.)
                                .blur(blur)
                                .transition(TransitionProperty::Blur, 420., Curve::ease_out()),
                        )
                        .on_resize(move |state, c| {
                            let same = state
                                .lyric_heights
                                .get(&isle)
                                .filter(|(id, _)| *id == song)
                                .and_then(|(_, hs)| hs.get(i).copied())
                                .is_some_and(|prev| (prev - c.h).abs() < 0.5);
                            (!same).then_some(StageMsg::LyricHeight(isle, song, i, c.h))
                        })
                        .boxed();
                    keyed((song, i), view)
                }));

                column(lines).style(Style::new().width(Size::Fill).gap(LYRIC_GAP))
            }),))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .translate(0., shift + by_hand.map_or(0., |r| r.moved))
                    .transition(
                        TransitionProperty::Transform,
                        motion_ms as f64,
                        motion_curve,
                    ),
            )
        });

        container((moving, fade(room, true), fade(room, false)))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .height(Size::Fill)
                    .overflow(Overflow::Hidden),
            )
            // A positive delta moves the lyrics down, back to earlier lines.
            .on_wheel(move |_, wheel| {
                Some(StageMsg::LyricsWheel {
                    song,
                    delta: wheel.delta_y,
                    touchpad: wheel.is_touchpad,
                    lifted: wheel.phase == mtk::winit::event::TouchPhase::Ended,
                    min,
                    max,
                })
            })
            .boxed()
    })
    .boxed()
}

/// The isle's background over the first and last stretch of lines, so they
/// fade into it rather than being cut.
fn fade(room: Room, top: bool) -> impl View<StageState, Message = StageMsg> + use<> {
    let edge = if top {
        PositionStrategy::absolute().top(0.).left(0.).right(0.)
    } else {
        PositionStrategy::absolute().bottom(0.).left(0.).right(0.)
    };
    spacer().style(
        Style::new()
            .position(edge)
            .width(Size::percent(1.))
            .height(Size::percent(0.2))
            .min_height(20.)
            .max_height(130.)
            .bg_gradient(LinearGradient::new(
                if top { 180. } else { 0. },
                // Nearly solid at the edge, where a line is clipped.
                [
                    ColorStop::new(0., room.bg),
                    ColorStop::new(0.35, room.bg.with_alpha(215)),
                    ColorStop::new(1., room.bg.with_alpha(0)),
                ],
            ))
            .transition(
                TransitionProperty::Background,
                MOVE_MS,
                Curve::spring(FLIGHT),
            )
            .pointer_events(PointerEvents::None),
    )
}

/// Lines fade with their distance from the sung one; those already sung
/// fade faster than those to come, so the eye goes forward. Read by hand,
/// they all come up enough to read.
fn line_opacity(distance: usize, past: bool, reading: bool) -> f32 {
    const COMING: [f32; 5] = [1., 0.48, 0.38, 0.3, 0.25];
    const SUNG: [f32; 5] = [1., 0.3, 0.24, 0.2, 0.17];
    let steps = if past { SUNG } else { COMING };
    let opacity = steps[distance.min(steps.len() - 1)];
    if reading { opacity.max(0.55) } else { opacity }
}

/// Lines two or more away from the sung one go out of focus, more as they
/// get further, in proportion to the text.
fn line_blur(distance: usize, size: f32) -> f32 {
    let steps = distance.saturating_sub(1).min(3) as f32;
    steps * 0.8 * (size / 28.).max(0.6)
}

/// Lines shrink a little with their distance from the sung one.
fn line_scale(distance: usize, past: bool) -> f32 {
    let step = if past { 0.016 } else { 0.012 };
    1. - step * distance.min(3) as f32
}

#[allow(clippy::too_many_arguments)]
fn plain_synced_line(
    line: &LyricLine,
    active: bool,
    distance: usize,
    past: bool,
    reading: bool,
    size: f32,
    fg: Color,
) -> Body {
    let opacity = line_opacity(distance, past, reading);
    let scale = line_scale(distance, past);
    let lift = if active { -1.5 } else { 0. };
    let at = line.at.unwrap_or_default();

    text(&line.text)
        .style(
            Style::new()
                .width(Size::Fill)
                .flex_shrink(0.)
                .set_text_style(style_text(size, FontWeight::BOLD, fg).wrap(true))
                .opacity(opacity)
                .scale(scale)
                .translate(0., lift)
                .transform_origin(Length::ZERO, Length::Percent(0.5))
                .on_hover(move |s| s.opacity(opacity.max(0.8)))
                .transition(TransitionProperty::Opacity, 320., Curve::ease_out())
                .transition(
                    TransitionProperty::Transform,
                    420.,
                    Curve::spring(WORD_LIFT),
                ),
        )
        .on_event(EventKind::Click, move |_| {
            Some(player(PlayerUiMsg::Seek(at.as_secs_f32())))
        })
        .boxed()
}

#[allow(clippy::too_many_arguments)]
fn word_line(
    line: &LyricLine,
    active: bool,
    next_up: bool,
    distance: usize,
    past: bool,
    reading: bool,
    pos: Duration,
    playing: bool,
    size: f32,
    fg: Color,
) -> Body {
    let at = line.at.unwrap_or_default();
    let use_sweep = active || next_up;
    // Active and next lines dim unsung words via the sweep gradient so word 0
    // transitions Linear -> Linear with no snap when the line becomes active.
    let container_opacity = if use_sweep {
        1.
    } else {
        line_opacity(distance, past, reading)
    };
    let scale = line_scale(distance, past);
    let word_space = (size * 0.26).round();
    let row_gap = (size * 0.14).round();
    let lift_px = (size * 0.06).clamp(1.5, 3.0);
    let dim = fg.with_alpha(118);

    let clusters = group_word_clusters(&line.words);
    let cluster_views = keyed_sequence(clusters.into_iter().enumerate().map(|(ci, range)| {
        let trailing_space = line.words[range.end - 1].space_after;
        let segs = keyed_sequence(range.map(|wi| {
            let w = &line.words[wi];
            let view = word_segment(w, active, use_sweep, pos, playing, size, lift_px, fg, dim);
            keyed(wi, view)
        }));
        let mut style = Style::new().align_items(AlignItems::Center);
        if trailing_space {
            style = style.margin(Edges::all(0.).right(word_space));
        }
        keyed(ci, row(segs).style(style))
    }));

    let mut style = Style::new()
        .width(Size::Fill)
        .flex_shrink(0.)
        .flex_wrap(FlexWrap::Wrap)
        .row_gap(row_gap)
        .align_items(AlignItems::Center)
        .opacity(container_opacity)
        .scale(scale)
        .transform_origin(Length::ZERO, Length::Percent(0.5))
        .transition(TransitionProperty::Opacity, 320., Curve::ease_out())
        .transition(
            TransitionProperty::Transform,
            420.,
            Curve::spring(WORD_LIFT),
        );
    if !active {
        style = style.on_hover(move |s| {
            let s = s.scale(0.99);
            if use_sweep {
                s
            } else {
                s.opacity(container_opacity.max(0.8))
            }
        });
    }

    row(cluster_views)
        .style(style)
        .on_event(EventKind::Click, move |_| {
            Some(player(PlayerUiMsg::Seek(at.as_secs_f32())))
        })
        .boxed()
}

#[allow(clippy::too_many_arguments)]
fn word_segment(
    w: &LyricWord,
    active: bool,
    use_sweep: bool,
    pos: Duration,
    playing: bool,
    size: f32,
    lift_px: f32,
    lit: Color,
    dim: Color,
) -> Body {
    let started = active && pos >= w.start;
    let word_dur = w.end.saturating_sub(w.start);
    let held_now = started && word_dur >= HELD_WORD_MIN && pos < w.end;

    let lift = if started { -lift_px } else { 0. };
    let scale = if held_now { 1.045 } else { 1.0 };

    let mut style = Style::new()
        .set_text_style(style_text(size, FontWeight::BOLD, lit))
        .translate(0., lift)
        .scale(scale)
        .transform_origin(Length::Percent(0.5), Length::Percent(0.8))
        .transition(
            TransitionProperty::Transform,
            if started { 420. } else { 360. },
            Curve::spring(WORD_LIFT),
        );
    if use_sweep {
        style = style.bg_clip(BackgroundClip::Text);
        if active {
            if playing {
                if pos < w.start {
                    style = style.bg_gradient(sweep_gradient(0.0, lit, dim)).transition(
                        TransitionProperty::Background,
                        180.,
                        Curve::ease_out(),
                    );
                } else if pos < w.end {
                    let remaining_ms = w.end.saturating_sub(pos).as_secs_f64() * 1000.;
                    style = style.bg_gradient(sweep_gradient(1.0, lit, dim)).transition(
                        TransitionProperty::Background,
                        remaining_ms.max(40.),
                        Curve::linear(),
                    );
                } else {
                    style = style.bg_gradient(sweep_gradient(1.0, lit, dim)).transition(
                        TransitionProperty::Background,
                        100.,
                        Curve::ease_out(),
                    );
                }
            } else {
                let p = word_progress(pos, w.start, w.end);
                style = style.bg_gradient(sweep_gradient(p, lit, dim));
            }
        } else {
            style = style.bg_gradient(sweep_gradient(0.0, lit, dim));
        }
    }

    text(&w.text).style(style).boxed()
}

#[allow(clippy::too_many_arguments)]
fn interlude_line(
    line: &LyricLine,
    active: bool,
    past: bool,
    pos: Duration,
    playing: bool,
    size: f32,
    fg: Color,
) -> Body {
    let at = line.at.unwrap_or_default();
    let dot_size = (size * 0.42).round().clamp(8., 16.);
    let dot_gap = (dot_size * 0.65).round();
    let dot_lift = (dot_size * 0.26).clamp(2., 4.);

    let dots = keyed_sequence((0..3).map(|k| {
        let (opacity, opacity_ms, scale, lift) = if !active {
            (if past { 0.16 } else { 0.24 }, 260., 0.78, 0.)
        } else if let Some((a, b)) = line.dot_span(k) {
            if !playing {
                let p = word_progress(pos, a, b);
                let s = if p <= 0. {
                    0.82
                } else if p < 1. {
                    1.08
                } else {
                    1.0
                };
                (
                    0.24 + 0.76 * p,
                    0.,
                    s,
                    if p > 0. && p < 1. { -dot_lift } else { 0. },
                )
            } else if pos < a {
                (0.24, 180., 0.82, 0.)
            } else if pos < b {
                let remaining_ms = b.saturating_sub(pos).as_secs_f64() * 1000.;
                (1.0, remaining_ms.max(80.), 1.14, -dot_lift)
            } else {
                (0.92, 180., 1.0, 0.)
            }
        } else {
            (0.24, 200., 0.82, 0.)
        };

        let mut dot_style = Style::new()
            .width(Size::px(dot_size))
            .height(Size::px(dot_size))
            .corner_radius(dot_size / 2.)
            .bg_color(fg)
            .opacity(opacity)
            .scale(scale)
            .translate(0., lift)
            .transition(
                TransitionProperty::Transform,
                380.,
                Curve::spring(DOT_SPRING),
            );
        if opacity_ms > 0. {
            dot_style =
                dot_style.transition(TransitionProperty::Opacity, opacity_ms, Curve::ease_out());
        }

        keyed(k, spacer().style(dot_style))
    }));

    row(dots)
        .style(
            Style::new()
                .width(Size::Fill)
                .flex_shrink(0.)
                .gap(dot_gap)
                .padding(Edges::symmetric(2., 8.))
                .align_items(AlignItems::Center),
        )
        .on_event(EventKind::Click, move |_| {
            Some(player(PlayerUiMsg::Seek(at.as_secs_f32())))
        })
        .boxed()
}

/// Horizontal gradient sweeping a soft edge from `0.0` (all dim) to `1.0` (all lit).
fn sweep_gradient(progress: f32, lit: Color, dim: Color) -> LinearGradient {
    let p = progress.clamp(0.0, 1.0);
    let edge = p * (1.0 + SWEEP_FADE);
    LinearGradient::new(
        90.0,
        [
            ColorStop::new(edge - SWEEP_FADE, lit),
            ColorStop::new(edge, dim),
        ],
    )
}

fn word_progress(pos: Duration, start: Duration, end: Duration) -> f32 {
    if pos <= start {
        0.0
    } else if pos >= end {
        1.0
    } else {
        let dur = end.saturating_sub(start).as_secs_f32();
        if dur <= 0.0 {
            1.0
        } else {
            (pos.saturating_sub(start).as_secs_f32() / dur).clamp(0.0, 1.0)
        }
    }
}

/// Group consecutive mid-word syllables into non-breaking clusters so words
/// like `Mor` + `ning` never wrap across lines, while CJK characters still
/// wrap freely.
fn group_word_clusters(words: &[LyricWord]) -> Vec<std::ops::Range<usize>> {
    let mut clusters = Vec::new();
    let mut start = 0;
    for (i, w) in words.iter().enumerate() {
        let breaks_after = w.space_after || ends_with_cjk(&w.text) || i + 1 == words.len();
        if breaks_after {
            clusters.push(start..i + 1);
            start = i + 1;
        }
    }
    clusters
}

fn ends_with_cjk(s: &str) -> bool {
    s.chars().next_back().is_some_and(|c| {
        matches!(
            c as u32,
            0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0xAC00..=0xD7AF
        )
    })
}
