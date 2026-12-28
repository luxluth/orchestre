//! The stage: the whole window, tiled with isles.
//!
//! Each isle keeps its view for as long as it is on the stage; only its
//! rectangle changes, and it follows the change on a spring. Dragging a seam
//! between two isles resizes both, a grid unit at a time. Dragging an isle
//! by its title moves it: the others make way while it is held, and it drops
//! into the slot they leave. An isle can grow over the whole stage and fold
//! back.

pub mod editor;
pub mod isles;
pub mod layout;
mod menu;
mod saved;
pub mod settings;

use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use mtk::{
    ActionButtonsStyle, AlignItems, BoxShadow, CursorIcon, Edges, Ellipsis, Lens, ObjectFit,
    Overflow, PointerEvents, PositionStrategy, Size, Style, SvgData, TextStyle, TransitionProperty,
    animation::{Curve, Keyframes},
    rgba,
    text_property::FontWeight,
    ui::{
        Derived, DragPhase, EventKind, Motion, Signal, View, ViewAdaptExt, ViewEventExt,
        ViewStyleExt, derived,
        keyed::{keyed, keyed_sequence},
        presence, scope,
        widgets::{
            action_buttons, column, container, input_text, modal, os_draggable, row, spacer, svg,
            text,
        },
    },
};

use self::editor::{Editor, Field, LyricsMsg, NewCover, SuggestMsg};
use self::isles::{Room, StageData};
use self::layout::{COLS, Cells, Column, Gutter, IsleId, Layout, ROWS, Side, Slot};
use self::menu::{Menu, Subject};
use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons,
    orchestra::{Orchestra, config::Config, track::Id},
    pages::{
        BANNER, BAR_HEIGHT, Theme,
        player::{FLIGHT, PlayerUiMsg},
    },
    platform::HeaderLayout,
};

/// Room between the stage's edge and the isles, on top of half a gap.
const PAD: f32 = 10.;
/// Room between two isles; a seam takes it and a bit more.
const GAP: f32 = 10.;
const SEAM: f32 = GAP + 6.;
const RADIUS: f32 = 14.;
/// An isle's padding: the header's buttons sit closer to the corner than the
/// body is to the edge, which `BODY_RIGHT` makes up.
const PAD_TOP: f32 = 8.;
const PAD_LEFT: f32 = 14.;
const PAD_RIGHT: f32 = 8.;
const PAD_BOTTOM: f32 = 14.;
const BODY_RIGHT: f32 = 6.;
const HEADER_H: f32 = 24.;
const HEADER_GAP: f32 = 6.;
/// How long an isle takes to reach a new rectangle, on [`FLIGHT`]: mtk fits
/// the spring to the duration, so it lands at about a third of it.
pub(super) const MOVE_MS: f64 = 520.;
/// How far the pointer must go before a pressed title lifts its isle; a
/// click or a double click stays a click.
const LIFT: f32 = 5.;
/// Over another isle, how close to an edge (in parts of its size) the
/// pointer must be to drop beside it there; nearer the middle, the two swap.
const EDGE: f32 = 0.28;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IsleKind {
    NowPlaying,
    Lyrics,
    Queue,
    Visualizer,
    Albums,
    Tracks,
    Artists,
    Genres,
    /// One album in detail.
    Album(Id),
    /// One artist in detail.
    Artist(Id),
    /// One genre in detail.
    Genre(Id),
}

impl IsleKind {
    pub const ALL: [IsleKind; 8] = [
        IsleKind::NowPlaying,
        IsleKind::Lyrics,
        IsleKind::Queue,
        IsleKind::Visualizer,
        IsleKind::Albums,
        IsleKind::Tracks,
        IsleKind::Artists,
        IsleKind::Genres,
    ];

    pub fn name(self) -> &'static str {
        match self {
            IsleKind::NowPlaying => "Now playing",
            IsleKind::Lyrics => "Lyrics",
            IsleKind::Queue => "Queue",
            IsleKind::Visualizer => "Visualizer",
            IsleKind::Albums => "Albums",
            IsleKind::Tracks => "Tracks",
            IsleKind::Artists => "Artists",
            IsleKind::Genres => "Genres",
            IsleKind::Album(_) => "Album",
            IsleKind::Artist(_) => "Artist",
            IsleKind::Genre(_) => "Genre",
        }
    }

    /// The ways a lens can order or group what it shows, for the chips in
    /// its title; the first is the default. Other isles have none.
    pub fn orders(self) -> &'static [&'static str] {
        match self {
            IsleKind::Albums => &["a–z", "year", "artist", "genre", "color", "plays"],
            IsleKind::Tracks => &["recent", "title", "artist", "length", "plays", "liked"],
            IsleKind::Artists | IsleKind::Genres => &["tracks", "a–z", "plays"],
            _ => &[],
        }
    }

    /// A lens shows the library a certain way: there can be several of one
    /// kind, each ordered its own way.
    pub fn is_lens(self) -> bool {
        !self.orders().is_empty()
    }

    /// Whether `self` and `other` are the same kind, whatever their subject:
    /// there is one detail isle of each kind, whose subject changes.
    fn same_kind(self, other: IsleKind) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    fn blurb(self) -> &'static str {
        match self {
            IsleKind::NowPlaying => "Cover, title and controls",
            IsleKind::Lyrics => "Synced lines of the current track",
            IsleKind::Queue => "What plays next",
            IsleKind::Visualizer => "The sound's shape",
            IsleKind::Albums => "Every album, as covers",
            IsleKind::Tracks => "Every track, as a table",
            IsleKind::Artists => "Everyone you listen to",
            IsleKind::Genres => "Every genre in your tags",
            IsleKind::Album(_) => "One album",
            IsleKind::Artist(_) => "One artist",
            IsleKind::Genre(_) => "One genre",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Isle {
    pub id: IsleId,
    pub kind: IsleKind,
    /// For a lens, which of its `orders` it uses.
    pub by: u8,
}

#[derive(Lens, Clone, Debug)]
pub struct StageState {
    pub layout: Layout,
    /// The isles on the stage, in the order they are drawn: the order they
    /// came in, whatever their place.
    pub isles: Vec<Isle>,
    next_id: u32,
    /// The isle grown over the whole stage.
    pub expanded: Option<IsleId>,
    /// Detail isles opened when the stage had no room, stacked so each
    /// can step back to the previous one until the stack is dismissed.
    floating: Vec<IsleId>,
    /// The stage's size in pixels, once laid out.
    pub size: Option<(f32, f32)>,
    /// Where the stage's top-left corner is in the window, to place the
    /// pointer on it.
    origin: (f32, f32),
    /// The seam being dragged, and the layout when the drag began.
    resizing: Option<(Gutter, Layout)>,
    /// The isle being moved by its title.
    moving: Option<Moving>,
    /// The add menu is open.
    pub adding: bool,
    /// The settings panel is open.
    pub settings: bool,
    /// The menu of a track, an album or an artist, or the last one there was.
    menu: Option<Menu>,
    menu_open: bool,
    /// The tag editor, or the last one there was.
    pub editor: Option<Editor>,
    editor_open: bool,
    pub notice: Notice,
    /// What the search field holds: every lens shows only what matches it.
    pub query: String,
    /// How tall each lyric line of this song is drawn, to scroll the one
    /// being sung into place.
    /// Each view of the lyrics measures its own lines: the Lyrics isle and
    /// Now playing's lyrics wrap them at different widths.
    lyric_heights: Signal<HashMap<IsleId, LineHeights>>,
    /// Lyrics moved by hand with the wheel, while they are. Only the column
    /// holding the lines reads how far: a move leaves the lines as they are.
    pub lyric_reading: Signal<Option<LyricReading>>,
    /// The song whose lyrics are read by hand.
    pub reading_song: Derived<Option<Id>>,
    /// When the wheel last moved the lyrics: they follow the song again a
    /// while after.
    pub lyric_turned_at: Option<Instant>,
    /// The touchpad's latest moves, for the glide once the fingers lift.
    lyric_strokes: Vec<(Instant, f32)>,
    /// Whether isles spring to their new rectangle. Off for the window's own
    /// resizing, which they follow at once.
    animate: bool,
    /// `layout.conf` as last written, to write it only when it changes.
    saved: String,
    /// Layout wanted be the desktop environment
    pub os_header_layout: HeaderLayout,
}

impl Default for StageState {
    /// The stage as it was left, or the first one.
    fn default() -> Self {
        let (layout, isles) = saved::load().unwrap_or_else(first_stage);
        StageState::with(layout, isles)
    }
}

impl StageState {
    /// A stage holding these isles, laid out so.
    fn with(layout: Layout, isles: Vec<Isle>) -> Self {
        let lyric_reading: Signal<Option<LyricReading>> = Signal::default();
        StageState {
            next_id: isles.iter().map(|i| i.id.0).max().unwrap_or(0) + 1,
            saved: saved::serialize(&layout, &isles),
            layout,
            isles,
            expanded: None,
            floating: Vec::new(),
            size: None,
            origin: (0., 0.),
            resizing: None,
            moving: None,
            lyric_heights: Signal::default(),
            reading_song: {
                let reading = lyric_reading.clone();
                derived(move || reading.get().map(|r| r.song))
            },
            lyric_reading,
            lyric_turned_at: None,
            lyric_strokes: Vec::new(),
            adding: false,
            settings: false,
            menu: None,
            menu_open: false,
            editor: None,
            editor_open: false,
            notice: Notice::default(),
            query: String::new(),
            animate: true,
            os_header_layout: HeaderLayout::default(),
        }
    }
}

impl StageState {
    /// `id` is the only isle on the stage. A floating isle is off the
    /// stage, so it can always be closed.
    pub fn is_last(&self, id: IsleId) -> bool {
        !self.is_floating(id)
            && matches!(self.layout.cols.as_slice(), [col] if col.slots.len() == 1)
    }

    /// Writes the stage to `layout.conf` when its arrangement changed. Not
    /// in the middle of a drag: once, when it ends.
    pub fn persist(&mut self) {
        if self.resizing.is_some() || self.moving.is_some() {
            return;
        }
        let text = saved::serialize(&self.layout, &self.isles);
        if text == self.saved {
            return;
        }
        if let Err(e) = saved::save(&self.layout, &self.isles) {
            log::warn!("cannot save the stage: {e}");
        }
        self.saved = text;
    }
}

/// The stage on a first run: the player and its queue, two lenses, the
/// visualizer and the lyrics.
fn first_stage() -> (Layout, Vec<Isle>) {
    {
        use IsleKind::*;
        let isles: Vec<Isle> = [NowPlaying, Queue, Albums, Tracks, Visualizer, Lyrics]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| Isle {
                by: 0,
                id: IsleId(i as u32 + 1),
                kind,
            })
            .collect();
        let id = |i: usize| isles[i].id;
        let layout = Layout {
            cols: vec![
                Column {
                    w: 5,
                    slots: vec![Slot { id: id(0), h: 4 }, Slot { id: id(1), h: 2 }],
                },
                Column {
                    w: 4,
                    slots: vec![Slot { id: id(2), h: 3 }, Slot { id: id(3), h: 3 }],
                },
                Column {
                    w: 3,
                    slots: vec![Slot { id: id(4), h: 3 }, Slot { id: id(5), h: 3 }],
                },
            ],
        };
        (layout, isles)
    }
}

