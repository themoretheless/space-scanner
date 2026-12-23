//! Repository maintenance without interpreter dependencies.
mod distribution;
mod notary;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use space_clean::{enrich_rule_kind, enrich_rule_tags, Rule};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in walkdir::WalkDir::new(root) {
        let entry = entry?;
        let p = entry.path();
        if entry.file_type().is_file()
            && matches!(p.extension().and_then(|s| s.to_str()), Some("yaml" | "yml"))
            && !p.file_name().unwrap().to_string_lossy().starts_with('_')
        {
            paths.push(p.to_owned());
        }
    }
    paths.sort();
    Ok(paths)
}
fn read(path: &Path) -> Result<Value> {
    serde_yaml::from_str(&fs::read_to_string(path)?).with_context(|| path.display().to_string())
}
fn write(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_yaml::to_string(value)?)?;
    Ok(())
}
fn duplicates(root: &Path) -> Result<BTreeMap<String, String>> {
    let mut seen = HashMap::new();
    let mut ids = HashSet::new();
    let mut aliases = BTreeMap::new();
    for path in files(root)? {
        let doc = read(&path)?;
        for v in doc["rules"].as_array().context("missing rules array")? {
            let mut rule: Rule = serde_json::from_value(v.clone())?;
            rule.id = rule.id.trim().to_owned();
            ensure!(
                ids.insert(rule.id.clone()),
                "repeated source ID: {}",
                rule.id
            );
            rule.name = rule.name.trim().to_owned();
            rule.category = rule.category.trim().to_owned();
            enrich_rule_kind(&mut rule);
            enrich_rule_tags(&mut rule);
            for list in [
                &mut rule.paths,
                &mut rule.include_globs,
                &mut rule.exclude_globs,
                &mut rule.required_ancestor_globs,
            ] {
                list.sort();
                list.dedup();
            }
            let mut value = serde_json::to_value(&rule)?;
            for key in ["id", "name", "description"] {
                value.as_object_mut().unwrap().remove(key);
            }
            let hash = blake3::hash(&serde_json::to_vec(&value)?);
            if let Some(id) = seen.get(&hash) {
                aliases.insert(rule.id, String::clone(id));
            } else {
                seen.insert(hash, rule.id);
            }
        }
    }
    Ok(aliases)
}
fn deduplicate(root: &Path, apply: bool) -> Result<()> {
    let aliases = duplicates(root)?;
    println!("Duplicate rules: {}", aliases.len());
    if !apply {
        for (dup, canonical) in &aliases {
            eprintln!("  duplicate: {dup} == {canonical}");
        }
        ensure!(aliases.is_empty(), "duplicate rules found");
        return Ok(());
    }
    let mut edits = Vec::new();
    let mut removed = HashSet::new();
    let mut retained = HashSet::new();
    for path in files(root)? {
        let text = fs::read_to_string(&path)?;
        let mut starts = Vec::new();
        let mut offset = 0;
        for raw_line in text.split_inclusive('\n') {
            let line = raw_line.trim_start();
            if line.starts_with("- id: ") || line.starts_with("- name: ") {
                starts.push(offset);
            }
            offset += raw_line.len();
        }
        let mut output = text[..starts.first().copied().unwrap_or(text.len())].to_owned();
        let mut changed = false;
        for (i, start) in starts.iter().enumerate() {
            let block = &text[*start..starts.get(i + 1).copied().unwrap_or(text.len())];
            let scalar = block
                .lines()
                .find_map(|line| {
                    line.trim_start()
                        .trim_start_matches("- ")
                        .strip_prefix("id: ")
                })
                .context("missing ID")?;
            let id: String = serde_yaml::from_str(scalar)?;
            let id = id.trim();
            if aliases.contains_key(id) {
                ensure!(removed.insert(id.to_owned()), "repeated ID");
                changed = true;
            } else {
                retained.insert(id.to_owned());
                output.push_str(block);
            }
        }
        if changed {
            if serde_yaml::from_str::<Value>(&output)?["rules"].is_null() {
                output = output
                    .lines()
                    .map(|l| if l.trim() == "rules:" { "rules: []" } else { l })
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n";
            }
            let _: Value = serde_yaml::from_str(&output)?;
            // Validate typed rules too, before any replacement.
            let doc: Value = serde_yaml::from_str(&output)?;
            for rule in doc["rules"].as_array().context("missing rules")? {
                let _: Rule = serde_json::from_value(rule.clone())?;
            }
            edits.push((path, output));
        }
    }
    ensure!(
        removed.len() == aliases.len(),
        "unrecognized YAML layout; no files changed"
    );
    ensure!(
        aliases.values().all(|id| retained.contains(id)),
        "missing canonical rule"
    );
    let alias_path = root.join("_rule-aliases.json");
    let mut previous: BTreeMap<String, String> = if alias_path.exists() {
        serde_json::from_str(&fs::read_to_string(&alias_path)?)?
    } else {
        BTreeMap::new()
    };
    for target in previous.values_mut() {
        if let Some(new) = aliases.get(target) {
            *target = new.clone();
        }
    }
    previous.extend(aliases);
    ensure!(
        previous.values().all(|id| retained.contains(id)),
        "stale alias targets; no files changed"
    );
    for (path, output) in &edits {
        fs::write(path, output)?;
    }
    if !previous.is_empty() {
        fs::write(alias_path, serde_json::to_string_pretty(&previous)? + "\n")?;
    }
    println!("Removed {} rules from {} files", removed.len(), edits.len());
    Ok(())
}
fn classify(path: &str) -> &'static str {
    let lower = path.to_lowercase();
    if path.contains('%')
        || path.contains('\\')
        || [
            "c:/",
            "program files",
            "localappdata",
            "appdata",
            "userprofile",
            "windir",
            "programdata",
            "systemdrive",
            "$recycle",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        "windows"
    } else if [
        "Library/",
        "/Applications",
        "Photos Library",
        ".savedState",
        "HTTPStorages",
        "Containers/",
        "QuickLook",
        "CoreSimulator",
        "Xcode",
        "Mobile Documents",
        "CloudStorage",
    ]
    .iter()
    .any(|s| path.contains(s))
    {
        "macos"
    } else if path == "/tmp"
        || path.starts_with("/tmp/")
        || [
            "$XDG_",
            "/var/",
            "/usr/",
            "/etc/",
            ".linuxbrew",
            ".var/app",
            "flatpak",
        ]
        .iter()
        .any(|s| path.contains(s))
    {
        "linux"
    } else {
        "unix"
    }
}
fn split_rule(rule: &Value) -> Result<Vec<Value>> {
    if rule["platform"].as_str().unwrap_or("any") != "any" {
        return Ok(vec![rule.clone()]);
    }
    let paths = rule["paths"].as_array().context("missing paths")?;
    let mut groups = Vec::new();
    for platform in ["macos", "linux", "windows"] {
        let mut selected = Vec::new();
        for path in paths {
            let class = classify(path.as_str().context("invalid path")?);
            if (class == platform || (class == "unix" && platform != "windows"))
                && !selected.contains(path)
            {
                selected.push(path.clone());
            }
        }
        if !selected.is_empty() || (paths.is_empty() && platform != "windows") {
            groups.push((platform, selected));
        }
    }
    let multiple = groups.len() > 1;
    groups
        .into_iter()
        .map(|(platform, paths)| {
            let mut r = rule.clone();
            if multiple {
                r["id"] = json!(format!(
                    "{}-{platform}",
                    rule["id"].as_str().context("missing id")?
                ));
            }
            r["platform"] = json!(platform);
            r["paths"] = json!(paths);
            Ok(r)
        })
        .collect()
}
fn split(root: &Path) -> Result<()> {
    let mut edits = Vec::new();
    for path in files(root)? {
        let mut doc = read(&path)?;
        let rules = doc["rules"].as_array().context("missing rules")?;
        if !rules
            .iter()
            .any(|r| r["platform"].as_str().unwrap_or("any") == "any")
        {
            continue;
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for rule in rules {
            for mut r in split_rule(rule)? {
                if r["paths"].as_array().unwrap().is_empty() {
                    continue;
                }
                let base = r["id"].as_str().context("missing ID")?.to_owned();
                let mut id = base.clone();
                let mut n = 2;
                while !seen.insert(id.clone()) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                r["id"] = json!(id);
                out.push(r);
            }
        }
        doc["rules"] = json!(out);
        edits.push((path, doc));
    }
    for (path, doc) in &edits {
        write(path, doc)?;
    }
    println!("Split {} packs", edits.len());
    Ok(())
}
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(64).collect()
}
fn catalog(root: &Path, source: &Path, prefix: &str, target: usize) -> Result<()> {
    ensure!(
        target > 0 && !prefix.is_empty() && slug(prefix) == prefix,
        "invalid prefix or target"
    );
    let mut seen = HashSet::new();
    for path in files(root)? {
        let doc = read(&path)?;
        for r in doc["rules"].as_array().context("missing rules")? {
            seen.insert(r["id"].as_str().context("missing id")?.to_owned());
        }
    }
    let mut rules = Vec::new();
    let mut names = HashSet::new();
    for line in fs::read_to_string(source)?.lines() {
        let name = line.split_whitespace().next().unwrap_or("");
        if name.len() < 2
            || name.len() > 64
            || !name.starts_with(|c: char| c.is_ascii_alphabetic())
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+._-".contains(c))
        {
            continue;
        }
        let s = slug(name);
        if !names.insert(s.clone()) {
            continue;
        }
        for (short, platform, paths) in [
            (
                "mac",
                "macos",
                vec![
                    format!("$HOME/Library/Caches/{name}"),
                    format!("$HOME/Library/Logs/{name}"),
                ],
            ),
            (
                "lin",
                "linux",
                vec![
                    format!("$HOME/.cache/{name}"),
                    format!("$XDG_CACHE_HOME/{name}"),
                ],
            ),
            (
                "win",
                "windows",
                vec![
                    format!("%LOCALAPPDATA%/{name}/Cache"),
                    format!("%LOCALAPPDATA%/{name}/Logs"),
                ],
            ),
        ] {
            let id = format!("{prefix}-{short}-{s}");
            if !seen.insert(id.clone()) {
                continue;
            }
            rules.push(json!({"id":id,"name":format!("{prefix} {name} {platform} cache"),"description":format!("Catalog cache/log paths for {name}; configurations are preserved. Review matches before enabling."),"category":"caches","platform":platform,"risk":"low","default_enabled":false,"min_age_days":14,"paths":paths,"delete_mode":"contents","max_depth":6}));
            if rules.len() == target {
                break;
            }
        }
        if rules.len() == target {
            break;
        }
    }
    ensure!(
        rules.len() == target,
        "only {} rules available, need {target}; no files changed",
        rules.len()
    );
    let mut outputs = Vec::new();
    for (i, chunk) in rules.chunks(800).enumerate() {
        let path = root.join(format!("generated/{prefix}-{:02}.yaml", i + 1));
        ensure!(!path.exists(), "output exists: {}", path.display());
        outputs.push((
            path,
            json!({"pack":format!("{prefix}-{}",i+1),"rules":chunk}),
        ));
    }
    for (path, doc) in outputs {
        write(&path, &doc)?;
    }
    println!("Generated {target} rules");
    Ok(())
}
fn main() -> Result<()> {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let rules = args
        .windows(2)
        .find(|a| a[0] == "--root")
        .map(|a| PathBuf::from(&a[1]))
        .unwrap_or_else(|| repo.join("rules"));
    match cmd {
        "deduplicate" => deduplicate(&rules, args.iter().any(|a| a == "--apply")),
        "split" => split(&rules),
        "catalog" => {
            ensure!(
                args.len() >= 4,
                "catalog <names.txt> <prefix> <target> [--root rules]"
            );
            catalog(&rules, Path::new(&args[1]), &args[2], args[3].parse()?)
        }
        "target-dir" => {
            let output = std::process::Command::new("cargo")
                .args(["metadata", "--format-version", "1", "--no-deps"])
                .current_dir(&repo)
                .output()?;
            ensure!(output.status.success(), "cargo metadata failed");
            let v: Value = serde_json::from_slice(&output.stdout)?;
            println!(
                "{}",
                v["target_directory"]
                    .as_str()
                    .context("missing target directory")?
            );
            Ok(())
        }
        "protections" => protections(&rules),
        "pypi" => {
            if args.get(1).is_some_and(|arg| arg != "--root") {
                ensure!(
                    args.len() >= 5,
                    "pypi <names.txt> <source.json> <prefix> <target> [--root rules]"
                );
                pypi_batch(
                    &rules,
                    Path::new(&args[1]),
                    Path::new(&args[2]),
                    &args[3],
                    args[4].parse()?,
                )
            } else {
                pypi(&repo, &rules)
            }
        }
        "appcast" => {
            ensure!(
                args.len() == 3,
                "appcast <SpaceScanner-version-arch.dmg> <new.xml>"
            );
            distribution::appcast(Path::new(&args[1]), Path::new(&args[2]))
        }
        "cask" => {
            ensure!(
                args.len() == 3,
                "cask <SpaceScanner-version-arch.dmg> <space-scanner.rb>"
            );
            distribution::cask(Path::new(&args[1]), Path::new(&args[2]))
        }
        "dmg" => {
            ensure!(args.len() == 3, "dmg <SpaceScanner.app> <new.dmg>");
            distribution::dmg(Path::new(&args[1]), Path::new(&args[2]))
        }
        "notary-check" => {
            let inspect = match &args[1..] {
                [_] => false,
                [_, flag] if flag == "--inspect" => true,
                _ => bail!("notary-check <SpaceScanner.app> [--inspect]"),
            };
            notary::check(Path::new(&args[1]), inspect)
        }
        "run-app" => launch(&repo),
        "dist-app" => dist_app(&repo),
        "dist" => {
            let flags = &args[1..];
            let include_generated = !flags.iter().any(|a| a == "--no-generated");
            let zip = flags.iter().any(|a| a == "--zip");
            let build = !flags.iter().any(|a| a == "--no-build");
            dist(&repo, include_generated, zip, build)
        }
        "help" | "--help" => {
            println!("cargo run -p space-tools -- <command>\nCommands: deduplicate [--apply] [--root rules], split [--root rules], catalog <names.txt> <prefix> <target> [--root rules], protections [--root rules], target-dir, pypi [--root rules], run-app, dist-app, appcast <SpaceScanner-version-arch.dmg> <new.xml>, cask <SpaceScanner-version-arch.dmg> <space-scanner.rb>, dmg <SpaceScanner.app> <new.dmg>, notary-check <SpaceScanner.app> [--inspect], dist [--no-generated] [--zip] [--no-build]");
            Ok(())
        }
        _ => bail!("unknown command: {cmd}"),
    }
}
fn protection_entries(platform: &str, app: &str) -> Vec<(&'static str, String)> {
    match (platform, app) {
        ("macos", "chrome") => vec![
            ("Login Data", "$HOME/Library/Application Support/Google/Chrome/Default/Login Data".into()),
            ("Bookmarks", "$HOME/Library/Application Support/Google/Chrome/Default/Bookmarks".into()),
            ("Web Data", "$HOME/Library/Application Support/Google/Chrome/Default/Web Data".into()),
            ("Local Storage", "$HOME/Library/Application Support/Google/Chrome/Default/Local Storage".into()),
        ],
        ("windows", "chrome") => vec![
            ("Login Data", "%LOCALAPPDATA%/Google/Chrome/User Data/Default/Login Data".into()),
            ("Bookmarks", "%LOCALAPPDATA%/Google/Chrome/User Data/Default/Bookmarks".into()),
            ("Local Storage", "%LOCALAPPDATA%/Google/Chrome/User Data/Default/Local Storage".into()),
        ],
        ("linux", "chrome") => vec![
            ("Login Data", "$HOME/.config/google-chrome/Default/Login Data".into()),
            ("Bookmarks", "$HOME/.config/google-chrome/Default/Bookmarks".into()),
            ("Local Storage", "$HOME/.config/google-chrome/Default/Local Storage".into()),
        ],
        ("macos", "chromium") => vec![
            ("Login Data", "$HOME/Library/Application Support/Chromium/Default/Login Data".into()),
            ("Bookmarks", "$HOME/Library/Application Support/Chromium/Default/Bookmarks".into()),
            ("Web Data", "$HOME/Library/Application Support/Chromium/Default/Web Data".into()),
            ("Local Storage", "$HOME/Library/Application Support/Chromium/Default/Local Storage".into()),
        ],
        ("windows", "chromium") => vec![
            ("Login Data", "%LOCALAPPDATA%/Chromium/User Data/Default/Login Data".into()),
            ("Bookmarks", "%LOCALAPPDATA%/Chromium/User Data/Default/Bookmarks".into()),
            ("Local Storage", "%LOCALAPPDATA%/Chromium/User Data/Default/Local Storage".into()),
        ],
        ("linux", "chromium") => vec![
            ("Login Data", "$HOME/.config/chromium/Default/Login Data".into()),
            ("Bookmarks", "$HOME/.config/chromium/Default/Bookmarks".into()),
            ("Local Storage", "$HOME/.config/chromium/Default/Local Storage".into()),
        ],
        ("macos", "edge") => vec![
            ("Login Data", "$HOME/Library/Application Support/Microsoft Edge/Default/Login Data".into()),
            ("Bookmarks", "$HOME/Library/Application Support/Microsoft Edge/Default/Bookmarks".into()),
            ("Web Data", "$HOME/Library/Application Support/Microsoft Edge/Default/Web Data".into()),
            ("Local Storage", "$HOME/Library/Application Support/Microsoft Edge/Default/Local Storage".into()),
        ],
        ("windows", "edge") => vec![
            ("Login Data", "%LOCALAPPDATA%/Microsoft/Edge/User Data/Default/Login Data".into()),
            ("Bookmarks", "%LOCALAPPDATA%/Microsoft/Edge/User Data/Default/Bookmarks".into()),
            ("Local Storage", "%LOCALAPPDATA%/Microsoft/Edge/User Data/Default/Local Storage".into()),
        ],
        ("linux", "edge") => vec![
            ("Login Data", "$HOME/.config/microsoft-edge/Default/Login Data".into()),
            ("Bookmarks", "$HOME/.config/microsoft-edge/Default/Bookmarks".into()),
            ("Local Storage", "$HOME/.config/microsoft-edge/Default/Local Storage".into()),
        ],
        ("macos", "brave") => vec![
            ("Login Data", "$HOME/Library/Application Support/BraveSoftware/Brave-Browser/Default/Login Data".into()),
            ("Bookmarks", "$HOME/Library/Application Support/BraveSoftware/Brave-Browser/Default/Bookmarks".into()),
            ("Web Data", "$HOME/Library/Application Support/BraveSoftware/Brave-Browser/Default/Web Data".into()),
            ("Local Storage", "$HOME/Library/Application Support/BraveSoftware/Brave-Browser/Default/Local Storage".into()),
        ],
        ("windows", "brave") => vec![
            ("Login Data", "%LOCALAPPDATA%/BraveSoftware/Brave-Browser/User Data/Default/Login Data".into()),
            ("Bookmarks", "%LOCALAPPDATA%/BraveSoftware/Brave-Browser/User Data/Default/Bookmarks".into()),
            ("Local Storage", "%LOCALAPPDATA%/BraveSoftware/Brave-Browser/User Data/Default/Local Storage".into()),
        ],
        ("linux", "brave") => vec![
            ("Login Data", "$HOME/.config/BraveSoftware/Brave-Browser/Default/Login Data".into()),
            ("Bookmarks", "$HOME/.config/BraveSoftware/Brave-Browser/Default/Bookmarks".into()),
            ("Local Storage", "$HOME/.config/BraveSoftware/Brave-Browser/Default/Local Storage".into()),
        ],
        ("macos", "vivaldi") => vec![
            ("Login Data", "$HOME/Library/Application Support/Vivaldi/Default/Login Data".into()),
            ("Bookmarks", "$HOME/Library/Application Support/Vivaldi/Default/Bookmarks".into()),
            ("Web Data", "$HOME/Library/Application Support/Vivaldi/Default/Web Data".into()),
            ("Local Storage", "$HOME/Library/Application Support/Vivaldi/Default/Local Storage".into()),
        ],
        ("windows", "vivaldi") => vec![
            ("Login Data", "%LOCALAPPDATA%/Vivaldi/User Data/Default/Login Data".into()),
            ("Bookmarks", "%LOCALAPPDATA%/Vivaldi/User Data/Default/Bookmarks".into()),
            ("Local Storage", "%LOCALAPPDATA%/Vivaldi/User Data/Default/Local Storage".into()),
        ],
        ("linux", "vivaldi") => vec![
            ("Login Data", "$HOME/.config/vivaldi/Default/Login Data".into()),
            ("Bookmarks", "$HOME/.config/vivaldi/Default/Bookmarks".into()),
            ("Local Storage", "$HOME/.config/vivaldi/Default/Local Storage".into()),
        ],
        ("macos", "arc") => vec![
            ("Login Data", "$HOME/Library/Application Support/Arc/User Data/Default/Login Data".into()),
            ("Bookmarks", "$HOME/Library/Application Support/Arc/User Data/Default/Bookmarks".into()),
            ("StorableSidebar", "$HOME/Library/Application Support/Arc/StorableSidebar.json".into()),
            ("Local Storage", "$HOME/Library/Application Support/Arc/User Data/Default/Local Storage".into()),
        ],
        ("windows", "arc") => vec![
            ("Login Data", "%LOCALAPPDATA%/Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc/User Data/Default/Login Data".into()),
            ("Bookmarks", "%LOCALAPPDATA%/Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc/User Data/Default/Bookmarks".into()),
            ("Local Storage", "%LOCALAPPDATA%/Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc/User Data/Default/Local Storage".into()),
        ],
        ("macos", "firefox") => vec![
            ("profiles-ini", "$HOME/Library/Application Support/Firefox/profiles.ini".into()),
            ("installs-ini", "$HOME/Library/Application Support/Firefox/installs.ini".into()),
            ("Profile Groups", "$HOME/Library/Application Support/Firefox/Profile Groups".into()),
            ("key4-db", "$HOME/Library/Application Support/Firefox/Profiles/default-release/key4.db".into()),
        ],
        ("windows", "firefox") => vec![
            ("profiles-ini", "%APPDATA%/Mozilla/Firefox/profiles.ini".into()),
            ("installs-ini", "%APPDATA%/Mozilla/Firefox/installs.ini".into()),
            ("Profile Groups", "%APPDATA%/Mozilla/Firefox/Profile Groups".into()),
        ],
        ("linux", "firefox") => vec![
            ("profiles-ini", "$HOME/.mozilla/firefox/profiles.ini".into()),
            ("installs-ini", "$HOME/.mozilla/firefox/installs.ini".into()),
            ("Profile Groups", "$HOME/.mozilla/firefox/Profile Groups".into()),
        ],
        ("macos", "safari") => vec![
            ("Bookmarks", "$HOME/Library/Safari/Bookmarks.plist".into()),
            ("Extensions", "$HOME/Library/Safari/Extensions".into()),
            ("TopSites", "$HOME/Library/Safari/TopSites.plist".into()),
            ("CloudTabs", "$HOME/Library/Safari/CloudTabs.db".into()),
        ],
        ("macos", "thunderbird") => vec![
            ("profiles-ini", "$HOME/Library/Thunderbird/profiles.ini".into()),
            ("installs-ini", "$HOME/Library/Thunderbird/installs.ini".into()),
            ("ImapMail", "$HOME/Library/Thunderbird/Profiles/default/ImapMail".into()),
            ("Mail", "$HOME/Library/Thunderbird/Profiles/default/Mail".into()),
        ],
        ("windows", "thunderbird") => vec![
            ("profiles-ini", "%APPDATA%/Thunderbird/profiles.ini".into()),
            ("installs-ini", "%APPDATA%/Thunderbird/installs.ini".into()),
            ("ImapMail", "%APPDATA%/Thunderbird/Profiles/default/ImapMail".into()),
        ],
        ("linux", "thunderbird") => vec![
            ("profiles-ini", "$HOME/.thunderbird/profiles.ini".into()),
            ("installs-ini", "$HOME/.thunderbird/installs.ini".into()),
            ("ImapMail", "$HOME/.thunderbird/Profiles/default/ImapMail".into()),
        ],
        ("macos", "1password") => vec![
            ("Group Container", "$HOME/Library/Group Containers/2BUA8C4S2C.com.1password".into()),
            ("Data", "$HOME/Library/Application Support/1Password/Data".into()),
            ("Backups", "$HOME/Library/Application Support/1Password/Backups".into()),
            ("Settings", "$HOME/Library/Application Support/1Password/settings".into()),
        ],
        ("windows", "1password") => vec![
            ("Data", "%LOCALAPPDATA%/1Password/data".into()),
            ("Settings", "%LOCALAPPDATA%/1Password/settings".into()),
            ("Backups", "%APPDATA%/1Password/Backups".into()),
        ],
        ("linux", "1password") => vec![
            ("Data", "$HOME/.config/1Password/data".into()),
            ("Settings", "$HOME/.config/1Password/settings".into()),
            ("Databases", "$HOME/.config/1Password/databases".into()),
        ],
        ("macos", "bitwarden") => vec![
            ("Data JSON", "$HOME/Library/Application Support/Bitwarden/data.json".into()),
            ("Local Storage", "$HOME/Library/Application Support/Bitwarden/Local Storage".into()),
            ("IndexedDB", "$HOME/Library/Application Support/Bitwarden/IndexedDB".into()),
            ("Session Storage", "$HOME/Library/Application Support/Bitwarden/Session Storage".into()),
        ],
        ("windows", "bitwarden") => vec![
            ("Data JSON", "%APPDATA%/Bitwarden/data.json".into()),
            ("Local Storage", "%APPDATA%/Bitwarden/Local Storage".into()),
            ("IndexedDB", "%APPDATA%/Bitwarden/IndexedDB".into()),
        ],
        ("linux", "bitwarden") => vec![
            ("Data JSON", "$HOME/.config/Bitwarden/data.json".into()),
            ("Local Storage", "$HOME/.config/Bitwarden/Local Storage".into()),
            ("IndexedDB", "$HOME/.config/Bitwarden/IndexedDB".into()),
        ],
        ("macos", "telegram") => vec![
            ("Account Keys", "$HOME/Library/Application Support/Telegram Desktop/tdata/key_datas".into()),
            ("Group Container", "$HOME/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/account-data".into()),
            ("D877F783D5D3EF8C", "$HOME/Library/Application Support/Telegram Desktop/tdata/D877F783D5D3EF8C".into()),
            ("Settings", "$HOME/Library/Application Support/Telegram Desktop/tdata/settingss".into()),
        ],
        ("windows", "telegram") => vec![
            ("Account Keys", "%APPDATA%/Telegram Desktop/tdata/key_datas".into()),
            ("D877F783D5D3EF8C", "%APPDATA%/Telegram Desktop/tdata/D877F783D5D3EF8C".into()),
            ("Settings", "%APPDATA%/Telegram Desktop/tdata/settings1".into()),
        ],
        ("linux", "telegram") => vec![
            ("Account Keys", "$HOME/.local/share/TelegramDesktop/tdata/key_datas".into()),
            ("D877F783D5D3EF8C", "$HOME/.local/share/TelegramDesktop/tdata/D877F783D5D3EF8C".into()),
            ("Settings", "$HOME/.local/share/TelegramDesktop/tdata/settings1".into()),
        ],
        ("macos", "vscode") => vec![
            ("User Settings", "$HOME/Library/Application Support/Code/User/settings.json".into()),
            ("Keybindings", "$HOME/Library/Application Support/Code/User/keybindings.json".into()),
            ("Snippets", "$HOME/Library/Application Support/Code/User/snippets".into()),
            ("GlobalStorage", "$HOME/Library/Application Support/Code/User/globalStorage".into()),
        ],
        ("windows", "vscode") => vec![
            ("User Settings", "%APPDATA%/Code/User/settings.json".into()),
            ("Snippets", "%APPDATA%/Code/User/snippets".into()),
            ("GlobalStorage", "%APPDATA%/Code/User/globalStorage".into()),
        ],
        ("linux", "vscode") => vec![
            ("User Settings", "$HOME/.config/Code/User/settings.json".into()),
            ("Snippets", "$HOME/.config/Code/User/snippets".into()),
            ("GlobalStorage", "$HOME/.config/Code/User/globalStorage".into()),
        ],
        ("macos", "cursor") => vec![
            ("User Settings", "$HOME/Library/Application Support/Cursor/User/settings.json".into()),
            ("Keybindings", "$HOME/Library/Application Support/Cursor/User/keybindings.json".into()),
            ("Snippets", "$HOME/Library/Application Support/Cursor/User/snippets".into()),
            ("GlobalStorage", "$HOME/Library/Application Support/Cursor/User/globalStorage".into()),
        ],
        ("windows", "cursor") => vec![
            ("User Settings", "%APPDATA%/Cursor/User/settings.json".into()),
            ("Snippets", "%APPDATA%/Cursor/User/snippets".into()),
            ("GlobalStorage", "%APPDATA%/Cursor/User/globalStorage".into()),
        ],
        ("linux", "cursor") => vec![
            ("User Settings", "$HOME/.config/Cursor/User/settings.json".into()),
            ("Snippets", "$HOME/.config/Cursor/User/snippets".into()),
            ("GlobalStorage", "$HOME/.config/Cursor/User/globalStorage".into()),
        ],
        ("macos", _) => vec![
            ("User Data", format!("$HOME/Library/Application Support/{app}/User Data")),
            ("Profiles", format!("$HOME/Library/Application Support/{app}/Profiles")),
            ("Databases", format!("$HOME/Library/Application Support/{app}/Databases")),
            ("Local Storage", format!("$HOME/Library/Application Support/{app}/Local Storage")),
        ],
        ("windows", _) => vec![
            ("User Data", format!("%APPDATA%/{app}/User Data")),
            ("Profiles", format!("%APPDATA%/{app}/Profiles")),
            ("Databases", format!("%APPDATA%/{app}/Databases")),
        ],
        ("linux", _) => vec![
            ("User Data", format!("$HOME/.config/{app}/User Data")),
            ("Profiles", format!("$HOME/.config/{app}/Profiles")),
            ("databases", format!("$HOME/.config/{app}/databases")),
        ],
        _ => Vec::new(),
    }
}
fn protections(root: &Path) -> Result<()> {
    let apps = "1password bitwarden keepassxc lastpass authy microsoft-authenticator google-authenticator proton-pass dashlane nordpass keeper enpass yubico electrum exodus metamask ledger-live trezor-suite phantom solflare sparrow-wallet wasabi-wallet monero-wallet bitcoin-core ethereum chrome chromium firefox safari edge brave vivaldi opera tor-browser arc thunderbird outlook proton-mail mailbird spark-mail airmail mailspring signal telegram whatsapp element discord slack teams zoom skype messages facetime contacts calendars reminders notes notion obsidian evernote onenote bear craft todoist things omnifocus logseq roam vscode cursor zed jetbrains xcode android-studio visual-studio github-desktop sourcetree tower fork gitkraken docker-desktop dropbox onedrive google-drive icloud-drive nextcloud syncthing box-drive photos lightroom photoshop affinity-photo capture-one davinci-resolve final-cut-pro logic-pro ableton-live pro-tools premiere-pro blender";
    ensure!(
        apps.split_whitespace().count() == 100,
        "expected 100 app families"
    );
    for platform in ["macos", "windows", "linux"] {
        let mut guards = Vec::new();
        for app in apps.split_whitespace() {
            for (suffix, path) in protection_entries(platform, app) {
                guards.push(json!({"id":format!("protect-{platform}-{}-{}",slug(app),slug(suffix)),"name":format!("Protect {app} {suffix}"),"description":"Hard safety boundary for credentials, profiles, settings, or user-created data.","platform":platform,"paths":[path],"tags":["never-delete",slug(app),slug(suffix)]}));
            }
        }
        write(
            &root.join(format!("protected/_protected-{platform}.yaml")),
            &json!({"pack":format!("protected-{platform}"),"description":"Generated hard deletion guards; do not load as cleanup rules.","protections":guards}),
        )?;
    }
    println!("Generated 1000 protections");
    Ok(())
}
fn pypi(repo: &Path, root: &Path) -> Result<()> {
    pypi_batch(
        root,
        &repo.join("scripts/catalogs/pypi-100k-names.txt"),
        &repo.join("scripts/catalogs/pypi-100k-source.json"),
        "pypi100k",
        100000,
    )
}
fn pypi_batch(
    root: &Path,
    names_path: &Path,
    source_path: &Path,
    prefix: &str,
    target: usize,
) -> Result<()> {
    ensure!(
        target > 0 && !prefix.is_empty() && slug(prefix) == prefix,
        "invalid prefix or target"
    );
    let names = fs::read_to_string(names_path)?;
    let names: Vec<_> = names.lines().collect();
    ensure!(
        names.len() == target.div_ceil(3)
            && names.iter().collect::<HashSet<_>>().len() == names.len(),
        "expected {} unique names",
        target.div_ceil(3)
    );
    let source: Value = serde_json::from_str(&fs::read_to_string(source_path)?)?;
    let date = source["retrieved"]
        .as_str()
        .context("missing source date")?;
    let url = source["source"].as_str().context("missing source URL")?;
    let mut seen = HashSet::new();
    for path in files(root)? {
        ensure!(
            !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&format!("src-{prefix}-")),
            "PyPI packs already exist; refusing to overwrite"
        );
        let doc = read(&path)?;
        for rule in doc["rules"].as_array().context("missing rules")? {
            seen.insert(rule["id"].as_str().context("missing ID")?.to_owned());
        }
    }
    let mut rules = Vec::new();
    for name in names {
        ensure!(
            (2..=64).contains(&name.len())
                && name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c)),
            "unsafe package name: {name}"
        );
        for (platform, paths) in [
            ("macos", vec![format!("$HOME/Library/Caches/{name}")]),
            (
                "linux",
                vec![
                    format!("$HOME/.cache/{name}"),
                    format!("$XDG_CACHE_HOME/{name}"),
                ],
            ),
            ("windows", vec![format!("%LOCALAPPDATA%/{name}/Cache")]),
        ] {
            if rules.len() == target {
                break;
            }
            let id = format!("{prefix}-{platform}-{}", slug(name));
            ensure!(seen.insert(id.clone()), "duplicate ID: {id}");
            rules.push(json!({"id":id,"name":format!("PyPI {name} {platform} cache probe"),"description":format!("Inferred cache path for PyPI project {name}; package presence and cache layout are unverified. Report only; preserves all files, configs and environments."),"category":"caches","platform":platform,"kind":"cache","risk":"report-only","report_only":true,"default_enabled":false,"min_age_days":14,"paths":paths,"delete_mode":"contents","max_depth":6,"tags":["pypi","catalog-probe","unverified-path"]}));
        }
    }
    ensure!(rules.len() == target, "expected exactly {target} rules");
    for (i, chunk) in rules.chunks(800).enumerate() {
        let n = i + 1;
        write(
            &root.join(format!("generated/src-{prefix}-{n:03}.yaml")),
            &json!({"pack":format!("src-{prefix}-{n}"),"description":format!("PyPI name snapshot {date}; inferred, disabled report-only cache probes. Source: {url}. Chunk {n}."),"rules":chunk}),
        )?;
    }
    println!("Generated {target} disabled report-only probes");
    Ok(())
}
fn cargo_target_dir(repo: &Path) -> Result<PathBuf> {
    let output = std::process::Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(repo)
        .output()?;
    ensure!(output.status.success(), "cargo metadata failed");
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    Ok(PathBuf::from(
        metadata["target_directory"]
            .as_str()
            .context("missing target directory")?,
    ))
}

