//! Rule tags: explicit YAML tags + inferred labels for filtering / bulk prefs.

use crate::rules::{Platform, Risk, Rule};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock};

/// Normalize a tag to kebab-case lowercase.
pub fn normalize_tag(raw: &str) -> String {
    let s = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    s.split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// An immutable tag list. Rules made from the same template carry the same tags, so
/// loaders share one allocation between them; the full catalog repeats 22M tags.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TagList(Arc<[String]>);

impl std::ops::Deref for TagList {
    type Target = [String];
    fn deref(&self) -> &[String] {
        &self.0
    }
}

impl std::fmt::Debug for TagList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<Vec<String>> for TagList {
    fn from(tags: Vec<String>) -> Self {
        Self(tags.into())
    }
}

impl<'a> IntoIterator for &'a TagList {
    type Item = &'a String;
    type IntoIter = std::slice::Iter<'a, String>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl Serialize for TagList {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TagList {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<String>::deserialize(deserializer).map(Self::from)
    }
}

/// Reuses equal [`TagList`]s while decoding.
#[derive(Default)]
pub(crate) struct TagInterner<'a>(HashMap<Vec<&'a str>, TagList>);

impl<'a> TagInterner<'a> {
    pub(crate) fn list(&mut self, tags: Vec<&'a str>) -> TagList {
        if let Some(list) = self.0.get(&tags) {
            return list.clone();
        }
        let list = TagList(tags.iter().map(|tag| (*tag).to_owned()).collect());
        self.0.insert(tags, list.clone());
        list
    }
}