#[derive(Clone, Debug)]
pub enum StageMsg {
    /// The stage was laid out at this position in the window, at this size.
    Resized {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// A seam is dragged; the offset is in pixels from where it was grabbed.
    Seam(Gutter, DragPhase, (f32, f32)),
    /// An isle is dragged by its title: how far from where it was grabbed,
    /// and where the pointer is in the window. Only sent once the pointer
    /// has gone [`LIFT`] pixels.
    Move {
        id: IsleId,
        end: bool,
        offset: (f32, f32),
        pointer: (f32, f32),
    },
    Close(IsleId),
    /// Grows the isle over the stage, or folds it back.
    ToggleExpand(IsleId),
    ToggleAdd,
    Add(IsleKind),
    /// From an isle's controls, for the player.
    Player(PlayerUiMsg),
    /// Opens or closes the settings panel.
    ToggleSettings,
    /// A track, an album or an artist was right-clicked.
    OpenMenu(Menu),
    CloseMenu,
    /// An item of the menu was clicked: closes it, and does this.
    Pick(Box<StageMsg>),
    /// Reads the tags of a track or an album, to edit them.
    EditTags(Subject),
    /// They were read.
    OpenEditor(Box<Editor>),
    EditField(Field, String),
    /// The names suggested for the field typed in.
    Suggest(SuggestMsg),
    EditLyrics(LyricsMsg),
    /// Asks for a picture to be the cover.
    PickCover,
    /// The one picked for the form with this id, if any.
    CoverPicked(uuid::Uuid, Option<Result<NewCover, String>>),
    /// Goes back to the cover it has.
    RemoveCover,
    KeepCover,
    /// Moves the file of a track to the system's trash.
    Trash(Id),
    /// Says this at the bottom of the stage, until [`StageMsg::HideNotice`].
    Notice(String),
    HideNotice(u32),
    /// Writes what was changed.
    SaveTags,
    /// It is done, but for these files.
    TagsSaved(Vec<(std::path::PathBuf, String)>),
    CloseEditor,
    /// Likes the song, or stops liking it.
    ToggleLike(Id),
    /// A change in the settings panel, for the app to apply and save.
    Settings(settings::SettingsMsg),
    /// Plays these songs, from the one at this index, or all of them
    /// shuffled.
    PlaySongs {
        songs: std::sync::Arc<Vec<Id>>,
        start: usize,
        shuffle: bool,
    },
    /// The search field changed.
    Search(String),
    /// A lens's chip was picked: order or group it this way.
    SetBy(IsleId, u8),
    /// Grows an isle of this kind over the stage, bringing it back first
    /// if it was closed.
    Summon(IsleKind),
    /// Shows an album, an artist or a genre (`IsleKind::Album`...) in its
    /// detail isle, opened beside the isle `from` if there is none yet.
    Open {
        kind: IsleKind,
        from: IsleId,
    },
    /// A lyric line of this song was laid out this tall.
    LyricHeight(IsleId, Id, usize, f32),
    /// The wheel over this song's lyrics: moves them by `delta`, keeping
    /// the move within `min..=max`.
    LyricsWheel {
        song: Id,
        delta: f32,
        touchpad: bool,
        /// The touchpad's fingers lifted.
        lifted: bool,
        min: f32,
        max: f32,
    },
    /// The lyrics follow the song again.
    LyricsFollow,
    /// Steps back one level in the floating isle stack.
    Back,
    /// Escape: puts back an isle being moved, else closes the menu, the add
    /// menu or settings, else steps back in the floating stack, else folds the grown
    /// isle back.
    Dismiss,
}

/// How tall an isle draws each lyric line of a song.
#[derive(Clone, Debug, Default)]
struct LineHeights {
    song: Id,
    heights: Vec<f32>,
    /// They were just measured: the lines are placed at once, the spring being
    /// for the sung line moving on.
    snap: bool,
}

/// Lyrics read by hand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LyricReading {
    pub song: Id,
    /// How far they are from where they follow the song.
    pub moved: f32,
    /// How they get there.
    pub motion: LyricMotion,
}

/// How lyrics read by hand move to their next place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LyricMotion {
    /// Under the fingers on a touchpad: no delay.
    Direct,
    /// A wheel's notch, or the touchpad's momentum: easing out over this
    /// many milliseconds.
    Glide(f32),
}

/// A notch's push, in px/s per px of delta, and how fast pushes die away,
/// as in mtk's scroll views.
const WHEEL_PUSH: f32 = 45.;
const FRICTION: f32 = 4.8;
/// How long a glide eases out: about when the push has died away.
const GLIDE_MS: f32 = 620.;
/// The touchpad moves its speed is taken from, before the fingers lift.
const STROKE_WINDOW: Duration = Duration::from_millis(100);

