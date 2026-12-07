//! Tooltips and the confirmation dialog (Material 3 "basic dialog").

use gpui::{
    AnyView, App, Context, Focusable, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, anchored, deferred, div, prelude::*, px,
};

use super::components::{ButtonKind, button};
use super::repo_view::RepoView;
use super::text_input::{InputEvent, TextInput};
use crate::theme::{self, theme};

// ---- tooltip -----------------------------------------------------------------

pub struct Tooltip {
    text: SharedString,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = theme();
        div()
            .font_family(t.font_sans.clone())
            .mt(px(6.))
            .px(px(8.))
            .py(px(4.))
            .rounded(theme::RADIUS_SM)
            .bg(t.surface_highest)
            .text_color(t.on_surface)
            .text_size(theme::text_sm())
            .shadow_md()
            .child(self.text.clone())
    }
}

/// `.tooltip(tooltip("Discard all changes"))`
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip { text: text.clone() }).into()
}

/// Platform shortcut label: `keys("⌘⇧F", "Ctrl+F")`
pub fn keys(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { other }
}

// ---- confirmation dialog -------------------------------------------------------

type ConfirmAction = Box<dyn FnOnce(&mut RepoView, &mut Context<RepoView>)>;

pub struct Confirm {
    pub title: String,
    pub detail: String,
    pub confirm_label: &'static str,
    /// red confirm button for destructive actions
    pub danger: bool,
    pub action: Option<ConfirmAction>,
}