fn find_icon(repo: &Path) -> Option<PathBuf> {
    [
        "assets/AppIcon.icns",
        "crates/space-app/assets/AppIcon.icns",
    ]
    .iter()
    .map(|p| repo.join(p))
    .find(|p| p.is_file())
}

fn info_plist(version: &str, has_icon: bool) -> String {
    let icon = if has_icon {
        "<key>CFBundleIconFile</key><string>AppIcon</string>\n"
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Space Scanner</string>
<key>CFBundleDisplayName</key><string>Space Scanner</string>
<key>CFBundleIdentifier</key><string>com.themoretheless.space-scanner</string>
<key>CFBundleVersion</key><string>{version}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleExecutable</key><string>SpaceScanner</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleURLTypes</key><array><dict>
<key>CFBundleURLName</key><string>com.themoretheless.space-scanner.folder</string>
<key>CFBundleURLSchemes</key><array><string>space-scanner</string></array>
</dict></array>
<key>NSUserActivityTypes</key><array>
<string>com.themoretheless.space-scanner.home</string>
<string>com.themoretheless.space-scanner.quick-clean</string>
<string>com.themoretheless.space-scanner.folders</string>
</array>
<key>NSServices</key><array><dict>
<key>NSMenuItem</key><dict>
<key>default</key><string>Open Folder in Space Scanner</string>
<key>ru</key><string>Открыть папку в Space Scanner</string>
</dict>
<key>NSMessage</key><string>openSpaceFolder</string>
<key>NSPortName</key><string>Space Scanner</string>
<key>NSRequiredContext</key><dict/>
<key>NSSendTypes</key><array><string>public.file-url</string></array>
</dict></array>
{icon}<key>LSMinimumSystemVersion</key><string>{minimum_system}</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
"#,
        minimum_system = distribution::MINIMUM_SYSTEM,
    )
}

