//! Opt-in, bounded navigation history. Only digests of folder components are
//! persisted. Restoring a position never reads a path outside the loaded tree.
use crate::{
    settings::AppSettings,
    volumes::{self, VolumeInfo},
};
use serde::{Deserialize, Serialize};
use space_core::{NodeId, SpaceTree};

const CAP: usize = 32;
const MAX_DEPTH: usize = 128;
type Digest = [u8; 16];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    root: Digest,
    components: Vec<Digest>,
}

fn digest(bytes: &[u8]) -> Digest {
    blake3::hash(bytes).as_bytes()[..16].try_into().unwrap()
}

fn root_key(tree: &SpaceTree, volumes: &[VolumeInfo]) -> Option<Digest> {
    let volume = tree.volume_key?;
    let path = tree.root_fs_path();
    let suffix = volumes::enclosing(volumes, &path)
        // Home is a shortcut in the fast list, not a volume. Boot aliases
        // may change when the detailed enumeration replaces that list.
        .filter(|v| {
            v.mount.parent().is_some()
                && v.mount != std::path::Path::new("/System/Volumes/Data")
                && !(v.name == "Home" && v.total == 0)
        })
        .and_then(|v| path.strip_prefix(&v.mount).ok())
        .unwrap_or(&path);
    let mut hash = blake3::Hasher::new();
    hash.update(&volume);
    hash.update(suffix.as_os_str().as_encoded_bytes());
    Some(hash.finalize().as_bytes()[..16].try_into().unwrap())
}

fn component(tree: &SpaceTree, id: NodeId) -> Digest {
    digest(
        tree.raw_names
            .get(&id.0)
            .map_or_else(|| tree.node(id).name.as_bytes(), AsRef::as_ref),
    )
}

pub fn sanitize(settings: &mut AppSettings) {
    if !settings.remember_folder {
        settings.folder_history.clear();
    }
    settings
        .folder_history
        .retain(|p| !p.components.is_empty() && p.components.len() <= MAX_DEPTH);
    settings.folder_history.truncate(CAP);
}

pub fn capture(
    settings: &mut AppSettings,
    tree: &SpaceTree,
    focus: NodeId,
    volumes: &[VolumeInfo],
) {
    if !settings.remember_folder
        || !tree
            .try_node(focus)
            .is_some_and(|n| n.is_dir && !n.synthetic)
    {
        return;
    }
    let Some(root) = root_key(tree, volumes) else {
        return;
    };
    settings.folder_history.retain(|p| p.root != root);
    if focus == tree.root {
        return;
    }
    let path = tree.path_to(focus);
    if path.first() != Some(&tree.root) || path.len() > MAX_DEPTH + 1 {
        return;
    }
    let components = path
        .into_iter()
        .skip(1)
        .map(|id| component(tree, id))
        .collect();
    settings
        .folder_history
        .insert(0, Position { root, components });
    settings.folder_history.truncate(CAP);
}

pub fn restore(settings: &AppSettings, tree: &SpaceTree, volumes: &[VolumeInfo]) -> NodeId {
    if !settings.remember_folder {
        return tree.root;
    }
    let Some(root) = root_key(tree, volumes) else {
        return tree.root;
    };
    let Some(saved) = settings.folder_history.iter().find(|p| p.root == root) else {
        return tree.root;
    };
    let mut id = tree.root;
    for key in &saved.components {
        let mut found = tree.children(id).iter().copied().filter(|&child| {
            let node = tree.node(child);
            node.is_dir
                && !node.synthetic
                && !node.permission_denied
                && component(tree, child) == *key
        });
        let Some(next) = found.next() else {
            return tree.root;
        };
        if found.next().is_some() {
            return tree.root;
        }
        id = next;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restored_focus_is_bound_to_the_volume_and_root() {
        let tmp = std::env::temp_dir().join(format!("space-focus-{}", std::process::id()));
        let dir = tmp.join("unlisted-folder-name/sub");
        std::fs::create_dir_all(&dir).unwrap();
        let mut tree = space_core::scan_path(&tmp).wait().unwrap();
        let id = tree.find_path(&dir).unwrap();
        let mut settings = AppSettings::default();
        capture(&mut settings, &tree, id, &[]);
        assert!(settings.folder_history.is_empty());
        settings.remember_folder = true;
        capture(&mut settings, &tree, id, &[]);
        let serialized = serde_json::to_string(&settings).unwrap();
        assert!(!serialized.contains("unlisted-folder-name"));
        let mut settings: AppSettings = serde_json::from_str(&serialized).unwrap();
        let mount = |mount: std::path::PathBuf| VolumeInfo {
            network: false,
            external: false,
            offline: false,
            mount,
            name: "Disk".into(),
            available: 42,
            total: 100,
            apfs_consumed: None,
            snapshot_count: 0,
        };
        let mut on_disk = settings.clone();
        let mut moved = tree.clone();
        let before = std::path::PathBuf::from("/Volumes/Old");
        let after = std::path::PathBuf::from("/Volumes/New");
        moved.raw_root_bytes = None;
        moved.root_path = before.join("project").display().to_string();
        capture(&mut on_disk, &moved, id, &[mount(before)]);
        moved.root_path = after.join("project").display().to_string();
        assert_eq!(restore(&on_disk, &moved, &[mount(after.clone())]), id);
        moved.root_path = after.join("other-project").display().to_string();
        assert_eq!(restore(&on_disk, &moved, &[mount(after)]), moved.root);
        let volume = tree.volume_key.unwrap();
        assert_eq!(restore(&settings, &tree, &[]), id);
        tree.volume_key.as_mut().unwrap()[0] ^= 1;
        assert_eq!(restore(&settings, &tree, &[]), tree.root);
        capture(&mut settings, &tree, tree.node(id).parent.unwrap(), &[]);
        assert_eq!(
            restore(&settings, &tree, &[]),
            tree.node(id).parent.unwrap()
        );
        tree.volume_key = Some(volume);
        assert_eq!(restore(&settings, &tree, &[]), id);
        tree.node_mut(id).permission_denied = true;
        assert_eq!(restore(&settings, &tree, &[]), tree.root);
        std::fs::remove_dir(&dir).unwrap();
        let new_tree = space_core::scan_path(&tmp).wait().unwrap();
        assert_eq!(restore(&settings, &new_tree, &[]), new_tree.root);
        for i in 0..100 {
            tree.volume_key = Some([i; 16]);
            capture(&mut settings, &tree, id, &[]);
        }
        assert_eq!(settings.folder_history.len(), CAP);
        settings.remember_folder = false;
        sanitize(&mut settings);
        assert!(settings.folder_history.is_empty());
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
