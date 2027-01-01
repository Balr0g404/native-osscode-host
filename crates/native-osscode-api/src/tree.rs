//! Tree views (`window.createTreeView`): the panels extensions fill with
//! items. An extension says which views it has and when they change; the
//! editor asks for the items it shows with `ExtensionHost::tree_children`,
//! from the roots down, as the person expands them.

use native_osscode_workspace::language::MarkupContent;
use native_osscode_workspace::Uri;

/// A `TreeView`'s own properties. What is `None` is the editor's to choose:
/// the title is then the view's name in the extension's manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeView {
    pub title: Option<String>,
    /// Next to the title, less prominent.
    pub description: Option<String>,
    /// Above the items.
    pub message: Option<String>,
    pub badge: Option<ViewBadge>,
    /// The person may select several items at once.
    pub can_select_many: bool,
    pub show_collapse_all: bool,
}

/// A number on the view's icon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewBadge {
    pub value: u32,
    pub tooltip: Option<String>,
}

/// `TreeItemCollapsibleState`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TreeItemState {
    /// It has no children.
    #[default]
    Leaf,
    Collapsed,
    Expanded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeIcon {
    /// One of VS Code's icons (`folder`, `git-commit`), and the id of a theme
    /// color. `file` and `folder` stand for the icon of the item's `resource`.
    Theme { id: String, color: Option<String> },
    /// An image, for light and for dark themes.
    Image { light: Uri, dark: Uri },
}

/// A `TreeItem`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeItem {
    /// Names it within its view. An item that is still there after a refresh
    /// keeps its handle: that is how to keep it expanded, and selected.
    pub handle: String,
    pub label: String,
    /// After the label, less prominent.
    pub description: Option<String>,
    /// `None`: show the label. May come with `ExtensionHost::resolve_tree_item`.
    pub tooltip: Option<MarkupContent>,
    pub icon: Option<TreeIcon>,
    /// The file or folder it stands for.
    pub resource: Option<Uri>,
    /// How it is shown at first; what the person expanded stays expanded.
    pub state: TreeItemState,
    /// `contextValue`: the `viewItem` of the `when` clauses of menus.
    pub context: Option<String>,
    /// The command it runs when the person picks it, to know that it has
    /// one: `ExtensionHost::execute_tree_item` runs it. May be known only
    /// then.
    pub command: Option<String>,
    /// Whether its check box is checked, if it has one.
    pub checked: Option<bool>,
}

/// `TreeView.reveal`: show an item, and maybe select it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeReveal {
    /// From the root to the item; empty to show the view only.
    pub path: Vec<TreeItem>,
    pub select: bool,
    pub focus: bool,
    /// How many levels to expand from the item (at most 3 in VS Code).
    pub expand: u32,
}

/// What the person does to a tree view, for the extension to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeEvent {
    Expanded {
        item: String,
    },
    Collapsed {
        item: String,
    },
    /// These items are the selected ones, by handle.
    Selected {
        items: Vec<String>,
    },
    /// Extensions often wait for it to compute what they show.
    Visible {
        visible: bool,
    },
    Checked {
        item: String,
        checked: bool,
    },
}

/// The tree views extensions have. A view is named by its id in the
/// manifest (`contributes.views`), which is unique in VS Code.
pub trait TreeHost {
    /// The extension has this view, or changed its properties. Its items are
    /// not known yet: ask when the view is shown.
    fn update_tree_view(&self, view: &str, state: &TreeView);
    /// The view has nothing to show any more.
    fn remove_tree_view(&self, view: &str);
    /// `onDidChangeTreeData`: with no items, ask again for all that is
    /// shown; else these items replace those with the same handle, and their
    /// children are to be asked for again.
    fn tree_changed(&self, view: &str, items: Option<&[TreeItem]>);
    fn reveal_tree_item(&self, view: &str, reveal: &TreeReveal);
}

/// A [`TreeHost`] that shows nothing: the default.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTrees;

impl TreeHost for NoTrees {
    fn update_tree_view(&self, _: &str, _: &TreeView) {}
    fn remove_tree_view(&self, _: &str) {}
    fn tree_changed(&self, _: &str, _: Option<&[TreeItem]>) {}
    fn reveal_tree_item(&self, _: &str, _: &TreeReveal) {}
}