fn assemble_bundle(
    binary: &Path,
    rules_dir: &Path,
    app: &Path,
    adhoc_sign: bool,
    include_generated: bool,
    icon: Option<&Path>,
) -> Result<()> {
    ensure!(binary.is_file(), "missing binary {}", binary.display());
    if app.exists() {
        fs::remove_dir_all(app)?;
    }
    fs::create_dir_all(app.join("Contents/MacOS"))?;
    fs::create_dir_all(app.join("Contents/Resources"))?;
    let exe_dest = app.join("Contents/MacOS/SpaceScanner");
    fs::copy(binary, &exe_dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&exe_dest)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&exe_dest, perms)?;
    }
    let generated = rules_dir.join("generated");
    for entry in walkdir::WalkDir::new(rules_dir)
        .into_iter()
        .filter_entry(|e| include_generated || e.path() != generated)
    {
        let entry = entry?;
        let dest = app
            .join("Contents/rules")
            .join(entry.path().strip_prefix(rules_dir)?);
        if entry.file_type().is_dir() {
            fs::create_dir_all(dest)?;
        } else if entry.file_type().is_file() {
            fs::copy(entry.path(), dest)?;
        }
    }
    // Must follow the copy and precede signing: it describes the bundled rules.
    space_clean::write_bundled_catalog(&app.join("Contents/rules"))?;
    if let Some(icon) = icon {
        fs::copy(icon, app.join("Contents/Resources/AppIcon.icns"))?;
    }
    let version = env!("CARGO_PKG_VERSION");
    fs::write(
        app.join("Contents/Info.plist"),
        info_plist(version, icon.is_some()),
    )?;
    if adhoc_sign && cfg!(target_os = "macos") {
        let status = std::process::Command::new("codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(app)
            .status()
            .context("failed to run codesign")?;
        ensure!(status.success(), "codesign failed for {}", app.display());
    }
    Ok(())
}