impl StageState {
    /// The sung line moved on: lyrics spring to it, wherever their lines
    /// were measured.
    pub fn lyric_line_moved(&mut self) {
        self.lyric_heights.update_if_changed(|isles| {
            let snapping = isles.values().any(|l| l.snap);
            isles.values_mut().for_each(|l| l.snap = false);
            snapping
        });
    }

    /// Whether this lyric line is known to be this tall.
    fn lyric_height_is(&self, isle: IsleId, song: Id, line: usize, h: f32) -> bool {
        self.lyric_heights.with_untracked(|isles| {
            isles
                .get(&isle)
                .filter(|l| l.song == song)
                .and_then(|l| l.heights.get(line))
                .is_some_and(|known| (known - h).abs() < 0.5)
        })
    }

    fn cell_size(&self) -> (f32, f32) {
        let (w, h) = self.size.unwrap_or((COLS as f32, ROWS as f32));
        (
            (w - 2. * PAD).max(0.) / COLS as f32,
            (h - 2. * PAD).max(0.) / ROWS as f32,
        )
    }

    fn top_floating(&self) -> Option<IsleId> {
        self.floating.last().copied()
    }

    fn is_floating(&self, id: IsleId) -> bool {
        self.floating.contains(&id)
    }

    fn active_overlay(&self) -> Option<IsleId> {
        self.top_floating().or(self.expanded)
    }

    fn pop_floating(&mut self) -> bool {
        let Some(id) = self.floating.pop() else {
            return false;
        };
        self.isles.retain(|i| i.id != id);
        true
    }

    /// An album whose name or artist changed is a new one: its isle follows
    /// its tracks to it.
    pub fn follow_albums(&mut self, before: &Orchestra, now: &Orchestra) {
        for isle in &mut self.isles {
            let IsleKind::Album(id) = isle.kind else {
                continue;
            };
            let Some(old) = before
                .get_album(&id)
                .filter(|_| now.get_album(&id).is_none())
            else {
                continue;
            };
            let songs = isles::album_songs(old, before);
            let moved = songs.iter().find_map(|song| now.get_song(&song.id)?.album);
            if let Some(album) = moved {
                isle.kind = IsleKind::Album(album);
            }
        }
    }

    fn clear_floating(&mut self) {
        if self.floating.is_empty() {
            return;
        }
        let ids: Vec<IsleId> = std::mem::take(&mut self.floating);
        self.isles.retain(|i| !ids.contains(&i.id));
    }

    /// Whether Escape has something to close.
    pub fn can_dismiss(&self) -> bool {
        self.moving.is_some()
            || self.menu_open
            || self.editor_open
            || self.adding
            || self.settings
            || self.expanded.is_some()
            || !self.floating.is_empty()
    }

    /// Whether `id` covers the whole stage: grown, or floating.
    fn over_stage(&self, id: IsleId) -> bool {
        self.expanded == Some(id) || self.is_floating(id)
    }

    /// Shows `kind`'s subject in the detail isle of its kind: the one on the
    /// stage, or a new one beside `from` (or anywhere there is room, or
    /// stacked over the stage when there is none or an overlay is open).
    fn open(&mut self, kind: IsleKind, from: IsleId) {
        if self.expanded.is_none() && self.floating.is_empty() {
            if let Some(isle) = self.isles.iter_mut().find(|i| i.kind.same_kind(kind)) {
                isle.kind = kind;
                return;
            }
            let id = IsleId(self.next_id);
            self.next_id += 1;
            self.isles.push(Isle { id, kind, by: 0 });
            let (cw, ch) = self.cell_size();
            let wide = self
                .layout
                .cells()
                .into_iter()
                .find(|(i, _)| *i == from)
                .is_some_and(|(_, c)| c.w as f32 * cw >= c.h as f32 * ch);
            let sides = if wide {
                [Side::Right, Side::Bottom]
            } else {
                [Side::Bottom, Side::Right]
            };
            let placed = sides.into_iter().any(|s| self.layout.split(from, id, s))
                || self.layout.place(id, cw / ch.max(1.));
            if !placed {
                self.floating.push(id);
            }
            return;
        }
        if self
            .top_floating()
            .and_then(|top| self.isles.iter().find(|i| i.id == top))
            .is_some_and(|i| i.kind == kind)
        {
            return;
        }
        let id = IsleId(self.next_id);
        self.next_id += 1;
        self.isles.push(Isle { id, kind, by: 0 });
        self.floating.push(id);
    }

    fn rect_of(&self, id: IsleId) -> Option<Px> {
        let (_, c) = self.layout.cells().into_iter().find(|(i, _)| *i == id)?;
        Some(isle_px(c, self.cell_size()))
    }

    /// The isle `id`, held by its title, follows the pointer. Where it lands
    /// depends only on where the pointer is over the layout it was lifted
    /// from: near an edge of another isle, beside it there; nearer its
    /// middle, in its place (the two swap); over its own old place, back
    /// there. Over a gap, nothing changes.
    ///
    /// Testing against the layout on screen instead, which already makes way,
    /// makes the target move from under the pointer.
    fn follow(&mut self, id: IsleId, offset: (f32, f32), pointer: (f32, f32)) {
        if self.moving.as_ref().is_none_or(|m| m.id != id) {
            let Some(from) = self.rect_of(id) else {
                return;
            };
            self.moving = Some(Moving {
                id,
                base: self.layout.clone(),
                from,
                offset,
            });
        }
        let m = self.moving.as_mut().unwrap();
        m.offset = offset;
        let base = m.base.clone();

        let (px, py) = (pointer.0 - self.origin.0, pointer.1 - self.origin.1);
        let cell = self.cell_size();
        let Some((target, r)) = base
            .cells()
            .into_iter()
            .map(|(i, c)| (i, isle_px(c, cell)))
            .find(|(_, r)| px >= r.x && px < r.x + r.w && py >= r.y && py < r.y + r.h)
        else {
            return;
        };
        if target == id {
            self.layout = base;
            return;
        }
        let (u, v) = ((px - r.x) / r.w.max(1.), (py - r.y) / r.h.max(1.));
        let edges = [
            (u, Side::Left),
            (1. - u, Side::Right),
            (v, Side::Top),
            (1. - v, Side::Bottom),
        ];
        let (near, side) = edges
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        let mut layout = base;
        let moved = if near < EDGE {
            layout.move_to(id, target, side)
        } else {
            layout.swap(id, target)
        };
        if moved {
            self.layout = layout;
        }
    }

    pub fn on_stage(&self, kind: IsleKind) -> bool {
        self.isles.iter().any(|i| i.kind == kind)
    }

