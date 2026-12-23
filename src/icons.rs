#![allow(dead_code)]

pub const FOLDER: &str = include_str!("./assets/icons/folder.svg");
pub const CHECK: &str = include_str!("./assets/icons/check.svg");
pub const PLAY: &str = include_str!("./assets/icons/play.svg");
pub const PAUSE: &str = include_str!("./assets/icons/pause.svg");
pub const SKIP_BACK: &str = include_str!("./assets/icons/skip-back.svg");
pub const SKIP_FORWARD: &str = include_str!("./assets/icons/skip-forward.svg");
pub const HEART: &str = include_str!("./assets/icons/heart.svg");
pub const HEART_OFF: &str = include_str!("./assets/icons/heart-off.svg");
pub const VOLUME_0: &str = include_str!("./assets/icons/volume-0.svg");
pub const VOLUME_1: &str = include_str!("./assets/icons/volume-1.svg");
pub const VOLUME_2: &str = include_str!("./assets/icons/volume-2.svg");

pub const LIST_SORT_DESCENDING: &str = include_str!("./assets/icons/list-sort-descending.svg");
pub const LIST_SORT_ASCENDING: &str = include_str!("./assets/icons/list-sort-ascending.svg");

pub const LIST_START: &str = include_str!("./assets/icons/list-start.svg");
pub const LIST_END: &str = include_str!("./assets/icons/list-end.svg");
pub const LIST_X: &str = include_str!("./assets/icons/list-x.svg");
pub const PENCIL: &str = include_str!("./assets/icons/pencil.svg");
pub const TRASH: &str = include_str!("./assets/icons/trash-2.svg");
pub const BRUSH_CLEANING: &str = include_str!("./assets/icons/brush-cleaning.svg");

pub const DECIMALS_ARROW_RIGHT: &str = include_str!("./assets/icons/decimals-arrow-right.svg");

pub const CALENDAR: &str = include_str!("./assets/icons/calendar.svg");
pub const A_LARGE_SMALL: &str = include_str!("./assets/icons/a-large-small.svg");

pub const DISC_ALBUM: &str = include_str!("./assets/icons/disc-album.svg");
pub const TAG: &str = include_str!("./assets/icons/tag.svg");
pub const MIC_VOCAL: &str = include_str!("./assets/icons/mic-vocal.svg");

pub const ROTATE_CCW_SQUARE: &str = include_str!("./assets/icons/rotate-ccw-square.svg");
pub const SETTINGS: &str = include_str!("./assets/icons/settings.svg");
pub const X: &str = include_str!("./assets/icons/x.svg");
pub const CHEVRON_DOWN: &str = include_str!("./assets/icons/chevron-down.svg");
pub const CHEVRON_LEFT: &str = include_str!("./assets/icons/chevron-left.svg");
pub const PLUS: &str = include_str!("./assets/icons/plus.svg");
pub const MAXIMIZE: &str = include_str!("./assets/icons/maximize-2.svg");
pub const MINIMIZE: &str = include_str!("./assets/icons/minimize-2.svg");
pub const SHUFFLE: &str = include_str!("./assets/icons/shuffle.svg");
pub const REPEAT: &str = include_str!("./assets/icons/repeat.svg");
pub const REPEAT_ONE: &str = include_str!("./assets/icons/repeat-1.svg");

#[macro_export]
macro_rules! svg_display {
    ($data:expr, $color:expr, $size:expr) => {
        container((svg($data).color($color).fit(ObjectFit::Contain).style(
            Style::new()
                .width(Size::px($size as f32))
                .height(Size::px($size as f32)),
        ),))
    };

    ($data:expr, $color:expr, $size:expr, $stroke_w:expr) => {
        container((svg($data)
            .color($color)
            .fit(ObjectFit::Contain)
            .stroke_width($stroke_w)
            .style(
                Style::new()
                    .width(Size::px($size as f32))
                    .height(Size::px($size as f32)),
            ),))
    };
}
