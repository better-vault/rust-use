use super::{action, dispatch, param, valid_path};
use crate::{ActionError, ActionSpec, Args, Behavior, Describe, Page, Query, Value};

type ChooseCallback = dyn FnMut(&str) + Send;

/// A menu with nested items addressed by slash-separated paths.
#[derive(Default)]
pub struct Menu {
    items: Vec<MenuItem>,
    open: bool,
    on_choose: Option<Box<ChooseCallback>>,
    last: Option<String>,
}

/// An item in a [`Menu`]. Items with children are submenus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    /// The item's label within its parent menu.
    pub label: String,
    /// Whether the item is enabled, independently of its ancestors.
    pub enabled: bool,
    /// The shortcut text to display, if provided.
    pub shortcut: Option<String>,
    /// The items in this submenu, in insertion order.
    pub children: Vec<MenuItem>,
}

impl Menu {
    /// Create an empty, closed menu.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an enabled item by path, creating missing parents as submenus.
    ///
    /// A slash separates labels. Paths with empty labels are skipped.
    #[must_use]
    pub fn item(self, path: &str) -> Self {
        self.item_with(path, None, true)
    }

    /// Add an item with a shortcut and an initial enabled state.
    ///
    /// Missing parents are created enabled. An exact existing path updates the
    /// item's shortcut and enabled state. Paths with empty labels are skipped.
    #[must_use]
    pub fn item_with(mut self, path: &str, shortcut: Option<&str>, enabled: bool) -> Self {
        if !valid_path(path) {
            return self;
        }
        let mut siblings = &mut self.items;
        let mut labels = path.split('/').peekable();
        while let Some(label) = labels.next() {
            let index = siblings
                .iter()
                .position(|item| item.label == label)
                .unwrap_or_else(|| {
                    siblings.push(MenuItem {
                        label: label.into(),
                        enabled: true,
                        shortcut: None,
                        children: Vec::new(),
                    });
                    siblings.len() - 1
                });
            let item = &mut siblings[index];
            if labels.peek().is_none() {
                item.shortcut = shortcut.map(str::to_owned);
                item.enabled = enabled;
            }
            siblings = &mut item.children;
        }
        self
    }

    /// Install a callback that receives the canonical path after a successful choice.
    #[must_use]
    pub fn on_choose(mut self, f: impl FnMut(&str) + Send + 'static) -> Self {
        self.on_choose = Some(Box::new(f));
        self
    }

    /// Enable or disable an item or submenu.
    ///
    /// Each path segment prefers an exact match before matching case-insensitively.
    ///
    /// # Errors
    /// Rejects unknown paths and lists the items at the deepest matching level.
    pub fn set_enabled(&mut self, path: &str, enabled: bool) -> Result<(), ActionError> {
        let mut siblings = self.items.as_mut_slice();
        let mut rest = path;
        while let Some((label, tail)) = rest.split_once('/') {
            let index = find_item(siblings, label, path)?;
            siblings = &mut siblings[index].children;
            rest = tail;
        }
        let index = find_item(siblings, rest, path)?;
        siblings[index].enabled = enabled;
        Ok(())
    }

    /// Show the menu.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Hide the menu.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Whether the menu is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Choose a leaf item from an open or closed menu.
    ///
    /// Each path segment prefers an exact match before matching case-insensitively.
    /// A successful choice closes the menu, records the canonical path, and calls
    /// the callback with that path.
    ///
    /// # Errors
    /// Rejects unknown paths, disabled items or ancestors, and submenus.
    pub fn choose(&mut self, path: &str) -> Result<(), ActionError> {
        let mut siblings = self.items.as_slice();
        let mut canonical = String::with_capacity(path.len());
        let mut enabled = true;
        for label in path.split('/') {
            let item = &siblings[find_item(siblings, label, path)?];
            enabled &= item.enabled;
            append_label(&mut canonical, &item.label);
            siblings = &item.children;
        }
        if !enabled {
            return Err(ActionError::Rejected(format!("{path} is disabled")));
        }
        if !siblings.is_empty() {
            let choices: Vec<_> = siblings.iter().map(|item| item.label.as_str()).collect();
            return Err(ActionError::Rejected(format!(
                "{path} is a submenu; choose one of: {}",
                choices.join(", ")
            )));
        }

        self.close();
        let chosen = self.last.insert(canonical);
        if let Some(on_choose) = &mut self.on_choose {
            on_choose(chosen);
        }
        Ok(())
    }

