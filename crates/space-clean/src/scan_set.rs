//! The rules one scan needs, without loading the full catalog.
//!
//! A default scan runs a couple of thousand rules out of roughly a million. Two small
//! files keep it from decoding the rest:
//!
//! * the **scan set** holds the rules selected for one set of preferences;
//! * the **scan index** holds every default-on rule plus a summary of each source file.
//!   With it, changed preferences select a new scan set after parsing only the files
//!   that can hold newly enabled rules. The app bundle ships one, so the first scan
//!   after an install or update does not parse the catalog either.
//!
//! Both are keyed by the content of the sources and by the code that reads them. A file
//! that does not match is ignored and built again from the sources.

use crate::manager::{RuleManager, RulePrefs};
use crate::rules::{
    catalog_cache_path, host_platform_name, parse_rule_file, source_fingerprint,
    source_fingerprint_uncached, write_atomic, Rule, RulePack, SourceFingerprint,
};
use anyhow::{bail, Result};
use rayon::prelude::*;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Index shipped in the root of a bundled rules directory. Not YAML, so the rule and
/// protection loaders skip it.
const BUNDLED_INDEX: &str = "_scan-index.bin";

type Target = Option<(PathBuf, blake3::Hash)>;

#[derive(Serialize, Deserialize)]
struct ScanIndex {
    /// One entry per source file, in fingerprint order.
    files: Vec<FileSummary>,
    /// Default-on rules for this platform, sorted by id.
    rules: Vec<Rule>,
}

/// What preferences can match among a file's default-off rules for this platform.
#[derive(Default, Serialize, Deserialize)]
struct FileSummary {
    categories: BTreeSet<String>,
    tags: BTreeSet<String>,
    /// Truncated hashes: a collision only means one more file is parsed.
    ids: Vec<u32>,
}

