use std::path::{Path, PathBuf};

use mtk::{
    AlignItems, AlignSelf, Color, Edges, JustifyContent, Lens, ObjectFit, PositionStrategy, Size,
    Style, SvgData, TextStyle,
    animation::Curve,
    clr, switch,
    text_property::{Alignment, FontWeight},
    ui::{
        EventKind, View, ViewEventExt, ViewStyleExt,
        widgets::{column, container, progress_bar, row, svg, text},
    },
};

use crate::{
    fonts::Font::{InterVariable, Iosevka},
    icons::{CHECK, FOLDER, X},
    orchestra::config::Config,
    pages::Theme,
};

const BANNER: &'static str = include_str!("../assets/banner.svg");

#[derive(Lens, Clone, Debug)]
pub struct LandingState {
    /// Folders to index, as edited on this page. Saved to the config when
    /// indexing starts.
    pub music_dirs: Vec<PathBuf>,
    /// Row under the mouse; its remove button is shown.
    pub hovered_folder: Option<usize>,
    pub is_indexing: bool,
    pub log: Option<String>,
    pub error: Option<String>,
}

impl Default for LandingState {
    fn default() -> Self {
        let mut music_dirs = Config::load().music_dirs;
        if music_dirs.is_empty() {
            // First run: suggest the usual music folder if there is one.
            let default_dir = dirs::audio_dir()
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Music"));
            if default_dir.is_dir() {
                music_dirs.push(default_dir);
            }
        }

        Self {
            music_dirs,
            hovered_folder: None,
            is_indexing: false,
            log: None,
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum LandingMsg {
    StartIndexing,
    PickFolder,
    RemoveFolder(usize),
    HoverFolder(usize),
    /// The mouse left this row.
    HoverFolderQuit(usize),
}

fn icon(
    data: &str,
    color: Color,
    size: u32,
) -> impl View<LandingState, Message = LandingMsg> + use<> {
    svg(SvgData::from_str_with_color(data, color).unwrap())
        .fit(ObjectFit::Contain)
        .style(
            Style::new()
                .width(Size::Fixed(size))
                .height(Size::Fixed(size)),
        )
}

/// One configured folder, laid out like a library song row: number, folder
/// name in place of the title, parent path in place of the artist.
fn folder_row(
    index: usize,
    dir: &Path,
    is_hovered: bool,
    theme: Theme,
) -> impl View<LandingState, Message = LandingMsg> + use<> {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.to_string_lossy().into_owned());
    let parent = dir
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    row((
        text(&format!("{}", index + 1)).style(
            Style::new().width(Size::Fixed(28)).set_text_style(
                TextStyle::new()
                    .font_size(14.)
                    .color(theme.fg().with_alpha(180))
                    .font_weight(FontWeight::BOLD)
                    .alignment(Alignment::Center)
                    .font_family(Iosevka.name()),
            ),
        ),
        text(&name).style(
            Style::new().set_text_style(
                TextStyle::new()
                    .font_size(14.)
                    .color(theme.fg())
                    .font_family(InterVariable.name()),
            ),
        ),
        text(&parent).style(
            Style::new().flex_grow(1.).set_text_style(
                TextStyle::new()
                    .font_size(13.)
                    .color(theme.fg().with_alpha(150))
                    .italic()
                    .font_family(Iosevka.name()),
            ),
        ),
        // Fixed-size slot so the row keeps its height when the button hides.
        container((switch! {
            if is_hovered => container((icon(X, theme.fg(), 14),))
                .on_event(EventKind::Click, move |_| Some(LandingMsg::RemoveFolder(index)))
                .style(
                    Style::new()
                        .padding(Edges::all(4.))
                        .corner_radius(50.)
                        .bg_color(clr!(ll_blue).with_alpha(38))
                        .on_hover(|s| s.bg_color(clr!(ll_blue).with_alpha(70)))
                        .on_active(|s| s.scale(0.92))
                        .transition_all(100., Curve::ease_in_out()),
                ),
            else => text(""),
        },))
        .style(
            Style::new()
                .width(Size::Fixed(22))
                .height(Size::Fixed(22))
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::Center),
        ),
    ))
    .on_event(EventKind::HoverIn, move |_| {
        Some(LandingMsg::HoverFolder(index))
    })
    .on_event(EventKind::HoverOut, move |_| {
        Some(LandingMsg::HoverFolderQuit(index))
    })
    .style(
        Style::new()
            .border(1.0, theme.teal_gray())
            .corner_radius(4.0)
            .width(Size::Fill)
            .align_items(AlignItems::Center)
            .gap(14.0)
            .padding(Edges::all(7.0))
            .on_hover(|s| s.border(1.0, theme.teal_gray_accent())),
    )
}

/// A pill button in the style of the library's filter tabs.
fn pill(
    leading: &str,
    content: &str,
    active: bool,
    theme: Theme,
    msg: LandingMsg,
) -> impl View<LandingState, Message = LandingMsg> + use<> {
    let (fg, bg) = if active {
        (clr!(white), clr!(ll_blue))
    } else {
        (theme.fg(), clr!(ll_blue).with_alpha(38))
    };

    row((
        icon(leading, fg, 18),
        text(content).style(
            Style::new().set_text_style(
                TextStyle::new()
                    .font_size(16.)
                    .font_weight(FontWeight::BOLD)
                    .font_family(InterVariable.name())
                    .color(fg),
            ),
        ),
    ))
    .on_event(EventKind::Click, move |_| Some(msg.clone()))
    .style(
        Style::new()
            .align_items(AlignItems::Center)
            .gap(6.)
            .padding(Edges::symmetric(18., 6.))
            .corner_radius(40.)
            .bg_color(bg)
            .on_active(|s| s.scale(0.96))
            .transition_all(100., Curve::ease_in_out()),
    )
}

/// The list of folders to index, plus "Add folder" and "Index library".
pub fn music_dirs_component(
    music_dirs: &[PathBuf],
    hovered_folder: Option<usize>,
    theme: Theme,
) -> impl View<LandingState, Message = LandingMsg> + use<> {
    let rows: Vec<_> = music_dirs
        .iter()
        .enumerate()
        .map(|(i, dir)| folder_row(i, dir, hovered_folder == Some(i), theme))
        .collect();

    column((
        column((
            text("Music folders").style(
                Style::new().set_text_style(
                    TextStyle::new()
                        .font_size(20.)
                        .font_weight(FontWeight::BOLD)
                        .font_family(InterVariable.name())
                        .color(theme.fg()),
                ),
            ),
            text("Everything inside these folders makes up your library.")
                .style(Style::new().apply(theme.subtitle(None))),
        ))
        .style(Style::new().gap(2.0)),
        music_dirs.is_empty().then_some(
            text("No folder yet, add one to get started.").style(
                Style::new()
                    .width(Size::Fill)
                    .padding(Edges::all(7.0))
                    .border(1.0, theme.teal_gray())
                    .corner_radius(4.0)
                    .set_text_style(
                        TextStyle::new()
                            .font_size(14.)
                            .color(theme.fg().with_alpha(150))
                            .italic()
                            .alignment(Alignment::Center)
                            .font_family(InterVariable.name()),
                    ),
            ),
        ),
        column(rows).style(Style::new().width(Size::Fill).gap(6.0)),
        row((
            pill(FOLDER, "Add folder", false, theme, LandingMsg::PickFolder),
            pill(
                CHECK,
                "Index library",
                true,
                theme,
                LandingMsg::StartIndexing,
            ),
        ))
        .style(
            Style::new()
                .width(Size::Fill)
                .align_items(AlignItems::Center)
                .justify_content(JustifyContent::SpaceBetween),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fixed(560))
            .gap(16.0)
            .padding(Edges::all(20.0))
            .bg_color(theme.bg())
            .corner_radius(12.0),
    )
}

pub fn render(
    state: &LandingState,
    theme: Theme,
) -> impl View<LandingState, Message = LandingMsg> + use<> {
    column((
        svg(SvgData::from_str(BANNER).unwrap())
            .color(clr!(white))
            .fit(ObjectFit::Contain)
            .style(
                Style::new()
                    .width(Size::Percent(0.70))
                    .height(Size::Fixed(120))
                    .align_self(AlignSelf::Center),
            ),
        (!state.is_indexing).then_some(music_dirs_component(
            &state.music_dirs,
            state.hovered_folder,
            theme,
        )),
        state.is_indexing.then_some(
            column((progress_bar(0.0)
                .indeterminate(true)
                .fill_color(clr!(white))
                .track_color(clr!(ll_blue)),))
            .style(
                Style::new()
                    .corner_radius(20.)
                    .width(Size::Fixed(200))
                    .height(Size::Fixed(10)),
            ),
        ),
        state.error.as_ref().and_then(|e| {
            Some(
                text(e).style(
                    Style::new().set_text_style(
                        TextStyle::new()
                            .family(InterVariable.name())
                            .color(theme.error())
                            .weight(FontWeight::BOLD),
                    ),
                ),
            )
        }),
        text(if state.log.is_some() {
            state.log.as_ref().unwrap()
        } else {
            ""
        })
        .style(
            Style::new()
                .set_text_style(
                    TextStyle::new()
                        .color(clr!(white))
                        .font_weight(FontWeight::BOLD)
                        .font_size(14.)
                        .font_family(Iosevka.name()),
                )
                .position(PositionStrategy::absolute().bottom(10.).left(10.)),
        ),
    ))
    .style(
        Style::new()
            .width(Size::Fill)
            .height(Size::Fill)
            .align_items(AlignItems::Center)
            .justify_content(JustifyContent::Center)
            .gap(24.0)
            .bg_color(clr!(ll_blue)),
    )
}
