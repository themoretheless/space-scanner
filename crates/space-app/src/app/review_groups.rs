//! Groups the frozen removal list by where its items came from.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{BasketItem, BasketOrigin, DeleteSource};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ReviewKey {
    Category { name: String, caution: bool },
    Downloads,
    Folders,
}

impl ReviewKey {
    fn of(item: &BasketItem) -> Self {
        match &item.origin {
            BasketOrigin::Folder => Self::Folders,
            BasketOrigin::Download => Self::Downloads,
            BasketOrigin::QuickClean {
                category, caution, ..
            } => Self::Category {
                name: category.clone(),
                caution: *caution,
            },
        }
    }
}

#[derive(Debug)]
pub(crate) struct ReviewGroup {
    pub(crate) key: ReviewKey,
    /// Positions in the removal list, in its order.
    pub(crate) indices: Vec<usize>,
    pub(crate) bytes: u64,
    pub(crate) folders: usize,
    /// Where the items are: the path of a single item, or the folder they share.
    pub(crate) location: String,
    /// The folder every item is inside; row labels start after it.
    pub(crate) base: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub(super) struct GroupState {
    /// Rebuilt after the list changes.
    groups: Option<Arc<[ReviewGroup]>>,
    /// `None` until first shown: a single group starts open, several start closed.
    open: Option<BTreeSet<ReviewKey>>,
}

impl DeleteSource {
    /// Groups of the current list, largest first.
    pub(crate) fn groups(&mut self) -> Arc<[ReviewGroup]> {
        let known = |groups: &[ReviewGroup]| groups.iter().map(|g| g.indices.len()).sum::<usize>();
        let current = self.review.groups.take();
        let groups = current
            .filter(|groups| known(groups) == self.items.len())
            .unwrap_or_else(|| build(&self.items).into());
        self.review.open.get_or_insert_with(|| {
            let single = groups.len() == 1;
            groups
                .iter()
                .filter(|_| single)
                .map(|g| g.key.clone())
                .collect()
        });
        self.review.groups = Some(Arc::clone(&groups));
        groups
    }

    /// Call after reordering or replacing `items`.
    pub(super) fn regroup(&mut self) {
        self.review.groups = None;
    }

    pub(crate) fn is_open(&self, key: &ReviewKey) -> bool {
        self.review
            .open
            .as_ref()
            .is_some_and(|open| open.contains(key))
    }

    pub(crate) fn toggle(&mut self, key: ReviewKey) {
        let open = self.review.open.get_or_insert_default();
        if !open.remove(&key) {
            open.insert(key);
        }
    }
}

fn build(items: &[BasketItem]) -> Vec<ReviewGroup> {
    let mut by_key = BTreeMap::<ReviewKey, Vec<usize>>::new();
    for (index, item) in items.iter().enumerate() {
        by_key.entry(ReviewKey::of(item)).or_default().push(index);
    }
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    let mut groups: Vec<ReviewGroup> = by_key
        .into_iter()
        .map(|(key, indices)| {
            let shared = shared_path(indices.iter().map(|&i| items[i].path.as_path()));
            let base = match indices.as_slice() {
                [_] => shared.parent().map(Path::to_path_buf).unwrap_or_default(),
                // The group line does not name a bare root or drive, so keep full paths.
                _ if shared.parent().is_none() => PathBuf::new(),
                _ => shared.clone(),
            };
            ReviewGroup {
                key,
                bytes: indices
                    .iter()
                    .fold(0, |sum: u64, &i| sum.saturating_add(items[i].bytes)),
                folders: indices.iter().filter(|&&i| items[i].is_dir).count(),
                location: location(&shared, indices.len(), home.as_deref()),
                base,
                indices,
            }
        })
        .collect();
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.key.cmp(&b.key)));
    groups
}

/// The path itself for one item, otherwise the deepest folder that holds them all.
fn shared_path<'a>(mut paths: impl Iterator<Item = &'a Path>) -> PathBuf {
    let mut shared = paths.next().map(Path::to_path_buf).unwrap_or_default();
    for path in paths {
        while !path.starts_with(&shared) && shared.pop() {}
    }
    shared
}