fn id_hash(id: &str) -> u32 {
    let hash = blake3::hash(id.as_bytes());
    let bytes = hash.as_bytes();
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

impl FileSummary {
    fn add(&mut self, rule: &Rule) {
        if !self.categories.contains(&rule.category) {
            self.categories.insert(rule.category.clone());
        }
        for tag in &rule.tags {
            if !self.tags.contains(tag) {
                self.tags.insert(tag.clone());
            }
        }
        self.ids.push(id_hash(&rule.id));
    }

    /// Whether `prefs` can turn on a rule of this file that is off by default. Mirrors
    /// the ways [`RulePrefs::is_enabled`] returns true; `on_ids` are the hashes of the
    /// rules forced on.
    fn may_enable(&self, prefs: &RulePrefs, on_ids: &HashSet<u32>) -> bool {
        !self.ids.is_empty()
            && (prefs.enable_all_by_default
                || !self.categories.is_disjoint(&prefs.categories_on)
                || !self.tags.is_disjoint(&prefs.tags_on)
                || (!on_ids.is_empty() && self.ids.iter().any(|id| on_ids.contains(id))))
    }
}

impl ScanIndex {
    /// Parse every source, keeping only what a scan can use. Rejects the same catalogs
    /// as [`RulePack::load_many`], without holding all rules in memory.
    fn build(fingerprint: &SourceFingerprint) -> Result<Self> {
        type Parsed = (FileSummary, Vec<Rule>, Vec<String>);
        let parsed: Vec<Result<Parsed>> = fingerprint
            .par_iter()
            .map(|entry| {
                let mut summary = FileSummary::default();
                let (mut kept, mut ids) = (Vec::new(), Vec::new());
                for rule in parse_rule_file(&entry.path)? {
                    ids.push(rule.id.clone());
                    if !rule.platform.matches_host() {
                        continue;
                    }
                    if rule.default_enabled {
                        kept.push(rule);
                    } else {
                        summary.add(&rule);
                    }
                }
                Ok((summary, kept, ids))
            })
            .collect();

        let mut seen = HashSet::new();
        let mut index = Self {
            files: Vec::with_capacity(fingerprint.len()),
            rules: Vec::new(),
        };
        for (entry, parsed) in fingerprint.iter().zip(parsed) {
            let (summary, kept, ids) = parsed?;
            for id in ids {
                if let Some(id) = seen.replace(id) {
                    bail!("{}: duplicate rule id '{id}'", entry.path.display());
                }
            }
            index.files.push(summary);
            index.rules.extend(kept);
        }
        if seen.is_empty() {
            bail!("no rules loaded from {} files", fingerprint.len());
        }
        index.rules.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(index)
    }

    /// The rules `prefs` selects, or `None` when they reach so many files that loading
    /// the catalog, which has its own cache, is the better choice.
    fn select(
        &self,
        fingerprint: &SourceFingerprint,
        prefs: &RulePrefs,
    ) -> Result<Option<Vec<Rule>>> {
        let on_ids: HashSet<u32> = prefs
            .rules
            .iter()
            .filter(|(_, on)| **on)
            .map(|(id, _)| id_hash(id))
            .collect();
        let extra: Vec<&Path> = fingerprint
            .iter()
            .zip(&self.files)
            .filter(|(_, file)| file.may_enable(prefs, &on_ids))
            .map(|(entry, _)| entry.path.as_path())
            .collect();
        if extra.len() > self.files.len() / 2 {
            return Ok(None);
        }
        let parsed: Vec<Result<Vec<Rule>>> = extra
            .par_iter()
            .map(|path| {
                let mut rules = parse_rule_file(path)?;
                rules.retain(|rule| {
                    !rule.default_enabled && rule.platform.matches_host() && prefs.is_enabled(rule)
                });
                Ok(rules)
            })
            .collect();
        let mut rules = self.rules.clone();
        for more in parsed {
            rules.extend(more?);
        }
        rules.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        let sources = Vec::new();
        Ok(Some(select_from(
            Arc::new(RulePack { rules, sources }),
            prefs,
        )))
    }
}

/// The one selection used by every path: what [`RuleManager::scan_rules`] returns.
fn select_from(pack: Arc<RulePack>, prefs: &RulePrefs) -> Vec<Rule> {
    let manager = RuleManager {
        pack,
        prefs: prefs.clone(),
    };
    manager.scan_rules(&[]).into_iter().cloned().collect()
}

/// Key of the scan set for `prefs`. Covers the catalog key (sources, parser, tags), the
/// selection code, the host platform and the preferences that decide the selection.
fn scan_set_target(fingerprint: &SourceFingerprint, prefs: &RulePrefs) -> Target {
    let (catalog, key) = catalog_cache_path(fingerprint)?;
    // Age overrides are applied while scanning and never change the selection.
    let selection = RulePrefs {
        min_age: BTreeMap::new(),
        ..prefs.clone()
    };
    let mut hash = blake3::Hasher::new();
    hash.update(b"scan-set-v2");
    hash.update(key.as_bytes());
    hash.update(include_bytes!("manager.rs"));
    hash.update(include_bytes!("scan_set.rs"));
    hash.update(host_platform_name().as_bytes());
    hash.update(&bincode::serialize(&selection).ok()?);
    // Not `.bin`: pruning superseded catalogs must leave this file alone.
    Some((catalog.with_extension("scanset"), hash.finalize()))
}

/// Key of the scan index. Paths are relative to their rules directory, so an index built
/// while packaging stays valid wherever the app is installed.
fn index_key(dirs: &[PathBuf], fingerprint: &SourceFingerprint) -> blake3::Hash {
    let roots: Vec<PathBuf> = dirs
        .iter()
        .map(|dir| dir.canonicalize().unwrap_or_else(|_| dir.clone()))
        .collect();
    let mut hash = blake3::Hasher::new();
    hash.update(b"scan-index-v1");
    for code in [
        &include_bytes!("rules.rs")[..],
        include_bytes!("tags.rs"),
        include_bytes!("scan_set.rs"),
        host_platform_name().as_bytes(),
    ] {
        hash.update(blake3::hash(code).as_bytes());
    }
    for entry in fingerprint {
        let path = roots
            .iter()
            .find_map(|root| entry.path.strip_prefix(root).ok())
            .unwrap_or(&entry.path);
        hash.update(blake3::hash(path.as_os_str().as_encoded_bytes()).as_bytes());
        hash.update(&entry.digest);
    }
    hash.finalize()
}

/// `key | checksum | payload`; anything that does not match reads as absent.
fn read_keyed<T: DeserializeOwned>(path: &Path, key: &blake3::Hash) -> Option<T> {
    use bincode::Options;
    let bytes = fs::read(path).ok()?;
    let (stored_key, bytes) = bytes.split_at_checked(32)?;
    let (checksum, payload) = bytes.split_at_checked(32)?;
    if stored_key != key.as_bytes() || blake3::hash(payload).as_bytes() != checksum {
        return None;
    }
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(payload.len() as u64)
        .reject_trailing_bytes()
        .deserialize(payload)
        .ok()
}

fn write_keyed<T: Serialize + ?Sized>(path: &Path, key: &blake3::Hash, value: &T) -> Result<()> {
    let payload = bincode::serialize(value)?;
    let mut bytes = Vec::with_capacity(payload.len() + 64);
    bytes.extend_from_slice(key.as_bytes());
    bytes.extend_from_slice(blake3::hash(&payload).as_bytes());
    bytes.extend_from_slice(&payload);
    write_atomic(path, &bytes)
}

/// [`write_keyed`] into the user cache. Names follow the list of source files, so files
/// of the same kind left by an earlier list are removed.
fn write_cached<T: Serialize + ?Sized>(path: &Path, key: &blake3::Hash, value: &T) -> Result<()> {
    write_keyed(path, key, value)?;
    let Some(entries) = path.parent().and_then(|dir| fs::read_dir(dir).ok()) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let other = entry.path();
        if other.extension() == path.extension() && other.file_name() != path.file_name() {
            let _ = fs::remove_file(other);
        }
    }
    Ok(())
}

