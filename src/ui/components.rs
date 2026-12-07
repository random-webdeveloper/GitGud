//! Small Material 3 building blocks.

use gpui::{
    AnyElement, ClickEvent, ElementId, Hsla, IntoElement, ParentElement, Pixels, SharedString,
    Stateful, Styled, Svg, App, Window, div, prelude::*, px, svg, Div, FontWeight,
};

use crate::assets::Icon;
use crate::theme::{self, theme};

pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> Svg {
    svg().path(icon.path()).size(size).flex_none().text_color(color)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Round icon button (M3 standard icon button, compact).
pub fn icon_button(
    id: impl Into<ElementId>,
    ic: Icon,
    size: Pixels,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let t = theme();
    div()
        .id(id)
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_FULL)
        .cursor_pointer()
        .text_color(t.on_surface_variant)
        .hover(|s| s.bg(t.hover))
        .active(|s| s.bg(t.pressed))
        .on_click(on_click)
        .child(icon(ic, size * 0.55, t.on_surface_variant))
}

pub enum ButtonKind {
    Filled,
    Tonal,
    Outlined,
    /// destructive confirmation (M3 error colour)
    Danger,
}

pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    kind: ButtonKind,
    height: Pixels,
    disabled: bool,
    full_width: bool,
    on_click: Option<ClickHandler>,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button {
        id: id.into(),
        label: label.into(),
        icon: None,
        kind: ButtonKind::Tonal,
        height: px(24.),
        disabled: false,
        full_width: false,
        on_click: None,
    }
}

impl Button {
    pub fn kind(mut self, k: ButtonKind) -> Self {
        self.kind = k;
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = px(h);
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl IntoElement for Button {
    type Element = Stateful<Div>;

    fn into_element(self) -> Self::Element {
        let t = theme();
        let (bg, fg, border) = match (&self.kind, self.disabled) {
            (_, true) => (Some(t.surface_highest), t.outline, None),
            (ButtonKind::Filled, _) => (Some(t.primary), t.on_primary, None),
            (ButtonKind::Tonal, _) => (Some(t.secondary_container), t.on_secondary_container, None),
            (ButtonKind::Outlined, _) => (None, t.on_surface_variant, Some(t.outline_variant)),
            (ButtonKind::Danger, _) => (Some(t.error), t.on_error, None),
        };
        let h = self.height;
        let text_size = if h >= px(32.) { theme::text() + px(0.5) } else { theme::text_sm() };
        let mut el = div()
            .id(self.id)
            .h(h)
            .px(if h >= px(32.) { px(16.) } else { px(10.) })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .rounded(theme::RADIUS_FULL)
            .text_size(text_size)
            .font_weight(if h >= px(32.) { FontWeight::BOLD } else { FontWeight::SEMIBOLD })
            .text_color(fg)
            .whitespace_nowrap();
        if self.full_width {
            el = el.w_full();
        }
        if let Some(bg) = bg {
            el = el.bg(bg);
        }
        if let Some(b) = border {
            el = el.border_1().border_color(b);
        }
        if let Some(i) = self.icon {
            el = el.child(icon(i, h * 0.5, fg));
        }
        el = el.child(self.label);
        if !self.disabled {
            el = el.cursor_pointer().hover(|s| s.opacity(0.88)).active(|s| s.opacity(0.76));
            if let Some(cb) = self.on_click {
                el = el.on_click(cb);
            }
        }
        el
    }
}

/// One segment of an M3 segmented button.
/// One option of a segmented control. Deliberately quiet: the selected
/// option is a soft raised pill, the others are plain muted text.
pub fn segment(
    id: impl Into<ElementId>,
    label: Option<&'static str>,
    ic: Option<Icon>,
    active: bool,
    _first: bool,
    _last: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let t = theme();
    let fg = if active { t.on_surface } else { t.outline };
    let mut el = div()
        .id(id)
        .h_full()
        .px(px(if label.is_some() { 8. } else { 7. }))
        .flex()
        .items_center()
        .gap(px(3.))
        .rounded(theme::RADIUS_FULL)
        .cursor_pointer()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(active, |s| s.bg(t.surface_highest))
        .when(!active, |s| s.hover(|s| s.text_color(t.on_surface_variant)))
        .on_click(on_click);
    if let Some(i) = ic {
        el = el.child(icon(i, px(11.), fg));
    } else if active {
        el = el.child(icon(Icon::Check, px(10.), t.on_surface_variant));
    }
    if let Some(l) = label {
        el = el.child(l);
    }
    el
}

/// Container for `segment`s: a faint track, no outline.
pub fn segmented(height: f32, children: Vec<AnyElement>) -> Div {
    let t = theme();
    div()
        .h(px(height))
        .p(px(2.))
        .flex()
        .flex_none()
        .rounded(theme::RADIUS_FULL)
        .bg(t.surface_high.opacity(0.55))
        .children(children)
}

/// Coloured status letter (M/A/D/R/?).
pub fn status_chip(kind: char) -> Div {
    let t = theme();
    let color = match kind {
        'A' | '?' => t.added,
        'D' => t.deleted,
        'R' => t.renamed,
        'C' => t.conflicted,
        _ => t.modified,
    };
    let letter = match kind {
        '?' => 'A',
        k => k,
    };
    div()
        .size(px(16.))
        .flex_none()
        .rounded(theme::RADIUS_SM)
        .bg(color.opacity(0.18))
        .text_color(color)
        .text_size(px(9.5))
        .font_weight(FontWeight::EXTRA_BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(letter.to_string())
}

pub fn count_badge(n: usize, bg: Hsla, fg: Hsla) -> Div {
    div()
        .min_w(px(18.))
        .h(px(16.))
        .px(px(5.))
        .rounded(px(8.))
        .bg(bg)
        .text_color(fg)
        .text_size(theme::text_xs() + px(0.5))
        .font_weight(FontWeight::BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(n.to_string())
}

/// "src/ui/" dim + "file.rs" bright
pub fn path_label(path: &str) -> Div {
    let t = theme();
    let (dir, name) = match path.rfind('/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => ("", path),
    };
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(theme::text_sm() + px(0.5))
        .flex()
        .child(div().flex_none().text_color(t.outline).child(dir.to_string()))
        .child(div().text_color(t.on_surface).truncate().child(name.to_string()))
}

/// Round author picture, or the initials on `color` without one.
pub fn avatar(initials: &str, color: Hsla, size: Pixels, image: Option<std::sync::Arc<gpui::Image>>) -> Div {
    if let Some(img) = image {
        return div()
            .size(size)
            .flex_none()
            .rounded(theme::RADIUS_FULL)
            .overflow_hidden()
            .bg(color)
            .child(gpui::img(img).size_full().rounded(theme::RADIUS_FULL));
    }
    div()
        .size(size)
        .flex_none()
        .rounded(theme::RADIUS_FULL)
        .bg(color)
        .text_color(theme().surface)
        .text_size(size * 0.38)
        .font_weight(FontWeight::EXTRA_BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(initials.to_string())
}