/// Tags written in YAML, normalized: everything in `tags` that was not inferred.
pub fn explicit_tags(rule: &Rule) -> Vec<String> {
    let inferred: HashSet<&str> = rule.inferred_tags.iter().map(String::as_str).collect();
    rule.tags
        .iter()
        .map(|t| normalize_tag(t))
        .filter(|t| !t.is_empty() && !inferred.contains(t.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Merge explicit + inferred tags (sorted, unique).
pub fn effective_tags(rule: &Rule) -> Vec<String> {
    let mut set: BTreeSet<String> = explicit_tags(rule).into_iter().collect();
    set.extend(infer_tags(rule));
    set.into_iter().collect()
}

/// Tokens borrow from a single ASCII-lowercased buffer, including across fields.
fn tokens(text: &str) -> impl Iterator<Item = &str> + Clone {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
}

fn same_token(a: &str, b: &str) -> bool {
    a == b
        || a.strip_suffix('s').is_some_and(|stem| stem == b)
        || b.strip_suffix('s').is_some_and(|stem| stem == a)
}

struct Keyword {
    tail: Vec<&'static str>,
    tag: &'static str,
}

const KEYWORDS: &[(&str, &str)] = &[
    ("browser", "browser"),
    ("chrome", "chrome"),
    ("chromium", "chrome"),
    ("firefox", "firefox"),
    ("safari", "safari"),
    ("edge", "edge"),
    ("brave", "brave"),
    ("opera", "opera"),
    ("electron", "electron"),
    ("discord", "discord"),
    ("slack", "slack"),
    ("spotify", "spotify"),
    ("steam", "steam"),
    ("docker", "docker"),
    ("podman", "containers"),
    ("npm", "npm"),
    ("yarn", "yarn"),
    ("pnpm", "pnpm"),
    ("pip", "python"),
    ("python", "python"),
    ("cargo", "rust"),
    ("rustup", "rust"),
    ("gradle", "java"),
    ("maven", "java"),
    ("nuget", "dotnet"),
    ("node_modules", "nodejs"),
    ("vscode", "editor"),
    ("cursor", "editor"),
    ("jetbrains", "ide"),
    ("xcode", "xcode"),
    ("android", "android"),
    ("huggingface", "ml"),
    ("torch", "ml"),
    ("ollama", "ml"),
    ("tensorflow", "ml"),
    ("game", "gaming"),
    ("shader", "shader"),
    ("temp", "temp"),
    ("tmp", "temp"),
    ("tmpdir", "temp"),
    ("log", "logs"),
    ("cache", "cache"),
    ("trash", "trash"),
    ("homebrew", "homebrew"),
    ("apt", "distro"),
    ("pacman", "distro"),
    ("dnf", "distro"),
    ("flatpak", "flatpak"),
    ("snap", "snap"),
    ("winget", "winget"),
    ("chocolatey", "chocolatey"),
    ("telegram", "messenger"),
    ("whatsapp", "messenger"),
    ("zoom", "meetings"),
    ("teams", "meetings"),
    ("adobe", "adobe"),
    ("nvidia", "gpu"),
    ("amd", "gpu"),
    ("project", "project"),
    ("deriveddata", "xcode"),
    ("cocoapods", "ios"),
    ("cookie", "cookies"),
    ("cookies", "cookies"),
    ("places.sqlite", "history"),
    ("browsing-history", "history"),
    ("typed url", "history"),
];

/// Index the constant vocabulary once. Only a matching first word needs a
/// lookahead for phrases such as `typed url` and `node_modules`.
static BY_FIRST_WORD: LazyLock<HashMap<String, Vec<Keyword>>> = LazyLock::new(|| {
    let mut table = HashMap::<String, Vec<Keyword>>::new();
    for &(needle, tag) in KEYWORDS {
        let mut words = tokens(needle);
        let first = words.next().expect("keyword must contain a word");
        // Same plain plural rule as same_token, in both directions.
        let plural = format!("{first}s");
        let forms = [Some(first), Some(plural.as_str()), first.strip_suffix('s')];
        for form in forms.into_iter().flatten() {
            table.entry(form.to_owned()).or_default().push(Keyword {
                tail: words.clone().collect(),
                tag,
            });
        }
    }
    table
});

/// Infer tags from id / category / paths / risk / platform.
pub fn infer_tags(rule: &Rule) -> Vec<String> {
    let mut set = BTreeSet::new();
    let mut text = format!(
        "{}\n{}\n{}\n{}",
        rule.id, rule.name, rule.category, rule.description
    );
    let path_start = text.len();
    for path in &rule.paths {
        text.push('\n');
        text.push_str(path);
    }
    text.make_ascii_lowercase();
    let id = &text[..rule.id.len()];
    let paths = &text[path_start..];

    // Category as tag
    let cat_tag = normalize_tag(&rule.category);
    if !cat_tag.is_empty() {
        set.insert(cat_tag);
    }

    // Platform
    match rule.platform {
        Platform::Macos => {
            set.insert("macos".into());
        }
        Platform::Linux => {
            set.insert("linux".into());
        }
        Platform::Windows => {
            set.insert("windows".into());
        }
        Platform::Any => {
            set.insert("cross-platform".into());
        }
    }

    if rule.is_report_only() {
        set.insert("report".into());
    }
    match rule.risk {
        Risk::Low => set.insert("risk-low".into()),
        Risk::Medium => set.insert("risk-medium".into()),
        Risk::High => set.insert("risk-high".into()),
        Risk::ReportOnly => set.insert("risk-report".into()),
    };
    set.insert(format!(
        "danger-{}",
        rule.risk.danger_label().replace(' ', "-")
    ));
    set.insert(format!("kind-{}", rule.kind.as_str()));
    set.insert(rule.kind.as_str().into());

    if rule.default_enabled {
        set.insert("default-on".into());
    } else {
        set.insert("default-off".into());
    }

    if id.starts_with("x10k-") || id.starts_with("gen-") {
        set.insert("generated".into());
    } else {
        set.insert("curated".into());
    }

    let mut words = tokens(&text);
    while let Some(first) = words.next() {
        let Some(candidates) = BY_FIRST_WORD.get(first) else {
            continue;
        };
        for keyword in candidates {
            let mut rest = words.clone();
            if !set.contains(keyword.tag)
                && keyword
                    .tail
                    .iter()
                    .all(|word| rest.next().is_some_and(|next| same_token(next, word)))
            {
                set.insert(keyword.tag.into());
            }
        }
    }

    // Path-shape tags
    if paths.contains("library/") {
        set.insert("library".into());
    }
    if paths.contains("%appdata%") || paths.contains("%localappdata%") {
        set.insert("appdata".into());
    }
    if paths.contains(".config/") || paths.contains("$xdg_") {
        set.insert("xdg".into());
    }
    if paths.contains("node_modules") || text.contains("**/") {
        set.insert("project".into());
    }

    set.into_iter().collect()
}

/// Fill `rule.inferred_tags` and merge them into `rule.tags` (idempotent:
/// re-running on an enriched rule re-infers from the explicit tags only).
pub fn enrich_rule_tags(rule: &mut Rule) {
    let explicit = explicit_tags(rule);
    let inferred = infer_tags(rule);
    let mut effective: BTreeSet<String> = explicit.into_iter().collect();
    effective.extend(inferred.iter().cloned());
    rule.inferred_tags = inferred.into();
    rule.tags = effective.into_iter().collect::<Vec<_>>().into();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{DeleteMode, JunkKind, Platform, Risk};

    fn sample() -> Rule {
        Rule {
            id: "app-discord-cache-macos".into(),
            name: "Discord cache".into(),
            description: "Electron Discord".into(),
            category: "app-cache".into(),
            platform: Platform::Macos,
            risk: Risk::Low,
            kind: JunkKind::Cache,
            default_enabled: false,
            min_age_days: 7,
            paths: vec!["$HOME/Library/Application Support/discord/Cache".into()],
            include_globs: vec![],
            exclude_globs: vec![],
            required_ancestor_globs: vec![],
            match_directories: false,
            max_depth: 6,
            delete_mode: DeleteMode::Contents,
            report_only: false,
            tags: TagList::default(),
            inferred_tags: TagList::default(),
        }
    }

    #[test]
    fn infers_browserish_app_tags() {
        let tags = infer_tags(&sample());
        assert!(tags.iter().any(|t| t == "macos"));
        assert!(tags.iter().any(|t| t == "discord"));
        assert!(tags.iter().any(|t| t == "app-cache"));
        assert!(tags.iter().any(|t| t == "curated"));
        assert!(tags.iter().any(|t| t == "kind-cache"));
        assert!(tags.iter().any(|t| t == "danger-safe"));
        assert!(tags.iter().any(|t| t == "electron"));
    }

    #[test]
    fn keywords_match_whole_words_and_plain_plurals_across_fields() {
        let mut rule = sample();
        rule.id = "gen-neutral".into();
        rule.category = "archives".into();
        rule.name = "neutral".into();
        rule.kind = JunkKind::Other;
        rule.paths.clear();
        for &(needle, expected) in KEYWORDS {
            let words: Vec<_> = needle
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect();
            for value in [
                needle.to_uppercase(),
                words
                    .iter()
                    .map(|s| format!("{s}s"))
                    .collect::<Vec<_>>()
                    .join(" / "),
                words
                    .iter()
                    .map(|s| s.strip_suffix('s').unwrap_or(s))
                    .collect::<Vec<_>>()
                    .join("-"),
            ] {
                rule.description = value.clone();
                let tags = infer_tags(&rule);
                assert!(tags.iter().any(|t| t == expected), "{value:?} -> {tags:?}");
            }
            rule.description = format!("pre{needle}post");
            let tags = infer_tags(&rule);
            assert!(
                !tags.iter().any(|t| t == expected),
                "{} -> {tags:?}",
                rule.description
            );
        }
        rule.description = "typed".into();
        rule.paths = vec!["URLs".into()];
        assert!(infer_tags(&rule).iter().any(|t| t == "history"));
        rule.paths = vec!["other URLs".into()];
        assert!(!infer_tags(&rule).iter().any(|t| t == "history"));
    }

    #[test]
    fn keyword_tags_match_whole_tokens_only() {
        let mut rule = sample();
        rule.id = "knowledge-base-amdgpu-cursorless".into();
        rule.name = "Knowledge".into();
        rule.description = "Hedge fund notes".into();
        rule.paths = vec!["$HOME/.local/share/knowledgebase".into()];
        let tags = infer_tags(&rule);
        assert!(!tags.iter().any(|t| t == "edge"), "{tags:?}");
        assert!(!tags.iter().any(|t| t == "gpu"), "{tags:?}");
        assert!(!tags.iter().any(|t| t == "editor"), "{tags:?}");
        rule.description = "Microsoft Edge profile; AMD shader cache; places.sqlite".into();
        let tags = infer_tags(&rule);
        assert!(tags.iter().any(|t| t == "edge"));
        assert!(tags.iter().any(|t| t == "gpu"));
        assert!(tags.iter().any(|t| t == "history"));
        assert!(tags.iter().any(|t| t == "shader"));
        rule.description = "Cookies".into();
        assert!(infer_tags(&rule).iter().any(|t| t == "cookies"));
    }

    #[test]
    fn enrichment_keeps_inferred_tags_separate_and_is_idempotent() {
        let mut rule = sample();
        rule.tags = vec!["Custom Tag".into(), "discord".into()].into();
        enrich_rule_tags(&mut rule);
        assert!(rule.tags.iter().any(|t| t == "custom-tag"));
        assert!(rule.tags.iter().any(|t| t == "discord"));
        assert!(rule.inferred_tags.iter().any(|t| t == "discord"));
        assert!(!rule.inferred_tags.iter().any(|t| t == "custom-tag"));
        assert_eq!(explicit_tags(&rule), vec!["custom-tag".to_string()]);
        let once = rule.clone();
        enrich_rule_tags(&mut rule);
        assert_eq!(rule.tags, once.tags);
        assert_eq!(rule.inferred_tags, once.inferred_tags);
        // Changing the rule re-infers instead of keeping a stale inference.
        rule.platform = Platform::Linux;
        enrich_rule_tags(&mut rule);
        assert!(!rule.tags.iter().any(|t| t == "macos"));
        assert!(rule.tags.iter().any(|t| t == "linux"));
        assert_eq!(explicit_tags(&rule), vec!["custom-tag".to_string()]);
    }

    #[test]
    fn infers_logs_kind_from_category() {
        let mut rule = sample();
        rule.category = "logs".into();
        rule.kind = JunkKind::Other;
        crate::rules::enrich_rule_kind(&mut rule);
        assert_eq!(rule.kind, JunkKind::Logs);
    }
}
