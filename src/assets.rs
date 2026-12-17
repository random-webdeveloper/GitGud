//! Embedded assets (SVG icons). Generated from assets/icons.

use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct Assets;

const ICONS: &[(&str, &[u8])] = &[
    ("icons/add.svg", include_bytes!("../assets/icons/add.svg")),
    ("icons/arrow_back.svg", include_bytes!("../assets/icons/arrow_back.svg")),
    ("icons/branch.svg", include_bytes!("../assets/icons/branch.svg")),
    ("icons/check.svg", include_bytes!("../assets/icons/check.svg")),
    ("icons/cherry_pick.svg", include_bytes!("../assets/icons/cherry_pick.svg")),
    ("icons/chevron_down.svg", include_bytes!("../assets/icons/chevron_down.svg")),
    ("icons/chevron_right.svg", include_bytes!("../assets/icons/chevron_right.svg")),
    ("icons/chevron_up.svg", include_bytes!("../assets/icons/chevron_up.svg")),
    ("icons/clone.svg", include_bytes!("../assets/icons/clone.svg")),
    ("icons/close.svg", include_bytes!("../assets/icons/close.svg")),
    ("icons/cloud.svg", include_bytes!("../assets/icons/cloud.svg")),
    ("icons/code.svg", include_bytes!("../assets/icons/code.svg")),
    ("icons/comment.svg", include_bytes!("../assets/icons/comment.svg")),
    ("icons/commit.svg", include_bytes!("../assets/icons/commit.svg")),
    ("icons/computer.svg", include_bytes!("../assets/icons/computer.svg")),
    ("icons/edit.svg", include_bytes!("../assets/icons/edit.svg")),
    ("icons/external.svg", include_bytes!("../assets/icons/external.svg")),
    ("icons/fetch.svg", include_bytes!("../assets/icons/fetch.svg")),
    ("icons/file.svg", include_bytes!("../assets/icons/file.svg")),
    ("icons/filter.svg", include_bytes!("../assets/icons/filter.svg")),
    ("icons/folder.svg", include_bytes!("../assets/icons/folder.svg")),
    ("icons/graph.svg", include_bytes!("../assets/icons/graph.svg")),
    ("icons/head.svg", include_bytes!("../assets/icons/head.svg")),
    ("icons/history.svg", include_bytes!("../assets/icons/history.svg")),
    ("icons/hub.svg", include_bytes!("../assets/icons/hub.svg")),
    ("icons/list.svg", include_bytes!("../assets/icons/list.svg")),
    ("icons/maximize.svg", include_bytes!("../assets/icons/maximize.svg")),
    ("icons/merge.svg", include_bytes!("../assets/icons/merge.svg")),
    ("icons/minimize.svg", include_bytes!("../assets/icons/minimize.svg")),
    ("icons/more_vert.svg", include_bytes!("../assets/icons/more_vert.svg")),
    ("icons/pull.svg", include_bytes!("../assets/icons/pull.svg")),
    ("icons/pull_request.svg", include_bytes!("../assets/icons/pull_request.svg")),
    ("icons/push.svg", include_bytes!("../assets/icons/push.svg")),
    ("icons/redo.svg", include_bytes!("../assets/icons/redo.svg")),
    ("icons/refresh.svg", include_bytes!("../assets/icons/refresh.svg")),
    ("icons/remove.svg", include_bytes!("../assets/icons/remove.svg")),
    ("icons/restore.svg", include_bytes!("../assets/icons/restore.svg")),
    ("icons/search.svg", include_bytes!("../assets/icons/search.svg")),
    ("icons/settings.svg", include_bytes!("../assets/icons/settings.svg")),
    ("icons/shield.svg", include_bytes!("../assets/icons/shield.svg")),
    ("icons/split.svg", include_bytes!("../assets/icons/split.svg")),
    ("icons/stash.svg", include_bytes!("../assets/icons/stash.svg")),
    ("icons/stash_pop.svg", include_bytes!("../assets/icons/stash_pop.svg")),
    ("icons/stash_push.svg", include_bytes!("../assets/icons/stash_push.svg")),
    ("icons/submodule.svg", include_bytes!("../assets/icons/submodule.svg")),
    ("icons/tag.svg", include_bytes!("../assets/icons/tag.svg")),
    ("icons/trash.svg", include_bytes!("../assets/icons/trash.svg")),
    ("icons/tree.svg", include_bytes!("../assets/icons/tree.svg")),
    ("icons/undo.svg", include_bytes!("../assets/icons/undo.svg")),
    ("icons/warning.svg", include_bytes!("../assets/icons/warning.svg")),
    ("icons/whitespace.svg", include_bytes!("../assets/icons/whitespace.svg")),
];

