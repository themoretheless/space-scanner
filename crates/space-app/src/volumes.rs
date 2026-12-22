//! Mounted volume listing — fast defaults first, full refresh in background.

use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::{Command, Output, Stdio};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use sysinfo::Disks;

mod mounts;

#[cfg(target_os = "macos")]
pub(crate) fn run_cmd_bounded(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> std::io::Result<Output> {
    use std::io::{self, Read};
    use std::os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    };
    // A descendant may keep the descriptors open indefinitely after the
    // immediate child exits. Drain both streams without waiting for EOF.
    fn channel() -> io::Result<(UnixStream, Stdio)> {
        let (read, write) = UnixStream::pair()?;
        read.set_nonblocking(true)?;
        Ok((read, Stdio::from(OwnedFd::from(write))))
    }
    fn drain(
        pipe: &mut UnixStream,
        poll_fd: &mut libc::pollfd,
        buf: &mut Vec<u8>,
    ) -> io::Result<usize> {
        if poll_fd.fd < 0 {
            return Ok(0);
        }
        let mut chunk = [0; 16384];
        match pipe.read(&mut chunk) {
            Ok(0) => {
                // EOF stays readable. Stop polling this stream while the other
                // one is active or the child is still finishing.
                poll_fd.fd = -1;
                Ok(0)
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                Ok(n)
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(0),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => Ok(1),
            Err(err) => Err(err),
        }
    }
    let expired = || {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!("{program} timed out after {timeout:?}"),
        )
    };
    if timeout.is_zero() {
        return Err(expired());
    }
    let deadline = Instant::now() + timeout;
    let (mut out_pipe, out) = channel()?;
    let (mut err_pipe, err) = channel()?;
    let mut readers = [&out_pipe, &err_pipe].map(|pipe| libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    });
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()?;
    let result = (|| {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        loop {
            if Instant::now() >= deadline {
                return Err(expired());
            }
            let status = child.try_wait()?;
            let bytes = drain(&mut out_pipe, &mut readers[0], &mut stdout)?
                + drain(&mut err_pipe, &mut readers[1], &mut stderr)?;
            if bytes != 0 {
                continue;
            }
            if let Some(status) = status {
                return Ok(Output {
                    status,
                    stdout,
                    stderr,
                });
            }
            // Wake on either writer instead of sleeping once per socket buffer.
            // Still check child exit regularly if a descendant inherited a writer.
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(15));
            // SAFETY: readers is a writable array of two pollfd entries. The
            // streams own the descriptors for this call. poll ignores -1.
            let ready = unsafe {
                libc::poll(
                    readers.as_mut_ptr(),
                    readers.len() as libc::nfds_t,
                    wait.as_millis() as libc::c_int,
                )
            };
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted {
                    return Err(err);
                }
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[derive(Debug, Clone)]
pub struct VolumeInfo {
    pub network: bool,
    pub external: bool,
    pub offline: bool,
    pub name: String,
    pub mount: PathBuf,
    pub total: u64,
    pub available: u64,
    /// APFS "Capacity Consumed" when known (often >> sum of visible files).
    pub apfs_consumed: Option<u64>,
    /// Local Time Machine / APFS snapshot count on this volume.
    pub snapshot_count: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeSort {
    #[default]
    Used,
    Capacity,
    Name,
}

impl VolumeSort {
    pub fn ordered(self, volumes: &[VolumeInfo]) -> Vec<&VolumeInfo> {
        use std::cmp::Reverse;
        let mut rows: Vec<_> = volumes.iter().collect();
        match self {
            Self::Name => rows.sort_by_cached_key(|v| (v.offline, v.name.to_lowercase(), &v.mount)),
            Self::Used => rows.sort_by_key(|v| (v.offline, Reverse(v.used()), &v.mount)),
            Self::Capacity => rows.sort_by_key(|v| (v.offline, Reverse(v.total), &v.mount)),
        }
        rows
    }
}

impl VolumeInfo {
    pub fn is_boot(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.mount == Path::new("/System/Volumes/Data") {
            return true;
        }
        #[cfg(windows)]
        return boot_mount().is_some_and(|boot| {
            self.mount
                .as_os_str()
                .eq_ignore_ascii_case(boot.as_os_str())
        });
        #[cfg(not(windows))]
        return self.mount == Path::new("/");
    }

    /// Scanning one folder is not evidence of a scan of its whole volume.
    pub fn last_scan<'a>(&self, roots: impl Iterator<Item = (&'a str, u64)>) -> Option<u64> {
        roots
            .filter_map(|(path, time)| (time > 0 && Path::new(path) == self.mount).then_some(time))
            .max()
    }

    pub fn used(&self) -> u64 {
        self.apfs_consumed
            .unwrap_or_else(|| self.total.saturating_sub(self.available))
    }
}

#[cfg(windows)]
fn boot_mount() -> Option<&'static Path> {
    static DISK: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DISK.get_or_init(|| {
        let drive = std::env::var("SystemDrive").ok()?;
        let [letter, b':'] = drive.as_bytes() else {
            return None;
        };
        letter
            .is_ascii_alphabetic()
            .then(|| PathBuf::from(format!("{drive}\\")))
    })
    .as_deref()
}

