//! Names to pick from: the artists, or the genres.

use std::sync::Arc;

use mtk::{
    AlignItems, Color, Edges, JustifyContent, Size, Style, TransitionProperty,
    animation::Curve,
    text_property::FontWeight,
    ui::{
        BoxedViewExt, EventKind, ViewEventExt, ViewStyleExt,
        keyed::{keyed, keyed_sequence},
        widgets::{container, row, scroll_view, spacer, text, virtual_list_count},
    },
};

use super::{
    Body,
    common::{scrollbar, style_text, track_row},
};
use crate::pages::stage::{
    StageMsg,
    layout::IsleId,
    menu::{Subject, with_menu},
};

const ROW: f32 = 34.;

pub(super) struct Name {
    /// What it names, for its menu and for what a click opens.
    pub of: Subject,
    pub name: String,
    /// Its tracks, or its plays.
    pub count: usize,
}

/// The names in alphabetical order: as a list with their counts, or as a cloud
/// where the more one counts, the larger it is. Clicking one opens it.
pub(super) fn names(mut names: Vec<Name>, as_list: bool, fg: Color, from: IsleId) -> Body {
    // A total order: they come out of a fresh hash map, in a new order each
    // render, and names tying here would swap places at every tick.
    names.sort_by_cached_key(|n| (n.name.to_lowercase(), n.name.clone(), format!("{:?}", n.of)));
    let names = Arc::new(names);
    let open = move |of: Subject| {
        of.isle()
            .map_or(StageMsg::Dismiss, |kind| StageMsg::Open { kind, from })
    };

    if as_list {
        return virtual_list_count(names.len(), ROW, move |i| {
            let Name { of, name, count } = &names[i];
            let row = track_row(
                spacer().style(Style::new().width(Size::px(0.))).boxed(),
                name,
                None,
                None,
                &count.to_string(),
                false,
                fg,
                open(*of),
            );
            container((with_menu(row, *of, from),)).style(
                Style::new()
                    .width(Size::Fill)
                    .height(Size::px(ROW))
                    .flex_shrink(0.)
                    .justify_content(JustifyContent::Center),
            )
        })
        .buffer(6)
        .scrollbar(scrollbar(fg))
        .style(Style::new().width(Size::Fill).height(Size::Fill))
        .boxed();
    }

    // Four sizes only, by how much each counts against the one that counts
    // most: few sizes read as tiers, and each is rasterized apart (see
    // `style_text`).
    let most = names.iter().map(|n| n.count).max().unwrap_or(1).max(1) as f32;
    let words = keyed_sequence(names.iter().map(|Name { of, name, count }| {
        let t = (*count as f32 / most).sqrt();
        let (size, weight, alpha) = match t {
            t if t > 0.75 => (26., FontWeight::BOLD, 240),
            t if t > 0.5 => (20., FontWeight::SEMI_BOLD, 210),
            t if t > 0.3 => (16., FontWeight::MEDIUM, 180),
            _ => (13., FontWeight::NORMAL, 140),
        };
        let msg = open(*of);
        let word = text(name)
            .style(
                Style::new()
                    .set_text_style(style_text(size, weight, fg.with_alpha(alpha)))
                    .padding(Edges::symmetric(5., 2.))
                    .corner_radius(6.)
                    .on_hover(move |s| s.bg_color(fg.with_alpha(14)))
                    .transition(TransitionProperty::Background, 120., Curve::ease_out()),
            )
            .on_event(EventKind::Click, move |_| Some(msg.clone()));
        keyed(*of, with_menu(word, *of, from))
    }));
    scroll_view(
        row(words).style(
            Style::new()
                .width(Size::Fill)
                .gap(4.)
                .align_items(AlignItems::Center)
                .flex_wrap(mtk::FlexWrap::Wrap)
                .padding(Edges::all(0.).right(8.)),
        ),
    )
    .scrollbar(scrollbar(fg))
    .style(Style::new().width(Size::Fill).height(Size::Fill))
    .boxed()
}
