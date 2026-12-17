mod accounts_ui;
mod branch_dnd;
mod context_menu;
mod desktop;
mod overlay;
pub mod components;
mod file_view;
#[cfg(target_os = "macos")]
pub mod mac_titlebar;
mod graph_view;
mod markdown;
mod panel;
mod pr_view;
mod rebase_dialog;
mod settings;
pub mod repo_view;
pub mod shortcuts;
mod sidebar;
pub mod text_input;
pub mod updater_ui;
pub mod workspace;
#[cfg(target_os = "linux")]
mod wayland_blur;