/// The initial operating system volume and cached mounts need no disk probes.
pub fn list_volumes_fast() -> Vec<VolumeInfo> {
    let mut out = Vec::new();

    #[cfg(windows)]
    let root = boot_mount();
    #[cfg(not(windows))]
    let root = Some(Path::new("/"));
    if let Some(root) = root {
        out.push(VolumeInfo {
            network: false,
            external: false,
            name: root.display().to_string(),
            mount: root.to_path_buf(),
            total: 0,
            available: 0,
            apfs_consumed: None,
            offline: false,
            snapshot_count: 0,
        });
    }

    #[cfg(target_os = "macos")]
    out.extend(
        mounts::cached().into_iter().filter(|volume| {
            volume.network || volume.mount.parent() == Some(Path::new("/Volumes"))
        }),
    );

    if let Some(home) = std::env::var_os("HOME") {
        out.push(VolumeInfo {
            network: false,
            external: false,
            name: "Home".into(),
            mount: PathBuf::from(home),
            total: 0,
            available: 0,
            apfs_consumed: None,
            offline: false,
            snapshot_count: 0,
        });
    }

    out
}

/// Full disk stats — can take seconds on macOS; call off the UI thread.
pub fn list_volumes(deadline: std::time::Instant) -> Vec<VolumeInfo> {
    let disks = Disks::new_with_refreshed_list();
    if std::time::Instant::now() >= deadline {
        return Vec::new();
    }
    let mut out: Vec<VolumeInfo> = disks
        .list()
        .iter()
        .filter_map(|d| {
            let mount = d.mount_point().to_path_buf();
            if should_skip_mount(&mount) {
                return None;
            }
            let mount_s = mount.to_string_lossy();
            let name = d.name().to_string_lossy().to_string();
            let name = if name.is_empty() {
                mount
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| mount_s.into_owned())
            } else {
                name.trim().to_string()
            };
            Some(VolumeInfo {
                network: mounts::network_fs(&d.file_system().to_string_lossy()),
                external: d.is_removable(),
                name,
                mount,
                total: d.total_space(),
                available: d.available_space(),
                apfs_consumed: None,
                offline: false,
                snapshot_count: 0,
            })
        })
        .collect();

    #[cfg(target_os = "macos")]
    {
        // Prefer basic disk information over waiting for optional APFS details.
        enrich_apfs(
            &mut out,
            deadline
                .checked_sub(Duration::from_millis(500))
                .unwrap_or(deadline),
        );
        out.extend(mounts::cached().into_iter().filter(|volume| volume.network));
    }

    #[cfg(windows)]
    out.extend(mounts::mapped_drives());
    out.sort_by(|a, b| {
        mount_preference(&b.mount)
            .cmp(&mount_preference(&a.mount))
            .then_with(|| b.total.cmp(&a.total))
    });

    let mut unique: Vec<VolumeInfo> = Vec::new();
    for vol in out {
        let dup = unique.iter().any(|u| same_disk(u, &vol));
        if !dup {
            unique.push(vol);
        }
    }

    unique.sort_by_key(|volume| std::cmp::Reverse(volume.used()));
    unique
}

