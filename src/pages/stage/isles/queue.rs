use std::sync::Arc;

use mtk::{
    JustifyContent, Size, Style,
    ui::{
        BoxedViewExt, ViewStyleExt,
        memoize::memoize,
        widgets::{container, spacer, virtual_list_count},
    },
};

use super::{
    ArcPtrEq, Body, Room, StageData, color_bits,
    common::{album_art, artists_of, minutes, note, player, scrollbar, small_cover, track_row},
};
use crate::{
    orchestra::audio::{QueueItem, QueueKind},
    pages::{TimeFormat, player::PlayerUiMsg},
};

const QUEUE_ROW: f32 = 48.;

pub(super) fn meta(data: &StageData) -> String {
    let next = up_next(data);
    if next.is_empty() {
        return String::new();
    }
    let total = next
        .iter()
        .filter_map(|(item, _)| data.orchestra.get_song(&item.song_id))
        .map(|s| s.duration)
        .sum();
    format!("{} next · {}", next.len(), minutes(total))
}

/// What plays next, in order; clicking a track jumps to it.
pub(super) fn body(room: Room, data: &StageData) -> Body {
    let next = up_next(data);
    let show_cover = room.w >= 260.;
    let key = (
        data.library_rev,
        ArcPtrEq(next.clone()),
        show_cover,
        color_bits(room.fg),
    );
    let orch = data.orchestra.clone();

    memoize(key, move |_| {
        let fg = room.fg;
        if next.is_empty() {
            return note("Nothing queued", Some("Play an album or a track"), fg);
        }
        let orch = orch.clone();
        let next = next.clone();
        // Only the rows in view are built: a queue can hold the whole library,
        // and the isle is rebuilt at every tick of the player.
        virtual_list_count(next.len(), QUEUE_ROW, move |i| {
            let (item, kind) = next[i];
            let song = orch.get_song(&item.song_id);
            let album = song
                .and_then(|s| s.album)
                .and_then(|id| orch.get_album(&id));
            let (path, tint) = album_art(album, &orch, fg);
            let artist = song.map_or(String::new(), |s| artists_of(s, &orch));
            let lead = if show_cover {
                small_cover(path, tint, 30.).boxed()
            } else {
                spacer().style(Style::new().width(Size::px(0.))).boxed()
            };
            container((track_row(
                lead,
                song.map_or("", |s| s.title.as_str()),
                Some(&artist),
                None,
                &song.map_or(String::new(), |s| {
                    s.duration.format_into_2_digit_seconds_multiple_part()
                }),
                false,
                fg,
                player(PlayerUiMsg::PlayQueued(item.queue_id, kind)),
            ),))
            .style(
                Style::new()
                    .width(Size::Fill)
                    .height(Size::px(QUEUE_ROW))
                    .flex_shrink(0.)
                    .justify_content(JustifyContent::Center),
            )
        })
        .buffer(6)
        .scrollbar(scrollbar(fg))
        .style(Style::new().width(Size::Fill).height(Size::Fill))
        .boxed()
    })
    .boxed()
}

fn up_next(data: &StageData) -> Arc<Vec<(QueueItem, QueueKind)>> {
    data.player
        .snapshot
        .as_ref()
        .map(|s| s.up_next.clone())
        .unwrap_or_default()
}
