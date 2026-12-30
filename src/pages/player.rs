use std::{path::PathBuf, sync::Arc, time::Duration};

use mtk::{
    AlignItems, BoxShadow, Color, Edges, Lens, ObjectFit, Overflow, PageTransition, PointerEvents,
    PositionStrategy, Size, Style, SvgData, TextStyle, TransitionProperty, ViewStyleExt,
    animation::{Curve, Keyframes, Spring},
    clr,
    layout::types::Length,
    rgba, router, switch,
    text_property::{Alignment, FontWeight},
    ui::{
        Derived, EventKind, Signal, View, ViewEventExt, derived,
        morph::morphable,
        scope, signal,
        widgets::{async_image, container, row, spacer, svg},
    },
};

use crate::{
    fonts::Font::InterVariable,
    icons,
    orchestra::{
        Orchestra,
        audio::{LoopMode, PlayerSnapshot, QueueItem, QueueKind},
        track::Id,
    },
    pages::Theme,
    widgets::marquee::marquee,
};

#[derive(Lens, Clone, Debug)]
pub struct PlayerState {
    /// Last state reported by the player thread. Views read what is derived
    /// from it: the player reports often, mostly to say the same.
    pub snapshot: Signal<Option<PlayerSnapshot>>,
    song: Derived<Option<Id>>,
    playing: Derived<bool>,
    /// Shuffle, and the loop mode.
    pub modes: Derived<(bool, LoopMode)>,
    pub up_next: Derived<Arc<Vec<(QueueItem, QueueKind)>>>,
    /// Position in the current track, refreshed by the player's ticks. Views
    /// read it in a `scope`, the only part of them a tick then updates.
    pub elapsed: Signal<Duration>,
    /// Position under the pointer while the timeline is dragged.
    pub scrub: Signal<Option<Duration>>,
    /// How loud the player is, from 0 to 1: read this rather than the
    /// snapshot's, which is only as recent as the player's last report.
    pub volume: Signal<f32>,
    /// The pointer is over the mini player, which shows its buttons.
    pub mini_hover: bool,
    /// Off, the player keeps [`FIXED_ACCENT`] whatever cover plays.
    pub accent_fixed: Signal<bool>,
}

impl Default for PlayerState {
    fn default() -> Self {
        let snapshot: Signal<Option<PlayerSnapshot>> = Signal::default();
        PlayerState {
            song: of(&snapshot, |s| s.song_id),
            playing: of(&snapshot, |s| s.is_playing && !s.is_paused),
            modes: of(&snapshot, |s| (s.is_shuffled, s.loop_mode)),
            up_next: of(&snapshot, |s| s.up_next.clone()),
            snapshot,
            elapsed: Signal::default(),
            scrub: Signal::default(),
            volume: signal(1.),
            mini_hover: false,
            accent_fixed: Signal::default(),
        }
    }
}

/// A part of the player's state, or its default before the first report. What
/// reads it runs again only when that part changes.
fn of<T>(
    snapshot: &Signal<Option<PlayerSnapshot>>,
    part: impl Fn(&PlayerSnapshot) -> T + Send + Sync + 'static,
) -> Derived<T>
where
    T: Default + PartialEq + Send + Sync + 'static,
{
    let snapshot = snapshot.clone();
    derived(move || snapshot.with(|s| s.as_ref().map(&part).unwrap_or_default()))
}

/// The accent when it does not follow the cover, or the cover has no color.
pub const FIXED_ACCENT: Color = mtk::rgba!(89, 140, 255, 255);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayerView {
    /// Nothing loaded: no player on screen.
    Hidden,
    Mini,
}

impl PlayerState {
    pub fn song_id(&self) -> Option<Id> {
        self.song.get()
    }