/// Multi-colour images (rendered with `img()`, not tinted like icons).
const IMAGES: &[(&str, &[u8])] = &[("logo/gitgud.svg", include_bytes!("../assets/logo/gitgud.svg"))];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .chain(IMAGES)
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .chain(IMAGES)
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

/// Icon names map 1:1 to files in `assets/icons`.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Add,
    ArrowBack,
    Branch,
    Check,
    CherryPick,
    ChevronDown,
    ChevronRight,
    ChevronUp,
    Clone,
    Close,
    Cloud,
    Code,
    Comment,
    Commit,
    Computer,
    Edit,
    External,
    Fetch,
    File,
    Filter,
    Folder,
    Graph,
    Head,
    History,
    Hub,
    List,
    Maximize,
    Merge,
    Minimize,
    MoreVert,
    Pull,
    PullRequest,
    Push,
    Redo,
    Refresh,
    Remove,
    Restore,
    Search,
    Settings,
    Shield,
    Split,
    Stash,
    StashPop,
    StashPush,
    Submodule,
    Tag,
    Trash,
    Tree,
    Undo,
    Warning,
    Whitespace,
}

impl Icon {
    pub fn path(self) -> &'static str {
        match self {
            Icon::Add => "icons/add.svg",
            Icon::ArrowBack => "icons/arrow_back.svg",
            Icon::Branch => "icons/branch.svg",
            Icon::Check => "icons/check.svg",
            Icon::CherryPick => "icons/cherry_pick.svg",
            Icon::ChevronDown => "icons/chevron_down.svg",
            Icon::ChevronRight => "icons/chevron_right.svg",
            Icon::ChevronUp => "icons/chevron_up.svg",
            Icon::Clone => "icons/clone.svg",
            Icon::Close => "icons/close.svg",
            Icon::Cloud => "icons/cloud.svg",
            Icon::Code => "icons/code.svg",
            Icon::Comment => "icons/comment.svg",
            Icon::Commit => "icons/commit.svg",
            Icon::Computer => "icons/computer.svg",
            Icon::Edit => "icons/edit.svg",
            Icon::External => "icons/external.svg",
            Icon::Fetch => "icons/fetch.svg",
            Icon::File => "icons/file.svg",
            Icon::Filter => "icons/filter.svg",
            Icon::Folder => "icons/folder.svg",
            Icon::Graph => "icons/graph.svg",
            Icon::Head => "icons/head.svg",
            Icon::History => "icons/history.svg",
            Icon::Hub => "icons/hub.svg",
            Icon::List => "icons/list.svg",
            Icon::Maximize => "icons/maximize.svg",
            Icon::Merge => "icons/merge.svg",
            Icon::Minimize => "icons/minimize.svg",
            Icon::MoreVert => "icons/more_vert.svg",
            Icon::Pull => "icons/pull.svg",
            Icon::PullRequest => "icons/pull_request.svg",
            Icon::Push => "icons/push.svg",
            Icon::Redo => "icons/redo.svg",
            Icon::Refresh => "icons/refresh.svg",
            Icon::Remove => "icons/remove.svg",
            Icon::Restore => "icons/restore.svg",
            Icon::Search => "icons/search.svg",
            Icon::Settings => "icons/settings.svg",
            Icon::Shield => "icons/shield.svg",
            Icon::Split => "icons/split.svg",
            Icon::Stash => "icons/stash.svg",
            Icon::StashPop => "icons/stash_pop.svg",
            Icon::StashPush => "icons/stash_push.svg",
            Icon::Submodule => "icons/submodule.svg",
            Icon::Tag => "icons/tag.svg",
            Icon::Trash => "icons/trash.svg",
            Icon::Tree => "icons/tree.svg",
            Icon::Undo => "icons/undo.svg",
            Icon::Warning => "icons/warning.svg",
            Icon::Whitespace => "icons/whitespace.svg",
        }
    }
}
