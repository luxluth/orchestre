//! The settings panel, opened from the gear in the top bar: the music
//! folders and the few choices Orchestre has. Each change is saved to
//! `orchestre.conf` at once; there is nothing to confirm.

use std::path::Path;

use mtk::{
    AlignItems, Edges, PointerEvents, PositionStrategy, Size, Style, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        EventKind, View, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{column, row, spacer, switch, text},
    },
};

use super::{GAP, PAD, StageMsg, StageState, icon, isles::StageData, label};
use crate::{
    icons,
    orchestra::config::{Config, ThemeChoice},
    pages::{BAR_HEIGHT, Theme},
};

#[derive(Clone, Debug)]
pub enum SettingsMsg {
    /// Opens the system's folder picker; the folder chosen is added.
    PickFolder,
    RemoveFolder(usize),
    /// Reads the folders again, for files added or changed outside.
    Rescan,
    SetTuning432(bool),
    SetLevelLoudness(bool),
    SetAccentFromCover(bool),
    SetTheme(ThemeChoice),
}

fn settings(msg: SettingsMsg) -> StageMsg {
    StageMsg::Settings(msg)
}

pub(super) fn panel(
    data: &StageData,
    config: &Config,
    scanning: Option<&str>,
    theme: Theme,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let fg = theme.fg();
    // Read as it is now: a new library comes with a rebuild of the whole app.
    let library = data.library.get_untracked();
    let dirs = &config.music_dirs;
    let only_one = dirs.len() <= 1;

    let folders = keyed_sequence(dirs.iter().enumerate().map(|(i, dir)| {
        let count = library
            .orchestra
            .collection
            .songs
            .values()
            .filter(|s| s.file_path.starts_with(dir))
            .count();
        let remove = (!only_one).then(|| {
            row((icon(icons::X, fg, 13.),))
                .style(
                    Style::new()
                        .padding(Edges::all(4.))
                        .corner_radius(6.)
                        .opacity(0.5)
                        .on_hover(move |s| s.opacity(1.).bg_color(fg.with_alpha(18)))
                        .transition(TransitionProperty::Background, 120., Curve::ease_out()),
                )
                .on_event(EventKind::Click, move |_| {
                    Some(settings(SettingsMsg::RemoveFolder(i)))
                })
        });
        let item = row((
            icon(icons::FOLDER, fg.with_alpha(150), 15.),
            column((
                text(shown_path(dir)).style(Style::new().width(Size::Fill).set_text_style(label(
                    13.,
                    FontWeight::MEDIUM,
                    fg,
                ))),
                text(if count == 1 {
                    "1 track".to_string()
                } else {
                    format!("{count} tracks")
                })
                .style(Style::new().set_text_style(label(
                    11.,
                    FontWeight::NORMAL,
                    fg.with_alpha(120),
                ))),
            ))
            .style(Style::new().width(Size::Fill).flex_shrink(1.).gap(1.)),
            remove,
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .gap(10.)
                .align_items(AlignItems::Center)
                .padding(Edges::symmetric(10., 6.)),
        );
        keyed(dir.display().to_string(), item)
    }));

    let scanning = scanning.map(|file| {
        text(format!("Reading {file}")).style(
            Style::new()
                .width(Size::Fill)
                .padding(Edges::symmetric(10., 2.))
                .set_text_style(label(11., FontWeight::NORMAL, fg.with_alpha(120))),
        )
    });

    let folder_actions = row((
        link_button(icons::PLUS, "Add a folder", fg, SettingsMsg::PickFolder),
        spacer().style(Style::new().width(Size::Fill)),
        scanning
            .is_none()
            .then(|| link_button(icons::ROTATE_CCW_SQUARE, "Rescan", fg, SettingsMsg::Rescan)),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .align_items(AlignItems::Center)
            .padding(Edges::all(0.).top(2.)),
    );

    let tuning = setting(
        "Tune to 432 Hz",
        "Plays A4 at 432 Hz instead of 440: about 1.8% slower and lower.",
        config.tuning_432,
        fg,
        SettingsMsg::SetTuning432,
    );
    let leveling = setting(
        "Even out loudness",
        "Brings quiet and loud tracks to a similar level as they play.",
        config.level_loudness,
        fg,
        SettingsMsg::SetLevelLoudness,
    );
    let accent = setting(
        "Accent follows the cover",
        "The player and the visualizer take the playing cover's color. Off, they stay blue.",
        config.accent_from_cover,
        fg,
        SettingsMsg::SetAccentFromCover,
    );

    column((
        heading("Music folders", fg),
        column(folders).style(Style::new().width(Size::Fill)),
        scanning,
        folder_actions,
        rule(theme),
        heading("Playback", fg),
        tuning,
        leveling,
        rule(theme),
        heading("Look", fg),
        theme_choice(config.theme, fg),
        accent,
    ))
    .style(
        Style::new()
            .position(
                PositionStrategy::absolute()
                    .top(BAR_HEIGHT - 4.)
                    .right(PAD + GAP / 2.),
            )
            .width(Size::px(330.))
            .padding(Edges::all(8.))
            .gap(2.)
            .bg_color(theme.bg())
            .border(1., theme.border())
            .corner_radius(12.)
            .z_index(20)
            .pointer_events(PointerEvents::Auto),
    )
}

fn heading(title: &str, fg: mtk::Color) -> impl View<StageState, Message = StageMsg> + use<> {
    text(title).style(
        Style::new()
            .padding(Edges::all(0.).left(10.).top(6.).bottom(4.))
            .set_text_style(label(11., FontWeight::SEMI_BOLD, fg.with_alpha(130))),
    )
}

fn rule(theme: Theme) -> impl View<StageState, Message = StageMsg> + use<> {
    spacer().style(
        Style::new()
            .width(Size::Fill)
            .height(Size::px(1.))
            .flex_shrink(0.)
            .bg_color(theme.border())
            .margin(Edges::symmetric(0., 6.)),
    )
}

/// One choice: its name and what it does, and a switch.
fn setting(
    title: &str,
    hint: &str,
    on: bool,
    fg: mtk::Color,
    msg: fn(bool) -> SettingsMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    row((
        column((
            text(title).style(Style::new().set_text_style(label(13., FontWeight::MEDIUM, fg))),
            text(hint).style(
                Style::new()
                    .width(Size::Fill)
                    .set_text_style(label(11., FontWeight::NORMAL, fg.with_alpha(120)).wrap(true)),
            ),
        ))
        .style(Style::new().width(Size::Fill).flex_shrink(1.).gap(2.)),
        switch(on)
            .active_color(fg.with_alpha(220))
            .inactive_color(fg.with_alpha(40))
            .knob_color(if fg.is_light() {
                mtk::rgba!(24, 24, 24, 255)
            } else {
                mtk::rgba!(255, 255, 255, 255)
            })
            .on_toggle(move |v| settings(msg(v))),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(14.)
            .align_items(AlignItems::Center)
            .padding(Edges::symmetric(10., 6.)),
    )
}

/// Theme: three words side by side, the chosen one raised.
fn theme_choice(
    chosen: ThemeChoice,
    fg: mtk::Color,
) -> impl View<StageState, Message = StageMsg> + use<> {
    let options = keyed_sequence(ThemeChoice::ALL.into_iter().map(|choice| {
        let on = choice == chosen;
        let item = text(choice.name())
            .style(
                Style::new()
                    .width(Size::Fill)
                    .padding(Edges::symmetric(0., 5.))
                    .corner_radius(6.)
                    .bg_color(fg.with_alpha(if on { 30 } else { 0 }))
                    .on_hover(move |s| if on { s } else { s.bg_color(fg.with_alpha(12)) })
                    .transition(TransitionProperty::Background, 120., Curve::ease_out())
                    .set_text_style(
                        label(
                            12.,
                            FontWeight::MEDIUM,
                            fg.with_alpha(if on { 255 } else { 150 }),
                        )
                        .align(mtk::text_property::Alignment::Center),
                    ),
            )
            .on_event(EventKind::Click, move |_| {
                (!on).then(|| settings(SettingsMsg::SetTheme(choice)))
            });
        keyed(choice.name(), item)
    }));
    row((
        text("Theme").style(
            Style::new()
                .width(Size::Fill)
                .flex_shrink(1.)
                .set_text_style(label(13., FontWeight::MEDIUM, fg)),
        ),
        row(options).style(
            Style::new()
                .width(Size::px(180.))
                .flex_shrink(0.)
                .gap(2.)
                .padding(Edges::all(2.))
                .corner_radius(8.)
                .bg_color(fg.with_alpha(10)),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .gap(14.)
            .align_items(AlignItems::Center)
            .padding(Edges::symmetric(10., 6.)),
    )
}

/// A small button made of an icon and a word.
fn link_button(
    data: &str,
    word: &str,
    fg: mtk::Color,
    msg: SettingsMsg,
) -> impl View<StageState, Message = StageMsg> + use<> {
    row((
        icon(data, fg, 13.),
        text(word).style(Style::new().set_text_style(label(12., FontWeight::MEDIUM, fg))),
    ))
    .style(
        Style::new()
            .gap(6.)
            .align_items(AlignItems::Center)
            .padding(Edges::all(6.).left(10.).right(10.))
            .corner_radius(8.)
            .on_hover(move |s| s.bg_color(fg.with_alpha(18)))
            .transition(TransitionProperty::Background, 120., Curve::ease_out()),
    )
    .on_event(EventKind::Click, move |_| Some(settings(msg.clone())))
}

/// A folder as people read it: the home folder as `~`.
fn shown_path(dir: &Path) -> String {
    match dirs::home_dir().and_then(|home| dir.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => dir.display().to_string(),
    }
}
