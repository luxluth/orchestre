//! The menu of a track, opened with a right click on its row. There is one for
//! the whole stage, drawn over it: the rows only say which track it is for.

use mtk::{
    AlignItems, BoxShadow, Color, Edges, Ellipsis, PointerEvents, Size, Style, TransitionProperty,
    animation::Curve,
    rgba,
    text_property::FontWeight,
    ui::{
        BoxedView, BoxedViewExt, EventKind, Motion, View, ViewEventExt, ViewOverlayExt,
        ViewStyleExt,
        widgets::{column, row, spacer, text},
    },
};
use uuid::Uuid;

use super::{IsleKind, StageMsg, StageState, icon, isles::StageData, label, layout::IsleId};
use crate::{
    icons,
    orchestra::{
        audio::QueueKind,
        track::{Id, Song},
    },
    pages::{Theme, player::PlayerUiMsg},
};

const WIDTH: f32 = 200.;

/// What the menu is for, and where it opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackMenu {
    pub song: Id,
    /// Its place in the queue, when that is where it was clicked.
    pub queued: Option<(Uuid, QueueKind)>,
    /// The isle its row is in.
    pub from: IsleId,
    /// The pointer, in the window.
    pub at: (f32, f32),
}

/// Opens the track's menu on a right click on `row`.
pub(super) fn with_menu<V>(
    row: V,
    song: Id,
    queued: Option<(Uuid, QueueKind)>,
    from: IsleId,
) -> impl View<StageState, Message = StageMsg> + use<V>
where
    V: View<StageState, Message = StageMsg>,
{
    row.on_right_click(move |_, mouse| {
        Some(StageMsg::OpenMenu(TrackMenu {
            song,
            queued,
            from,
            at: mouse.pos(),
        }))
    })
}

type Item = BoxedView<StageState, StageMsg>;

/// The menu, where it was opened. It holds the last track it was for while it
/// fades out.
pub(super) fn track_menu(
    state: &StageState,
    data: &StageData,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let items = state
        .menu
        .map_or(Vec::new(), |menu| items(menu, state, data, theme.fg()));
    spacer()
        .style(Style::new().width(Size::px(0.)).height(Size::px(0.)))
        .context_menu(
            state.menu_open,
            state.menu.map(|m| m.at),
            panel(items, theme),
        )
        // Escape is the app's, which closes one thing at a time.
        .close_on_escape(false)
        .on_dismiss(|| StageMsg::CloseMenu)
        .enter(Motion::fade_in().combined(Motion::scale_in(0.96)))
        .duration_ms(120.)
}

fn items(menu: TrackMenu, state: &StageState, data: &StageData, fg: Color) -> Vec<Item> {
    let library = data.library.get();
    let orchestra = &library.orchestra;
    let Some(song) = orchestra.get_song(&menu.song) else {
        return Vec::new();
    };
    let player = StageMsg::Player;
    let item = |icon, name, msg| item(icon, name, fg, msg).boxed();

    let mut items = match menu.queued {
        Some((id, kind)) => {
            let next = data.player.up_next.get();
            let is_first = next.first().is_some_and(|(first, _)| first.queue_id == id);
            let mut items = vec![item(
                icons::PLAY,
                "Play now",
                player(PlayerUiMsg::PlayQueued(id, kind)),
            )];
            if !is_first {
                items.push(item(
                    icons::LIST_START,
                    "Move to next",
                    player(PlayerUiMsg::MoveToNext(id, kind)),
                ));
            }
            items.push(item(
                icons::LIST_X,
                "Remove from queue",
                player(PlayerUiMsg::Dequeue(id, kind)),
            ));
            items
        }
        None => vec![
            item(
                icons::LIST_START,
                "Play next",
                player(PlayerUiMsg::PlayNext(vec![song.id])),
            ),
            item(
                icons::LIST_END,
                "Add to queue",
                player(PlayerUiMsg::Enqueue(vec![song.id])),
            ),
        ],
    };

    items.push(separator(fg));
    items.push(if data.listening.get().liked(&song.id) {
        item(icons::HEART_OFF, "Unlike", StageMsg::ToggleLike(song.id))
    } else {
        item(icons::HEART, "Like", StageMsg::ToggleLike(song.id))
    });
    items.extend(places(song, menu.from, state, data, fg));

    if menu.queued.is_some() {
        items.push(separator(fg));
        items.push(item(
            icons::TRASH,
            "Clear queue",
            player(PlayerUiMsg::ClearUpNext),
        ));
    }
    items
}

/// Its album and its artists, but for the one the row is already in.
fn places(song: &Song, from: IsleId, state: &StageState, data: &StageData, fg: Color) -> Vec<Item> {
    let here = state.isles.iter().find(|i| i.id == from).map(|i| i.kind);
    let library = data.library.get();
    let open = |kind| StageMsg::Open { kind, from };
    let mut items = Vec::new();

    if let Some(id) = song.album
        && here != Some(IsleKind::Album(id))
    {
        let msg = open(IsleKind::Album(id));
        items.push(item(icons::DISC_ALBUM, "Go to album", fg, msg).boxed());
    }

    let artists: Vec<(&str, IsleKind)> = song
        .artists
        .iter()
        .filter(|id| here != Some(IsleKind::Artist(**id)))
        .filter_map(|id| library.orchestra.get_artist(id))
        .map(|a| (a.name.as_str(), IsleKind::Artist(a.id)))
        .collect();
    match artists.as_slice() {
        [] => {}
        [(_, artist)] => {
            items.push(item(icons::MIC_VOCAL, "Go to artist", fg, open(*artist)).boxed())
        }
        // Which one is asked for by name.
        several => items.extend(
            several
                .iter()
                .map(|(name, artist)| item(icons::MIC_VOCAL, name, fg, open(*artist)).boxed()),
        ),
    }
    items
}

fn panel(items: Vec<Item>, theme: Theme) -> impl View<StageState, Message = StageMsg> + use<> {
    column(items).style(
        Style::new()
            .width(Size::px(WIDTH))
            .padding(Edges::all(5.))
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(12.)
            .box_shadow(BoxShadow::new(rgba!(0, 0, 0, 60)).offset(0., 8.).blur(24.))
            .pointer_events(PointerEvents::Auto),
    )
}

fn item(
    glyph: &str,
    name: &str,
    fg: Color,
    msg: StageMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    row((
        icon(glyph, fg.with_alpha(170), 14.),
        text(name).style(Style::new().set_text_style(
            label(12., FontWeight::MEDIUM, fg.with_alpha(230)).ellipsis(Ellipsis::End),
        )),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(10.)
            .align_items(AlignItems::Center)
            .padding(Edges::symmetric(9., 7.))
            .corner_radius(8.)
            .on_hover(move |s| s.bg_color(fg.with_alpha(16)))
            .transition(TransitionProperty::Background, 90., Curve::ease_out()),
    )
    .on_event(EventKind::Click, move |_| {
        Some(StageMsg::Pick(Box::new(msg.clone())))
    })
}

fn separator(fg: Color) -> Item {
    spacer()
        .style(
            Style::new()
                .width(Size::Fill)
                .height(Size::px(1.))
                .flex_shrink(0.)
                .margin(Edges::symmetric(9., 5.))
                .bg_color(fg.with_alpha(20)),
        )
        .boxed()
}
