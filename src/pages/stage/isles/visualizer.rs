//! The sound's shape, in the cover's colors. It moves with what is heard
//! and settles into a still ring when the sound stops.

use mtk::{
    Size, Style,
    ui::{BoxedViewExt, ViewStyleExt, widgets::wgpu_canvas},
};

use super::{Body, Room, StageData};
use crate::widgets::sound_blob::{Look, SoundBlob, look_for};

pub(super) fn body(room: Room, data: &StageData) -> Body {
    // A light text color means a dark isle.
    let on_light = !room.fg.is_light();
    let look = data
        .now_playing()
        .map_or(Look::default(), |np| look_for(np.accent, on_light));
    wgpu_canvas(SoundBlob::new(look))
        .premultiplied(true)
        .style(Style::new().width(Size::Fill).height(Size::Fill))
        .boxed()
}
