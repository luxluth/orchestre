//! The sound's shape, in the cover's colors. It moves with what is heard
//! and settles into a still ring when the sound stops.

use mtk::{
    Size, Style,
    ui::{BoxedViewExt, ViewStyleExt, memoize::memoize, widgets::wgpu_canvas},
};

use super::{Body, Room, StageData};
use crate::widgets::sound_blob::{Look, SoundBlob, look_for};

pub(super) fn body(room: Room, data: &StageData) -> Body {
    // A light text color means a dark isle.
    let on_light = !room.fg.is_light();
    let playing = data.player.is_playing();
    let key = (
        data.library_rev,
        data.player.song_id(),
        playing,
        data.player.accent_fixed,
        on_light,
    );
    let look = data
        .now_playing()
        .map_or(Look::default(), |np| look_for(np.accent, on_light));
    memoize(key, move |_| {
        wgpu_canvas(SoundBlob::new(look, playing))
            .premultiplied(true)
            .style(Style::new().width(Size::Fill).height(Size::Fill))
            .boxed()
    })
    .boxed()
}