/// Store the scan index inside `rules_dir`, for packaging. Run it on the final copy of
/// the rules and before signing. Fails if the catalog does not load.
pub fn write_bundled_scan_index(rules_dir: &Path) -> Result<PathBuf> {
    let dirs = [rules_dir.to_path_buf()];
    // Copies can keep the timestamps of other content, so read every file.
    let fingerprint = source_fingerprint_uncached(&dirs)?;
    let index = ScanIndex::build(&fingerprint)?;
    let path = rules_dir.join(BUNDLED_INDEX);
    write_keyed(&path, &index_key(&dirs, &fingerprint), &index)?;
    Ok(path)
}

/// The rules [`RuleManager::scan_rules`] selects for `prefs`, in the same order, without
/// loading the full catalog unless `prefs` reach most of it.
pub fn load_scan_set(dirs: &[PathBuf], prefs: &RulePrefs) -> Result<Vec<Rule>> {
    let fingerprint = source_fingerprint(dirs)?;
    let set = scan_set_target(&fingerprint, prefs);
    let index = catalog_cache_path(&fingerprint).map(|(path, _)| path.with_extension("scanindex"));
    load_scan_set_at(dirs, prefs, &fingerprint, set, index)
}

fn load_scan_set_at(
    dirs: &[PathBuf],
    prefs: &RulePrefs,
    fingerprint: &SourceFingerprint,
    set: Target,
    index_path: Option<PathBuf>,
) -> Result<Vec<Rule>> {
    if let Some(rules) = set.as_ref().and_then(|(path, key)| read_keyed(path, key)) {
        return Ok(rules);
    }
    let mut built = None;
    let rules = if let Some(pack) = RulePack::shared_if_loaded(fingerprint) {
        select_from(pack, prefs)
    } else if prefs.enable_all_by_default {
        // Every file is needed, so an index would only add a second parse.
        select_from(RulePack::load_many_shared(dirs)?, prefs)
    } else {
        let key = index_key(dirs, fingerprint);
        let stored = dirs
            .iter()
            .map(|dir| dir.join(BUNDLED_INDEX))
            .chain(index_path.clone())
            .find_map(|path| read_keyed::<ScanIndex>(&path, &key))
            .filter(|index| index.files.len() == fingerprint.len());
        let fresh = stored.is_none();
        let index = match stored {
            Some(index) => index,
            None => ScanIndex::build(fingerprint)?,
        };
        let rules = match index.select(fingerprint, prefs)? {
            Some(rules) => rules,
            None => select_from(RulePack::load_many_shared(dirs)?, prefs),
        };
        if fresh {
            built = index_path.map(|path| (path, key, index));
        }
        rules
    };
    // Sources edited meanwhile would be saved under the wrong key.
    if source_fingerprint(dirs)? == *fingerprint {
        if let Some((path, key, index)) = built {
            let _ = write_cached(&path, &key, &index);
        }
        if let Some((path, key)) = set {
            let _ = write_cached(&path, &key, &rules);
        }
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::SHARED_PACK_TESTS;

    fn json(rules: &[Rule]) -> serde_json::Value {
        serde_json::to_value(rules).unwrap()
    }

    fn catalog_selection(dirs: &[PathBuf], prefs: &RulePrefs) -> Vec<Rule> {
        select_from(Arc::new(RulePack::load_many(dirs).unwrap()), prefs)
    }

    fn ids(rules: &[Rule]) -> Vec<&str> {
        rules.iter().map(|rule| rule.id.as_str()).collect()
    }

    /// A default-on file and three default-off ones, so that one preference reaches a
    /// minority of the files and the index path is used.
    fn write_rules(root: &Path, name: &str) {
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(
            root.join("a.yaml"),
            format!(
                "rules:\n\
                 - {{id: on, description: d, name: {name}, category: logs, tags: [cookies], paths: [/tmp/a]}}\n\
                 - {{id: listed, description: d, name: Listed, risk: report-only, paths: [/tmp/c]}}\n"
            ),
        )
        .unwrap();
        for (file, extra) in [
            ("b", "category: caches"),
            ("nested/c", "category: temp, tags: [history]"),
            ("d", "category: other"),
        ] {
            let id = file.rsplit('/').next().unwrap();
            fs::write(
                root.join(format!("{file}.yaml")),
                format!(
                    "rules:\n\
                     - {{id: off-{id}, description: d, name: n, {extra}, default_enabled: false, paths: [/tmp/b]}}\n"
                ),
            )
            .unwrap();
        }
    }

    #[test]
    fn scan_set_matches_the_catalog_and_follows_every_input() {
        let _shared = SHARED_PACK_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("rules");
        write_rules(&root, "First");
        let dirs = [root.clone()];
        let cache = temp.path().join("x.scanset");
        let index = temp.path().join("x.scanindex");
        let stale = temp.path().join("old.scanindex");
        let catalog = temp.path().join("old.bin");
        fs::write(&stale, "old").unwrap();
        fs::write(&catalog, "kept").unwrap();
        let load = |prefs: &RulePrefs| {
            let fingerprint = source_fingerprint(&dirs).unwrap();
            let key = scan_set_target(&fingerprint, prefs).unwrap().1;
            let hit = read_keyed::<Vec<Rule>>(&cache, &key).is_some();
            let set = Some((cache.clone(), key));
            let rules =
                load_scan_set_at(&dirs, prefs, &fingerprint, set, Some(index.clone())).unwrap();
            assert_eq!(json(&rules), json(&catalog_selection(&dirs, prefs)));
            (hit, rules)
        };

        let mut prefs = RulePrefs::default();
        let (hit, rules) = load(&prefs);
        assert_eq!((hit, ids(&rules)), (false, vec!["on"]));
        assert!(load(&prefs).0, "an unchanged catalog is served from disk");
        assert!(index.is_file() && !stale.exists() && catalog.is_file());

        prefs.min_age.insert("on".into(), 9);
        assert!(load(&prefs).0, "ages do not change the selection");
        prefs.rules.insert("off-b".into(), true);
        let (hit, rules) = load(&prefs);
        assert_eq!((hit, ids(&rules)), (false, vec!["off-b", "on"]));
        prefs.tags_off.insert("cookies".into());
        assert_eq!(ids(&load(&prefs).1), ["off-b"]);
        prefs.include_report_only = true;
        assert_eq!(ids(&load(&prefs).1), ["listed", "off-b"]);

        prefs = Default::default();
        load(&prefs);
        write_rules(&root, "Second one");
        let (hit, rules) = load(&prefs);
        assert_eq!((hit, rules[0].name.as_str()), (false, "Second one"));

        for path in [&cache, &index] {
            let mut bytes = fs::read(path).unwrap();
            *bytes.last_mut().unwrap() ^= 1;
            fs::write(path, bytes).unwrap();
        }
        assert!(!load(&prefs).0, "damaged files are rebuilt");
        assert!(load(&prefs).0);

        let everything = RulePrefs {
            enable_all_by_default: true,
            ..Default::default()
        };
        assert_eq!(ids(&load(&everything).1), ["off-b", "off-c", "off-d", "on"]);

        fs::write(
            root.join("e.yaml"),
            "rules:\n- {id: on, description: d, name: n, paths: [/tmp/e]}\n",
        )
        .unwrap();
        let error = load_scan_set(&dirs, &prefs).unwrap_err().to_string();
        assert!(error.contains("duplicate rule id 'on'"), "{error}");
        fs::write(root.join("e.yaml"), "rules: [invalid").unwrap();
        assert!(load_scan_set(&dirs, &prefs).is_err());
    }

    #[test]
    fn index_selection_equals_the_catalog_for_every_preference() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        write_rules(&root, "First");
        let dirs = [root];
        let fingerprint = source_fingerprint_uncached(&dirs).unwrap();
        let index = ScanIndex::build(&fingerprint).unwrap();
        type Change = fn(&mut RulePrefs);
        let cases: [(Change, &[&str]); 7] = [
            (|_| {}, &["on"]),
            (
                |p| {
                    p.rules.insert("off-c".into(), true);
                },
                &["off-c", "on"],
            ),
            (
                |p| {
                    p.rules.insert("off-c".into(), false);
                },
                &["on"],
            ),
            (
                |p| {
                    p.rules.insert("on".into(), false);
                },
                &[],
            ),
            (
                |p| {
                    p.categories_on.insert("caches".into());
                },
                &["off-b", "on"],
            ),
            (
                |p| {
                    p.tags_on.insert("history".into());
                },
                &["off-c", "on"],
            ),
            (
                |p| {
                    p.categories_on.insert("temp".into());
                    p.tags_off.insert("history".into());
                },
                &["on"],
            ),
        ];
        for (number, (change, expected)) in cases.into_iter().enumerate() {
            let mut prefs = RulePrefs::default();
            change(&mut prefs);
            let selected = index.select(&fingerprint, &prefs).unwrap().unwrap();
            assert_eq!(ids(&selected), expected, "case {number}");
            assert_eq!(json(&selected), json(&catalog_selection(&dirs, &prefs)));
        }
        let everything = RulePrefs {
            enable_all_by_default: true,
            ..Default::default()
        };
        assert!(index.select(&fingerprint, &everything).unwrap().is_none());
    }

    #[test]
    fn bundled_index_survives_moving_the_rules_but_not_editing_them() {
        let temp = tempfile::tempdir().unwrap();
        let built = temp.path().join("dist/rules");
        write_rules(&built, "First");
        write_bundled_scan_index(&built).unwrap();
        let installed = temp.path().join("Applications/rules");
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::rename(&built, &installed).unwrap();

        let dirs = [installed.clone()];
        let read = || {
            let key = index_key(&dirs, &source_fingerprint_uncached(&dirs).unwrap());
            read_keyed::<ScanIndex>(&installed.join(BUNDLED_INDEX), &key)
        };
        assert_eq!(ids(&read().unwrap().rules), ["listed", "on"]);
        write_rules(&installed, "Other");
        assert!(read().is_none(), "edited rules must not use the old index");
        write_rules(&installed, "First");
        assert!(read().is_some());
        fs::rename(installed.join("d.yaml"), installed.join("z.yaml")).unwrap();
        assert!(read().is_none(), "renamed files must not use the old index");
    }

    /// The real catalog, with the preferences the app always applies.
    #[test]
    fn index_selection_equals_the_real_catalog() {
        let dirs = crate::default_rules_dirs();
        let fingerprint = source_fingerprint(&dirs).unwrap();
        let index = ScanIndex::build(&fingerprint).unwrap();
        let pack = Arc::new(RulePack::load_many(&dirs).unwrap());
        let off = |rule: &&Rule| !rule.default_enabled && rule.platform.matches_host();
        let first = pack.rules.iter().find(off).unwrap().id.clone();
        let last = pack.rules.iter().rev().find(off).unwrap().id.clone();
        let mut private = RulePrefs::default();
        private
            .tags_off
            .extend(["cookies".into(), "history".into()]);
        let mut open = RulePrefs::default();
        open.tags_on.extend(["cookies".into(), "history".into()]);
        open.rules.extend([(first, true), (last, true)]);
        for prefs in [RulePrefs::default(), private, open] {
            let selected = index.select(&fingerprint, &prefs).unwrap().unwrap();
            assert!(!selected.is_empty());
            assert_eq!(
                json(&selected),
                json(&select_from(Arc::clone(&pack), &prefs))
            );
        }
    }
}
