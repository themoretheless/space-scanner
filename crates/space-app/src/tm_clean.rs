//! Local Time Machine / APFS snapshot listing and cleanup (macOS).

#[cfg(target_os = "macos")]
use std::time::Duration;

#[cfg(target_os = "macos")]
use crate::volumes::run_cmd_bounded;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum SnapKind {
    TimeMachine,
    OsUpdate,
    Other,
}

#[derive(Debug, Clone)]
pub struct LocalSnapshot {
    pub name: String,
    /// `YYYY-MM-DD-HHMMSS` for TM `tmutil deletelocalsnapshots`, if applicable.
    pub date: Option<String>,
    pub kind: SnapKind,
    pub purgeable: bool,
}

impl LocalSnapshot {
    pub fn label(&self) -> String {
        match (&self.date, self.kind) {
            (Some(d), SnapKind::TimeMachine) => format_tm_date(d),
            _ => short_name(&self.name),
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            SnapKind::TimeMachine => "Time Machine",
            SnapKind::OsUpdate => "OS update",
            SnapKind::Other => "Snapshot",
        }
    }

    pub fn is_tm(&self) -> bool {
        self.kind == SnapKind::TimeMachine && self.date.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct CleanReport {
    pub before: u32,
    pub deleted: u32,
    pub kept: u32,
    pub errors: Vec<String>,
}

/// All local APFS snapshots (TM + OS update + other), oldest first.
pub fn list_local_snapshots() -> Vec<LocalSnapshot> {
    #[cfg(target_os = "macos")]
    {
        // tmutil is the complete list; diskutil often returns a subset (or fails
        // inside a translocated .app) and used to hide ~15 snapshots.
        let mut by_name = std::collections::BTreeMap::<String, LocalSnapshot>::new();
        for snap in list_via_tmutil() {
            by_name.insert(snap.name.clone(), snap);
        }
        for snap in list_via_diskutil() {
            by_name
                .entry(snap.name.clone())
                .and_modify(|s| s.purgeable = s.purgeable || snap.purgeable)
                .or_insert(snap);
        }
        let mut snaps: Vec<_> = by_name.into_values().collect();
        snaps.sort_by(|a, b| {
            a.date
                .as_deref()
                .unwrap_or(&a.name)
                .cmp(b.date.as_deref().unwrap_or(&b.name))
        });
        snaps
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
fn list_via_diskutil() -> Vec<LocalSnapshot> {
    let device = volume_device("/System/Volumes/Data")
        .or_else(|| volume_device("/"))
        .unwrap_or_default();
    if device.is_empty() {
        return Vec::new();
    }
    let out = run_cmd_bounded(
        "diskutil",
        &["apfs", "listSnapshots", &device],
        Duration::from_secs(15),
    );
    let Ok(o) = out else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    parse_diskutil_snapshots(&String::from_utf8_lossy(&o.stdout))
}

#[cfg(target_os = "macos")]
fn parse_diskutil_snapshots(text: &str) -> Vec<LocalSnapshot> {
    let mut snaps = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_purgeable = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Name:") {
            if let Some(name) = cur_name.take() {
                snaps.push(classify_snapshot(name, cur_purgeable));
            }
            cur_name = Some(rest.trim().to_string());
            cur_purgeable = false;
        } else if t.starts_with("Purgeable:") {
            cur_purgeable = t.to_ascii_lowercase().contains("yes");
        }
    }
    if let Some(name) = cur_name {
        snaps.push(classify_snapshot(name, cur_purgeable));
    }
    snaps
}

#[cfg(target_os = "macos")]
fn list_via_tmutil() -> Vec<LocalSnapshot> {
    let out = run_cmd_bounded(
        "tmutil",
        &["listlocalsnapshots", "/"],
        Duration::from_secs(15),
    );
    let Ok(o) = out else {
        return Vec::new();
    };
    let mut snaps = Vec::new();
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("Snapshots for") {
            continue;
        }
        if line.starts_with("com.apple.") {
            snaps.push(classify_snapshot(line.to_string(), true));
        }
    }
    snaps
}

#[cfg(any(target_os = "macos", test))]
fn classify_snapshot(name: String, purgeable: bool) -> LocalSnapshot {
    let kind = if name.contains("TimeMachine") {
        SnapKind::TimeMachine
    } else if name.contains("os.update") || name.contains("OSUpdate") {
        SnapKind::OsUpdate
    } else {
        SnapKind::Other
    };
    let date = name
        .strip_prefix("com.apple.TimeMachine.")
        .map(|rest| rest.strip_suffix(".local").unwrap_or(rest).to_string())
        .filter(|d| {
            d.len() == 17
                && d.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 4 | 7 | 10) {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
        });
    LocalSnapshot {
        name,
        date,
        kind,
        purgeable,
    }
}

#[cfg(target_os = "macos")]
fn volume_device(mount: &str) -> Option<String> {
    let out = run_cmd_bounded(
        "diskutil",
        &["info", "-plist", mount],
        Duration::from_secs(12),
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    plist_string(&txt, "DeviceIdentifier")
}

#[cfg(target_os = "macos")]
fn plist_string(plist: &str, key: &str) -> Option<String> {
    let key_tag = format!("<key>{key}</key>");
    let idx = plist.find(&key_tag)?;
    let rest = &plist[idx + key_tag.len()..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")? + start;
    Some(rest[start..end].trim().to_string())
}

fn format_tm_date(date: &str) -> String {
    // 2026-09-13-181501 → 2026-09-13 18:15:01
    if date.len() >= 17 {
        let (d, t) = date.split_at(10);
        let t = t.trim_start_matches('-');
        if t.len() >= 6 {
            return format!("{} {}:{}:{}", d, &t[0..2], &t[2..4], &t[4..6]);
        }
    }
    date.to_string()
}

fn short_name(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).to_string()
}

/// Freeze the dates shown in the confirmation. Never thin the whole volume
/// or re-enumerate the targets after the user decides.
pub fn delete_old_tm_locals(
    snaps: &[LocalSnapshot],
    stop: &std::sync::atomic::AtomicBool,
) -> CleanReport {
    delete_confirmed(snaps, stop, |date| {
        #[cfg(target_os = "macos")]
        {
            let out = run_cmd_bounded(
                "tmutil",
                &["deletelocalsnapshots", date],
                Duration::from_secs(20),
            );
            match out {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
                Err(e) => Err(e.to_string()),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = date;
            Err("Time Machine cleanup is only available on macOS".to_string())
        }
    })
}

fn delete_confirmed(
    snaps: &[LocalSnapshot],
    stop: &std::sync::atomic::AtomicBool,
    mut remove: impl FnMut(&str) -> Result<(), String>,
) -> CleanReport {
    let mut dates: Vec<_> = snaps
        .iter()
        .filter(|s| s.is_tm())
        .filter_map(|s| s.date.as_deref())
        .collect();
    dates.sort_unstable();
    dates.dedup();
    let before = dates.len() as u32;
    if dates.len() > 1 {
        dates.pop();
    }
    let mut errors = Vec::new();
    let mut deleted = 0;
    for date in dates {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        match remove(date) {
            Ok(()) => deleted += 1,
            Err(err) => errors.push(format!("{date}: {err}")),
        }
    }
    let kept = before.saturating_sub(deleted);
    CleanReport {
        before,
        deleted,
        kept,
        errors,
    }
}

#[test]
fn snapshot_stop_never_touches_other_dates_or_the_newest() {
    let stop = std::sync::atomic::AtomicBool::new(false);
    let samples = [
        "com.apple.TimeMachine.2026-12-21-100000.local",
        "com.apple.os.update.12",
        "com.apple.TimeMachine.2026-12-21-110000.local",
        "com.apple.TimeMachine.2026-12-21-120000.local",
        "com.apple.TimeMachine.-----------------",
    ]
    .map(|s| classify_snapshot(s.into(), true));
    let mut calls = vec![];
    let r = delete_confirmed(&samples, &stop, |date| {
        calls.push(date.to_owned());
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    });
    assert_eq!(calls, ["2026-12-21-100000"]);
    assert_eq!((r.before, r.deleted, r.kept), (3, 1, 2));
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
    let r = delete_confirmed(&samples, &stop, |date| {
        assert_ne!(date, "2026-12-21-120000");
        Ok(())
    });
    assert_eq!((r.before, r.deleted, r.kept), (3, 2, 1));
}
