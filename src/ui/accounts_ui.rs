//! Account UI: titlebar button + menu, the OAuth connect dialog, and the
//! "Your repositories" list on the start page.

use gpui::{
    AnyElement, Context, Entity, FontWeight, Window, anchored, deferred, div,
    point, prelude::*, px,
};
use std::time::Duration;

use super::components::{ButtonKind, button, icon, icon_button};
use super::overlay::tooltip;
use super::text_input::TextInput;
use super::workspace::Workspace;
use crate::accounts::{self, Account, AccountsFile, DeviceCode, Poll, Provider, RemoteRepo};
use crate::assets::Icon;
use crate::theme::{self, theme};

pub enum ConnectStage {
    /// asking for host / client id
    Setup,
    Requesting,
    /// code shown, polling in the background
    Waiting(DeviceCode),
    Error(String),
}

pub struct AccountDetail {
    /// host/username of the account (indices shift when accounts change)
    pub key: String,
    /// showing the sign-out confirmation
    pub confirming: bool,
    pub focus: gpui::FocusHandle,
}

pub struct Connect {
    pub provider: Provider,
    pub stage: ConnectStage,
    pub host: Entity<TextInput>,
    pub client_id: Entity<TextInput>,
    /// Some = sign in with a personal access token instead of OAuth
    pub token: Option<Entity<TextInput>>,
    pub _task: Option<gpui::Task<()>>,
}

pub enum RepoList {
    Loading,
    Loaded(Vec<(Account, RemoteRepo)>, Vec<String>),
}

fn provider_icon(p: Provider) -> Icon {
    match p {
        Provider::GitHub | Provider::GitLab => Icon::Hub,
    }
}

fn registration_url(provider: Provider, host: &str) -> String {
    match provider {
        Provider::GitHub => "https://github.com/settings/applications/new".into(),
        Provider::GitLab => format!("https://{host}/-/user_settings/applications"),
    }
}

impl Workspace {
    // ---- state changes ---------------------------------------------------------

    pub(super) fn begin_connect(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let default_host = match provider {
            Provider::GitHub => "github.com",
            Provider::GitLab => "gitlab.com",
        };
        let client = self.accounts.client_id(provider, default_host).unwrap_or_default();
        let host = cx.new(|cx| {
            let mut i = TextInput::new(cx, "gitlab.example.com");
            i.set_text(default_host, cx);
            i
        });
        cx.subscribe(&host, |_, _, _: &super::text_input::InputEvent, cx| cx.notify()).detach();
        let client_id = cx.new(|cx| {
            let mut i = TextInput::new(cx, "OAuth application client ID");
            i.set_text(client, cx);
            i
        });
        self.account_menu = false;
        self.connect = Some(Connect { provider, stage: ConnectStage::Setup, host, client_id, token: None, _task: None });
        cx.notify();
    }

    /// GitLab (gitlab.com or self-hosted) with a personal access token.
    pub(super) fn begin_token_connect(&mut self, cx: &mut Context<Self>) {
        let host = cx.new(|cx| TextInput::new(cx, "gitlab.example.com"));
        // "Create token …" depends on the typed server: re-render on input
        cx.subscribe(&host, |_, _, _: &super::text_input::InputEvent, cx| cx.notify()).detach();
        let client_id = cx.new(|cx| TextInput::new(cx, ""));
        let token = cx.new(|cx| TextInput::new(cx, "glpat-…").masked());
        self.account_menu = false;
        self.connect = Some(Connect {
            provider: Provider::GitLab,
            stage: ConnectStage::Setup,
            host,
            client_id,
            token: Some(token),
            _task: None,
        });
        cx.notify();
    }