    pub fn update(&mut self, msg: StageMsg) {
        self.animate = true;
        match msg {
            StageMsg::Resized { x, y, w, h } => {
                self.animate = self.size.is_none();
                self.size = Some((w, h));
                self.origin = (x, y);
            }
            StageMsg::Move {
                id,
                end,
                offset,
                pointer,
            } => {
                if self.expanded.is_some() || !self.floating.is_empty() {
                    return;
                }
                self.follow(id, offset, pointer);
                if end {
                    // Lands where the others made room.
                    self.moving = None;
                }
            }
            StageMsg::Seam(gutter, phase, (dx, dy)) => {
                if phase == DragPhase::Start {
                    self.resizing = Some((gutter, self.layout.clone()));
                    return;
                }
                let Some((held, base)) = self.resizing.clone() else {
                    return;
                };
                if held != gutter {
                    return;
                }
                let (cw, ch) = self.cell_size();
                let units = match gutter {
                    Gutter::Col(_) => dx / cw.max(1.),
                    Gutter::Row { .. } => dy / ch.max(1.),
                };
                let mut layout = base;
                layout.nudge(gutter, units.round() as i32);
                self.layout = layout;
                if phase == DragPhase::End {
                    self.resizing = None;
                }
            }
            StageMsg::Close(id) if self.is_floating(id) => {
                self.clear_floating();
            }
            StageMsg::Close(id) => {
                if self.layout.remove(id) {
                    self.isles.retain(|i| i.id != id);
                    if self.expanded == Some(id) {
                        self.expanded = None;
                    }
                }
            }
            // A floating isle has no place to fold back to.
            StageMsg::ToggleExpand(id) if self.is_floating(id) => {
                self.clear_floating();
            }
            StageMsg::ToggleExpand(id) => {
                self.expanded = if self.expanded == Some(id) {
                    None
                } else {
                    Some(id)
                };
            }
            StageMsg::ToggleAdd => {
                self.adding = !self.adding;
                self.settings = false;
            }
            StageMsg::ToggleSettings => {
                self.settings = !self.settings;
                self.adding = false;
            }
            StageMsg::Add(kind) => {
                if !kind.is_lens() && self.on_stage(kind) {
                    return;
                }
                let id = IsleId(self.next_id);
                let (cw, ch) = self.cell_size();
                if self.layout.place(id, cw / ch.max(1.)) {
                    self.next_id += 1;
                    self.isles.push(Isle { id, kind, by: 0 });
                    self.adding = false;
                    self.expanded = None;
                    self.clear_floating();
                }
            }
            // Handled by the app.
            StageMsg::Player(_)
            | StageMsg::PlaySongs { .. }
            | StageMsg::Settings(_)
            | StageMsg::Pick(_)
            | StageMsg::EditTags(_)
            | StageMsg::Trash(_)
            | StageMsg::PickCover
            | StageMsg::SaveTags
            | StageMsg::ToggleLike(_) => {}
            StageMsg::OpenMenu(menu) => {
                self.menu = Some(menu);
                self.menu_open = true;
            }
            StageMsg::CloseMenu => self.menu_open = false,
            StageMsg::OpenEditor(editor) => {
                self.editor = Some(*editor);
                self.editor_open = true;
            }
            StageMsg::EditField(field, text) => {
                if let Some(editor) = &mut self.editor {
                    editor.set(field, text);
                }
            }
            StageMsg::Suggest(msg) => {
                if let Some(editor) = &mut self.editor {
                    editor.suggest(msg);
                }
            }
            StageMsg::CoverPicked(id, cover) => {
                if let Some(editor) = &mut self.editor {
                    editor.picked(id, cover);
                }
            }
            StageMsg::EditLyrics(msg) => {
                if let Some(editor) = &mut self.editor {
                    editor.edit_lyrics(msg);
                }
            }
            StageMsg::Notice(text) => {
                self.notice = Notice {
                    text,
                    nth: self.notice.nth + 1,
                    open: true,
                };
            }
            // A later one has its own time.
            StageMsg::HideNotice(nth) => self.notice.open &= self.notice.nth != nth,
            StageMsg::RemoveCover => {
                if let Some(editor) = &mut self.editor {
                    editor.remove_cover();
                }
            }
            StageMsg::KeepCover => {
                if let Some(editor) = &mut self.editor {
                    editor.keep_cover();
                }
            }
            StageMsg::TagsSaved(failed) => {
                if self.editor.as_mut().is_some_and(|e| e.saved(failed)) {
                    self.editor_open = false;
                }
            }
            // It stays until the files are written, to say how that went.
            StageMsg::CloseEditor => {
                self.editor_open = self.editor.as_ref().is_some_and(Editor::is_saving);
            }
            StageMsg::Open { kind, from } => self.open(kind, from),
            StageMsg::Search(q) => self.query = q,
            StageMsg::SetBy(id, by) => {
                if let Some(isle) = self.isles.iter_mut().find(|i| i.id == id) {
                    isle.by = by;
                }
            }
            StageMsg::Summon(kind) => {
                self.adding = false;
                if let Some(id) = self
                    .isles
                    .iter()
                    .find(|i| !self.is_floating(i.id) && i.kind.same_kind(kind))
                    .map(|i| i.id)
                {
                    self.clear_floating();
                    self.expanded = Some(id);
                    return;
                }
                if self
                    .top_floating()
                    .and_then(|top| self.isles.iter().find(|i| i.id == top))
                    .is_some_and(|i| i.kind.same_kind(kind))
                {
                    return;
                }
                let id = IsleId(self.next_id);
                self.next_id += 1;
                self.isles.push(Isle { id, kind, by: 0 });
                let (cw, ch) = self.cell_size();
                if self.floating.is_empty() && self.layout.place(id, cw / ch.max(1.)) {
                    self.expanded = Some(id);
                } else {
                    self.floating.push(id);
                }
            }
            StageMsg::Back => {
                self.pop_floating();
            }
            StageMsg::LyricsWheel {
                song,
                delta,
                touchpad,
                lifted,
                min,
                max,
            } => {
                let moved = self
                    .lyric_reading
                    .get_untracked()
                    .filter(|r| r.song == song)
                    .map_or(0., |r| r.moved);
                let now = Instant::now();
                // As mtk's scroll views move: a touchpad follows the fingers,
                // then glides on at their speed; a wheel's notch pushes, the
                // push dying away (see `KineticTracker`, friction 4.8).
                let (by, motion) = if !touchpad {
                    (delta * WHEEL_PUSH / FRICTION, LyricMotion::Glide(GLIDE_MS))
                } else if lifted {
                    self.lyric_strokes
                        .retain(|(at, _)| now.duration_since(*at) < STROKE_WINDOW);
                    let speed = self.lyric_strokes.iter().map(|(_, d)| d).sum::<f32>()
                        / STROKE_WINDOW.as_secs_f32();
                    self.lyric_strokes.clear();
                    (speed / FRICTION, LyricMotion::Glide(GLIDE_MS))
                } else {
                    self.lyric_strokes.push((now, delta));
                    self.lyric_strokes
                        .retain(|(at, _)| now.duration_since(*at) < STROKE_WINDOW);
                    (delta, LyricMotion::Direct)
                };
                self.lyric_reading.set(Some(LyricReading {
                    song,
                    moved: (moved + by).clamp(min, max.max(min)),
                    motion,
                }));
                self.lyric_turned_at = Some(now);
            }
            StageMsg::LyricsFollow => {
                self.lyric_reading.set(None);
                self.lyric_line_moved();
            }
            StageMsg::LyricHeight(isle, song, i, h) => {
                if self.lyric_height_is(isle, song, i, h) {
                    return;
                }
                self.lyric_heights.update(|isles| {
                    let lines = isles
                        .entry(isle)
                        .and_modify(|l| {
                            if l.song != song {
                                l.heights.clear();
                            }
                        })
                        .or_default();
                    lines.song = song;
                    lines.snap = true;
                    if lines.heights.len() <= i {
                        lines.heights.resize(i + 1, 0.);
                    }
                    lines.heights[i] = h;
                });
            }
            StageMsg::Dismiss => {
                if let Some(m) = self.moving.take() {
                    self.layout = m.base;
                } else if self.menu_open {
                    self.menu_open = false;
                } else if self.editor_open {
                    let suggesting = self.editor.as_ref().is_some_and(Editor::is_suggesting);
                    self.update(if suggesting {
                        StageMsg::Suggest(SuggestMsg::Close)
                    } else {
                        StageMsg::CloseEditor
                    });
                } else if self.adding {
                    self.adding = false;
                } else if self.settings {
                    self.settings = false;
                } else if self.pop_floating() {
                } else {
                    self.expanded = None;
                }
            }
        }
    }
}

/// An isle held by its title.
#[derive(Clone, Debug)]
struct Moving {
    id: IsleId,
    /// The layout when it was lifted: each place it could land is worked
    /// out from this one, so passing over isles leaves no trace.
    base: Layout,
    /// Where it was when lifted, and how far the pointer has taken it.
    from: Px,
    offset: (f32, f32),
}

