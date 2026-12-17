//! Settings dialog: theme (dark / graphite / light), UI text size, translucency, and the git
//! identity (user.name / user.email) of the repository in the active tab.

use gpui::{AnyElement, Context, Entity, FontWeight, Window, anchored, deferred, div, prelude::*, px};
use std::path::PathBuf;

use super::components::{ButtonKind, button, segment, segmented};
use super::text_input::TextInput;
use super::workspace::{Tab, Workspace};
use crate::git;
use crate::theme::{self, Palette, theme};

pub struct Settings {
    /// repository of the active tab (identity section), if any
    repo: Option<(PathBuf, String)>,
    name: Entity<TextInput>,
    email: Entity<TextInput>,
    /// the values the fields started with, to see what changed
    initial: (String, String),
    message: Option<(bool, String)>,
    /// Escape closes the dialog while it has focus
    focus: gpui::FocusHandle,
}

const SIZES: [(f32, &str); 4] = [(11., "Small"), (12., "Default"), (13., "Large"), (14., "Larger")];

impl Workspace {
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repo = match self.tabs.get(self.active) {
            Some(Tab::Repo(v)) => {
                let v = v.read(cx);
                Some((v.path.clone(), v.title()))
            }
            _ => None,
        };
        let (local, global) = match &repo {
            Some((p, _)) => (git::ops::identity(p, true), git::ops::identity(p, false)),
            None => ((String::new(), String::new()), (String::new(), String::new())),
        };
        let field = |placeholder: String, value: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut i = TextInput::new(cx, placeholder);
                i.set_text(value, cx);
                i
            })
        };
        let name_ph = if global.0.is_empty() { "Your Name".to_string() } else { format!("{} (global)", global.0) };
        let email_ph = if global.1.is_empty() { "you@example.com".to_string() } else { format!("{} (global)", global.1) };
        let name = field(name_ph, local.0.clone(), cx);
        let email = field(email_ph, local.1.clone(), cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.settings = Some(Settings { repo, name, email, initial: local, message: None, focus });
        cx.notify();
    }

    fn apply_appearance(&mut self, palette: Option<Palette>, size: Option<f32>, cx: &mut Context<Self>) {
        if let Some(p) = palette {
            theme::set_palette(p);
            self.state.light = p == Palette::Light;
            self.state.graphite = p == Palette::Graphite;
        }
        if let Some(s) = size {
            theme::set_text_size(s);
            self.state.text_size = s;
        }
        self.state.save();
        // syntax colours depend on the theme: reload open file views
        for tab in &self.tabs {
            if let Tab::Repo(v) = tab {
                v.update(cx, |v, cx| v.reload_file_view(cx));
            }
        }
        cx.refresh_windows();
    }

    fn set_translucent(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        theme::set_translucent(on);
        self.state.translucent = on;
        self.state.save();
        window.set_background_appearance(theme::window_background());
        cx.refresh_windows();
    }

    fn set_gravatar(&mut self, on: bool, cx: &mut Context<Self>) {
        crate::avatars::set_gravatar(on);
        self.state.gravatar = on;
        self.state.save();
        crate::avatars::reset(cx);
    }

    fn set_wip_in_sidebar(&mut self, on: bool, cx: &mut Context<Self>) {
        super::repo_view::set_wip_in_sidebar(on);
        self.state.wip_in_sidebar = on;
        self.state.save();
        // the graph gains / loses its WIP row
        for tab in &self.tabs {
            if let Tab::Repo(v) = tab {
                v.update(cx, |v, cx| v.reload(cx));
            }
        }
        cx.notify();
    }

    fn set_snackbar(&mut self, on: bool, cx: &mut Context<Self>) {
        super::repo_view::set_snackbar(on);
        self.state.snackbar = on;
        self.state.save();
        for tab in &self.tabs {
            if let Tab::Repo(v) = tab {
                v.update(cx, |_, cx| cx.notify());
            }
        }
        cx.notify();
    }

    fn save_identity(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.settings.as_mut() else { return };
        let Some((path, _)) = s.repo.clone() else { return };
        let name = s.name.read(cx).text().trim().to_string();
        let email = s.email.read(cx).text().trim().to_string();
        s.message = Some(match git::ops::set_identity(&path, &name, &email) {
            Ok(()) => {
                s.initial = (name, email);
                (false, "Saved for this repository".into())
            }
            Err(e) => (true, e.to_string()),
        });
        // the toolbar avatar shows user.name
        for tab in &self.tabs {
            if let Tab::Repo(v) = tab {
                if v.read(cx).path == path {
                    v.update(cx, |v, cx| v.reload(cx));
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme();
        let s = self.settings.as_ref()?;
        let size = window.viewport_size();
        let palette = theme::palette();
        let current = theme::text_size();
        let gravatar = self.state.gravatar;
        let translucent = self.state.translucent;
        let wip_in_sidebar = self.state.wip_in_sidebar;
        let snackbar = self.state.snackbar;
        let changed = (s.name.read(cx).text().trim(), s.email.read(cx).text().trim()) != (s.initial.0.as_str(), s.initial.1.as_str());

        let label = |text: &'static str| div().text_size(theme::text_sm()).font_weight(FontWeight::BOLD).text_color(t.on_surface_variant).child(text);
        let row = |title: &'static str, control: AnyElement| {
            div().flex().items_center().justify_between().gap(px(12.)).child(div().child(title)).child(control)
        };
        let field = |label: &'static str, input: Entity<TextInput>| {
            div()
                .relative()
                .child(
                    div()
                        .h(px(36.))
                        .px(px(11.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(t.outline)
                        .child(input),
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
                        .text_color(t.on_surface_variant)
                        .child(label),
                )
        };

        let theme_ctl = segmented(
            26.,
            vec![
                segment("theme-dark", Some("Dark"), None, palette == Palette::Dark, true, false, cx.listener(|this, _, _, cx| {
                    this.apply_appearance(Some(Palette::Dark), None, cx)
                }))
                .px(px(12.))
                .into_any_element(),
                segment("theme-graphite", Some("Graphite"), None, palette == Palette::Graphite, false, false, cx.listener(|this, _, _, cx| {
                    this.apply_appearance(Some(Palette::Graphite), None, cx)
                }))
                .px(px(12.))
                .into_any_element(),
                segment("theme-light", Some("Light"), None, palette == Palette::Light, false, true, cx.listener(|this, _, _, cx| {
                    this.apply_appearance(Some(Palette::Light), None, cx)
                }))
                .px(px(12.))
                .into_any_element(),
            ],
        );
        let size_ctl = segmented(
            26.,
            SIZES
                .iter()
                .enumerate()
                .map(|(i, (px_size, name))| {
                    let v = *px_size;
                    segment(("text-size", i), Some(*name), None, (current - v).abs() < 0.1, i == 0, i == SIZES.len() - 1, cx.listener(move |this, _, _, cx| {
                        this.apply_appearance(None, Some(v), cx)
                    }))
                    .px(px(10.))
                    .into_any_element()
                })
                .collect(),
        );

        let identity: AnyElement = match &s.repo {
            Some((_, title)) => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(label("GIT IDENTITY"))
                .child(div().mt(px(-6.)).text_size(theme::text_sm()).text_color(t.outline).child(format!(
                    "Name and e-mail for commits in {title}. Empty fields fall back to your global git config."
                )))
                .child(field("Name", s.name.clone()))
                .child(field("E-mail", s.email.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().text_size(theme::text_sm()).children(s.message.clone().map(|(err, m)| {
                            div().text_color(if err { t.error } else { t.added }).child(m)
                        })))
                        .child(
                            button("save-identity", "Save identity")
                                .kind(ButtonKind::Tonal)
                                .height(30.)
                                .disabled(!changed)
                                .on_click(cx.listener(|this, _, _, cx| this.save_identity(cx))),
                        ),
                )
                .into_any_element(),
            None => div()
                .text_size(theme::text_sm())
                .text_color(t.outline)
                .child("Open a repository to set its git identity.")
                .into_any_element(),
        };

        Some(
            deferred(anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("settings-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("settings-card")
                            .track_focus(&s.focus)
                            .key_context("Settings")
                            .on_action(cx.listener(|this, _: &super::shortcuts::Dismiss, _, cx| {
                                this.settings = None;
                                cx.notify();
                            }))
                            .w(px(460.))
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(18.))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child("Settings"))
                            .child(label("APPEARANCE"))
                            .child(row("Theme", theme_ctl.into_any_element()))
                            .child(row("Text size", size_ctl.into_any_element()))
                            .child(
                                div()
                                    .id("translucent")
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| this.set_translucent(!translucent, window, cx)))
                                    .child(div().pt(px(1.)).child(super::overlay::checkbox(translucent)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child("Translucent window")
                                            .child(div().text_size(theme::text_sm()).text_color(t.outline).child(
                                                "Lets the desktop shimmer through the window background, \
                                                 blurred where the system supports it.",
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("snackbar")
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| this.set_snackbar(!snackbar, cx)))
                                    .child(div().pt(px(1.)).child(super::overlay::checkbox(snackbar)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child("Status messages as a snackbar")
                                            .child(div().text_size(theme::text_sm()).text_color(t.outline).child(
                                                "Progress, results and errors pop up above the status bar \
                                                 instead of at its right end. Results go away by themselves.",
                                            )),
                                    ),
                            )
                            .child(label("AUTHOR PICTURES"))
                            .child(
                                div()
                                    .id("gravatar")
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| this.set_gravatar(!gravatar, cx)))
                                    .child(div().pt(px(1.)).child(super::overlay::checkbox(gravatar)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child("Load pictures from Gravatar")
                                            .child(div().text_size(theme::text_sm()).text_color(t.outline).child(
                                                "Sends a hash of each commit author's e-mail to gravatar.com. \
                                                 GitHub noreply addresses always show the GitHub picture.",
                                            )),
                                    ),
                            )
                            .child(label("WORKING COPY"))
                            .child(
                                div()
                                    .id("wip-in-sidebar")
                                    .flex()
                                    .items_start()
                                    .gap(px(10.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| this.set_wip_in_sidebar(!wip_in_sidebar, cx)))
                                    .child(div().pt(px(1.)).child(super::overlay::checkbox(wip_in_sidebar)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child("Show the working copy above the branches")
                                            .child(div().text_size(theme::text_sm()).text_color(t.outline).child(
                                                "Instead of as the first row of the commit graph. \
                                                 It is shown there even when nothing has changed.",
                                            )),
                                    ),
                            )
                            .child(div().h(px(1.)).bg(t.outline_variant.opacity(0.6)))
                            .child(identity)
                            .child(
                                div().flex().justify_end().child(
                                    button("settings-close", "Done").kind(ButtonKind::Filled).height(34.).on_click(cx.listener(|this, _, _, cx| {
                                        this.settings = None;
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
