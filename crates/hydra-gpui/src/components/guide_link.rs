//! Text and a question glyph that open a help article
//! (`services::help::open_article`). The text underlines while hovered; an
//! optional native `title`.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{
    AnyElement, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*, px, svg,
};

use crate::assets::icon;

/// The theme slot of a link (`a.link`).
const LINK: &str = crate::custom_theme::slot::CONTENT_LINK;

/// `text` then the question icon at `icon_size` (12 or 16), the glyph in the
/// muted color (the section titles it sits in).
pub fn guide_link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    article: &'static str,
    icon_size: f32,
    title: Option<SharedString>,
) -> AnyElement {
    if !hydra_core::config::ONLINE_SERVICES {
        return div().child(text.into()).into_any_element();
    }
    let id: ElementId = id.into();
    let group = SharedString::from(format!("guide-link-{article}"));
    let link = div()
        .id(id)
        .group(group.clone())
        .flex()
        .items_center()
        .gap(px(4.))
        .cursor_pointer()
        .on_click(move |_, _, _| crate::services::help::open_article(article))
        // an id gives the text its hover state, so a change of the group's
        // hover redraws it (without one the underline waited for the next
        // repaint of the view)
        .child(
            div()
                .id("guide-link-text")
                .map(|d| crate::custom_theme::apply::text(d, LINK))
                .group_hover(group, |s| {
                    crate::custom_theme::apply::hover(s.underline(), LINK)
                })
                .child(text.into()),
        )
        .child(
            svg()
                .path(icon(if icon_size >= 16.0 {
                    "question-16"
                } else {
                    "question-12"
                }))
                .size(px(icon_size))
                .flex_none()
                .text_color(crate::theme::hex(crate::theme::MUTED)),
        );
    match title {
        Some(title) => crate::components::title_tip::title(link, title).into_any_element(),
        None => link.into_any_element(),
    }
}

thread_local! {
    /// Each inline guide link's paragraph width, measured last frame.
    static WIDTHS: RefCell<HashMap<String, f32>> = RefCell::default();
}