/// Pixel rectangle, from the stage's top-left corner.
#[derive(Clone, Copy, Debug)]
struct Px {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn isle_px(c: Cells, (cw, ch): (f32, f32)) -> Px {
    Px {
        x: PAD + c.x as f32 * cw + GAP / 2.,
        y: PAD + c.y as f32 * ch + GAP / 2.,
        w: (c.w as f32 * cw - GAP).max(0.),
        h: (c.h as f32 * ch - GAP).max(0.),
    }
}

fn seam_px(gutter: Gutter, c: Cells, (cw, ch): (f32, f32)) -> Px {
    let r = isle_px(c, (cw, ch));
    match gutter {
        Gutter::Col(_) => Px {
            x: PAD + c.x as f32 * cw - SEAM / 2.,
            y: r.y,
            w: SEAM,
            h: c.h as f32 * ch - GAP,
        },
        Gutter::Row { .. } => Px {
            x: r.x,
            y: PAD + c.y as f32 * ch - SEAM / 2.,
            w: r.w,
            h: SEAM,
        },
    }
}

/// A box at `r` on the stage, moving to it on the spring when `animate`.
fn placed(r: Px, animate: bool) -> Style {
    Style::new()
        .position(PositionStrategy::absolute().top(r.y).left(r.x))
        .width(Size::px(r.w))
        .height(Size::px(r.h))
        // A near-instant transition rather than none, so the next spring
        // starts from where the box is, not from where it last sprang to.
        .transition(
            TransitionProperty::All,
            if animate { MOVE_MS } else { 1. },
            Curve::spring(FLIGHT),
        )
}

fn icon<Msg: 'static>(
    data: &str,
    color: mtk::Color,
    size: f32,
) -> impl View<StageState, Message = Msg> + use<Msg> {
    svg(SvgData::from_str(data).unwrap())
        .color(color)
        .stroke_width(2.)
        .fit(ObjectFit::Contain)
        .style(Style::new().width(Size::px(size)).height(Size::px(size)))
}

