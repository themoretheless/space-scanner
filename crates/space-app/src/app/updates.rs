//! User-initiated metadata check. Never download or launch a release asset.
use super::{workers::spawn_bg, BgMsg, SpaceApp};
use crate::i18n::t;
use crate::widgets::{caption, secondary};
use eframe::egui;
use semver::Version;
use std::io::Read as _;
use std::process::{Command, Stdio};

const RELEASES: &str = "https://github.com/themoretheless/space-scanner/releases";
const LATEST: &str = "https://api.github.com/repos/themoretheless/space-scanner/releases/latest";
const MAX_REPLY: u64 = 512 * 1024;

#[derive(Debug, PartialEq, Eq, Default)]
pub(super) enum Check {
    #[default]
    Idle,
    Checking,
    NoRelease,
    Current,
    Available(Version),
    Failed,
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn classify(current: &str, payload: &[u8]) -> Check {
    if payload.len() as u64 > MAX_REPLY {
        return Check::Failed;
    }
    let Some(index) = payload.iter().rposition(|&b| b == b'\n') else {
        return Check::Failed;
    };
    let body = &payload[..index];
    let code = &payload[index + 1..];
    if code == b"404" {
        return Check::NoRelease;
    }
    if code != b"200" {
        return Check::Failed;
    }
    let Ok(release) = serde_json::from_slice::<Release>(body) else {
        return Check::Failed;
    };
    let tag = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    let (Ok(latest), Ok(running)) = (Version::parse(tag), Version::parse(current)) else {
        return Check::Failed;
    };
    if release.draft || release.prerelease || !latest.pre.is_empty() || tag.len() > 80 {
        return Check::Failed;
    }
    if latest.cmp_precedence(&running).is_gt() {
        Check::Available(latest)
    } else {
        Check::Current
    }
}

fn request() -> std::io::Result<Check> {
    #[cfg(windows)]
    let exe = std::path::PathBuf::from(
        std::env::var_os("SystemRoot").ok_or(std::io::ErrorKind::NotFound)?,
    )
    .join("System32")
    .join("curl.exe");
    #[cfg(not(windows))]
    let exe = "/usr/bin/curl";
    // -q is first to ignore user curl configuration. The endpoint, user agent
    // and release page are fixed, and server-supplied links are never followed.
    let mut child = Command::new(exe)
        .args([
            "-q",
            "--proto",
            "=https",
            "--silent",
            "--connect-timeout",
            "4",
            "--max-time",
            "12",
            "--user-agent",
            "SpaceScanner",
            "--header",
            "Accept: application/vnd.github+json",
            "--write-out",
            "\n%{http_code}",
            LATEST,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped")
        .take(MAX_REPLY + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_REPLY {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    if !status.success() {
        return Ok(Check::Failed);
    }
    Ok(classify(env!("CARGO_PKG_VERSION"), &bytes))
}

impl SpaceApp {
    pub(super) fn update_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.update_check != Check::Checking,
                    secondary("Check for updates"),
                )
                .on_hover_text(t("Request the latest public release from GitHub"))
                .clicked()
            {
                let tx = self.bg_tx.clone();
                let ctx = ui.ctx().clone();
                self.update_check = Check::Checking;
                if spawn_bg("space-updates", move || {
                    let _ = tx.send(BgMsg::UpdateChecked(request().unwrap_or(Check::Failed)));
                    ctx.request_repaint();
                })
                .is_err()
                {
                    self.update_check = Check::Failed;
                }
            }
            if self.update_check == Check::Checking {
                ui.spinner();
            }
            ui.hyperlink_to(t("GitHub releases"), RELEASES);
        });
        let text = match &self.update_check {
            Check::Idle | Check::Checking => return,
            Check::NoRelease => t("No public release found on GitHub.").to_owned(),
            Check::Current => t("No newer stable release found.").to_owned(),
            Check::Available(v) => crate::tr!("Version {} is available.", v),
            Check::Failed => {
                t("Update check failed. Check your connection or open GitHub releases.").to_owned()
            }
        };
        ui.label(caption(text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_check_rejects_errors_and_only_accepts_newer_stable_versions() {
        let compare = |s: &str| classify("0.9.1", s.as_bytes());
        assert_eq!(compare("{}\n404"), Check::NoRelease);
        for bad in ["{}\n403", "{}\n500", "{}\n200", "not json\n200", ""] {
            assert_eq!(compare(bad), Check::Failed);
        }
        for (tag, draft, pre, expected) in [
            (
                "v0.10.0",
                false,
                false,
                Check::Available(Version::new(0, 10, 0)),
            ),
            ("0.9.1+1", false, false, Check::Current),
            ("0.8.9", false, false, Check::Current),
            ("0.11.0", true, false, Check::Failed),
            ("0.11.0", false, true, Check::Failed),
            ("1.0.0-rc.1", false, false, Check::Failed),
            ("latest", false, false, Check::Failed),
        ] {
            let json = serde_json::json!({"tag_name":tag,"draft":draft,"prerelease":pre,"html_url":"file:///x"});
            assert_eq!(compare(&format!("{json}\n200")), expected);
        }
        assert_eq!(
            classify("0.9.1", &vec![0; MAX_REPLY as usize + 1]),
            Check::Failed
        );
    }
    #[test]
    #[ignore = "read-only network request to the public repository"]
    fn live_update_check() {
        let result = request().unwrap();
        eprintln!("release check {result:?}");
        assert!(matches!(
            result,
            Check::NoRelease | Check::Current | Check::Available(_)
        ));
    }
}