#[cfg(test)]
fn bundle_app(binary: &Path, rules_dir: &Path, app: &Path, adhoc_sign: bool) -> Result<()> {
    assemble_bundle(binary, rules_dir, app, adhoc_sign, true, None)
}

fn dist(repo: &Path, include_generated: bool, zip: bool, build: bool) -> Result<()> {
    let target = if build {
        build_release_app(repo)?
    } else {
        cargo_target_dir(repo)?
    };
    let exe = if cfg!(windows) {
        "space-scanner.exe"
    } else {
        "space-scanner"
    };
    let app = target.join("dist/SpaceScanner.app");
    let icon = find_icon(repo);
    assemble_bundle(
        &target.join("release").join(exe),
        &repo.join("rules"),
        &app,
        cfg!(target_os = "macos"),
        include_generated,
        icon.as_deref(),
    )?;
    println!("Assembled {}", app.display());
    if zip {
        if cfg!(target_os = "macos") {
            let archive = target.join(format!(
                "dist/SpaceScanner-{}.zip",
                env!("CARGO_PKG_VERSION")
            ));
            let _ = fs::remove_file(&archive);
            let status = std::process::Command::new("/usr/bin/ditto")
                .args([
                    "-c",
                    "-k",
                    "--sequesterRsrc",
                    "--keepParent",
                    app.to_str().context("non-utf8 app path")?,
                    archive.to_str().context("non-utf8 zip path")?,
                ])
                .status()?;
            ensure!(status.success(), "zipping the bundle failed");
            println!("Zipped {}", archive.display());
        } else {
            eprintln!("--zip is macOS-only; bundle layout left unzipped");
        }
    }
    Ok(())
}

