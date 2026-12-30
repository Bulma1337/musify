//! Rows and grids of cards.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, ElementId, Window, div};
use musify_core::i18n::t;
use musify_ui::*;

use super::card::{card_height, text_width};
use super::page_link;
use crate::state::Route;

const CARD_MIN_WIDTH: f32 = 176.;

/// How many cards fit beside each other, at least two.
fn columns(width: f32) -> usize {
    ((width / CARD_MIN_WIDTH) as usize).max(2)
}

/// Width of a card in a shelf or grid of this width.
pub fn card_width(width: f32) -> f32 {
    width / columns(width) as f32
}

/// A titled row with as many cards as fit; `more` is the page with all of them. `width` is that of
/// the shelf, `card` draws one of the `count` cards with the width it gets. Nothing without cards.
pub fn shelf(
    id: impl Into<ElementId>,
    title: impl Into<gpui::SharedString>,
    more: Option<Route>,
    width: f32,
    count: usize,
    card: impl Fn(usize, f32) -> AnyElement,
) -> Option<impl IntoElement> {
    if count == 0 {
        return None;
    }
    let columns = columns(width);
    let title = title.into();
    let heading = div().min_w_0().type_2xl().bold().tight();
    let heading = match &more {
        Some(route) => heading.child(page_link("title", title, route.clone())),
        None => heading.truncate().child(title),
    };
    let all = more.filter(|_| count > columns).map(|route| {
        div()
            .flex_none()
            .type_sm()
            .bold()
            .text_color(theme::subdued())
            .child(page_link("all", t("common.showAll"), route))
    });
    let cards = (0..count.min(columns)).map(|i| card(i, width / columns as f32));
    Some(
        div()
            .id(id)
            .w_full()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(4.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(u(16.))
                    .px(u(12.))
                    .child(heading)
                    .children(all),
            )
            .child(div().flex().items_start().children(cards)),
    )
}

/// Subtitles with their widths, measured once.
#[derive(Default)]
struct Measured {
    texts: Vec<(String, f32)>,
}

/// All cards of a page below each other; only the visible ones exist. `subtitle` is the plain text
/// below a card's title, which decides how high its row is.
pub fn card_grid(
    id: impl Into<ElementId>,
    width: f32,
    count: usize,
    subtitle: impl Fn(usize) -> String,
    card: impl Fn(usize, f32, &mut Window, &mut App) -> AnyElement + 'static,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let id = id.into();
    let columns = columns(width);
    let card_width = width / columns as f32;
    let room = text_width(card_width);
    let measured = window.use_keyed_state((id.clone(), "texts"), cx, |_, _| Measured::default());
    let lines: Vec<usize> = measured.update(cx, |measured, _| {
        measured.texts.truncate(count);
        (0..count)
            .map(|i| {
                let text = subtitle(i);
                let known = measured.texts.get(i).filter(|(known, _)| *known == text);
                let width = match known {
                    Some((_, width)) => *width,
                    None => {
                        let width = text_px(&text, 14., window);
                        if i < measured.texts.len() {
                            measured.texts[i] = (text.clone(), width);
                        } else {
                            measured.texts.push((text.clone(), width));
                        }
                        width
                    }
                };
                match text.is_empty() {
                    true => 0,
                    false if width > room => 2,
                    false => 1,
                }
            })
            .collect()
    });
    let heights: Rc<[f32]> = lines
        .chunks(columns)
        .map(|row| card_height(card_width, row.iter().copied().max().unwrap_or(0)))
        .collect();
    virtual_list(id, heights, move |row, _, window, cx| {
        let first = row * columns;
        let cards = (first..count.min(first + columns)).map(|i| card(i, card_width, window, cx));
        div()
            .flex()
            .items_start()
            .children(cards.collect::<Vec<_>>())
            .into_any_element()
    })
    .overscan(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_columns_as_fit() {
        assert_eq!(columns(100.), 2);
        assert_eq!(columns(527.), 2);
        assert_eq!(columns(528.), 3);
        assert_eq!(columns(1000.), 5);
        assert!((card_width(532.) - 177.333).abs() < 0.001);
    }
}
