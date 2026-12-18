//! The stage: the whole window, tiled with isles.
//!
//! Each isle keeps its view for as long as it is on the stage; only its
//! rectangle changes, and it follows the change on a spring. Dragging a seam
//! between two isles resizes both, a grid unit at a time. An isle can grow
//! over the whole stage and fold back.

pub mod layout;

use mtk::{
    AlignItems, CursorIcon, Edges, JustifyContent, Lens, ObjectFit, Overflow, PointerEvents,
    PositionStrategy, Size, Style, SvgData, TextStyle, TransitionProperty,
    animation::{Curve, Keyframes},
    text_property::FontWeight,
    ui::{
        DragPhase, EventKind, Motion, View, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        presence,
        widgets::{column, container, row, spacer, svg, text},
    },
};

use self::layout::{COLS, Cells, Column, Gutter, IsleId, Layout, ROWS, Slot};
use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons,
    pages::{BAR_HEIGHT, Theme, player::FLIGHT},
};

/// Room between the stage's edge and the isles, on top of half a gap.
const PAD: f32 = 10.;
/// Room between two isles; a seam takes it and a bit more.
const GAP: f32 = 10.;
const SEAM: f32 = GAP + 6.;
const RADIUS: f32 = 14.;
/// How long an isle takes to reach a new rectangle, on [`FLIGHT`]: mtk fits
/// the spring to the duration, so it lands at about a third of it.
const MOVE_MS: f64 = 520.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IsleKind {
    NowPlaying,
    Lyrics,
    Queue,
    Visualizer,
    Albums,
    Tracks,
    Artists,
}

impl IsleKind {
    pub const ALL: [IsleKind; 7] = [
        IsleKind::NowPlaying,
        IsleKind::Lyrics,
        IsleKind::Queue,
        IsleKind::Visualizer,
        IsleKind::Albums,
        IsleKind::Tracks,
        IsleKind::Artists,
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
        }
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
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Isle {
    pub id: IsleId,
    pub kind: IsleKind,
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
    /// The stage's size in pixels, once laid out.
    pub size: Option<(f32, f32)>,
    /// The seam being dragged, and the layout when the drag began.
    resizing: Option<(Gutter, Layout)>,
    /// The add menu is open.
    pub adding: bool,
    /// Whether isles spring to their new rectangle. Off for the window's own
    /// resizing, which they follow at once.
    animate: bool,
}

impl Default for StageState {
    fn default() -> Self {
        use IsleKind::*;
        let isles: Vec<Isle> = [NowPlaying, Queue, Albums, Visualizer, Lyrics]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| Isle {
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
                    slots: vec![Slot { id: id(2), h: 6 }],
                },
                Column {
                    w: 3,
                    slots: vec![Slot { id: id(3), h: 3 }, Slot { id: id(4), h: 3 }],
                },
            ],
        };
        StageState {
            next_id: isles.len() as u32 + 1,
            layout,
            isles,
            expanded: None,
            size: None,
            resizing: None,
            adding: false,
            animate: true,
        }
    }
}

#[derive(Clone, Debug)]
pub enum StageMsg {
    Resized(f32, f32),
    /// A seam is dragged; the offset is in pixels from where it was grabbed.
    Seam(Gutter, DragPhase, (f32, f32)),
    Close(IsleId),
    /// Grows the isle over the stage, or folds it back.
    ToggleExpand(IsleId),
    ToggleAdd,
    Add(IsleKind),
    /// Escape: closes the add menu, else folds the grown isle back.
    /// Answers whether there was anything to close.
    Dismiss,
}

impl StageState {
    fn cell_size(&self) -> (f32, f32) {
        let (w, h) = self.size.unwrap_or((COLS as f32, ROWS as f32));
        (
            (w - 2. * PAD).max(0.) / COLS as f32,
            (h - 2. * PAD).max(0.) / ROWS as f32,
        )
    }

    /// Whether Escape has something to close.
    pub fn can_dismiss(&self) -> bool {
        self.adding || self.expanded.is_some()
    }

    fn on_stage(&self, kind: IsleKind) -> bool {
        self.isles.iter().any(|i| i.kind == kind)
    }