    /// Borrow the last chosen item's canonical path, if any.
    pub fn last_chosen(&self) -> Option<&str> {
        self.last.as_deref()
    }

    /// Iterate over top-level items in insertion order for rendering.
    pub fn items(&self) -> impl Iterator<Item = &MenuItem> {
        self.items.iter()
    }

    fn enabled_leaves(&self) -> impl Iterator<Item = (String, &MenuItem)> {
        let mut stack = vec![(0, self.items.iter())];
        let mut path = String::new();
        std::iter::from_fn(move || {
            while let Some((parent_len, siblings)) = stack.last_mut() {
                path.truncate(*parent_len);
                if let Some(item) = siblings.find(|item| item.enabled) {
                    append_label(&mut path, &item.label);
                    if item.children.is_empty() {
                        return Some((path.clone(), item));
                    }
                    stack.push((path.len(), item.children.iter()));
                } else {
                    stack.pop();
                }
            }
            None
        })
    }
}

fn find_item(siblings: &[MenuItem], label: &str, path: &str) -> Result<usize, ActionError> {
    siblings
        .iter()
        .position(|item| item.label == label)
        .or_else(|| {
            let folded = label.to_lowercase();
            siblings
                .iter()
                .position(|item| item.label.to_lowercase() == folded)
        })
        .ok_or_else(|| {
            let choices: Vec<_> = siblings
                .iter()
                .map(|item| {
                    if item.enabled {
                        std::borrow::Cow::Borrowed(item.label.as_str())
                    } else {
                        std::borrow::Cow::Owned(format!("{} (disabled)", item.label))
                    }
                })
                .collect();
            ActionError::Rejected(format!(
                "no item {path}; items here: {}",
                choices.join(", ")
            ))
        })
}

fn append_label(path: &mut String, label: &str) {
    if !path.is_empty() {
        path.push('/');
    }
    path.push_str(label);
}

fn enabled_leaf_count(items: &[MenuItem]) -> usize {
    items
        .iter()
        .filter(|item| item.enabled)
        .map(|item| {
            if item.children.is_empty() {
                1
            } else {
                enabled_leaf_count(&item.children)
            }
        })
        .sum()
}

const ACTIONS: [ActionSpec; 3] = [
    action(
        "choose",
        "Choose a menu item by path.",
        &[param("path", "str")],
    ),
    action("open", "Show the menu.", &[]),
    action("close", "Hide the menu.", &[]),
];

impl Behavior for Menu {
    fn describe(&self, out: &mut Describe) {
        out.flag("open", self.is_open());
        if let Some(last) = self.last_chosen() {
            out.attr("last", last);
        }
        out.attr("n", enabled_leaf_count(&self.items));
    }

    fn actions(&self) -> Vec<ActionSpec> {
        ACTIONS.to_vec()
    }

    fn owns(&self, action: &str) -> bool {
        ACTIONS.iter().any(|spec| spec.name == action)
    }

    fn is_enabled(&self, name: &str) -> bool {
        match name {
            "choose" => enabled_leaf_count(&self.items) > 0,
            "open" => !self.is_open(),
            "close" => self.is_open(),
            _ => false,
        }
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch(&ACTIONS, name, args, || {
            if !self.is_enabled(name) {
                return Err(ActionError::Disabled(name.into()));
            }
            match name {
                "choose" => self.choose(&args.get::<String>(0, "path")?)?,
                "open" => self.open(),
                _ => self.close(),
            }
            Ok(())
        })
    }

    fn queryable(&self) -> bool {
        true
    }