/// A small square button holding an icon, faint until hovered.
fn icon_button(
    data: &str,
    fg: mtk::Color,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    container((icon(data, fg, 14.),))
        .style(
            Style::new()
                .padding(Edges::all(5.))
                .corner_radius(7.)
                .opacity(0.4)
                .on_hover(move |s| s.opacity(1.).bg_color(fg.with_alpha(18)))
                .on_active(|s| s.scale(0.9))
                .transition(TransitionProperty::All, 140., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(msg.clone()))
}

/// The width of the outline of the field typed in.
const FOCUS_RING: f32 = 1.5;

fn label(size: f32, weight: FontWeight, color: mtk::Color) -> TextStyle {
    TextStyle::new()
        .font_size(size)
        .font_weight(weight)
        .font_family(InterVariable.name())
        .color(color)
        .wrap(false)
}

fn isle_view(
    isle: Isle,
    cells: Cells,
    state: &StageState,
    data: &StageData,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let cell = state.cell_size();
    let expanded = state.over_stage(isle.id);
    let active = state.active_overlay();
    let hidden = active.is_some_and(|a| a != isle.id);
    let lifted = state.moving.as_ref().filter(|m| m.id == isle.id);
    let r = if let Some(m) = lifted {
        Px {
            x: m.from.x + m.offset.0,
            y: m.from.y + m.offset.1,
            ..m.from
        }
    } else if expanded {
        isle_px(
            Cells {
                x: 0,
                y: 0,
                w: COLS,
                h: ROWS,
            },
            cell,
        )
    } else {
        isle_px(cells, cell)
    };
    // Grown over the stage, the player and the lyrics take the cover's
    // color, as the full player does; on the stage, every isle is plain.
    let cover = (expanded && matches!(isle.kind, IsleKind::NowPlaying | IsleKind::Lyrics))
        .then(|| data.now_playing())
        .flatten()
        .map(|np| (np.bg, np.fg));
    let (bg, fg) = cover.unwrap_or((theme.bg(), theme.fg()));

    // The title, up to the buttons: double-click it to grow the isle or fold
    // it back.
    let meta = isles::meta(isle.kind, isle.by, state, data);
    let title = row((
        text(isle.kind.name()).style(Style::new().set_text_style(label(
            12.,
            FontWeight::SEMI_BOLD,
            fg.with_alpha(210),
        ))),
        text(&meta).style(
            Style::new().set_text_style(
                TextStyle::new()
                    .font_size(11.)
                    .font_family(Iosevka.name())
                    .color(fg.with_alpha(110))
                    .wrap(false)
                    .ellipsis(Ellipsis::End),
            ),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .gap(8.)
            .align_items(AlignItems::Center)
            .cursor(if lifted.is_some() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            }),
    )
    // Silent until the pointer has gone LIFT pixels, so that a click or a
    // double click on the title does not nudge the isle.
    .on_drag(move |s: &StageState, d| {
        let (dx, dy) = d.total_delta;
        let held = s.moving.as_ref().is_some_and(|m| m.id == isle.id);
        let far = held || dx.hypot(dy) >= LIFT;
        (far && d.phase != DragPhase::Start).then_some(StageMsg::Move {
            id: isle.id,
            end: d.phase == DragPhase::End,
            offset: d.total_delta,
            pointer: d.current_pos,
        })
    })
    .on_double_click(move |_, _| Some(StageMsg::ToggleExpand(isle.id)));

    let back = state
        .floating
        .iter()
        .position(|&id| id == isle.id)
        .is_some_and(|pos| pos > 0)
        .then(|| icon_button(icons::CHEVRON_LEFT, fg, StageMsg::Back));

    // A lens's ways of showing, all of them when the header has room beside
    // the title, else the one in use, which moves to the next when clicked.
    // Widths are guessed from the words: the header is built before it is
    // measured.
    let orders = isle.kind.orders();
    let chip_w = |name: &str| name.chars().count() as f32 * 5.6 + 16.;
    let all_w: f32 = orders.iter().map(|o| chip_w(o)).sum();
    let title_w = isle.kind.name().len() as f32 * 7.4 + meta.len() as f32 * 6.8 + 8.;
    let buttons_w = if back.is_some() { 88. } else { 56. };
    let room = r.w - 2. - PAD_LEFT - PAD_RIGHT - buttons_w - title_w - 16.;
    let shown: Vec<usize> = if all_w <= room {
        (0..orders.len()).collect()
    } else if r.w >= 220. {
        vec![(isle.by as usize).min(orders.len().saturating_sub(1))]
    } else {
        Vec::new()
    };
    let cycle = shown.len() == 1 && orders.len() > 1;
    let chips = (!orders.is_empty() && !shown.is_empty()).then(|| {
        row(keyed_sequence(shown.into_iter().map(|i| {
            let name = orders[i];
            let on = isle.by as usize == i;
            let to = if cycle { (i + 1) % orders.len() } else { i };
            keyed(
                i,
                row((
                    text(name).style(Style::new().set_text_style(label(
                        11.,
                        FontWeight::MEDIUM,
                        fg.with_alpha(if on { 230 } else { 120 }),
                    ))),
                    cycle.then(|| icon::<StageMsg>(icons::CHEVRON_DOWN, fg.with_alpha(160), 10.)),
                ))
                .style(
                    Style::new()
                        .gap(3.)
                        .align_items(AlignItems::Center)
                        .padding(Edges::symmetric(8., 3.))
                        .corner_radius(99.)
                        .bg_color(if on {
                            fg.with_alpha(22)
                        } else {
                            rgba!(0, 0, 0, 0)
                        })
                        .on_hover(move |s| s.bg_color(fg.with_alpha(16)))
                        .transition(TransitionProperty::Background, 120., Curve::ease_out()),
                )
                .on_event(EventKind::Click, move |_| {
                    Some(StageMsg::SetBy(isle.id, to as u8))
                }),
            )
        })))
        .style(
            Style::new()
                .gap(2.)
                .align_items(AlignItems::Center)
                .flex_shrink(0.),
        )
    });

    let header = row((
        back,
        title,
        chips,
        icon_button(
            if expanded {
                icons::MINIMIZE
            } else {
                icons::MAXIMIZE
            },
            fg,
            StageMsg::ToggleExpand(isle.id),
        ),
        // The last isle on the stage stays: there would be nothing left.
        (!state.is_last(isle.id)).then(|| icon_button(icons::X, fg, StageMsg::Close(isle.id))),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(HEADER_H))
            .flex_shrink(0.)
            .gap(8.)
            .align_items(AlignItems::Center),
    );

    // The room left under the header, inside the isle's border and padding.
    let room = Room {
        w: (r.w - 2. - PAD_LEFT - PAD_RIGHT - BODY_RIGHT).max(0.),
        h: (r.h - 2. - PAD_TOP - PAD_BOTTOM - HEADER_H - HEADER_GAP).max(0.),
        fg,
        bg,
        expanded,
        hidden,
        id: isle.id,
    };
    // Not clipped: the isle's own clip bounds it, and a body flush with its
    // edge (the cover) keeps its shadow over the isle's padding. Lists
    // scroll and clip themselves.
    let body = container((isles::body(isle.kind, isle.by, room, state, data),)).style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .padding(Edges::all(0.).right(BODY_RIGHT)),
    );

    // Fades in once, when the isle comes on the stage. A keyframe's style
    // stands for the node's whole style, so each carries the layout.
    let inner = Style::new()
        .width(Size::Fill)
        .height(Size::Fill)
        .gap(HEADER_GAP);
    let entrance = Keyframes::new()
        .keyframe(0.0, inner.clone().opacity(0.).scale(0.97))
        .keyframe(1.0, inner.clone().opacity(1.).scale(1.))
        .duration_ms(260.)
        .curve(Curve::ease_out());
    let content = column((header, body))
        .style(inner)
        .animate_keyframes(entrance);

    // Held, it follows the pointer at once, above the others, with a
    // shadow; let go, it springs into its slot.
    let style = placed(r, state.animate && lifted.is_none())
        .padding(
            Edges::all(PAD_TOP)
                .left(PAD_LEFT)
                .right(PAD_RIGHT)
                .bottom(PAD_BOTTOM),
        )
        .bg_color(bg)
        .border(1., if cover.is_some() { bg } else { theme.border() })
        .corner_radius(RADIUS)
        .overflow(Overflow::Hidden);
    let style = if lifted.is_some() {
        style.box_shadow(BoxShadow::new(rgba!(0, 0, 0, 90)).offset(0., 14.).blur(32.))
    } else {
        style
    };
    container((content,)).style(
        style
            .z_index(if lifted.is_some() {
                3
            } else if active == Some(isle.id) {
                2
            } else {
                1
            })
            .opacity(if hidden { 0. } else { 1. })
            .scale(if hidden { 0.97 } else { 1. })
            .pointer_events(if hidden {
                PointerEvents::None
            } else {
                PointerEvents::Auto
            }),
    )
}

/// A seam between two isles: drag it to resize both. It shows while hovered
/// or held.
fn seam_view(
    gutter: Gutter,
    cells: Cells,
    state: &StageState,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let r = seam_px(gutter, cells, state.cell_size());
    let held = state.resizing.as_ref().is_some_and(|(g, _)| *g == gutter);
    let tint = theme.fg().with_alpha(if held { 40 } else { 0 });
    let cursor = match gutter {
        Gutter::Col(_) => CursorIcon::ColResize,
        Gutter::Row { .. } => CursorIcon::RowResize,
    };
    spacer()
        .style(
            placed(r, state.animate)
                .corner_radius(SEAM / 2.)
                .bg_color(tint)
                .cursor(cursor)
                .on_hover(move |s| s.bg_color(theme.fg().with_alpha(if held { 40 } else { 20 })))
                .pointer_events(PointerEvents::Auto),
        )
        .on_drag(move |_, d| Some(StageMsg::Seam(gutter, d.phase, d.total_delta)))
}

fn add_menu(state: &StageState, theme: Theme) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    let (cw, ch) = state.cell_size();
    let room = state
        .layout
        .clone()
        .place(IsleId(u32::MAX), cw / ch.max(1.));
    let missing: Vec<IsleKind> = IsleKind::ALL
        .into_iter()
        .filter(|k| k.is_lens() || !state.on_stage(*k))
        .collect();

    let note = if missing.is_empty() {
        Some("Every isle is on the stage")
    } else if !room {
        Some("No room left: close an isle first")
    } else {
        None
    };

    let items = keyed_sequence(missing.into_iter().map(|kind| {
        let item = column((
            text(kind.name()).style(Style::new().set_text_style(label(
                13.,
                FontWeight::MEDIUM,
                fg,
            ))),
            text(kind.blurb()).style(Style::new().set_text_style(label(
                11.,
                FontWeight::NORMAL,
                fg.with_alpha(120),
            ))),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .gap(2.)
                .padding(Edges::all(8.).left(10.))
                .corner_radius(8.)
                .opacity(if room { 1. } else { 0.4 })
                .on_hover(move |s| {
                    if room {
                        s.bg_color(fg.with_alpha(14))
                    } else {
                        s
                    }
                })
                .transition(TransitionProperty::Background, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| {
            room.then_some(StageMsg::Add(kind))
        });
        keyed(kind.name(), item)
    }));

    let note = note.map(|n| {
        text(n).style(
            Style::new()
                .padding(Edges::all(8.).left(10.))
                .set_text_style(label(12., FontWeight::NORMAL, fg.with_alpha(130))),
        )
    });

    column((column(items).style(Style::new().width(Size::Fill)), note)).style(
        Style::new()
            .position(
                PositionStrategy::absolute()
                    .top(BAR_HEIGHT - 4.)
                    .right(PAD + GAP / 2.),
            )
            .width(Size::px(250.))
            .padding(Edges::all(5.))
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(12.)
            .z_index(20)
            .pointer_events(PointerEvents::Auto),
    )
}

/// The bar above the stage: the name and the library's size, the search
/// field and the add menu. Its empty parts move the window, and a double
/// click on them maximizes it.
fn top_bar(
    state: &StageState,
    data: &StageData,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    let library = data.library.clone();
    // The caption buttons of Windows fill the bar up to the window's corner.
    let (button_style, right_padding) = if cfg!(target_os = "windows") {
        (ActionButtonsStyle::Windows, 0.)
    } else {
        (ActionButtonsStyle::Circles, PAD + GAP / 2.)
    };
    let add = row((
        icon(icons::PLUS, fg, 14.),
        text("Add").style(Style::new().set_text_style(label(13., FontWeight::MEDIUM, fg))),
    ))
    .style(
        Style::new()
            .gap(6.)
            .align_items(AlignItems::Center)
            .padding(Edges::all(6.).left(10.).right(12.))
            .corner_radius(8.)
            .bg_color(fg.with_alpha(if state.adding { 18 } else { 0 }))
            .on_hover(move |s| s.bg_color(fg.with_alpha(18)))
            .transition(TransitionProperty::Background, 120., Curve::ease_out()),
    )
    .on_event(EventKind::Click, |_| Some(StageMsg::ToggleAdd));

    let gear = container((icon(icons::SETTINGS, fg, 15.),))
        .style(
            Style::new()
                .padding(Edges::all(7.))
                .corner_radius(8.)
                .bg_color(fg.with_alpha(if state.settings { 18 } else { 0 }))
                .on_hover(move |s| s.bg_color(fg.with_alpha(18)))
                .transition(TransitionProperty::Background, 120., Curve::ease_out()),
        )
        .on_event(EventKind::Click, |_| Some(StageMsg::ToggleSettings));

    let search = input_text()
        .placeholder("Search the library".to_string())
        .style(
            Style::new()
                // Its own width, shrinking only when the window is narrow:
                // as `Fill` it shared the room with the spacers around it.
                .width(Size::px(320.))
                .min_width(180.)
                .flex_shrink(1.)
                .height(Size::px(30.))
                .padding(Edges::symmetric(14., 0.))
                .corner_radius(99.)
                .bg_color(theme.bg())
                .border(1., theme.slot_edge().with_alpha(0))
                .overflow(Overflow::Hidden)
                .set_text_style(
                    TextStyle::new()
                        .font_size(13.)
                        .font_family(InterVariable.name())
                        .color(fg),
                )
                .on_focus(|s| s.border(1., theme.slot_edge()))
                .focus_ring(FOCUS_RING, theme.focus()),
        )
        .adapt(StageState::query, StageMsg::Search);

    os_draggable(
        row((
            // LEFT ACTIONS BUTTONS
            action_buttons()
                .buttons(&state.os_header_layout.left_buttons())
                .button_style(button_style)
                .dominant_color(fg),
            svg(SvgData::from_str(BANNER).unwrap())
                .color(fg)
                .fit(ObjectFit::Contain)
                .style(
                    Style::new()
                        .width(Size::px(84.))
                        .height(Size::px(21.))
                        .flex_shrink(0.),
                ),
            scope(move || {
                text(&library.get().totals).style(
                    Style::new().set_text_style(
                        TextStyle::new()
                            .font_size(11.)
                            .font_family(Iosevka.name())
                            .color(fg.with_alpha(120))
                            .wrap(false),
                    ),
                )
            }),
            spacer().style(Style::new().width(Size::Fill)),
            search,
            spacer().style(Style::new().width(Size::Fill)),
            isles::volume(&data.player, fg),
            add,
            gear,
            // RIGHT ACTIONS BUTTONS
            action_buttons()
                .buttons(&state.os_header_layout.right_buttons())
                .button_style(button_style)
                .dominant_color(fg),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(BAR_HEIGHT))
                .flex_shrink(0.)
                .gap(12.)
                .align_items(AlignItems::Center)
                .padding(
                    Edges::all(0.)
                        .left(PAD + GAP / 2. + 4.)
                        .right(right_padding),
                ),
        ),
    )
}

/// What went wrong with something asked from a menu, which has closed since.
#[derive(Clone, Debug, Default)]
pub struct Notice {
    text: String,
    /// Tells it from the ones before.
    pub nth: u32,
    open: bool,
}

fn notice_view(notice: &str, theme: Theme) -> impl View<StageState, Message = StageMsg> + use<> {
    let words = text(notice).style(
        Style::new()
            .max_width(560.)
            .padding(Edges::symmetric(16., 10.))
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(12.)
            .set_text_style(label(12., FontWeight::MEDIUM, theme.fg()).wrap(true)),
    );
    row((words,)).style(
        Style::new()
            .position(PositionStrategy::absolute().bottom(24.).left(0.))
            .width(Size::percent(1.))
            .justify_content(mtk::JustifyContent::Center)
            // Over the isles.
            .z_index(30)
            .pointer_events(PointerEvents::None),
    )
}

pub fn render(
    state: &StageState,
    data: &StageData,
    config: &Config,
    scanning: Option<&str>,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fill = || {
        Style::new()
            .position(PositionStrategy::absolute().top(0.).left(0.))
            .width(Size::percent(1.))
            .height(Size::percent(1.))
    };

    // Nothing to place until the stage has a size.
    let cells: Vec<(IsleId, Cells)> = if state.size.is_some() {
        state.layout.cells()
    } else {
        Vec::new()
    };
    // Each isle in a scope: it follows what its header and its colors show of
    // the track and the library.
    let shared = Rc::new((state.clone(), data.clone()));
    let isles = keyed_sequence(state.isles.iter().filter_map(|isle| {
        let c = if state.is_floating(isle.id) && state.size.is_some() {
            Cells {
                x: 0,
                y: 0,
                w: COLS,
                h: ROWS,
            }
        } else {
            cells.iter().find(|(id, _)| *id == isle.id)?.1
        };
        let (isle, shared) = (*isle, Rc::clone(&shared));
        Some(keyed(
            isle.id,
            scope(move || isle_view(isle, c, &shared.0, &shared.1, theme)),
        ))
    }));

    // Where the held isle will land, under the isles.
    let slot = state
        .moving
        .as_ref()
        .and_then(|m| state.rect_of(m.id))
        .map(|r| {
            spacer::<StageMsg>().style(
                placed(r, true)
                    .corner_radius(RADIUS)
                    .border(1.5, theme.slot_edge())
                    .bg_color(theme.slot()),
            )
        });

    let seams: Vec<(Gutter, Cells)> = if state.size.is_some()
        && state.expanded.is_none()
        && state.floating.is_empty()
        && state.moving.is_none()
    {
        state.layout.gutters()
    } else {
        Vec::new()
    };
    let seams = keyed_sequence(
        seams
            .into_iter()
            .map(|(g, c)| keyed(g, seam_view(g, c, state, theme))),
    );

    let stage = container((
        container((slot,)).style(fill().pointer_events(PointerEvents::None)),
        container(isles).style(fill()),
        container(seams).style(fill().pointer_events(PointerEvents::None)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .overflow(Overflow::Hidden),
    )
    .on_resize(|_, c| {
        Some(StageMsg::Resized {
            x: c.x,
            y: c.y,
            w: c.w,
            h: c.h,
        })
    });

    let menu = presence(state.adding, add_menu(state, theme))
        .enter(Motion::fade_in().combined(Motion::scale_in(0.96)))
        .exit(Motion::fade_out())
        .duration_ms(160.);
    let settings = presence(
        state.settings,
        settings::panel(data, config, scanning, theme),
    )
    .enter(Motion::fade_in().combined(Motion::scale_in(0.96)))
    .exit(Motion::fade_out())
    .duration_ms(160.);

    let notice = presence(state.notice.open, notice_view(&state.notice.text, theme))
        .enter(Motion::fade_in())
        .exit(Motion::fade_out())
        .duration_ms(160.);

    let stage = container((
        // First, to take the click that closes it before what is under it.
        menu::view(state, data, theme),
        column((top_bar(state, data, theme), stage)).style(fill()),
        menu,
        settings,
        notice,
    ))
    .style(
        Style::new()
            .width(Size::percent(1.))
            .height(Size::percent(1.))
            .bg_color(theme.stage()),
    );
    modal(
        state.editor_open,
        stage,
        editor::panel(state.editor.as_ref(), theme),
    )
    // What was typed is not lost to a click beside it, and Escape is the
    // app's, which closes one thing at a time.
    .close_on_backdrop(false)
    .close_on_escape(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_moves_the_lyrics_within_bounds() {
        let (layout, isles) = first_stage();
        let mut state = StageState::with(layout, isles);
        let wheel = |delta| StageMsg::LyricsWheel {
            song: Id::Unresolved,
            delta,
            touchpad: true,
            lifted: false,
            min: -50.,
            max: 20.,
        };
        let moved = |s: &StageState| s.lyric_reading.get_untracked().map(|r| r.moved);
        assert_eq!(state.reading_song.get(), None);

        state.update(wheel(-30.));
        assert_eq!(state.reading_song.get(), Some(Id::Unresolved));
        assert_eq!(moved(&state), Some(-30.));
        state.update(wheel(-30.));
        assert_eq!(moved(&state), Some(-50.));

        state.update(StageMsg::LyricsFollow);
        assert_eq!(state.reading_song.get(), None);
    }

    #[test]
    fn escape_closes_the_menu_before_the_isle_under_it() {
        let (layout, isles) = first_stage();
        let mut stage = StageState::with(layout, isles);
        let isle = stage.isles[0].id;
        stage.update(StageMsg::ToggleExpand(isle));
        stage.update(StageMsg::OpenMenu(Menu {
            of: menu::Subject::Track(Id::Unresolved),
            from: isle,
            at: (0., 0.),
        }));
        stage.update(StageMsg::Dismiss);
        assert!(!stage.menu_open);
        assert_eq!(stage.expanded, Some(isle));
        stage.update(StageMsg::Dismiss);
        assert_eq!(stage.expanded, None);
    }

    #[test]
    fn the_last_isle_cannot_be_closed() {
        let (layout, isles) = first_stage();
        let mut stage = StageState::with(layout, isles);
        let ids: Vec<IsleId> = stage.isles.iter().map(|i| i.id).collect();
        let (last, others) = ids.split_last().unwrap();
        for &id in others {
            assert!(!stage.is_last(id));
            stage.update(StageMsg::Close(id));
        }
        assert!(stage.is_last(*last));
        // Asked anyway, it stays.
        stage.update(StageMsg::Close(*last));
        assert_eq!(stage.isles.len(), 1);
    }

    fn full_stage(with_now_playing: bool) -> StageState {
        let mut isles = Vec::with_capacity(12);
        let mut cols = Vec::with_capacity(4);
        let mut id = 1u32;
        for c in 0..4 {
            let mut slots = Vec::with_capacity(3);
            for r in 0..3 {
                let kind = match (c, r) {
                    (0, 0) if with_now_playing => IsleKind::NowPlaying,
                    (0, 1) => IsleKind::Artists,
                    (0, 2) => IsleKind::Albums,
                    _ => IsleKind::Tracks,
                };
                let isle_id = IsleId(id);
                id += 1;
                isles.push(Isle {
                    id: isle_id,
                    kind,
                    by: 0,
                });
                slots.push(Slot { id: isle_id, h: 2 });
            }
            cols.push(Column { w: 3, slots });
        }
        let mut stage = StageState::with(Layout { cols }, isles);
        stage.size = Some((1200., 800.));
        stage
    }

    #[test]
    fn floating_stack_back_and_reopen() {
        let mut stage = full_stage(true);
        let artists_id = stage
            .isles
            .iter()
            .find(|i| i.kind == IsleKind::Artists)
            .unwrap()
            .id;
        let albums_id = stage
            .isles
            .iter()
            .find(|i| i.kind == IsleKind::Albums)
            .unwrap()
            .id;

        let a1 = Id::from_bytes("artist-1");
        let a2 = Id::from_bytes("artist-2");
        let al1 = Id::from_bytes("album-1");
        let al2 = Id::from_bytes("album-2");

        // Artist -> Album -> Dismiss -> Dismiss -> click another Artist
        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: artists_id,
        });
        assert_eq!(stage.floating.len(), 1);
        let artist_float = stage.top_floating().unwrap();

        stage.update(StageMsg::Open {
            kind: IsleKind::Album(al1),
            from: artist_float,
        });
        assert_eq!(stage.floating.len(), 2);
        let album_float = stage.top_floating().unwrap();
        assert_ne!(artist_float, album_float);

        stage.update(StageMsg::Dismiss);
        assert_eq!(stage.floating, vec![artist_float]);

        stage.update(StageMsg::Dismiss);
        assert!(stage.floating.is_empty());
        assert_eq!(stage.isles.len(), stage.layout.len());

        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a2),
            from: artists_id,
        });
        assert_eq!(stage.floating.len(), 1);
        assert_eq!(stage.isles.last().unwrap().kind, IsleKind::Artist(a2));
        stage.update(StageMsg::Dismiss);
        assert!(stage.floating.is_empty());

        // Album -> Artist -> Back -> Back -> click another Album
        stage.update(StageMsg::Open {
            kind: IsleKind::Album(al1),
            from: albums_id,
        });
        let album_float = stage.top_floating().unwrap();
        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: album_float,
        });
        assert_eq!(stage.floating.len(), 2);

        stage.update(StageMsg::Back);
        assert_eq!(stage.floating, vec![album_float]);

        stage.update(StageMsg::Back);
        assert!(stage.floating.is_empty());
        assert_eq!(stage.isles.len(), stage.layout.len());

        stage.update(StageMsg::Open {
            kind: IsleKind::Album(al2),
            from: albums_id,
        });
        assert_eq!(stage.floating.len(), 1);
        assert_eq!(stage.isles.last().unwrap().kind, IsleKind::Album(al2));
    }

    #[test]
    fn floating_stack_action_buttons_dismiss_stack() {
        let mut stage = full_stage(true);
        let artists_id = stage
            .isles
            .iter()
            .find(|i| i.kind == IsleKind::Artists)
            .unwrap()
            .id;
        let a1 = Id::from_bytes("artist-1");
        let a2 = Id::from_bytes("artist-2");
        let al1 = Id::from_bytes("album-1");

        // Close on top floating isle dismisses the entire stack.
        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: artists_id,
        });
        let top = stage.top_floating().unwrap();
        stage.update(StageMsg::Open {
            kind: IsleKind::Album(al1),
            from: top,
        });
        let top = stage.top_floating().unwrap();
        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a2),
            from: top,
        });
        assert_eq!(stage.floating.len(), 3);
        let top = stage.top_floating().unwrap();

        stage.update(StageMsg::Close(top));
        assert!(stage.floating.is_empty());
        assert_eq!(stage.isles.len(), stage.layout.len());

        // ToggleExpand (minimize) on top floating isle also dismisses the stack.
        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: artists_id,
        });
        let top = stage.top_floating().unwrap();
        stage.update(StageMsg::Open {
            kind: IsleKind::Album(al1),
            from: top,
        });
        let top = stage.top_floating().unwrap();
        stage.update(StageMsg::ToggleExpand(top));
        assert!(stage.floating.is_empty());
        assert_eq!(stage.isles.len(), stage.layout.len());

        // Both Artist and Album can still be opened cleanly afterward.
        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: artists_id,
        });
        assert_eq!(stage.floating.len(), 1);
        stage.update(StageMsg::Dismiss);
        stage.update(StageMsg::Open {
            kind: IsleKind::Album(al1),
            from: artists_id,
        });
        assert_eq!(stage.floating.len(), 1);
    }

    #[test]
    fn summon_maintains_floating_invariant() {
        // Without NowPlaying on stage: Summon pushes on top of floating stack.
        let mut stage = full_stage(false);
        let artists_id = stage
            .isles
            .iter()
            .find(|i| i.kind == IsleKind::Artists)
            .unwrap()
            .id;
        let a1 = Id::from_bytes("artist-1");

        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: artists_id,
        });
        let artist_float = stage.top_floating().unwrap();
        stage.update(StageMsg::Summon(IsleKind::NowPlaying));
        assert_eq!(stage.floating.len(), 2);
        assert!(stage.expanded.is_none());

        stage.update(StageMsg::Dismiss);
        assert_eq!(stage.floating, vec![artist_float]);

        // With NowPlaying tiled on stage: Summon clears floating stack and expands it.
        let mut stage = full_stage(true);
        let artists_id = stage
            .isles
            .iter()
            .find(|i| i.kind == IsleKind::Artists)
            .unwrap()
            .id;
        let np_id = stage
            .isles
            .iter()
            .find(|i| i.kind == IsleKind::NowPlaying)
            .unwrap()
            .id;

        stage.update(StageMsg::Open {
            kind: IsleKind::Artist(a1),
            from: artists_id,
        });
        assert_eq!(stage.floating.len(), 1);

        stage.update(StageMsg::Summon(IsleKind::NowPlaying));
        assert!(stage.floating.is_empty());
        assert_eq!(stage.expanded, Some(np_id));
        assert_eq!(stage.isles.len(), stage.layout.len());
    }

    #[test]
    fn an_album_isle_follows_its_tracks() {
        use crate::orchestra::track::{Album, Song};
        let [song, old, new] = ["song", "old", "new"].map(Id::from_bytes);
        let library = |album: Id| {
            let mut orchestra = Orchestra::new();
            let mut s = Song::new(song, "song".into());
            s.album = Some(album);
            orchestra.collection.songs.insert(song, s);
            let mut a = Album::new(album);
            a.songs = vec![song];
            orchestra.collection.albums.insert(album, a);
            orchestra
        };
        let (layout, mut isles) = first_stage();
        isles[0].kind = IsleKind::Album(old);
        let mut state = StageState::with(layout, isles);
        state.follow_albums(&library(old), &library(old));
        assert_eq!(state.isles[0].kind, IsleKind::Album(old));
        state.follow_albums(&library(old), &library(new));
        assert_eq!(state.isles[0].kind, IsleKind::Album(new));
    }
}
