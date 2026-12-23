//! What the app needs from the rules, without loading the full catalog.
//!
//! A default scan runs a couple of thousand rules out of more than a million, and the
//! Rules window shows the third that applies to this platform. Three files keep them
//! from decoding the rest:
//!
//! * the **scan set** holds the rules selected for one set of preferences;
//! * the **scan index** holds every default-on rule plus a summary of each source file.
//!   With it, changed preferences select a new scan set after parsing only the files
//!   that can hold newly enabled rules. The app bundle ships one, so the first scan
//!   after an install or update does not parse the catalog either;
//! * the **host catalog** holds every rule for this platform, compressed per source file
//!   so that it decodes in parallel. It ships next to the index.
//!
//! All are keyed by the content of the sources and by the code that reads them. A file
//! that does not match is ignored and built again from the sources.

use crate::manager::{RuleManager, RulePrefs};
use crate::rules::{
    catalog_cache_path, host_platform_name, parse_rule_file, prune_stale_catalog_caches,
    source_fingerprint, source_fingerprint_uncached, write_atomic, BorrowedRule, Rule, RulePack,
    SourceFingerprint,
};
use crate::tags::TagInterner;
use anyhow::{bail, Context, Result};
use rayon::prelude::*;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

/// Index shipped in the root of a bundled rules directory. Not YAML, so the rule and
/// protection loaders skip it.
const BUNDLED_INDEX: &str = "_scan-index.bin";
const BUNDLED_CATALOG: &str = "_host-catalog.bin";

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

/// One zstd frame per source file: its rules for this platform, in file order.
#[derive(Serialize)]
struct HostCatalog {
    files: Vec<Vec<u8>>,
}

/// The same bytes without copying the frames.
#[derive(Deserialize)]
struct BorrowedHostCatalog<'a> {
    #[serde(borrow)]
    files: Vec<&'a [u8]>,
}

/// Fast to build and within a few percent of the best size: the files are repetitive.
const COMPRESSION_LEVEL: i32 = 3;

fn compress_rules(rules: &[Rule]) -> Result<Vec<u8>> {
    let bytes = bincode::serialize(rules)?;
    Ok(zstd::bulk::Compressor::new(COMPRESSION_LEVEL)?.compress(&bytes)?)
}