    pub fn view(&self) -> PlayerView {
        match self.song_id() {
            None => PlayerView::Hidden,
            Some(_) => PlayerView::Mini,
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing.get()
    }
}

#[derive(Clone, Debug)]
pub enum PlayerUiMsg {
    /// The pill was clicked: the app brings the Now playing isle up.
    Expand,
    TogglePlay,
    Next,
    Previous,
    /// The timeline is being dragged over this many seconds into the track.
    Scrub(f32),
    /// Seek to this many seconds into the track.
    Seek(f32),
    SetVolume(f32),
    ToggleShuffle,
    /// Jumps to this track of the queue.
    PlayQueued(uuid::Uuid, crate::orchestra::audio::QueueKind),
    /// Puts this track of the queue before all the others.
    MoveToNext(uuid::Uuid, crate::orchestra::audio::QueueKind),
    /// Takes this track out of the queue.
    Dequeue(uuid::Uuid, crate::orchestra::audio::QueueKind),
    /// Plays these after the current track.
    PlayNext(Vec<Id>),
    /// Adds these at the end of the queue.
    Enqueue(Vec<Id>),
    /// Takes out of the queue what is still to play.
    ClearUpNext,
    /// Off, then the track alone, then the whole queue.
    CycleLoop,
    MiniHover(bool),
}

/// What the views show about the current track.
pub struct NowPlaying {
    pub album_id: Option<Id>,
    pub artist_ids: Vec<Id>,
    pub title: String,
    pub artists: String,
    pub album: Option<String>,
    /// Bitrate and format, as `320 kbps · MP3`.
    pub format: String,
    pub cover: PathBuf,
    /// The color to set the cover on, the full view's background, and the text
    /// color that reads on it (as on the album page).
    pub bg: Color,
    pub fg: Color,
    /// The cover's accent color as it is, for what glows with it.
    pub accent: Color,
    pub duration: Duration,
}

pub fn now_playing(state: &PlayerState, orchestra: &Orchestra) -> Option<NowPlaying> {
    let song = orchestra.get_song(&state.song_id()?)?;
    let album = song.album.and_then(|id| orchestra.get_album(&id));
    let cover = album
        .and_then(|a| a.cover)
        .and_then(|id| orchestra.get_cover(&id))
        .or_else(|| orchestra.get_cover(&Id::Unresolved))?;

    let artists = song
        .artists
        .iter()
        .filter_map(|id| orchestra.get_artist(id))
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    let fixed = state.accent_fixed.get().then_some(FIXED_ACCENT);
    let accent = fixed.or_else(|| cover.accent()).unwrap_or(FIXED_ACCENT);
    // Always white on the cover's color: the color is darkened until white
    // reads on it.
    let backdrop = fixed.or_else(|| cover.backdrop()).unwrap_or(FIXED_ACCENT);
    let bg = under_white(backdrop);
    let fg = clr!(white);

    let codec = song
        .file_path
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    let format = match (song.bitrate, codec.is_empty()) {
        (0, _) => codec,
        (kbps, true) => format!("{kbps} kbps"),
        (kbps, false) => format!("{kbps} kbps · {codec}"),
    };

    Some(NowPlaying {
        album_id: song.album,
        artist_ids: song.artists.clone(),
        title: song.title.clone(),
        artists,
        album: album.map(|a| a.name.clone()),
        format,
        cover: cover.get_path(),
        bg,
        fg,
        accent,
        duration: song.duration,
    })
}

/// How much of a track this long is behind `at`, from 0 to 1.
pub fn progress(at: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        0.0
    } else {
        (at.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// An icon drawn filled, as elsewhere in the app. Open strokes marked
/// `class="line"` (the skip icons' bars, the volume icon's waves) stay
/// outlined, since filling them would erase them.
fn icon(
    data: &str,
    color: Color,
    size: Length,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    svg(SvgData::from_str(data).unwrap())
        .color(color)
        .fill(color)
        .stroke_width(0.)
        .custom_css(".line { fill: none; stroke: currentColor; stroke-width: 3px; }")
        .fit(ObjectFit::Contain)
        .style(
            Style::new()
                .width(Size::Length(size.clone()))
                .height(Size::Length(size)),
        )
}

fn button(
    view: impl View<PlayerState, Message = PlayerUiMsg>,
    msg: PlayerUiMsg,
) -> impl View<PlayerState, Message = PlayerUiMsg> {
    container((view,))
        .style(
            Style::new()
                .opacity(0.85)
                .on_hover(|s| s.opacity(1.))
                .on_active(|s| s.scale(0.9))
                .transition(TransitionProperty::Opacity, 150., Curve::ease_in_out())
                .transition(TransitionProperty::Transform, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(msg.clone()))
}

/// The flights' motion, which the morphables take from the router: a lively
/// spring (damping ratio 0.7). mtk stretches a spring to settle exactly at the
/// end of the transition, so this one reaches its target at 30 % of it,
/// overshoots by 4.5 % and springs back by 70 %: quick to arrive, with a bit
/// of give, and no slow creep at the end.
pub const FLIGHT: Spring = Spring::new(1.0, 100.0, 14.0);

/// How long the router's transition lasts: flights arrive at about 200 ms
/// and are settled by about 450 ms.
const TRANSITION_MS: f32 = 650.;
/// When the content that does not fly starts fading in: as the transition
/// ends. Until then the flying surface, drawn above the whole view, covers
/// it, so an earlier fade would play out of sight and the content would pop
/// in when the surface goes.
const LANDED_MS: f64 = TRANSITION_MS as f64;
const REVEAL_MS: f64 = 220.;

/// Content that does not fly: it stays hidden while the flights (which pass
/// over it) are under way, then fades in.
fn reveal(
    view: impl View<PlayerState, Message = PlayerUiMsg>,
    style: Style,
) -> impl View<PlayerState, Message = PlayerUiMsg> {
    // A keyframe's style stands for the node's whole style while it plays and
    // after, so each one carries the layout too.
    let entrance = Keyframes::new()
        .keyframe(0.0, style.clone().opacity(0.))
        .keyframe(
            LANDED_MS / (LANDED_MS + REVEAL_MS),
            style.clone().opacity(0.),
        )
        .keyframe(1.0, style.clone().opacity(1.))
        .duration_ms(LANDED_MS + REVEAL_MS)
        .curve(Curve::ease_out());
    container((view,))
        .style(style.opacity(1.))
        .animate_keyframes(entrance)
}

/// The speaker with as many waves as the volume is loud.
pub fn volume_icon(volume: f32) -> &'static str {
    if volume <= 0.001 {
        icons::VOLUME_0
    } else if volume < 0.5 {
        icons::VOLUME_1
    } else {
        icons::VOLUME_2
    }
}

pub fn play_pause_icon(state: &PlayerState) -> &'static str {
    if state.is_playing() {
        icons::PAUSE
    } else {
        icons::PLAY
    }
}

/// The cover, shared by both views so it flies from one to the other. A view
/// gets one `.style()`: a second one would replace the first's size.
fn cover_art(
    np: &NowPlaying,
    size: Length,
    radius: Length,
    lifted: bool,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    let style = Style::new()
        .width(Size::Length(size.clone()))
        .height(Size::Length(size))
        .flex_shrink(0.)
        .corner_radius(radius)
        .bg_color(np.bg);
    let style = if lifted {
        style.box_shadow(BoxShadow::new(rgba!(0, 0, 0, 70)).offset(0., 9.).blur(20.))
    } else {
        style
    };
    morphable(
        "player-cover",
        async_image(np.cover.clone())
            .fit(ObjectFit::Cover)
            .style(style),
    )
}

fn title_text(
    title: &str,
    size: f32,
    weight: FontWeight,
    color: Color,
    alignment: Alignment,
    width: Size,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    morphable(
        "player-title",
        marquee(
            title,
            TextStyle::new()
                .font_size(size)
                .font_weight(weight)
                .font_family(InterVariable.name())
                .alignment(alignment)
                .color(color),
        )
        .width(width),
    )
}

/// A view's background, as its first child: beside the content rather than
/// around it, since a flight carries a morphable's whole subtree (a cover
/// inside a morphing surface would not fly on its own). Its flight goes under
/// the cover's and the title's.
fn surface(style: Style) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    morphable("player-surface", spacer().style(fill_layer(style))).morph_z(-1)
}

fn fill_layer(style: Style) -> Style {
    style
        .position(PositionStrategy::absolute().top(0.).left(0.))
        .width(Size::percent(1.))
        .height(Size::percent(1.))
}

/// The mini player: a pill in the corner with the cover and the title, the
/// song's progress filling its background. Hovering it springs open a slot
/// with play/pause and next; clicking it opens the full view.
fn mini(
    state: &PlayerState,
    np: NowPlaying,
    theme: Theme,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    const HEIGHT: u32 = 44;
    const RADIUS: f32 = HEIGHT as f32 / 2.;
    let fg = theme.fg();
    let hovered = state.mini_hover;

    // Played part of the song, as a faint wash behind the content, clipped
    // to the pill's rounded ends.
    let elapsed = state.elapsed.clone();
    let duration = np.duration;
    let played = reveal(
        container((scope(move || {
            spacer().style(
                Style::new()
                    .width(Size::percent(progress(elapsed.get(), duration)))
                    .height(Size::percent(1.))
                    .bg_color(theme.played_wash()),
            )
        }),))
        .style(
            Style::new()
                .width(Size::percent(1.))
                .height(Size::percent(1.))
                .corner_radius(RADIUS)
                .overflow(Overflow::Hidden),
        ),
        fill_layer(Style::new()),
    );

    // A row, for a long title to be given less room than it asks for.
    let title = row((title_text(
        &np.title,
        13.,
        FontWeight::MEDIUM,
        fg,
        Alignment::Start,
        Size::Fit,
    ),))
    .style(
        Style::new()
            .max_width(180.)
            .flex_shrink(0.)
            .padding(Edges::all(0.).left(10.).right(14.)),
    );

    // Opens to its full width on hover; the pill, anchored to the corner,
    // grows to the left to make room.
    let controls = reveal(
        container((row((
            button(
                icon(play_pause_icon(state), fg, Length::Px(16.)),
                PlayerUiMsg::TogglePlay,
            ),
            button(
                icon(icons::SKIP_FORWARD, fg, Length::Px(16.)),
                PlayerUiMsg::Next,
            ),
        ))
        .style(
            Style::new()
                .gap(12.)
                .align_items(AlignItems::Center)
                .padding(Edges::all(0.).right(16.)),
        ),))
        .style(
            Style::new()
                .width(Size::px(if hovered { 60. } else { 0. }))
                .flex_shrink(0.)
                .overflow(Overflow::Hidden)
                .opacity(if hovered { 1. } else { 0. })
                .transition(TransitionProperty::Width, 420., Curve::spring(FLIGHT))
                .transition(TransitionProperty::Opacity, 200., Curve::ease_out()),
        ),
        Style::new(),
    );

    let pill = container((
        surface(
            Style::new()
                .corner_radius(RADIUS)
                .bg_color(theme.bg())
                .border(1., theme.border())
                .box_shadow(BoxShadow::new(rgba!(0, 0, 0, 24)).offset(0., 6.).blur(18.)),
        ),
        played,
        row((
            cover_art(
                &np,
                Length::Px((HEIGHT - 12) as f32),
                Length::Px(RADIUS - 6.),
                false,
            ),
            title,
            controls,
        ))
        .style(
            Style::new()
                .height(Size::Fill)
                .align_items(AlignItems::Center)
                .padding(Edges::all(6.).right(0.)),
        ),
    ))
    .style(
        Style::new()
            .position(PositionStrategy::absolute().right(20.).bottom(20.))
            .width(Size::Fit)
            .height(Size::px(HEIGHT as f32))
            .pointer_events(PointerEvents::Auto),
    )
    .on_event(EventKind::HoverIn, |_| Some(PlayerUiMsg::MiniHover(true)))
    .on_event(EventKind::HoverOut, |_| Some(PlayerUiMsg::MiniHover(false)))
    .on_event(EventKind::Click, |_| Some(PlayerUiMsg::Expand));

    container((pill,)).style(
        Style::new()
            .width(Size::percent(1.))
            .height(Size::percent(1.)),
    )
}

/// The player layer: a full-window, pointer-transparent container to stack
/// above the pages. Without `mini_shown`, the mini player stays hidden: the
/// page shows the track itself.
pub fn render(
    state: &PlayerState,
    orchestra: &Arc<Orchestra>,
    theme: Theme,
    mini_shown: bool,
) -> impl View<PlayerState, Message = PlayerUiMsg> + use<> {
    let np = now_playing(state, orchestra);
    let view = match state.view() {
        _ if np.is_none() => PlayerView::Hidden,
        PlayerView::Mini if !mini_shown => PlayerView::Hidden,
        view => view,
    };

    let page = switch! {
        match (view, np) {
            (PlayerView::Mini, Some(np)) => mini(state, np, theme),
            _ => spacer(),
        }
    };

    router(view, page)
        .transition_spec(|_, _| {
            PageTransition::fade()
                .duration_ms(TRANSITION_MS)
                .curve(Curve::spring(FLIGHT))
        })
        .style(
            Style::new()
                .position(PositionStrategy::absolute().top(0.).left(0.))
                .width(Size::percent(1.))
                .height(Size::percent(1.))
                // Above the pages: their router raises a page to z-index 1
                // while it transitions, which would otherwise pass over the
                // mini player and dim it.
                .z_index(10)
                .pointer_events(PointerEvents::None),
        )
}

/// `color`, darkened just enough for white text to read on it (WCAG AA,
/// 4.5:1). Only the lightness drops, in OKLCH, so the hue stays the cover's.
pub fn under_white(color: Color) -> Color {
    let white = clr!(white);
    let (mut l, c, h, a) = color.to_oklch();
    let mut out = color;
    while out.contrast_ratio(&white) < 4.5 && l > 0. {
        l = (l - 0.02).max(0.);
        out = Color::from_oklch(l, c, h, a);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_the_state_change_on_their_own() {
        let state = PlayerState::default();
        assert_eq!((state.song_id(), state.is_playing()), (None, false));
        let queue = || {
            Arc::new(vec![(
                QueueItem {
                    queue_id: uuid::Uuid::nil(),
                    song_id: Id::Unresolved,
                },
                QueueKind::Normal,
            )])
        };
        let report = PlayerSnapshot {
            song_id: Some(Id::Unresolved),
            is_playing: true,
            is_paused: false,
            elapsed: Duration::ZERO,
            volume: 0.5,
            is_shuffled: false,
            loop_mode: LoopMode::Off,
            has_next: true,
            up_next: queue(),
        };
        state.snapshot.set(Some(report.clone()));
        assert!(state.is_playing());
        let up_next = state.up_next.get();

        // The same queue, listed anew: what reads it has nothing to redo.
        state.snapshot.set(Some(PlayerSnapshot {
            volume: 0.8,
            up_next: queue(),
            ..report
        }));
        assert!(state.is_playing());
        assert!(Arc::ptr_eq(&state.up_next.get(), &up_next));
    }

    #[test]
    fn white_reads_on_every_cover_color() {
        for color in [
            clr!(white),
            clr!(0xF2D14BFF),
            clr!(0x7FD3FFFF),
            clr!(0xE0457BFF),
            clr!(0x101010FF),
        ] {
            let bg = under_white(color);
            assert!(
                bg.contrast_ratio(&clr!(white)) >= 4.5,
                "{color:?} -> {bg:?}"
            );
        }
        // A color dark enough already is kept as it is.
        assert_eq!(under_white(clr!(0x101010FF)), clr!(0x101010FF));
    }
}