fn build_release_app(repo: &Path) -> Result<PathBuf> {
    let status = std::process::Command::new("cargo")
        .args(["build", "-p", "space-app", "--release", "--locked"])
        .current_dir(repo)
        .status()?;
    ensure!(status.success(), "app build failed");
    cargo_target_dir(repo)
}

fn launch(repo: &Path) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "run-app bundles a macOS app; elsewhere use cargo run -p space-app --release"
    );
    let target = build_release_app(repo)?;
    let app = target.join("run/SpaceScanner.app");
    for name in ["SpaceScanner", "space-scanner"] {
        let _ = std::process::Command::new("pkill")
            .args(["-x", name])
            .status();
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let icon = find_icon(repo);
    assemble_bundle(
        &target.join("release/space-scanner"),
        &repo.join("rules"),
        &app,
        true,
        false,
        icon.as_deref(),
    )?;
    ensure!(
        std::process::Command::new("open")
            .arg(&app)
            .status()?
            .success(),
        "opening app failed"
    );
    println!("Launched {}", app.display());
    Ok(())
}

fn dist_app(repo: &Path) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "dist-app builds a macOS .app/.zip bundle; elsewhere use cargo build -p space-app --release"
    );
    let target = build_release_app(repo)?;
    let dist_dir = target.join("dist");
    fs::create_dir_all(&dist_dir)?;
    let app = dist_dir.join("SpaceScanner.app");
    let icon = find_icon(repo);
    assemble_bundle(
        &target.join("release/space-scanner"),
        &repo.join("rules"),
        &app,
        true,
        true,
        icon.as_deref(),
    )?;
    let zip_path = dist_dir.join("SpaceScanner-macos.zip");
    if zip_path.exists() {
        fs::remove_file(&zip_path)?;
    }
    let status = std::process::Command::new("/usr/bin/ditto")
        .args([
            "-c",
            "-k",
            "--sequesterRsrc",
            "--keepParent",
            app.to_str().context("non-utf8 app path")?,
            zip_path.to_str().context("non-utf8 zip path")?,
        ])
        .status()?;
    ensure!(status.success(), "ditto archive creation failed");
    println!("Packaged {} and {}", app.display(), zip_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT_FIXTURE: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "space-tools-{}-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn duplicate_apply_preserves_text_and_migrates_aliases() {
        let f = Fixture::new();
        let prefix = "# retain this comment\npack: fixture\nrules:\n";
        let canonical = "- id: first\n  name: Example\n  category: caches\n  platform: linux\n  paths: ['$HOME/.cache/example']\n";
        let duplicate = canonical.replace("id: first", "id: second");
        fs::write(
            f.0.join("fixture.yaml"),
            format!("{prefix}{canonical}{duplicate}"),
        )
        .unwrap();
        fs::write(f.0.join("_rule-aliases.json"), "{\"older\":\"second\"}").unwrap();
        assert!(deduplicate(&f.0, false).is_err());
        deduplicate(&f.0, true).unwrap();
        assert_eq!(
            fs::read_to_string(f.0.join("fixture.yaml")).unwrap(),
            format!("{prefix}{canonical}")
        );
        let aliases: Value =
            serde_json::from_str(&fs::read_to_string(f.0.join("_rule-aliases.json")).unwrap())
                .unwrap();
        assert_eq!(aliases, json!({"older":"first","second":"first"}));
        assert!(duplicates(&f.0).unwrap().is_empty());
    }
    #[test]
    fn protection_generator_matches_existing_guards() {
        let f = Fixture::new();
        protections(&f.0).unwrap();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../rules");
        for platform in ["macos", "linux", "windows"] {
            let path = format!("protected/_protected-{platform}.yaml");
            assert_eq!(
                read(&f.0.join(&path)).unwrap(),
                read(&repo.join(&path)).unwrap()
            );
        }
    }
    #[test]
    fn catalog_rejects_short_input_and_overwrite() {
        let f = Fixture::new();
        let source = f.0.join("names.txt");
        fs::write(&source, "valid-name\n../unsafe\nvalid-name\n").unwrap();
        assert!(catalog(&f.0, &source, "test-wave", 4).is_err());
        assert!(!f.0.join("generated").exists());
        catalog(&f.0, &source, "test-wave", 3).unwrap();
        let path = f.0.join("generated/test-wave-01.yaml");
        let original = fs::read(&path).unwrap();
        assert!(catalog(&f.0, &source, "test-wave", 3).is_err());
        assert_eq!(fs::read(path).unwrap(), original);
    }
    #[test]
    fn pypi_custom_batch_is_report_only_and_refuses_overwrite() {
        let f = Fixture::new();
        let names = f.0.join("names.txt");
        let source = f.0.join("source.json");
        fs::write(&names, "alpha-example\nbeta-example\n").unwrap();
        fs::write(
            &source,
            r#"{"retrieved":"2026-10-01","source":"https://pypi.org/simple/"}"#,
        )
        .unwrap();
        assert!(pypi_batch(&f.0, &names, &source, "../bad", 5).is_err());
        assert!(pypi_batch(&f.0, &names, &source, "test-pypi", 7).is_err());
        assert!(!f.0.join("generated").exists());
        pypi_batch(&f.0, &names, &source, "test-pypi", 5).unwrap();
        let path = f.0.join("generated/src-test-pypi-001.yaml");
        let original = fs::read(&path).unwrap();
        let doc = read(&path).unwrap();
        let rules = doc["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 5);
        for value in rules {
            let rule: Rule = serde_json::from_value(value.clone()).unwrap();
            assert!(rule.report_only);
            assert!(!rule.default_enabled);
            assert_eq!(rule.risk, space_clean::Risk::ReportOnly);
        }
        assert!(pypi_batch(&f.0, &names, &source, "test-pypi", 5).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    #[test]
    fn pypi_matches_all_existing_rules_and_refuses_overwrite() {
        let f = Fixture::new();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        pypi(&repo, &f.0).unwrap();
        for n in 1..=125 {
            let path = format!("generated/src-pypi100k-{n:03}.yaml");
            assert_eq!(
                read(&f.0.join(&path)).unwrap(),
                read(&repo.join("rules").join(&path)).unwrap()
            );
        }
        assert!(pypi(&repo, &f.0).is_err());
    }
    #[test]
    fn split_shared_and_specific_paths() {
        let rules = split_rule(&json!({"id":"a","platform":"any","paths":["$HOME/.cache/a","$HOME/Library/Caches/a","%APPDATA%/a"]})).unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0]["paths"].as_array().unwrap().len(), 2);
        assert_eq!(rules[1]["paths"], json!(["$HOME/.cache/a"]));
        assert_eq!(rules[2]["id"], "a-windows");
    }
    #[test]
    fn single_platform_keeps_id() {
        assert_eq!(
            split_rule(&json!({"id":"a","paths":["%APPDATA%/a"]})).unwrap()[0]["id"],
            "a"
        );
    }
    #[test]
    fn bundle_app_populates_contents_and_rules() {
        let f = Fixture::new();
        let bin = f.0.join("space-scanner");
        let rules = f.0.join("rules");
        let app = f.0.join("SpaceScanner.app");
        fs::write(&bin, b"stub-binary").unwrap();
        fs::create_dir_all(rules.join("curated")).unwrap();
        fs::write(
            rules.join("curated/sample.yaml"),
            "rules:\n- {id: sample, name: n, description: d, paths: [/tmp/x]}\n",
        )
        .unwrap();

        bundle_app(&bin, &rules, &app, false).unwrap();
        assert!(app.join("Contents/MacOS/SpaceScanner").is_file());
        assert!(app.join("Contents/rules/curated/sample.yaml").is_file());
        assert!(app.join("Contents/rules/_scan-index.bin").is_file());
        assert!(app.join("Contents/rules/_host-catalog.bin").is_file());
        let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        assert!(plist.contains("com.themoretheless.space-scanner"));
        assert!(plist.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn app_icon_covers_every_finder_scale() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bytes = fs::read(find_icon(&repo).expect("missing bundle icon")).unwrap();
        let length = |chunk: &[u8]| u32::from_be_bytes(chunk[4..8].try_into().unwrap()) as usize;
        assert_eq!(&bytes[..4], b"icns");
        assert_eq!(length(&bytes), bytes.len());
        let mut icons = std::collections::BTreeSet::new();
        let mut rest = &bytes[8..];
        while !rest.is_empty() {
            let n = length(rest);
            assert!(n > 8 && n <= rest.len());
            icons.insert(&rest[..4]);
            rest = &rest[n..];
        }
        for kind in [
            b"ic04", b"ic05", b"ic07", b"ic08", b"ic09", b"ic10", b"ic11", b"ic12", b"ic13",
            b"ic14",
        ] {
            assert!(icons.contains(kind.as_slice()), "missing icon {kind:?}");
        }
    }

    #[test]
    fn bundle_layout_plist_and_generated_filter() {
        let f = Fixture::new();
        let bin = f.0.join("space-scanner");
        fs::write(&bin, b"bin").unwrap();
        let rules = f.0.join("rules");
        fs::create_dir_all(rules.join("generated")).unwrap();
        fs::create_dir_all(rules.join("categories")).unwrap();
        fs::write(
            rules.join("generated/g.yaml"),
            "rules:\n- {id: g, name: n, description: d, paths: [/tmp/x]}\n",
        )
        .unwrap();
        fs::write(
            rules.join("categories/c.yaml"),
            "rules:\n- {id: c, name: n, description: d, paths: [/tmp/x]}\n",
        )
        .unwrap();
        let icon = f.0.join("AppIcon.icns");
        fs::write(&icon, b"icns").unwrap();
        let app = f.0.join("dist/SpaceScanner.app");

        assemble_bundle(&bin, &rules, &app, false, false, Some(&icon)).unwrap();
        let c = app.join("Contents");
        assert_eq!(fs::read(c.join("MacOS/SpaceScanner")).unwrap(), b"bin");
        assert!(c.join("rules/categories/c.yaml").is_file());
        assert!(!c.join("rules/generated").exists());
        assert!(c.join("Resources/AppIcon.icns").is_file());
        let plist = fs::read_to_string(c.join("Info.plist")).unwrap();
        assert!(plist.contains("<key>NSHighResolutionCapable</key><true/>"));
        assert!(plist.contains(&format!("<string>{}</string>", env!("CARGO_PKG_VERSION"))));
        assert!(plist.contains("CFBundleIconFile"));
        assert!(plist.contains("<key>NSServices</key>"));
        assert!(plist.contains("<key>NSUserActivityTypes</key>"));
        for screen in ["quick-clean", "folders"] {
            assert!(plist.contains(&format!(
                "<string>com.themoretheless.space-scanner.{screen}</string>"
            )));
        }
        assert!(plist.contains("<key>NSMessage</key><string>openSpaceFolder</string>"));
        assert!(
            plist.contains("<key>NSSendTypes</key><array><string>public.file-url</string></array>")
        );
        assert!(plist.contains("CFBundleURLSchemes"));
        assert!(plist.contains("<string>space-scanner</string>"));

        assemble_bundle(&bin, &rules, &app, false, true, None).unwrap();
        assert!(c.join("rules/generated/g.yaml").is_file());
        assert!(!fs::read_to_string(c.join("Info.plist"))
            .unwrap()
            .contains("CFBundleIconFile"));
        assert!(assemble_bundle(&f.0.join("missing"), &rules, &app, false, true, None).is_err());
    }
}