    pub fn update(&mut self, msg: StageMsg) {
        self.animate = true;
        match msg {
            StageMsg::Resized(w, h) => {
                self.animate = self.size.is_none();
                self.size = Some((w, h));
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
            StageMsg::Close(id) => {
                if self.layout.remove(id) {
                    self.isles.retain(|i| i.id != id);
                    if self.expanded == Some(id) {
                        self.expanded = None;
                    }
                }
            }
            StageMsg::ToggleExpand(id) => {
                self.expanded = if self.expanded == Some(id) {
                    None
                } else {
                    Some(id)
                };
            }
            StageMsg::ToggleAdd => self.adding = !self.adding,
            StageMsg::Add(kind) => {
                if self.on_stage(kind) {
                    return;
                }
                let id = IsleId(self.next_id);
                let (cw, ch) = self.cell_size();
                if self.layout.place(id, cw / ch.max(1.)) {
                    self.next_id += 1;
                    self.isles.push(Isle { id, kind });
                    self.adding = false;
                    self.expanded = None;
                }
            }
            StageMsg::Dismiss => {
                if self.adding {
                    self.adding = false;
                } else {
                    self.expanded = None;
                }
            }
        }
    }
}

/// Pixel rectangle, from the stage's top-left corner.
#[derive(Clone, Copy)]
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
    theme: Theme,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    container((icon(data, theme.fg(), 14.),))
        .style(
            Style::new()
                .padding(Edges::all(5.))
                .corner_radius(7.)
                .opacity(0.4)
                .on_hover(|s| s.opacity(1.).bg_color(theme.fg().with_alpha(18)))
                .on_active(|s| s.scale(0.9))
                .transition(TransitionProperty::All, 140., Curve::ease_out()),
        )
        .on_event(EventKind::Click, move |_| Some(msg.clone()))
}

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
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let cell = state.cell_size();
    let expanded = state.expanded == Some(isle.id);
    let hidden = state.expanded.is_some() && !expanded;
    let r = if expanded {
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
    let fg = theme.fg();

    // The title, up to the buttons: double-click it to grow the isle or fold
    // it back.
    let title = row((
        text(isle.kind.name()).style(Style::new().set_text_style(label(
            12.,
            FontWeight::SEMI_BOLD,
            fg.with_alpha(210),
        ))),
        text(&format!("{}×{}", cells.w, cells.h)).style(
            Style::new().set_text_style(
                TextStyle::new()
                    .font_size(11.)
                    .font_family(Iosevka.name())
                    .color(fg.with_alpha(90)),
            ),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .gap(8.)
            .align_items(AlignItems::Center),
    )
    .on_double_click(move |_, _| Some(StageMsg::ToggleExpand(isle.id)));

    let header = row((
        title,
        icon_button(
            if expanded {
                icons::MINIMIZE
            } else {
                icons::MAXIMIZE
            },
            theme,
            StageMsg::ToggleExpand(isle.id),
        ),
        icon_button(icons::X, theme, StageMsg::Close(isle.id)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(8.)
            .align_items(AlignItems::Center),
    );

    let body = column((
        text(isle.kind.blurb()).style(Style::new().set_text_style(label(
            13.,
            FontWeight::NORMAL,
            fg.with_alpha(110),
        ))),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center),
    );

    // Fades in once, when the isle comes on the stage. A keyframe's style
    // stands for the node's whole style, so each carries the layout.
    let inner = Style::new().width(Size::Fill).height(Size::Fill).gap(4.);
    let entrance = Keyframes::new()
        .keyframe(0.0, inner.clone().opacity(0.).scale(0.97))
        .keyframe(1.0, inner.clone().opacity(1.).scale(1.))
        .duration_ms(260.)
        .curve(Curve::ease_out());
    let content = column((header, body))
        .style(inner)
        .animate_keyframes(entrance);

    container((content,)).style(
        placed(r, state.animate)
            .padding(Edges::all(8.).left(14.))
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(RADIUS)
            .overflow(Overflow::Hidden)
            .z_index(if expanded { 2 } else { 1 })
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
        .filter(|k| !state.on_stage(*k))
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
        keyed(kind as u8, item)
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

fn top_bar(state: &StageState, theme: Theme) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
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

    row((
        text("orchestre").style(Style::new().set_text_style(label(15., FontWeight::BOLD, fg))),
        spacer().style(Style::new().width(Size::Fill)),
        add,
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(BAR_HEIGHT))
            .flex_shrink(0.)
            .align_items(AlignItems::Center)
            .padding(
                Edges::all(0.)
                    .left(PAD + GAP / 2. + 4.)
                    .right(PAD + GAP / 2.),
            ),
    )
}

pub fn render(
    state: &StageState,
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
    let isles = keyed_sequence(state.isles.iter().filter_map(|isle| {
        let c = cells.iter().find(|(id, _)| *id == isle.id)?.1;
        Some(keyed(isle.id, isle_view(*isle, c, state, theme)))
    }));

    let seams: Vec<(Gutter, Cells)> = if state.size.is_some() && state.expanded.is_none() {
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
        container(isles).style(fill()),
        container(seams).style(fill().pointer_events(PointerEvents::None)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .overflow(Overflow::Hidden),
    )
    .on_resize(|_, c| Some(StageMsg::Resized(c.w, c.h)));

    let menu = presence(state.adding, add_menu(state, theme))
        .enter(Motion::fade_in().combined(Motion::scale_in(0.96)))
        .exit(Motion::fade_out())
        .duration_ms(160.);

    container((column((top_bar(state, theme), stage)).style(fill()), menu)).style(
        Style::new()
            .width(Size::percent(1.))
            .height(Size::percent(1.))
            .bg_color(theme.stage()),
    )
}