impl BorrowedHostCatalog<'_> {
    /// `None` if any part is damaged.
    fn into_pack(self) -> Option<RulePack> {
        let files: Vec<Option<Vec<Rule>>> = self
            .files
            .into_par_iter()
            .map(|frame| {
                let bytes = zstd::stream::decode_all(frame).ok()?;
                let rules: Vec<BorrowedRule> = bincode::deserialize(&bytes).ok()?;
                let mut interner = TagInterner::default();
                Some(
                    rules
                        .into_iter()
                        .map(|r| r.into_rule(&mut interner))
                        .collect(),
                )
            })
            .collect();
        let mut rules = Vec::new();
        for file in files {
            rules.extend(file?);
        }
        rules.par_sort_unstable_by(|a, b| a.id.cmp(&b.id));
        let sources = Vec::new();
        Some(RulePack { rules, sources })
    }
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
    /// Parse every source into the index and the host catalog. Rejects the same catalogs
    /// as [`RulePack::load_many`], without holding all rules in memory.
    fn build(fingerprint: &SourceFingerprint) -> Result<(Self, HostCatalog)> {
        type Parsed = (FileSummary, Vec<Rule>, Vec<String>, Vec<u8>);
        let parsed: Vec<Result<Parsed>> = fingerprint
            .par_iter()
            .map(|entry| {
                let mut summary = FileSummary::default();
                let mut rules = parse_rule_file(&entry.path)?;
                let ids = rules.iter().map(|rule| rule.id.clone()).collect();
                rules.retain(|rule| rule.platform.matches_host());
                let frame = compress_rules(&rules)?;
                let mut kept = Vec::new();
                for rule in rules {
                    if rule.default_enabled {
                        kept.push(rule);
                    } else {
                        summary.add(&rule);
                    }
                }
                Ok((summary, kept, ids, frame))
            })
            .collect();

        let mut seen = HashSet::new();
        let mut index = Self {
            files: Vec::with_capacity(fingerprint.len()),
            rules: Vec::new(),
        };
        let mut files = Vec::with_capacity(fingerprint.len());
        for (entry, parsed) in fingerprint.iter().zip(parsed) {
            let (summary, kept, ids, frame) = parsed?;
            files.push(frame);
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
        Ok((index, HostCatalog { files }))
    }

    /// The rules `prefs` selects, or `None` when they reach so many files that decoding
    /// the host catalog is the better choice.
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

/// Key of the scan set for `prefs`: the sources, the selection code and the preferences
/// that decide the selection.
fn scan_set_key(sources: &blake3::Hash, prefs: &RulePrefs) -> Option<blake3::Hash> {
    // Age overrides are applied while scanning and never change the selection.
    let selection = RulePrefs {
        min_age: BTreeMap::new(),
        ..prefs.clone()
    };
    let mut hash = blake3::Hasher::new();
    hash.update(b"scan-set-v3");
    hash.update(sources.as_bytes());
    hash.update(include_bytes!("manager.rs"));
    hash.update(&bincode::serialize(&selection).ok()?);
    Some(hash.finalize())
}

/// Key of the scan index and the host catalog. Paths are relative to their rules directory, so an index built
/// while packaging stays valid wherever the app is installed.
fn index_key(dirs: &[PathBuf], fingerprint: &SourceFingerprint) -> blake3::Hash {
    let roots: Vec<PathBuf> = dirs
        .iter()
        .map(|dir| dir.canonicalize().unwrap_or_else(|_| dir.clone()))
        .collect();
    let mut hash = blake3::Hasher::new();
    hash.update(b"scan-index-v2");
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
    decode_keyed(&fs::read(path).ok()?, key)
}

fn decode_keyed<'a, T: Deserialize<'a>>(bytes: &'a [u8], key: &blake3::Hash) -> Option<T> {
    use bincode::Options;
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

/// Store the scan index and host catalog inside `rules_dir`, for packaging. Run it on the final copy of
/// the rules and before signing. Fails if the catalog does not load.
pub fn write_bundled_catalog(rules_dir: &Path) -> Result<()> {
    let dirs = [rules_dir.to_path_buf()];
    // Copies can keep the timestamps of other content, so read every file.
    let fingerprint = source_fingerprint_uncached(&dirs)?;
    let (index, catalog) = ScanIndex::build(&fingerprint)?;
    let key = index_key(&dirs, &fingerprint);
    write_keyed(&rules_dir.join(BUNDLED_INDEX), &key, &index)?;
    write_keyed(&rules_dir.join(BUNDLED_CATALOG), &key, &catalog)
}

/// The rules [`RuleManager::scan_rules`] selects for `prefs`, in the same order, without
/// loading the full catalog.
pub fn load_scan_set(dirs: &[PathBuf], prefs: &RulePrefs) -> Result<Vec<Rule>> {
    Sources::new(dirs, cache_base)?.scan_set(prefs)
}

/// Every rule for this platform, sorted by id. Repeated calls share one pack while it is
/// in use and the sources have not changed.
pub(crate) fn load_host_catalog(dirs: &[PathBuf]) -> Result<Arc<RulePack>> {
    Sources::new(dirs, cache_base)?.host_catalog()
}

fn cache_base(fingerprint: &SourceFingerprint) -> Option<PathBuf> {
    catalog_cache_path(fingerprint).map(|(path, _)| path)
}

/// Weak, so that closing its last user frees the pack.
static HOST_PACK: Mutex<Option<(blake3::Hash, Weak<RulePack>)>> = Mutex::new(None);

/// Held while parsing the sources, so a scan and the Rules window do it once.
static BUILD: Mutex<()> = Mutex::new(());

/// The rule files as they are now, and where their derived files are cached.
struct Sources<'a> {
    dirs: &'a [PathBuf],
    fingerprint: SourceFingerprint,
    key: blake3::Hash,
    /// Cache file name without its extension; `None` without a cache directory.
    cache: Option<PathBuf>,
}

impl<'a> Sources<'a> {
    fn new(
        dirs: &'a [PathBuf],
        cache: impl Fn(&SourceFingerprint) -> Option<PathBuf>,
    ) -> Result<Self> {
        let fingerprint = source_fingerprint(dirs)?;
        Ok(Self {
            dirs,
            key: index_key(dirs, &fingerprint),
            cache: cache(&fingerprint),
            fingerprint,
        })
    }

    /// Files edited since [`Self::new`] would be saved under the wrong key.
    fn unchanged(&self) -> bool {
        source_fingerprint(self.dirs).is_ok_and(|now| now == self.fingerprint)
    }

    fn cached(&self, extension: &str) -> Option<PathBuf> {
        Some(self.cache.as_ref()?.with_extension(extension))
    }

    fn candidates(&self, bundled: &str, extension: &str) -> impl Iterator<Item = PathBuf> {
        let bundled: Vec<_> = self.dirs.iter().map(|dir| dir.join(bundled)).collect();
        bundled.into_iter().chain(self.cached(extension))
    }

    fn read_index(&self) -> Option<ScanIndex> {
        self.candidates(BUNDLED_INDEX, "scanindex")
            .find_map(|path| read_keyed::<ScanIndex>(&path, &self.key))
            .filter(|index| index.files.len() == self.fingerprint.len())
    }

    fn read_catalog(&self) -> Option<RulePack> {
        self.candidates(BUNDLED_CATALOG, "hostcatalog")
            .find_map(|path| {
                let bytes = fs::read(path).ok()?;
                decode_keyed::<BorrowedHostCatalog>(&bytes, &self.key)?.into_pack()
            })
    }

    /// Parse the sources and cache what they produce.
    fn build(&self) -> Result<(ScanIndex, HostCatalog)> {
        let (index, catalog) = ScanIndex::build(&self.fingerprint)?;
        if self.unchanged() {
            if let Some(path) = self.cached("scanindex") {
                let _ = write_cached(&path, &self.key, &index);
            }
            if let Some(path) = self.cached("hostcatalog") {
                let _ = write_cached(&path, &self.key, &catalog);
            }
        }
        Ok((index, catalog))
    }

    fn index(&self) -> Result<ScanIndex> {
        if let Some(index) = self.read_index() {
            return Ok(index);
        }
        let _build = BUILD.lock().unwrap_or_else(|p| p.into_inner());
        match self.read_index() {
            Some(index) => Ok(index),
            None => Ok(self.build()?.0),
        }
    }

    fn loaded_catalog(&self) -> Option<Arc<RulePack>> {
        let slot = HOST_PACK.lock().unwrap_or_else(|p| p.into_inner());
        let (key, pack) = slot.as_ref()?;
        (*key == self.key).then(|| pack.upgrade()).flatten()
    }

    fn host_catalog(&self) -> Result<Arc<RulePack>> {
        if let Some(pack) = self.loaded_catalog() {
            return Ok(pack);
        }
        let _build = BUILD.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(pack) = self.loaded_catalog() {
            return Ok(pack);
        }
        let pack = match self.read_catalog() {
            Some(pack) => pack,
            None => {
                let (_, catalog) = self.build()?;
                let files = catalog.files.iter().map(Vec::as_slice).collect();
                BorrowedHostCatalog { files }
                    .into_pack()
                    .context("decode the catalog that was just built")?
            }
        };
        let pack = Arc::new(pack);
        let _ = pack.index();
        if self.unchanged() {
            *HOST_PACK.lock().unwrap_or_else(|p| p.into_inner()) =
                Some((self.key, Arc::downgrade(&pack)));
        }
        Ok(pack)
    }

    fn scan_set(&self, prefs: &RulePrefs) -> Result<Vec<Rule>> {
        let key = scan_set_key(&self.key, prefs);
        let path = self.cached("scanset");
        if let Some(rules) = path.as_ref().and_then(|path| read_keyed(path, &key?)) {
            return Ok(rules);
        }
        let rules = if let Some(pack) = self.loaded_catalog() {
            select_from(pack, prefs)
        } else if prefs.enable_all_by_default {
            select_from(self.host_catalog()?, prefs)
        } else {
            match self.index()?.select(&self.fingerprint, prefs)? {
                Some(rules) => rules,
                None => select_from(self.host_catalog()?, prefs),
            }
        };
        if let Some((path, key)) = path.zip(key).filter(|_| self.unchanged()) {
            let new_sources = !path.exists();
            let _ = write_cached(&path, &key, &rules);
            prune_stale_catalog_caches(&path.with_extension("bin"), &self.fingerprint, new_sources);
        }
        Ok(rules)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let sources = Sources::new(&dirs, |_| Some(temp.path().join("x"))).unwrap();
            let key = scan_set_key(&sources.key, prefs).unwrap();
            let hit = read_keyed::<Vec<Rule>>(&cache, &key).is_some();
            let rules = sources.scan_set(prefs).unwrap();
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
        let index = ScanIndex::build(&fingerprint).unwrap().0;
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
        write_bundled_catalog(&built).unwrap();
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

    #[test]
    fn scans_drop_outdated_full_catalogs_but_keep_other_directories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("rules");
        write_rules(&root, "First");
        let dirs = [root];
        let (own, other) = (temp.path().join("x.bin"), temp.path().join("cli.bin"));
        let scan = |prefs: &RulePrefs| {
            let sources = Sources::new(&dirs, |_| Some(temp.path().join("x"))).unwrap();
            sources.scan_set(prefs).unwrap();
            catalog_cache_path(&sources.fingerprint).unwrap().1
        };
        let big = vec![0; 2 << 20];
        fs::write(&other, &big).unwrap();
        let mut prefs = RulePrefs::default();
        let key = scan(&prefs);
        assert!(!other.exists(), "a new list of files replaces older caches");

        fs::write(&other, &big).unwrap();
        fs::write(&own, &big).unwrap();
        prefs.tags_off.insert("cookies".into());
        scan(&prefs);
        assert!(!own.exists(), "outdated for these sources");
        assert!(other.exists(), "belongs to another rules directory");

        fs::write(&own, [key.as_bytes(), &big[..]].concat()).unwrap();
        prefs.tags_off.clear();
        scan(&prefs);
        assert!(own.exists(), "still valid for the CLI");
    }

    fn host_rules(pack: &RulePack) -> Vec<&Rule> {
        let host = |rule: &&Rule| rule.platform.matches_host();
        pack.rules.iter().filter(host).collect()
    }

    /// Hash instead of JSON: the real catalog has half a million rules per platform.
    fn digest(rules: &[&Rule]) -> blake3::Hash {
        let mut hasher = blake3::Hasher::new();
        bincode::serialize_into(&mut hasher, rules).unwrap();
        hasher.finalize()
    }

    #[test]
    fn host_catalog_is_shared_cached_and_rebuilt_when_damaged() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("rules");
        write_rules(&root, "First");
        let other = if cfg!(windows) { "linux" } else { "windows" };
        fs::write(
            root.join("other.yaml"),
            format!("rules:\n- {{id: other, description: d, name: n, platform: {other}, paths: [/x]}}\n"),
        )
        .unwrap();
        let dirs = [root.clone()];
        let sources = || Sources::new(&dirs, |_| Some(temp.path().join("x"))).unwrap();
        let expected = || {
            let pack = RulePack::load_many(&dirs).unwrap();
            digest(&host_rules(&pack))
        };
        let all = |pack: &RulePack| digest(&pack.rules.iter().collect::<Vec<_>>());

        let first = sources().host_catalog().unwrap();
        assert_eq!(first.rules.len(), 5, "the other platform is left out");
        assert_eq!(all(&first), expected());
        assert!(Arc::ptr_eq(&first, &sources().host_catalog().unwrap()));
        drop(first);
        assert!(
            sources().loaded_catalog().is_none(),
            "unused packs are freed"
        );
        assert_eq!(all(&sources().read_catalog().unwrap()), expected());

        let file = temp.path().join("x.hostcatalog");
        let mut bytes = fs::read(&file).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&file, bytes).unwrap();
        assert!(sources().read_catalog().is_none());
        assert_eq!(all(&sources().host_catalog().unwrap()), expected());
        assert!(sources().read_catalog().is_some());

        write_rules(&root, "Second");
        assert_eq!(all(&sources().host_catalog().unwrap()), expected());

        write_bundled_catalog(&root).unwrap();
        fs::remove_file(&file).unwrap();
        assert_eq!(all(&sources().read_catalog().unwrap()), expected());
    }

    /// The real catalog, with the preferences the app always applies.
    #[test]
    fn index_selection_equals_the_real_catalog() {
        let dirs = crate::default_rules_dirs();
        let fingerprint = source_fingerprint(&dirs).unwrap();
        let (index, catalog) = ScanIndex::build(&fingerprint).unwrap();
        let files = catalog.files.iter().map(Vec::as_slice).collect();
        let host = BorrowedHostCatalog { files }.into_pack().unwrap();
        let pack = Arc::new(RulePack::load_many(&dirs).unwrap());
        assert_eq!(
            digest(&host.rules.iter().collect::<Vec<_>>()),
            digest(&host_rules(&pack))
        );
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