/// Keep up to 64 disconnected mounts, newest first. Ignore quick-list
/// placeholders (Home and the APFS root alias are not separate volumes).
pub fn reconcile(previous: &[VolumeInfo], mut mounted: Vec<VolumeInfo>) -> Vec<VolumeInfo> {
    let mut offline = 0;
    for old in previous
        .iter()
        .filter(|v| !v.offline)
        .chain(previous.iter().filter(|v| v.offline))
    {
        if offline == 64 {
            break;
        }

        if old.total == 0
            || mounted
                .iter()
                .any(|v| v.mount == old.mount || boot_pair(&old.mount, &v.mount))
        {
            continue;
        }
        offline += 1;
        mounted.push(VolumeInfo {
            offline: true,
            ..old.clone()
        });
    }
    mounted
}

fn boot_pair(a: &Path, b: &Path) -> bool {
    (a == Path::new("/") && b == Path::new("/System/Volumes/Data"))
        || (b == Path::new("/") && a == Path::new("/System/Volumes/Data"))
}

/// Attribute a path to its deepest enclosing mount, never a descendant.
/// An offline mount shadows an enclosing boot volume for saved scans.
pub fn enclosing<'a>(volumes: &'a [VolumeInfo], root: &Path) -> Option<&'a VolumeInfo> {
    volumes
        .iter()
        .filter(|v| root.starts_with(&v.mount))
        .max_by_key(|v| v.mount.components().count())
        .or_else(|| {
            volumes
                .iter()
                .find(|v| v.mount == Path::new("/System/Volumes/Data") && root.is_absolute())
        })
}

pub fn match_volume<'a>(volumes: &'a [VolumeInfo], root: &str) -> Option<&'a VolumeInfo> {
    enclosing(volumes, Path::new(root)).filter(|v| !v.offline)
}