impl RepoView {
    /// Ask before doing something non-destructive (blue confirm button).
    pub(super) fn confirm_safe(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        confirm_label: &'static str,
        action: impl FnOnce(&mut RepoView, &mut Context<RepoView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.confirm(title, detail, confirm_label, action, cx);
        if let Some(c) = self.confirm.as_mut() {
            c.danger = false;
        }
    }

    /// Ask before doing something destructive. Escape / Cancel / click on
    /// the scrim aborts.
    pub(super) fn confirm(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        confirm_label: &'static str,
        action: impl FnOnce(&mut RepoView, &mut Context<RepoView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.pull_menu = false;
        self.branch_popover = false;
        self.confirm = Some(Confirm {
            title: title.into(),
            detail: detail.into(),
            confirm_label,
            danger: true,
            action: Some(Box::new(action)),
        });
        cx.notify();
    }

    pub(super) fn render_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = theme();
        let c = self.confirm.as_ref()?;
        let size = window.viewport_size();
        Some(
            deferred(anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("confirm-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("confirm-card")
                            .w(px(380.))
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            // clicks inside the card must not reach the scrim
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(c.title.clone()))
                            .child(div().text_color(t.on_surface_variant).line_height(px(18.)).child(c.detail.clone()))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .pt(px(8.))
                                    .child(
                                        button("confirm-cancel", "Cancel")
                                            .kind(ButtonKind::Outlined)
                                            .height(34.)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.confirm = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        button("confirm-ok", c.confirm_label)
                                            .kind(if c.danger { ButtonKind::Danger } else { ButtonKind::Filled })
                                            .height(34.)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(mut c) = this.confirm.take() {
                                                    if let Some(action) = c.action.take() {
                                                        action(this, cx);
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }
}

// ---- input dialog ------------------------------------------------------------------

type PromptAction = Box<dyn FnOnce(&mut RepoView, PromptResult, &mut Context<RepoView>)>;

/// What the user entered: one string per field, and the checkbox state.
pub struct PromptResult {
    pub values: Vec<String>,
    pub checked: bool,
}

pub struct PromptField {
    pub label: &'static str,
    pub input: gpui::Entity<TextInput>,
    /// the dialog can't be confirmed while this field is empty
    pub required: bool,
}

/// A small form dialog: title, optional text, 1–n text fields, an optional
/// checkbox. Enter in a single-line field confirms.
pub struct Prompt {
    pub title: String,
    pub detail: Option<String>,
    pub fields: Vec<PromptField>,
    pub check: Option<(&'static str, bool)>,
    pub confirm_label: &'static str,
    pub action: Option<PromptAction>,
    /// focus the first field on the next render (we have no window here)
    pub focus_pending: bool,
    _subs: Vec<gpui::Subscription>,
}

/// Builder: `PromptSpec::new("Rename branch", "Rename").field("Name", "", "main", true)`.
pub struct PromptSpec {
    title: String,
    detail: Option<String>,
    fields: Vec<(&'static str, String, String, bool, usize)>,
    check: Option<(&'static str, bool)>,
    confirm_label: &'static str,
}

impl PromptSpec {
    pub fn new(title: impl Into<String>, confirm_label: &'static str) -> Self {
        Self { title: title.into(), detail: None, fields: Vec::new(), check: None, confirm_label }
    }
    pub fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }
    /// label, placeholder, initial value, required
    pub fn field(mut self, label: &'static str, placeholder: impl Into<String>, value: impl Into<String>, required: bool) -> Self {
        self.fields.push((label, placeholder.into(), value.into(), required, 0));
        self
    }
    /// multi-line field with `lines` visible lines (Ctrl+Enter confirms)
    pub fn multiline(mut self, label: &'static str, placeholder: impl Into<String>, value: impl Into<String>, lines: usize) -> Self {
        self.fields.push((label, placeholder.into(), value.into(), false, lines));
        self
    }
    pub fn check(mut self, label: &'static str, on: bool) -> Self {
        self.check = Some((label, on));
        self
    }
}

impl RepoView {
    pub(super) fn prompt(
        &mut self,
        spec: PromptSpec,
        action: impl FnOnce(&mut RepoView, PromptResult, &mut Context<RepoView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.pull_menu = false;
        self.branch_popover = false;
        let mut subs = Vec::new();
        let fields = spec
            .fields
            .into_iter()
            .map(|(label, placeholder, value, required, lines)| {
                let input = cx.new(|cx| {
                    let mut i = TextInput::new(cx, placeholder);
                    if lines > 0 {
                        i = i.multiline(lines);
                    }
                    i.set_text(value, cx);
                    i
                });
                subs.push(cx.subscribe(&input, |this, _, ev: &InputEvent, cx| match ev {
                    InputEvent::Submit => this.submit_prompt(cx),
                    InputEvent::Changed => cx.notify(),
                }));
                PromptField { label, input, required }
            })
            .collect();
        self.prompt = Some(Prompt {
            title: spec.title,
            detail: spec.detail,
            fields,
            check: spec.check,
            confirm_label: spec.confirm_label,
            action: Some(Box::new(action)),
            focus_pending: true,
            _subs: subs,
        });
        cx.notify();
    }

    fn prompt_ready(&self, cx: &gpui::App) -> bool {
        self.prompt
            .as_ref()
            .is_some_and(|p| p.fields.iter().all(|f| !f.required || !f.input.read(cx).text().trim().is_empty()))
    }

    pub(super) fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        if !self.prompt_ready(cx) {
            return;
        }
        let Some(mut p) = self.prompt.take() else { return };
        let values = p.fields.iter().map(|f| f.input.read(cx).text().to_string()).collect();
        let checked = p.check.map(|(_, on)| on).unwrap_or(false);
        if let Some(action) = p.action.take() {
            action(self, PromptResult { values, checked }, cx);
        }
        cx.notify();
    }

    pub(super) fn render_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = theme();
        let ready = self.prompt_ready(cx);
        let p = self.prompt.as_mut()?;
        if p.focus_pending {
            p.focus_pending = false;
            if let Some(f) = p.fields.first() {
                window.focus(&f.input.read(cx).focus_handle(cx));
            }
        }
        let p = self.prompt.as_ref()?;
        let size = window.viewport_size();
        let fields: Vec<gpui::AnyElement> = p
            .fields
            .iter()
            .enumerate()
            .map(|(ix, f)| {
                let focused = f.input.read(cx).focus_handle(cx).is_focused(window);
                div()
                    .relative()
                    .child(
                        div()
                            .id(("prompt-field", ix))
                            .min_h(px(36.))
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .px(px(11.))
                            .py(px(9.))
                            .rounded(px(6.))
                            .when(focused, |s| s.border_2().border_color(t.primary))
                            .when(!focused, |s| s.border_1().border_color(t.outline))
                            .line_height(px(17.))
                            .child(f.input.clone()),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(9.))
                            .top(px(-7.))
                            .px(px(4.))
                            .bg(t.surface_high)
                            .text_size(theme::text_xs())
                            .line_height(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if focused { t.primary } else { t.on_surface_variant })
                            .child(f.label),
                    )
                    .into_any_element()
            })
            .collect();
        let check = p.check;
        Some(
            deferred(anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("prompt-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.prompt = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("prompt-card")
                            .w(px(420.))
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(18.))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(p.title.clone()))
                            .when_some(p.detail.clone(), |s, d| {
                                s.child(div().mt(px(-6.)).text_color(t.on_surface_variant).line_height(px(18.)).child(d))
                            })
                            .children(fields)
                            .when_some(check, |s, (label, on)| {
                                s.child(
                                    div()
                                        .id("prompt-check")
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some((_, on)) = this.prompt.as_mut().and_then(|p| p.check.as_mut()) {
                                                *on = !*on;
                                            }
                                            cx.notify();
                                        }))
                                        .child(checkbox(on))
                                        .child(label),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        button("prompt-cancel", "Cancel")
                                            .kind(ButtonKind::Outlined)
                                            .height(34.)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.prompt = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        button("prompt-ok", p.confirm_label)
                                            .kind(ButtonKind::Filled)
                                            .height(34.)
                                            .disabled(!ready)
                                            .on_click(cx.listener(|this, _, _, cx| this.submit_prompt(cx))),
                                    ),
                            ),
                    ),
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }
}

/// M3 checkbox (18 px).
pub fn checkbox(on: bool) -> impl IntoElement {
    let t = theme();
    div()
        .size(px(18.))
        .flex_none()
        .rounded(px(3.))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |s| s.bg(t.primary))
        .when(!on, |s| s.border_2().border_color(t.on_surface_variant))
        .when(on, |s| s.child(super::components::icon(crate::assets::Icon::Check, px(14.), t.on_primary)))
}

// ---- error details ---------------------------------------------------------------------

/// The line of a git error worth showing in the status bar: the first
/// "fatal:" / "error:" / rejected / denied line, otherwise the first line.
pub fn error_summary(msg: &str) -> String {
    let lines: Vec<&str> = msg.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let key = lines.iter().find(|l| {
        let l = l.to_lowercase();
        l.contains("fatal:") || l.contains("error:") || l.contains("rejected]") || l.contains("denied") || l.contains("conflict")
    });
    key.or(lines.first()).copied().unwrap_or("").to_string()
}

/// A plain-language hint for common git failures.
pub fn error_hint(msg: &str) -> Option<&'static str> {
    let m = msg.to_lowercase();
    if m.contains("without `workflow` scope") {
        Some("The commit changes a GitHub Actions workflow, and GitGud's GitHub login was made without permission for that. Sign out of the GitHub account (profile menu → account settings) and connect it again – the new login asks for the workflow permission.")
    } else if m.contains("could not read username") || m.contains("authentication failed") || m.contains("invalid username or password") || m.contains("terminal prompts disabled") {
        Some("Git couldn't log in to the server. Connect your GitHub / GitLab account in the profile menu (top right), or set up an SSH key or a credential helper.")
    } else if m.contains("permission denied (publickey)") {
        Some("The server rejected your SSH key. Add your public key to your account on the server, or use an HTTPS remote with a connected account.")
    } else if m.contains("403") || m.contains("permission to") && m.contains("denied") {
        Some("You are logged in but have no write access to this repository (or the token lacks the needed permission).")
    } else if m.contains("[rejected]") && (m.contains("non-fast-forward") || m.contains("fetch first")) {
        Some("The remote has commits you don't have yet. Pull first, then push again.")
    } else if m.contains("stale info") {
        Some("Force push with lease refused: someone pushed in the meantime. Fetch and check their commits first.")
    } else if m.contains("no upstream") || m.contains("has no upstream branch") {
        Some("This branch has no upstream yet. Use Push in the branch's context menu or set an upstream.")
    } else if m.contains("does not appear to be a git repository") {
        Some("That remote doesn't exist in this repository. Check the remotes in the sidebar (Remote view) or add one.")
    } else if m.contains("could not resolve host") || m.contains("network is unreachable") || m.contains("connection timed out") {
        Some("The server isn't reachable. Check the network connection and the remote URL.")
    } else if m.contains("would be overwritten") || m.contains("please commit your changes or stash them") {
        Some("Uncommitted changes are in the way. Commit or stash them first.")
    } else {
        None
    }
}

impl RepoView {
    pub(super) fn render_error_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = theme();
        let msg = self.error_detail.clone()?;
        let size = window.viewport_size();
        let hint = error_hint(&msg);
        let copy_text = msg.clone();
        Some(
            deferred(anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("error-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.error_detail = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("error-card")
                            .w(px(620.))
                            .max_h(size.height * 0.8)
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(super::components::icon(crate::assets::Icon::Warning, px(20.), t.error))
                                    .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child("Something went wrong")),
                            )
                            .when_some(hint, |s, h| {
                                s.child(
                                    div()
                                        .p(px(12.))
                                        .rounded(theme::RADIUS)
                                        .bg(t.primary.opacity(0.10))
                                        .line_height(px(18.))
                                        .child(h),
                                )
                            })
                            .child(div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.on_surface_variant).child("GIT OUTPUT"))
                            .child(
                                div()
                                    .id("error-text")
                                    .flex_1()
                                    .min_h(px(60.))
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .p(px(12.))
                                    .rounded(theme::RADIUS)
                                    .bg(t.surface_lowest)
                                    .font_family(t.font_mono.clone())
                                    .text_size(theme::text_sm())
                                    .line_height(px(17.))
                                    .children(msg.lines().map(|l| div().child(l.to_string()))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(button("error-copy", "Copy").kind(ButtonKind::Outlined).height(34.).on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()))
                                    }))
                                    .child(button("error-close", "Close").kind(ButtonKind::Filled).height(34.).on_click(cx.listener(|this, _, _, cx| {
                                        this.error_detail = None;
                                        cx.notify();
                                    }))),
                            ),
                    ),
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }
}
