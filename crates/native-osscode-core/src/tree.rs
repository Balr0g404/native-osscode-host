//! Tree views, between their wire form and the editor's.

use native_osscode_api::tree::{
    TreeEvent, TreeIcon, TreeItem, TreeItemState, TreeReveal, TreeView, ViewBadge,
};
use native_osscode_api::workspace::Uri;
use native_osscode_protocol::{WireTreeEvent, WireTreeIcon, WireTreeItem, WireTreeView};

use crate::language;

/// Longest URI of an icon; `data:` ones hold the icon.
const MAX_ICON: usize = 64 * 1024;

pub(crate) fn view(wire: WireTreeView) -> TreeView {
    TreeView {
        title: wire.title,
        description: wire.description,
        message: wire.message,
        badge: wire.badge.map(|badge| ViewBadge {
            value: badge.value,
            tooltip: badge.tooltip,
        }),
        can_select_many: wire.can_select_many,
        show_collapse_all: wire.show_collapse_all,
    }
}

/// An icon or a resource that cannot be read is left out, not the item.
pub(crate) fn item(wire: WireTreeItem) -> TreeItem {
    let uri = |text: &str| {
        (text.len() <= MAX_ICON)
            .then(|| Uri::parse(text).ok())
            .flatten()
    };
    TreeItem {
        icon: wire.icon.and_then(|icon| match icon {
            WireTreeIcon::Theme { theme, color } => Some(TreeIcon::Theme { id: theme, color }),
            WireTreeIcon::Image { light, dark } => Some(TreeIcon::Image {
                light: uri(&light)?,
                dark: uri(&dark)?,
            }),
        }),
        handle: wire.handle,
        label: wire.label,
        description: wire.description,
        tooltip: wire.tooltip.as_ref().map(language::markup),
        resource: wire.resource.as_deref().and_then(uri),
        state: match wire.collapsible {
            1 => TreeItemState::Collapsed,
            2 => TreeItemState::Expanded,
            _ => TreeItemState::Leaf,
        },
        context: wire.context,
        command: wire.command,
        checked: wire.checked,
    }
}

pub(crate) fn items(wire: Vec<WireTreeItem>) -> Vec<TreeItem> {
    wire.into_iter().map(item).collect()
}

pub(crate) fn reveal(
    path: Vec<WireTreeItem>,
    select: bool,
    focus: bool,
    expand: u32,
) -> TreeReveal {
    TreeReveal {
        path: items(path),
        select,
        focus,
        expand: expand.min(3),
    }
}

pub(crate) fn wire_event(event: &TreeEvent) -> WireTreeEvent {
    match event.clone() {
        TreeEvent::Expanded { item } => WireTreeEvent::Expanded { item },
        TreeEvent::Collapsed { item } => WireTreeEvent::Collapsed { item },
        TreeEvent::Selected { items } => WireTreeEvent::Selected { items },
        TreeEvent::Visible { visible } => WireTreeEvent::Visible { visible },
        TreeEvent::Checked { item, checked } => WireTreeEvent::Checked { item, checked },
    }
}