fn location(shared: &Path, count: usize, home: Option<&Path>) -> String {
    let shown = match home.and_then(|home| shared.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => PathBuf::from("~"),
        Some(rest) => Path::new("~").join(rest),
        None => shared.to_path_buf(),
    };
    if count == 1 {
        return shown.display().to_string();
    }
    let items = crate::i18n::count(count, "item");
    // A bare root or drive says nothing about where the items are.
    if shared.parent().is_none() {
        return items;
    }
    format!("{} · {items}", shown.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, bytes: u64, category: Option<(&str, bool)>) -> BasketItem {
        BasketItem {
            path: path.into(),
            bytes,
            is_dir: false,
            origin: match category {
                None => BasketOrigin::Folder,
                Some((name, caution)) => BasketOrigin::QuickClean {
                    root: None,
                    min_age_days: 0,
                    category: name.into(),
                    caution,
                },
            },
        }
    }

    #[test]
    fn groups_keep_list_order_and_follow_every_change() {
        let mut source = DeleteSource {
            items: vec![
                item("/h/logs/b", 50, Some(("logs", false))),
                item("/h/x", 40, None),
                item("/h/logs/a", 30, Some(("logs", false))),
                item("/h/logs/c", 5, Some(("logs", true))),
            ],
            ..Default::default()
        };
        let summary = |source: &mut DeleteSource| -> Vec<(u64, Vec<usize>)> {
            let groups = source.groups();
            groups
                .iter()
                .map(|g| (g.bytes, g.indices.clone()))
                .collect()
        };
        assert_eq!(
            summary(&mut source),
            [(80, vec![0, 2]), (40, vec![1]), (5, vec![3])],
            "the same category stays apart when it needs a look"
        );
        let groups = source.groups();
        assert!(groups.iter().all(|group| !source.is_open(&group.key)));
        source.toggle(groups[0].key.clone());
        assert!(source.is_open(&groups[0].key));

        source.items.swap(0, 2);
        source.regroup();
        assert_eq!(summary(&mut source)[0], (80, vec![0, 2]));
        source.items.remove(1);
        assert_eq!(summary(&mut source), [(80, vec![0, 1]), (5, vec![2])]);
        assert!(source.is_open(&groups[0].key), "open groups stay open");
    }

    #[test]
    fn a_single_group_starts_open() {
        let mut source = DeleteSource {
            items: vec![item("/h/x", 1, None), item("/h/y", 1, None)],
            ..Default::default()
        };
        let groups = source.groups();
        assert!(source.is_open(&groups[0].key));
        source.toggle(groups[0].key.clone());
        source.groups();
        assert!(!source.is_open(&groups[0].key));
    }

    #[cfg(unix)]
    #[test]
    fn rows_keep_the_full_path_when_only_the_root_is_shared() {
        let base = |paths: [&str; 2]| {
            let items = paths.map(|path| item(path, 1, None));
            build(&items)[0].base.clone()
        };
        assert_eq!(base(["/var/log/x", "/home/me/y"]), PathBuf::new());
        assert_eq!(base(["/var/log/x", "/var/tmp"]), PathBuf::from("/var"));
    }

    #[cfg(unix)]
    #[test]
    fn location_names_the_shared_folder() {
        let _ui = crate::app::UI_GLOBALS_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let at = |paths: &[&str]| {
            location(
                &shared_path(paths.iter().map(Path::new)),
                paths.len(),
                Some(Path::new("/home/me")),
            )
        };
        let two = crate::i18n::count(2, "item");
        assert_eq!(at(&["/home/me/.cache/pip"]), "~/.cache/pip");
        assert_eq!(
            at(&["/home/me/a/b", "/home/me/a/bc"]),
            format!("~/a · {two}")
        );
        assert_eq!(at(&["/home/me/a", "/home/me/b"]), format!("~ · {two}"));
        assert_eq!(at(&["/var/log/x", "/var/tmp"]), format!("/var · {two}"));
        assert_eq!(at(&["/var/log", "/home/me"]), two);
    }
}