    fn query(&self, q: &Query) -> Option<Page> {
        let needle = q.text.as_ref().map(|text| text.to_lowercase());
        let items = self
            .enabled_leaves()
            .filter(|(path, _)| {
                needle
                    .as_ref()
                    .is_none_or(|text| path.to_lowercase().contains(text))
            })
            .map(|(path, item)| {
                Value::String(match item.shortcut.as_deref() {
                    Some(shortcut) => format!("{path}  ({shortcut})"),
                    None => path,
                })
            });
        Some(Page::from_iter(items, q))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn builds_nested_items_in_insertion_order() {
        let menu = Menu::new()
            .item("File/Export/PDF")
            .item("Edit/Undo")
            .item("File/Export/SVG")
            .item_with("File/Export/PDF", Some("⌘P"), false)
            .item("Missing//Label");
        let roots: Vec<_> = menu.items().collect();
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].label, "File");
        assert_eq!(roots[1].label, "Edit");
        let export = &roots[0].children[0];
        assert_eq!(export.label, "Export");
        assert!(export.enabled);
        assert_eq!(
            export.children,
            [
                MenuItem {
                    label: "PDF".into(),
                    enabled: false,
                    shortcut: Some("⌘P".into()),
                    children: Vec::new(),
                },
                MenuItem {
                    label: "SVG".into(),
                    enabled: true,
                    shortcut: None,
                    children: Vec::new(),
                },
            ]
        );
    }

    #[test]
    fn chooses_canonical_path_and_prefers_exact_segments() -> Result<(), ActionError> {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let mut menu = Menu::new()
            .item_with("File/Export/pdf", None, false)
            .item("File/Export/PDF")
            .on_choose(move |path| {
                if let Ok(mut paths) = recorded.lock() {
                    paths.push(path.to_owned());
                }
            });

        assert!(!menu.is_open());
        assert_eq!(
            menu.choose("File/Export/pdf"),
            Err(ActionError::Rejected("File/Export/pdf is disabled".into()))
        );
        menu.choose("file/eXpOrT/PDF")?;
        assert_eq!(menu.last_chosen(), Some("File/Export/PDF"));
        assert_eq!(
            calls.lock().ok().as_deref().map(Vec::as_slice),
            Some(&["File/Export/PDF".into()][..])
        );
        assert!(!menu.is_open());
        Ok(())
    }

    #[test]
    fn reports_path_errors_and_honors_disabled_ancestors() -> Result<(), ActionError> {
        let mut menu = Menu::new()
            .item("File/Export/PDF")
            .item_with("File/Export/SVG", None, false)
            .item_with("Edit", None, false);
        menu.open();
        for (path, message) in [
            ("View", "no item View; items here: File, Edit (disabled)"),
            (
                "file/export/html/extra",
                "no item file/export/html/extra; items here: PDF, SVG (disabled)",
            ),
            ("File/Export/SVG", "File/Export/SVG is disabled"),
            (
                "File/Export",
                "File/Export is a submenu; choose one of: PDF, SVG",
            ),
        ] {
            assert_eq!(
                menu.choose(path),
                Err(ActionError::Rejected(message.into()))
            );
        }
        assert_eq!(
            menu.set_enabled("file/missing", false),
            Err(ActionError::Rejected(
                "no item file/missing; items here: Export".into()
            ))
        );
        menu.set_enabled("file", false)?;
        assert_eq!(
            menu.choose("File/Export/PDF"),
            Err(ActionError::Rejected("File/Export/PDF is disabled".into()))
        );
        assert!(!menu.is_enabled("choose"));
        let mut description = Describe::new();
        menu.describe(&mut description);
        assert_eq!(description.get("n"), Some(&0.into()));
        assert!(menu.is_open());
        assert_eq!(menu.last_chosen(), None);

        menu.set_enabled("File", true)?;
        assert!(menu.is_enabled("choose"));
        menu.choose("File/Export/PDF")?;
        assert!(!menu.is_open());
        Ok(())
    }

    #[test]
    fn queries_enabled_leaf_paths_with_shortcuts_and_pagination() {
        let menu = Menu::new()
            .item_with("File/Export/PDF", Some("⌘P"), true)
            .item("File/Export/SVG")
            .item_with("File/Export/HTML", Some("⌘H"), false)
            .item_with("File/Import", None, false)
            .item("File/Import/Text")
            .item("Edit/Undo");

        assert!(menu.queryable());
        assert_eq!(
            menu.query(&Query::default()),
            Some(Page {
                items: vec![
                    "File/Export/PDF  (⌘P)".into(),
                    "File/Export/SVG".into(),
                    "Edit/Undo".into()
                ],
                total: 3,
                next: None,
            })
        );
        assert_eq!(
            menu.query(&Query {
                text: Some("EXPORT".into()),
                from: 0,
                limit: 1,
            }),
            Some(Page {
                items: vec!["File/Export/PDF  (⌘P)".into()],
                total: 2,
                next: Some(1),
            })
        );
    }
}