    fn token_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.connect.as_mut() else { return };
        let Some(token_input) = c.token.clone() else { return };
        let host = c.host.read(cx).text().trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
        let token = token_input.read(cx).text().trim().to_string();
        if host.is_empty() || token.is_empty() {
            c.stage = ConnectStage::Error("Server and token are required.".into());
            cx.notify();
            return;
        }
        c.stage = ConnectStage::Requesting;
        cx.notify();
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // a personal access token works as a bearer token for the API
                    let info = accounts::fetch_user(Provider::GitLab, &host, &token)?;
                    let account = Account {
                        provider: Provider::GitLab,
                        host,
                        username: info.username,
                        name: info.name,
                        client_id: String::new(),
                        avatar_url: info.avatar_url,
                    };
                    accounts::store_token(&account, &accounts::Token { access_token: token, refresh_token: None, expires_at: None })?;
                    anyhow::Ok(account)
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(account) => {
                    this.accounts.accounts.retain(|a| !(a.host == account.host && a.username == account.username));
                    this.accounts.accounts.push(account);
                    this.accounts.save();
                    this.connect = None;
                    this.after_accounts_changed(cx);
                }
                Err(e) => this.connect_failed(format!("Could not sign in: {e}"), cx),
            })
            .ok();
        });
        if let Some(c) = self.connect.as_mut() {
            c._task = Some(task);
        }
    }

    fn connect_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.connect.as_mut() else { return };
        let provider = c.provider;
        let host = c.host.read(cx).text().trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
        let typed = c.client_id.read(cx).text().trim().to_string();
        let client_id = accounts::builtin_client_id(provider, &host).unwrap_or(typed);
        if host.is_empty() || client_id.is_empty() {
            c.stage = ConnectStage::Error("Host and client ID are required.".into());
            cx.notify();
            return;
        }
        if accounts::builtin_client_id(provider, &host).is_none() {
            self.accounts.client_ids.insert(host.clone(), client_id.clone());
            self.accounts.save();
        }
        c.stage = ConnectStage::Requesting;
        cx.notify();

        let task = cx.spawn_in(window, async move |this, cx| {
            let (h, cid) = (host.clone(), client_id.clone());
            let code = cx.background_executor().spawn(async move { accounts::start_device_flow(provider, &h, &cid) }).await;
            let code = match code {
                Ok(code) => code,
                Err(e) => {
                    this.update(cx, |this, cx| this.connect_failed(e.to_string(), cx)).ok();
                    return;
                }
            };
            // show the code, copy it, open the browser
            this.update(cx, |this, cx| {
                super::desktop::copy_text(cx, code.user_code.clone());
                super::desktop::open_url(cx, code.verification_uri_complete.as_deref().unwrap_or(&code.verification_uri));
                if let Some(c) = this.connect.as_mut() {
                    c.stage = ConnectStage::Waiting(code.clone());
                }
                cx.notify();
            })
            .ok();

            // poll until approved, denied or expired
            let mut interval = code.interval;
            let token = loop {
                cx.background_executor().timer(Duration::from_secs(interval)).await;
                if this.update(cx, |this, _| this.connect.is_none()).unwrap_or(true) {
                    return; // dialog was cancelled
                }
                if accounts::now_pub() > code.expires_at {
                    this.update(cx, |this, cx| this.connect_failed("The code expired – please start again.".into(), cx)).ok();
                    return;
                }
                let (h, cid, dc) = (host.clone(), client_id.clone(), code.device_code.clone());
                match cx.background_executor().spawn(async move { accounts::poll_device_flow(provider, &h, &cid, &dc) }).await {
                    Ok(Poll::Pending) => {}
                    Ok(Poll::SlowDown) => interval += 5,
                    Ok(Poll::Done(token)) => break token,
                    Err(e) => {
                        this.update(cx, |this, cx| this.connect_failed(e.to_string(), cx)).ok();
                        return;
                    }
                }
            };

            // who is it? then store the token in the keyring
            let (h, cid) = (host.clone(), client_id.clone());
            let result = cx
                .background_executor()
                .spawn(async move {
                    let info = accounts::fetch_user(provider, &h, &token.access_token)?;
                    let account = Account {
                        provider,
                        host: h,
                        username: info.username,
                        name: info.name,
                        client_id: cid,
                        avatar_url: info.avatar_url,
                    };
                    accounts::store_token(&account, &token)?;
                    anyhow::Ok(account)
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(account) => {
                    this.accounts.accounts.retain(|a| !(a.host == account.host && a.username == account.username));
                    this.accounts.accounts.push(account);
                    this.accounts.save();
                    this.connect = None;
                    this.after_accounts_changed(cx);
                }
                Err(e) => this.connect_failed(e.to_string(), cx),
            })
            .ok();
        });
        if let Some(c) = self.connect.as_mut() {
            c._task = Some(task);
        }
    }

    fn connect_failed(&mut self, msg: String, cx: &mut Context<Self>) {
        if let Some(c) = self.connect.as_mut() {
            c.stage = ConnectStage::Error(msg);
            c._task = None;
        }
        cx.notify();
    }

    /// Account details with a (confirmed) sign out.
    fn open_account(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.accounts.accounts.get(ix) else { return };
        let focus = cx.focus_handle();
        window.focus(&focus);
        self.account_menu = false;
        self.account_detail = Some(AccountDetail { key: avatar_key(a), confirming: false, focus });
        cx.notify();
    }

    pub(super) fn render_account_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme();
        let d = self.account_detail.as_ref()?;
        let Some(ix) = self.accounts.accounts.iter().position(|a| avatar_key(a) == d.key) else {
            self.account_detail = None;
            return None;
        };
        let a = self.accounts.accounts[ix].clone();
        let confirming = d.confirming;
        let size = window.viewport_size();
        let avatar = account_avatar(&a, cx.try_global::<AccountsGlobal>().and_then(|g| g.avatars.get(&avatar_key(&a))), px(48.));
        let info = |label: &'static str, value: String| {
            div()
                .flex()
                .gap(px(12.))
                .child(div().w(px(110.)).flex_none().text_color(t.outline).child(label))
                .child(div().flex_1().min_w_0().truncate().child(value))
        };
        let close = cx.listener(|this, _, _, cx| {
            this.account_detail = None;
            cx.notify();
        });
        let footer: AnyElement = if confirming {
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(14.))
                .rounded(theme::RADIUS)
                .bg(t.error.opacity(0.10))
                .border_1()
                .border_color(t.error.opacity(0.4))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Sign out of @{} on {}?", a.username, a.host)))
                .child(div().text_color(t.on_surface_variant).line_height(px(18.)).child(format!(
                    "GitGud deletes the token from the system keyring. HTTPS remotes on {} then use git's own credentials again. You can connect the account again at any time.",
                    a.host
                )))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(button("signout-cancel", "Cancel").kind(ButtonKind::Outlined).height(34.).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = this.account_detail.as_mut() {
                                d.confirming = false;
                            }
                            cx.notify();
                        })))
                        .child(button("signout-confirm", "Sign out").kind(ButtonKind::Danger).height(34.).on_click(cx.listener(move |this, _, _, cx| {
                            this.account_detail = None;
                            this.disconnect(ix, cx);
                        }))),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(button("signout", "Sign out …").kind(ButtonKind::Outlined).height(34.).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(d) = this.account_detail.as_mut() {
                        d.confirming = true;
                    }
                    cx.notify();
                })))
                .child(div().flex_1())
                .child(button("account-close", "Done").kind(ButtonKind::Filled).height(34.).on_click(close))
                .into_any_element()
        };
        Some(
            deferred(anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("account-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.account_detail = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id("account-card")
                            .track_focus(&d.focus)
                            .key_context("Dialog")
                            .on_action(cx.listener(|this, _: &super::shortcuts::Dismiss, _, cx| {
                                match this.account_detail.as_mut() {
                                    Some(d) if d.confirming => d.confirming = false,
                                    _ => this.account_detail = None,
                                }
                                cx.notify();
                            }))
                            .w(px(420.))
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(18.))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(format!("{} account", a.provider.label())))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(14.))
                                    .child(avatar)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().text_size(theme::text_lg()).font_weight(FontWeight::SEMIBOLD).truncate().child(a.name.clone().unwrap_or_else(|| a.username.clone())))
                                            .child(div().text_color(t.outline).truncate().child(format!("@{}", a.username))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .text_size(theme::text_sm())
                                    .child(info("Server", a.host.clone()))
                                    .child(info("Used for", format!("HTTPS remotes on {}", a.host)))
                                    .child(info("Token", "Stored in the system keyring".to_string())),
                            )
                            .child(footer),
                    ),
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }

    fn disconnect(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.accounts.accounts.len() {
            return;
        }
        let account = self.accounts.accounts.remove(ix);
        self.accounts.save();
        cx.background_executor().spawn(async move { accounts::delete_token(&account) }).detach();
        self.after_accounts_changed(cx);
    }

    /// Re-read tokens for the git CLI and reload the repository list.
    pub(super) fn after_accounts_changed(&mut self, cx: &mut Context<Self>) {
        let list = self.accounts.accounts.clone();
        self.repo_list = None;
        cx.background_executor().spawn(async move { accounts::refresh_git_credentials(&list) }).detach();
        self.publish_accounts(cx);
        cx.notify();
    }

    /// Share the account list with every tab (toolbar profile picture) and
    /// fetch profile pictures that aren't loaded yet.
    pub(super) fn publish_accounts(&mut self, cx: &mut Context<Self>) {
        let mut avatars = cx.try_global::<AccountsGlobal>().map(|g| g.avatars.clone()).unwrap_or_default();
        avatars.retain(|k, _| self.accounts.accounts.iter().any(|a| avatar_key(a) == *k));
        cx.set_global(AccountsGlobal { accounts: self.accounts.accounts.clone(), avatars: avatars.clone() });

        for account in self.accounts.accounts.clone() {
            if avatars.contains_key(&avatar_key(&account)) {
                continue;
            }
            cx.spawn(async move |this, cx| {
                let acc = account.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        // older accounts may lack the URL: ask the API once
                        let url = match acc.avatar_url.clone() {
                            Some(u) => u,
                            None => {
                                let token = accounts::access_token(&acc)?;
                                accounts::fetch_user(acc.provider, &acc.host, &token)?.avatar_url.ok_or_else(|| anyhow::anyhow!("no avatar"))?
                            }
                        };
                        let bytes = accounts::download_avatar(&url)?;
                        anyhow::Ok((url, bytes))
                    })
                    .await;
                let Ok((url, bytes)) = result else { return };
                let Some(format) = image_format_of(&bytes) else { return };
                this.update(cx, |this, cx| {
                    if let Some(a) = this.accounts.accounts.iter_mut().find(|a| avatar_key(a) == avatar_key(&account)) {
                        if a.avatar_url.as_deref() != Some(url.as_str()) {
                            a.avatar_url = Some(url);
                            this.accounts.save();
                        }
                    }
                    let image = std::sync::Arc::new(gpui::Image::from_bytes(format, bytes));
                    if let Some(g) = cx.try_global::<AccountsGlobal>() {
                        let mut g = AccountsGlobal { accounts: g.accounts.clone(), avatars: g.avatars.clone() };
                        g.avatars.insert(avatar_key(&account), image);
                        cx.set_global(g);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn load_repo_list(&mut self, cx: &mut Context<Self>) {
        if self.repo_list.is_some() || self.accounts.accounts.is_empty() {
            return;
        }
        self.repo_list = Some(RepoList::Loading);
        let list = self.accounts.accounts.clone();
        cx.spawn(async move |this, cx| {
            let (repos, errors) = cx
                .background_executor()
                .spawn(async move {
                    let mut repos = Vec::new();
                    let mut errors = Vec::new();
                    for a in list {
                        match accounts::access_token(&a).and_then(|t| accounts::list_repos(&a, &t)) {
                            Ok(rs) => repos.extend(rs.into_iter().map(|r| (a.clone(), r))),
                            Err(e) => errors.push(format!("{} ({}): {e}", a.username, a.host)),
                        }
                    }
                    (repos, errors)
                })
                .await;
            this.update(cx, |this, cx| {
                this.repo_list = Some(RepoList::Loaded(repos, errors));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ---- titlebar button & menu ------------------------------------------------------

    /// Open (or close) the account menu below the profile picture at `at`.
    pub fn toggle_account_menu(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        self.account_menu = !self.account_menu;
        self.account_menu_at = point(at.x + px(16.), at.y + px(22.));
        cx.notify();
    }

    pub(super) fn render_account_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.account_menu {
            return None;
        }
        let t = theme();
        let _ = window;
        let at = self.account_menu_at;
        let rows: Vec<AnyElement> = self
            .accounts
            .accounts
            .iter()
            .enumerate()
            .map(|(ix, a)| {
                div()
                    .h(px(44.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(account_avatar(a, cx.try_global::<AccountsGlobal>().and_then(|g| g.avatars.get(&avatar_key(a))), px(32.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(a.name.clone().unwrap_or_else(|| a.username.clone())))
                            .child(div().text_size(theme::text_sm()).text_color(t.outline).truncate().child(format!("{} · @{} · {}", a.provider.label(), a.username, a.host))),
                    )
                    .child(
                        icon_button(("account-settings", ix), Icon::Settings, px(26.), cx.listener(move |this, _, window, cx| {
                            this.open_account(ix, window, cx)
                        }))
                        .tooltip(tooltip("Account settings")),
                    )
                    .into_any_element()
            })
            .collect();
        let item = |id: &'static str, label: &'static str, provider: Provider| {
            div()
                .id(id)
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.begin_connect(provider, cx)))
                .child(icon(Icon::Add, px(15.), t.on_surface_variant))
                .child(label)
        };
        let has_rows = !rows.is_empty();
        // the remote of the repository in the active tab
        let connection = match self.tabs.get(self.active) {
            Some(super::workspace::Tab::Repo(v)) => v.read(cx).connection(),
            _ => None,
        };
        let connection = connection.map(|(title, account, url, web)| {
            div()
                .px(px(12.))
                .pt(px(4.))
                .pb(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_size(theme::text_xs()).font_weight(FontWeight::BOLD).text_color(t.outline).child("THIS REPOSITORY"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon(Icon::Hub, px(16.), t.on_surface_variant))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(match &account {
                                    Some(a) => format!("{title} · @{a}"),
                                    None => title.clone(),
                                }))
                                .child(div().text_size(theme::text_sm()).text_color(t.outline).truncate().child(url)),
                        )
                        .when_some(web, |s, web| {
                            s.child(
                                icon_button("open-remote", Icon::External, px(26.), move |_, _, cx| super::desktop::open_url(cx, &web))
                                    .tooltip(tooltip("Open in browser")),
                            )
                        }),
                )
                .when(account.is_none(), |s| {
                    s.child(div().text_size(theme::text_xs()).text_color(t.outline).child("No account connected for this host – git's own credentials are used."))
                })
        });
        let has_connection = connection.is_some();
        Some(
            deferred(
                anchored().position(at).anchor(gpui::Corner::TopRight).snap_to_window_with_margin(px(8.)).child(
                    div()
                        .id("account-menu")
                        .occlude()
                        .w(px(300.))
                        .py(px(6.))
                        .rounded(theme::RADIUS)
                        .bg(t.surface_high)
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.account_menu = false;
                            cx.notify();
                        }))
                        .children(connection)
                        .when(has_connection, |s| s.child(div().my(px(4.)).h(px(1.)).bg(t.outline_variant.opacity(0.6))))
                        .children(rows)
                        .when(has_rows, |s| s.child(div().my(px(4.)).h(px(1.)).bg(t.outline_variant.opacity(0.6))))
                        .child(item("connect-github", "Connect GitHub …", Provider::GitHub))
                        // GitLab OAuth is hidden until GitGud has its own gitlab.com app;
                        // personal access tokens work for gitlab.com and self-hosted servers.
                        .child(
                            div()
                                .id("connect-gitlab-token")
                                .h(px(34.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover))
                                .on_click(cx.listener(|this, _, _, cx| this.begin_token_connect(cx)))
                                .child(icon(Icon::Add, px(15.), t.on_surface_variant))
                                .child("Add GitLab server …"),
                        ),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    // ---- connect dialog -----------------------------------------------------------------

    pub(super) fn render_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme();
        let c = self.connect.as_ref()?;
        let provider = c.provider;
        let label = provider.label();
        let host = c.host.read(cx).text().trim().to_string();
        let size = window.viewport_size();

        let field = |label: &'static str, input: Entity<TextInput>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_size(theme::text_sm()).text_color(t.on_surface_variant).child(label))
                .child(div().h(px(34.)).px(px(11.)).flex().items_center().rounded(px(6.)).border_1().border_color(t.outline).child(input))
        };
        let cancel = button("connect-cancel", "Cancel").kind(ButtonKind::Outlined).height(34.).on_click(cx.listener(|this, _, _, cx| {
            this.connect = None;
            cx.notify();
        }));

        let token_mode = c.token.clone();
        let body: AnyElement = match &c.stage {
            ConnectStage::Setup | ConnectStage::Error(_) if token_mode.is_some() => {
                let error = if let ConnectStage::Error(e) = &c.stage { Some(e.clone()) } else { None };
                let create_url = format!(
                    "https://{}/-/user_settings/personal_access_tokens?name=GitGud&scopes=read_user,read_api,read_repository,write_repository",
                    if host.is_empty() { "gitlab.com" } else { host.as_str() }
                );
                let has_host = !host.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(div().text_color(t.on_surface_variant).line_height(px(18.)).child(
                        "Works with gitlab.com and self-hosted GitLab. Create a personal access token on the server \
                         and paste it here – it is stored in your system keyring.",
                    ))
                    .child(field("Server", c.host.clone()))
                    .child(field("Personal access token", token_mode.unwrap()))
                    .child(div().text_size(theme::text_sm()).text_color(t.outline).line_height(px(16.)).child(
                        "Scopes: read_user, read_api, read_repository, write_repository. “Create token …” opens the page with them preselected.",
                    ))
                    .when_some(error, |s, e| {
                        s.child(div().px(px(12.)).py(px(8.)).rounded(theme::RADIUS).bg(t.error.opacity(0.14)).text_color(t.error).child(e))
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(
                                button("token-create", "Create token …")
                                    .kind(ButtonKind::Outlined)
                                    .height(34.)
                                    .icon(Icon::External)
                                    .disabled(!has_host)
                                    .on_click(move |_, _, cx| super::desktop::open_url(cx, &create_url)),
                            )
                            .child(div().flex_1())
                            .child(cancel)
                            .child(
                                button("token-connect", "Connect")
                                    .kind(ButtonKind::Filled)
                                    .height(34.)
                                    .on_click(cx.listener(|this, _, window, cx| this.token_continue(window, cx))),
                            ),
                    )
                    .into_any_element()
            }
            ConnectStage::Setup | ConnectStage::Error(_) => {
                let error = if let ConnectStage::Error(e) = &c.stage { Some(e.clone()) } else { None };
                let reg = registration_url(provider, if host.is_empty() { "gitlab.com" } else { &host });
                let needs_client_id = accounts::builtin_client_id(provider, &host).is_none();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(div().text_color(t.on_surface_variant).line_height(px(18.)).child(format!(
                        "GitGud signs in with {label}'s device login: you confirm a short code in your browser, \
                         no password is entered here. The access token is stored in your system keyring."
                    )))
                    .when(provider == Provider::GitLab, |s| s.child(field("GitLab host", c.host.clone())))
                    .when(needs_client_id, |s| s.child(field("OAuth client ID", c.client_id.clone())))
                    .when(needs_client_id, |s| s.child(
                        div()
                            .text_size(theme::text_sm())
                            .text_color(t.outline)
                            .line_height(px(16.))
                            .child(match provider {
                                Provider::GitHub => "Needs a GitHub OAuth app with “Enable Device Flow” turned on (no callback needed).",
                                Provider::GitLab => "This server needs its own GitLab application: not confidential, scopes read_user, read_api, read_repository, write_repository.",
                            }),
                    ))
                    .when_some(error, |s, e| {
                        s.child(div().px(px(12.)).py(px(8.)).rounded(theme::RADIUS).bg(t.error.opacity(0.14)).text_color(t.error).child(e))
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .pt(px(4.))
                            .when(needs_client_id, |s| {
                                s.child(
                                    button("connect-register", "Register app …").kind(ButtonKind::Outlined).height(34.).icon(Icon::External).on_click(
                                        move |_, _, cx| super::desktop::open_url(cx, &reg),
                                    ),
                                )
                            })
                            .child(div().flex_1())
                            .child(cancel)
                            .child(
                                button("connect-continue", "Continue")
                                    .kind(ButtonKind::Filled)
                                    .height(34.)
                                    .on_click(cx.listener(|this, _, window, cx| this.connect_continue(window, cx))),
                            ),
                    )
                    .into_any_element()
            }
            ConnectStage::Requesting => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(div().text_color(t.on_surface_variant).child(format!("Contacting {host} …")))
                .child(div().flex().justify_end().child(cancel))
                .into_any_element(),
            ConnectStage::Waiting(code) => {
                let (user_code, uri) = (code.user_code.clone(), code.verification_uri_complete.clone().unwrap_or(code.verification_uri.clone()));
                let shown_uri = code.verification_uri.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(div().text_color(t.on_surface_variant).line_height(px(18.)).child(format!(
                        "Your browser opened {shown_uri}. Enter this code there and approve GitGud (it is already in your clipboard):"
                    )))
                    .child(
                        div()
                            .id("user-code")
                            .py(px(14.))
                            .rounded(theme::RADIUS_LG)
                            .bg(t.surface_container)
                            .flex()
                            .justify_center()
                            .font_family(t.font_mono.clone())
                            .text_size(px(28.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.primary)
                            .cursor_pointer()
                            .tooltip(tooltip("Copy code"))
                            .on_click({
                                let user_code = user_code.clone();
                                move |_, _, cx| super::desktop::copy_text(cx, user_code.clone())
                            })
                            .child(user_code.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(theme::text_sm())
                            .text_color(t.outline)
                            .child(icon(Icon::Refresh, px(13.), t.outline))
                            .child("Waiting for approval …"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                button("connect-open", "Open browser again").kind(ButtonKind::Outlined).height(34.).icon(Icon::External).on_click(
                                    move |_, _, cx| super::desktop::open_url(cx, &uri),
                                ),
                            )
                            .child(div().flex_1())
                            .child(cancel),
                    )
                    .into_any_element()
            }
        };

        Some(
            deferred(anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("connect-scrim")
                    .w(size.width)
                    .h(size.height)
                    .bg(gpui::hsla(0., 0., 0., 0.5))
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("connect-card")
                            .w(px(460.))
                            .p(px(24.))
                            .rounded(px(28.))
                            .bg(t.surface_high)
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .font_family(t.font_sans.clone())
                            .text_size(theme::text())
                            .text_color(t.on_surface)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(icon(provider_icon(provider), px(20.), t.primary))
                                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(if c.token.is_some() {
                                        "Add GitLab server".to_string()
                                    } else {
                                        format!("Connect {label}")
                                    })),
                            )
                            .child(body),
                    ),
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }

    // ---- start page: repositories of all connected accounts --------------------------------

    pub(super) fn render_remote_repos(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.accounts.accounts.is_empty() {
            return None;
        }
        self.load_repo_list(cx);
        let t = theme();
        let filter = self.repo_filter.read(cx).text().trim().to_lowercase();
        let content: AnyElement = match self.repo_list.as_ref() {
            None | Some(RepoList::Loading) => div().p(px(12.)).text_color(t.outline).child("Loading repositories …").into_any_element(),
            Some(RepoList::Loaded(repos, errors)) => {
                let rows: Vec<AnyElement> = repos
                    .iter()
                    .filter(|(_, r)| filter.is_empty() || r.full_name.to_lowercase().contains(&filter))
                    .take(200)
                    .enumerate()
                    .map(|(ix, (a, r))| {
                        let url = r.clone_url.clone();
                        div()
                            .id(("remote-repo", ix))
                            .h(px(40.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(theme::RADIUS)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover))
                            .tooltip(tooltip("Clone …"))
                            .on_click(cx.listener(move |this, _, window, cx| this.clone_url_into(url.clone(), window, cx)))
                            .child(icon(provider_icon(a.provider), px(15.), t.on_surface_variant))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(r.full_name.clone()))
                                    .when_some(r.description.clone(), |s, d| s.child(div().text_size(theme::text_sm()).text_color(t.outline).truncate().child(d))),
                            )
                            .when(r.private, |s| {
                                s.child(div().px(px(6.)).rounded(px(8.)).border_1().border_color(t.outline_variant).text_size(theme::text_xs()).text_color(t.outline).child("private"))
                            })
                            .child(div().text_size(theme::text_xs()).text_color(t.outline).child(format!("@{}", a.username)))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .children(errors.iter().map(|e| div().px(px(12.)).py(px(6.)).text_color(t.error).text_size(theme::text_sm()).child(e.clone())))
                    .when(rows.is_empty(), |s| s.child(div().p(px(12.)).text_color(t.outline).child("No repositories found.")))
                    .children(rows)
                    .into_any_element()
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().text_size(theme::text_xs() + px(0.5)).font_weight(FontWeight::BOLD).text_color(t.on_surface_variant).child("YOUR REPOSITORIES"))
                        .child(div().flex_1())
                        .child(
                            div()
                                .w(px(220.))
                                .h(px(28.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(theme::RADIUS)
                                .bg(t.surface_container)
                                .child(icon(Icon::Search, px(13.), t.outline))
                                .child(div().flex_1().min_w_0().overflow_hidden().child(self.repo_filter.clone())),
                        )
                        .child(icon_button("reload-repos", Icon::Refresh, px(28.), cx.listener(|this, _, _, cx| {
                            this.repo_list = None;
                            cx.notify();
                        }))),
                )
                .child(div().id("remote-repo-list").max_h(px(320.)).overflow_y_scroll().child(content))
                .into_any_element(),
        )
    }
}

/// Load accounts at start-up and hand their tokens to the git CLI.
pub fn init_accounts(cx: &mut gpui::App) -> AccountsFile {
    let file = AccountsFile::load();
    let list = file.accounts.clone();
    cx.background_executor().spawn(async move { accounts::refresh_git_credentials(&list) }).detach();
    cx.set_global(AccountsGlobal { accounts: file.accounts.clone(), avatars: Default::default() });
    file
}

// ---- shared account state & profile picture ------------------------------------

/// Connected accounts and their decoded profile pictures, readable from
/// every tab. The workspace owns and updates it.
#[derive(Default)]
pub struct AccountsGlobal {
    pub accounts: Vec<Account>,
    pub avatars: std::collections::HashMap<String, std::sync::Arc<gpui::Image>>,
}

impl gpui::Global for AccountsGlobal {}

pub fn avatar_key(a: &Account) -> String {
    format!("{}/{}", a.host, a.username)
}

fn image_format_of(bytes: &[u8]) -> Option<gpui::ImageFormat> {
    use gpui::ImageFormat::*;
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => Png,
        [0xFF, 0xD8, ..] => Jpeg,
        [b'G', b'I', b'F', ..] => Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Webp,
        _ if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") => Svg,
        _ => return None,
    })
}

/// One round profile picture (image, or initials until it has loaded).
pub fn account_avatar(a: &Account, image: Option<&std::sync::Arc<gpui::Image>>, size: gpui::Pixels) -> gpui::Div {
    let t = theme();
    let base = div().size(size).flex_none().rounded(theme::RADIUS_FULL).overflow_hidden().border_2().border_color(t.surface_container);
    match image {
        Some(img) => base.child(gpui::img(img.clone()).size_full().rounded(theme::RADIUS_FULL)),
        None => base
            .bg(if a.provider == Provider::GitHub { t.secondary_container } else { t.lane(6).opacity(0.35) })
            .text_color(t.on_secondary_container)
            .text_size(size * 0.4)
            .font_weight(FontWeight::BOLD)
            .flex()
            .items_center()
            .justify_center()
            .child(a.initials()),
    }
}

/// The profile picture button: all connected accounts overlapping, or the
/// git user's initials with a hint to connect. `on_open` gets the click
/// position for the account menu.
pub fn profile_button(
    fallback_initials: Option<String>,
    cx: &gpui::App,
    on_open: impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let t = theme();
    let g = cx.try_global::<AccountsGlobal>();
    let accounts = g.map(|g| g.accounts.clone()).unwrap_or_default();
    let mut el = div()
        .id("profile-button")
        .h(px(32.))
        .px(px(2.))
        .flex()
        .items_center()
        .rounded(theme::RADIUS_FULL)
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .on_click(move |ev, window, cx| on_open(ev.position(), window, cx))
        .tooltip(tooltip(if accounts.is_empty() { "Connect GitHub / GitLab" } else { "Accounts" }));
    if accounts.is_empty() {
        el = el.child(
            div()
                .relative()
                .child(
                    div()
                        .size(px(28.))
                        .rounded(theme::RADIUS_FULL)
                        .bg(t.secondary_container)
                        .text_color(t.on_secondary_container)
                        .text_size(theme::text_sm())
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(fallback_initials.unwrap_or_else(|| "?".into())),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(-3.))
                        .bottom(px(-3.))
                        .size(px(14.))
                        .rounded(theme::RADIUS_FULL)
                        .bg(t.primary)
                        .border_2()
                        .border_color(t.surface_container)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Add, px(9.), t.on_primary)),
                ),
        );
    } else {
        for (i, a) in accounts.iter().enumerate() {
            let image = g.and_then(|g| g.avatars.get(&avatar_key(a)));
            el = el.child(account_avatar(a, image, px(28.)).when(i > 0, |s| s.ml(px(-8.))));
        }
    }
    el
}
