//! Update notice in the status bar: checks GitHub at start and then every
//! hour; a click downloads the new version, replaces the app and restarts
//! (or opens the release page where the app can't replace itself).

use gpui::{AnyElement, App, Global, div, prelude::*, px};
use std::sync::Arc;
use std::time::Duration;

use super::overlay::tooltip;
use crate::theme::{self, theme};
use crate::updater::{self, Progress, Release, Target};

const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

pub enum UpdateState {
    None,
    Available(Release),
    Working(Release),
    Failed(Release, String),
}

pub struct Updater {
    pub state: UpdateState,
    target: Option<Target>,
    progress: Arc<Progress>,
}

impl Global for Updater {}

pub fn init(cx: &mut App) {
    let target = updater::install_target();
    cx.set_global(Updater { state: UpdateState::None, target: target.clone(), progress: Default::default() });
    if !updater::check_enabled() {
        return;
    }
    if let Some(t) = target {
        cx.background_executor().spawn(async move { updater::cleanup(&t) }).detach();
    }
    cx.spawn(async move |cx| {
        loop {
            match cx.background_executor().spawn(async { updater::check() }).await {
                Ok(Some(release)) => {
                    let _ = cx.update_global::<Updater, _>(|u, _| {
                        let replace = match &u.state {
                            UpdateState::None => true,
                            UpdateState::Available(r) | UpdateState::Failed(r, _) => release.version > r.version,
                            UpdateState::Working(_) => false,
                        };
                        if replace {
                            u.state = UpdateState::Available(release);
                        }
                    });
                }
                Ok(None) => {}
                Err(e) => eprintln!("GitGud: update check failed: {e:#}"),
            }
            cx.background_executor().timer(CHECK_EVERY).await;
        }
    })
    .detach();
}

/// Download + install + restart, or open the release page.
fn start(cx: &mut App) {
    let u = cx.global::<Updater>();
    let release = match &u.state {
        UpdateState::Available(r) | UpdateState::Failed(r, _) => r.clone(),
        _ => return,
    };
    let Some(target) = u.target.clone().filter(|_| release.asset.is_some()) else {
        super::desktop::open_url(cx, &release.page);
        return;
    };
    let progress = u.progress.clone();
    progress.reset();
    cx.update_global::<Updater, _>(|u, _| u.state = UpdateState::Working(release.clone()));

    cx.spawn(async move |cx| {
        // repaint the progress while the download runs
        let ticker = cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                if cx.update_global::<Updater, _>(|_, _| ()).is_err() {
                    break;
                }
            }
        });
        let (r, t) = (release.clone(), target.clone());
        let res = cx.background_executor().spawn(async move { updater::install(&r, &t, &progress) }).await;
        drop(ticker);
        let res = res.and_then(|()| {
            updater::restart(&target).map_err(|e| e.context("the update is installed, but GitGud could not restart – please start it again"))
        });
        let _ = cx.update(|cx| match res {
            Ok(()) => cx.quit(),
            Err(e) => {
                eprintln!("GitGud: update failed: {e:#}");
                cx.update_global::<Updater, _>(|u, _| u.state = UpdateState::Failed(release, format!("{e:#}")));
            }
        });
    })
    .detach();
}

/// The status bar notice, if there is anything to show.
pub fn chip(cx: &App) -> Option<AnyElement> {
    let t = theme();
    let u = cx.try_global::<Updater>()?;
    let can_install = |r: &Release| u.target.is_some() && r.asset.is_some();
    Some(match &u.state {
        UpdateState::None => return None,
        UpdateState::Available(r) => {
            let tip = if can_install(r) {
                format!("Download {}, replace GitGud and restart", r.tag)
            } else {
                "Open the release page to download it".to_string()
            };
            div()
                .id("update-chip")
                .h(px(16.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(t.primary.opacity(0.18))
                .text_color(t.primary)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.bg(t.primary.opacity(0.28)))
                .tooltip(tooltip(tip))
                .on_click(|_, _, cx| start(cx))
                .child(format!("Update to {} available", r.tag))
                .into_any_element()
        }
        UpdateState::Working(r) => {
            let p = &u.progress;
            if p.installing.load(std::sync::atomic::Ordering::Relaxed) {
                div().text_color(t.primary).child(format!("Installing {} …", r.tag)).into_any_element()
            } else {
                let pct = p.percent().unwrap_or(0);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(t.primary)
                    .child(format!("Downloading {} · {pct}%", r.tag))
                    .child(
                        div()
                            .w(px(90.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(t.surface_highest)
                            .child(div().h_full().rounded(px(2.)).bg(t.primary).w(px(90. * pct as f32 / 100.))),
                    )
                    .into_any_element()
            }
        }
        UpdateState::Failed(r, msg) => {
            let page = r.page.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("update-failed")
                        .max_w(px(360.))
                        .truncate()
                        .text_color(t.error)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .tooltip(tooltip(format!("{msg}\n\nClick to try again")))
                        .on_click(|_, _, cx| start(cx))
                        .child(format!("Update to {} failed: {}", r.tag, msg.lines().next().unwrap_or(""))),
                )
                .child(
                    div()
                        .id("update-page")
                        .text_color(t.primary)
                        .text_size(theme::text_xs())
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_click(move |_, _, cx| super::desktop::open_url(cx, &page))
                        .child("Release page"),
                )
                .into_any_element()
        }
    })
}