#[cfg(target_os = "macos")]
fn enrich_apfs(vols: &mut [VolumeInfo], deadline: Instant) {
    for vol in vols.iter_mut() {
        if Instant::now() >= deadline {
            break;
        }
        let mount = vol.mount.to_string_lossy();
        let probe = if mount.as_ref() == "/" {
            "/System/Volumes/Data"
        } else {
            mount.as_ref()
        };
        if let Some(info) = disk_info(probe, deadline) {
            vol.external = external_disk(&info).unwrap_or(vol.external);
            let Some(consumed) =
                plist_u64(&info, "VolumeUsedSpace").or_else(|| plist_u64(&info, "CapacityInUse"))
            else {
                continue;
            };
            let snaps = snapshot_count_for_plist(&info, deadline);
            vol.apfs_consumed = Some(consumed);
            vol.snapshot_count = snaps;
            if vol.total == 0 {
                vol.total = consumed;
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn disk_info(mount: &str, deadline: Instant) -> Option<String> {
    let out = run_cmd_bounded(
        "diskutil",
        &["info", "-plist", mount],
        deadline.saturating_duration_since(Instant::now()),
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

#[cfg(target_os = "macos")]
fn external_disk(info: &str) -> Option<bool> {
    if plist_string(info, "BusProtocol")
        .is_some_and(|value| value.eq_ignore_ascii_case("Disk Image"))
    {
        return Some(false);
    }
    let (_, value) = info.split_once("<key>Internal</key>")?;
    let value = value.trim_start();
    if value.starts_with("<true/>") {
        Some(false)
    } else if value.starts_with("<false/>") {
        Some(true)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn plist_u64(plist: &str, key: &str) -> Option<u64> {
    let key_tag = format!("<key>{key}</key>");
    let idx = plist.find(&key_tag)?;
    let rest = &plist[idx + key_tag.len()..];
    let value = rest.trim_start().strip_prefix("<integer>")?;
    value.split_once("</integer>")?.0.trim().parse().ok()
}

#[cfg(target_os = "macos")]
fn snapshot_count_for_plist(info_plist: &str, deadline: Instant) -> u32 {
    let device = plist_string(info_plist, "DeviceIdentifier").unwrap_or_default();
    if device.is_empty() {
        return tmutil_snapshot_lines(deadline);
    }
    let out = run_cmd_bounded(
        "diskutil",
        &["apfs", "listSnapshots", &device],
        deadline.saturating_duration_since(Instant::now()),
    );
    match out {
        Ok(o) if o.status.success() => {
            let t = String::from_utf8_lossy(&o.stdout);
            t.lines()
                .filter(|l| l.trim_start().starts_with("Name:"))
                .count() as u32
        }
        _ => tmutil_snapshot_lines(deadline),
    }
}

#[cfg(target_os = "macos")]
fn plist_string(plist: &str, key: &str) -> Option<String> {
    let key_tag = format!("<key>{key}</key>");
    let idx = plist.find(&key_tag)?;
    let rest = &plist[idx + key_tag.len()..];
    let value = rest.trim_start().strip_prefix("<string>")?;
    Some(value.split_once("</string>")?.0.trim().to_string())
}

#[cfg(target_os = "macos")]
fn tmutil_snapshot_lines(deadline: Instant) -> u32 {
    run_cmd_bounded(
        "tmutil",
        &["listlocalsnapshots", "/"],
        deadline.saturating_duration_since(Instant::now()),
    )
    .ok()
    .map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter(|l| l.contains("com.apple."))
            .count() as u32
    })
    .unwrap_or(0)
}

fn should_skip_mount(mount: &Path) -> bool {
    let s = mount.to_string_lossy();
    s.starts_with("/System/Volumes/Preboot")
        || s.starts_with("/System/Volumes/Update")
        || s.starts_with("/System/Volumes/xarts")
        || s.starts_with("/System/Volumes/iSCPreboot")
        || s.starts_with("/System/Volumes/Hardware")
        || s.starts_with("/System/Volumes/VM")
        || s.starts_with("/private/var/vm")
        || s == "/dev"
        || s.starts_with("/dev/")
        || s.starts_with("/System/Volumes/CloudStorage")
}

fn mount_preference(mount: &Path) -> u8 {
    let s = mount.to_string_lossy();
    if s == "/System/Volumes/Data" {
        100
    } else if s == "/" {
        90
    } else if s.starts_with("/Volumes/") {
        70
    } else if s.starts_with("/System/Volumes/") {
        20
    } else {
        50
    }
}

fn same_disk(a: &VolumeInfo, b: &VolumeInfo) -> bool {
    if a.mount == b.mount {
        return true;
    }
    let root_pair = boot_pair(&a.mount, &b.mount);
    root_pair && a.total > 0 && a.total == b.total
}

/// Quick Clean can start with only the Home shortcut and unrelated cached mounts.
/// Never show another disk's capacity while the home volume is still unknown.
pub fn home_volume<'a>(volumes: &'a [VolumeInfo], home: Option<&Path>) -> Option<&'a VolumeInfo> {
    let home = home.filter(|path| path.is_absolute());
    volumes
        .iter()
        .filter(|v| v.mount.is_absolute())
        .filter(|v| match home {
            Some(path) => {
                path.starts_with(&v.mount)
                    || (cfg!(target_os = "macos") && v.mount == Path::new("/System/Volumes/Data"))
            }
            None => v.is_boot(),
        })
        .max_by_key(|v| {
            // A measured mount beats a shortcut. A real enclosing mount wins over
            // the boot aliases even when the Data alias has a longer path.
            (
                v.total > 0 || v.offline,
                !v.is_boot(),
                v.mount.components().count(),
            )
        })
        // A disconnected share shadows its parent. It cannot lend its old capacity.
        .filter(|v| !v.offline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn volume_command_deadline_even_if_a_descendant_keeps_output_open() {
        let start = Instant::now();
        let result = run_cmd_bounded(
            "/bin/sh",
            &["-c", "printf ready; printf err >&2; /bin/sleep 2 &"],
            Duration::from_millis(350),
        )
        .unwrap();
        assert_eq!(result.stdout, b"ready");
        assert_eq!(result.stderr, b"err");
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
        let error = run_cmd_bounded("/bin/sleep", &["3"], Duration::from_millis(80)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_millis(1400));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn volume_command_drains_both_streams_past_pipe_capacity() {
        let o=run_cmd_bounded("/bin/sh",&["-c","/bin/dd if=/dev/zero bs=1024 count=384 2>/dev/null; /bin/dd if=/dev/zero bs=1024 count=512 >&2 2>/dev/null; exit 7"],Duration::from_secs(5)).unwrap();
        assert_eq!(o.stdout.len(), 384 * 1024);
        assert_eq!(o.stderr.len(), 512 * 1024);
        assert_eq!(o.status.code(), Some(7));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn volume_command_keeps_draining_after_stdout_closes() {
        let output = run_cmd_bounded(
            "/bin/sh",
            &[
                "-c",
                "printf ready; exec 1>&-; /bin/dd if=/dev/zero bs=1024 count=8192 >&2 2>/dev/null; exit 11",
            ],
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(output.stdout, b"ready");
        assert_eq!(output.stderr.len(), 8 * 1024 * 1024);
        assert!(output.stderr.iter().all(|&b| b == 0));
        assert_eq!(output.status.code(), Some(11));
    }

    #[cfg(unix)]
    #[test]
    fn home_volume_never_borrows_capacity_while_loading() {
        let home = Path::new("/Users/qa");
        let unrelated = vol("Recovery", "/Volumes/Recovery", 800, 123);
        let root = vol("/", "/", 0, 0);
        let placeholder = vol("Home", "/Users/qa", 0, 0);
        let startup = [root, unrelated.clone(), placeholder];
        let chosen = home_volume(&startup, Some(home)).unwrap();
        assert_eq!(chosen.mount, home);
        assert_eq!((chosen.total, chosen.available), (0, 0));
        assert!(home_volume(std::slice::from_ref(&unrelated), Some(home)).is_none());
        assert!(home_volume(&[unrelated], None).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn home_volume_prefers_nested_mounts_over_the_data_alias() {
        let data = vol("System", "/System/Volumes/Data", 1000, 555);
        let boot = vol("Boot", "/", 1000, 500);
        let external = vol("USB", "/Volumes/A", 70, 21);
        let share = vol("Share", "/Volumes/A/Team", 50, 4);
        for list in [
            [data.clone(), boot.clone(), external.clone(), share.clone()],
            [share, external, boot, data],
        ] {
            for (home, expected) in [
                ("/Volumes/A/Team/review", 4),
                ("/Volumes/A/other", 21),
                ("/Volumes/Another", 555),
                ("/Users/qa", 555),
                ("/System/Volumes/Data/Users/qa", 555),
            ] {
                assert_eq!(
                    home_volume(&list, Some(Path::new(home))).unwrap().available,
                    expected,
                    "{home}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn home_volume_disconnected_share_shadows_boot() {
        let mut share = vol("Team", "/work", 400, 200);
        share.offline = true;
        let list = [share, vol("Boot", "/", 100, 10)];
        assert!(home_volume(&list, Some(Path::new("/work/user"))).is_none());
        assert_eq!(
            home_volume(&list, Some(Path::new("/worker")))
                .unwrap()
                .available,
            10
        );
    }

    #[cfg(windows)]
    #[test]
    fn home_volume_uses_the_profile_drive() {
        let volumes = [
            vol("Other", r"D:\", 900, 600),
            vol("Profile", r"C:\", 300, 90),
        ];
        assert_eq!(
            home_volume(&volumes, Some(Path::new(r"C:\Users\qa")))
                .unwrap()
                .available,
            90
        );
        assert!(home_volume(&volumes, Some(Path::new(r"E:\Users\qa"))).is_none());
    }

    #[test]
    fn disconnected_history_only_caps_offline_mounts() {
        let mut recent = Vec::new();
        for n in 0..200 {
            recent = reconcile(&recent, vec![vol("drive", &format!("/mnt/{n}"), 100, 30)]);
        }
        assert_eq!(recent.len(), 65);
        assert_eq!(recent[1].mount, std::path::Path::new("/mnt/198"));
        assert_eq!(recent.iter().filter(|v| !v.offline).count(), 1);
        let live = (0..128)
            .map(|i| vol("live", &format!("/live/{i}"), 500, 10))
            .collect();
        assert_eq!(
            reconcile(&recent, live)
                .iter()
                .filter(|v| !v.offline)
                .count(),
            128
        );
    }

    fn vol(name: &str, mount: &str, total: u64, available: u64) -> VolumeInfo {
        VolumeInfo {
            network: false,
            external: false,
            name: name.into(),
            mount: PathBuf::from(mount),
            total,
            available,
            apfs_consumed: None,
            offline: false,
            snapshot_count: 0,
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn external_flag_distinguishes_internal_usb_and_virtual_disks() {
        for (info, expected) in [
            (
                "<key>Internal</key>  <false/><key>BusProtocol</key><string>USB</string>",
                Some(true),
            ),
            ("<key>Internal</key>\n<true/>", Some(false)),
            (
                "<key>Internal</key><false/><key>BusProtocol</key><string>Disk Image</string>",
                Some(false),
            ),
            ("<key>Internal</key><key>Other</key><false/>", None),
            ("", None),
        ] {
            assert_eq!(external_disk(info), expected);
        }
    }

    #[test]
    fn boot_volume_is_identified_by_its_mount() {
        assert!(!vol("Macintosh HD", "/Volumes/Macintosh HD", 10, 0).is_boot());
        #[cfg(not(windows))]
        assert!(vol("Custom", "/", 123, 45).is_boot());
        assert_eq!(
            vol("Data", "/System/Volumes/Data", 100, 25).is_boot(),
            cfg!(target_os = "macos")
        );
        #[cfg(windows)]
        if let Some(path) = boot_mount() {
            assert!(vol(
                "Custom",
                &path.to_string_lossy().to_ascii_lowercase(),
                100,
                25
            )
            .is_boot());
        }
    }

    #[test]
    fn volume_name_order_handles_cyrillic_and_same_labels() {
        let items = [
            vol("Ящик", "/c", 10, 2),
            vol("архив", "/b", 20, 3),
            vol("Архив", "/a", 20, 3),
            VolumeInfo {
                offline: true,
                ..vol("AAA", "/d", 30, 1)
            },
        ];
        let sorted = VolumeSort::Name.ordered(&items);
        assert_eq!(
            sorted
                .iter()
                .map(|v| v.mount.to_str().unwrap())
                .collect::<Vec<_>>(),
            ["/a", "/b", "/c", "/d"]
        );
        assert!(!same_disk(&items[1], &items[2]));
    }

    #[test]
    fn capacity_order_retains_offline_tail_and_does_not_change_source() {
        let items = [
            vol("A", "/a", 100, 30),
            vol("B", "/b", 200, 180),
            VolumeInfo {
                offline: true,
                ..vol("C", "/c", 500, 20)
            },
            vol("D", "/d", 0, 0),
        ];
        let sorted = VolumeSort::Capacity.ordered(&items);
        assert_eq!(
            sorted.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
            ["B", "A", "D", "C"]
        );
        assert_eq!(items[0].name, "A");
        assert_eq!(VolumeSort::Used.ordered(&items)[0].name, "A");
    }

    #[test]
    fn scan_age_uses_latest_exact_mount_only() {
        let disk = vol("Photos", "/Volumes/Photos", 100, 20);
        let dates = [
            ("/Volumes/Photos", 7),
            ("/Volumes/Photos/Sub", 20),
            ("/Volumes/Photos/", 9),
            ("/Volumes/Photos 2", 15),
        ];
        assert_eq!(disk.last_scan(dates.into_iter()), Some(9));
        assert_eq!(
            disk.last_scan([("/Volumes/Photos", 0), ("/Volumes/Photos/Sub", 30)].into_iter()),
            None
        );
    }

    #[test]
    fn disconnected_mount_shadows_boot_without_lending_stale_capacity() {
        let root = vol("Boot", "/", 1000, 500);
        let ext = vol("Projects", "/Volumes/Projects", 100, 20);
        let previous = [root.clone(), ext.clone()];
        let list = reconcile(&previous, vec![root.clone()]);
        assert!(list[1].offline);
        assert!(match_volume(&list, "/Volumes/Projects/readme").is_none());
        assert_eq!(match_volume(&list, "/").unwrap().name, "Boot");
        assert_eq!(
            match_volume(&list, "/Volumes/Projects 2").unwrap().name,
            "Boot"
        );
        let restored = reconcile(&list, vec![root, ext]);
        assert_eq!(restored.len(), 2);
        assert_eq!(
            match_volume(&restored, "/Volumes/Projects")
                .unwrap()
                .available,
            20
        );
        assert!(!reconcile(
            &previous,
            vec![vol("Data", "/System/Volumes/Data", 1000, 500)]
        )
        .iter()
        .any(|v| v.mount == Path::new("/")));
    }

    #[test]
    fn skips_system_auxiliary_mounts() {
        for path in [
            "/System/Volumes/Preboot",
            "/System/Volumes/Update",
            "/System/Volumes/xarts",
            "/System/Volumes/iSCPreboot",
            "/System/Volumes/Hardware",
            "/System/Volumes/VM",
            "/private/var/vm",
            "/dev",
            "/dev/fd",
            "/System/Volumes/CloudStorage",
        ] {
            assert!(should_skip_mount(Path::new(path)), "expected skip: {path}");
        }
        assert!(!should_skip_mount(Path::new("/")));
        assert!(!should_skip_mount(Path::new("/System/Volumes/Data")));
        assert!(!should_skip_mount(Path::new("/Volumes/External")));
    }

    #[test]
    fn prefers_data_volume_and_dedupes_apfs_pair() {
        assert!(
            mount_preference(Path::new("/System/Volumes/Data")) > mount_preference(Path::new("/"))
        );
        assert!(mount_preference(Path::new("/")) > mount_preference(Path::new("/Volumes/Ext")));
        let root = vol("Macintosh HD", "/", 1000, 400);
        let data = vol("Data", "/System/Volumes/Data", 1000, 400);
        let external = vol("External", "/Volumes/External", 2000, 1000);
        assert!(same_disk(&root, &data));
        assert!(!same_disk(&root, &external));
    }

    #[test]
    fn match_volume_picks_deepest_mount_and_used_prefers_apfs_consumed() {
        let mut root = vol("Macintosh HD", "/", 1000, 400);
        root.apfs_consumed = Some(720);
        let ext = vol("SSD", "/Volumes/SSD", 2000, 500);
        let vols = [root.clone(), ext];

        assert_eq!(root.used(), 720);
        assert_eq!(vols[1].used(), 1500);
        assert_eq!(
            match_volume(&vols, "/Volumes/SSD/Projects").map(|v| v.name.as_str()),
            Some("SSD")
        );
        assert_eq!(
            match_volume(&vols, "/Users/me").map(|v| v.name.as_str()),
            Some("Macintosh HD")
        );
    }
}
