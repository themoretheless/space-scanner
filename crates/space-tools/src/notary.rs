//! Local readiness check. This command never signs, uploads or reads credentials.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn issues(details: &str, entitlements: &Value) -> Vec<&'static str> {
    let value = |field: &str| details.lines().find_map(|line| line.strip_prefix(field));
    let mut problems = Vec::new();
    if value("Identifier=") != Some("com.themoretheless.space-scanner") {
        problems.push("Unexpected bundle identifier");
    }
    if !value("Authority=").is_some_and(|a| a.starts_with("Developer ID Application: "))
        || !value("TeamIdentifier=")
            .is_some_and(|id| id.len() == 10 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        problems.push("Developer ID Application signature required");
    }
    if !value("CodeDirectory ").is_some_and(|line| {
        line.split_whitespace().any(|word| {
            word.starts_with("flags=") && word.split(['(', ',', ')']).any(|f| f == "runtime")
        })
    }) {
        problems.push("Hardened Runtime required");
    }
    if !value("Timestamp=").is_some_and(|s| !s.is_empty() && s != "none") {
        problems.push("Secure timestamp required");
    }
    if !entitlements.is_object()
        || entitlements
            .get("com.apple.security.get-task-allow")
            .is_some_and(|v| v != false)
    {
        problems.push("Remove the debugging entitlement");
    }
    problems
}

fn read_entitlements(bytes: &[u8]) -> Result<Value> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    let mut child = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let write = child.stdin.take().context("plutil input")?.write_all(bytes);
    let output = child.wait_with_output()?;
    write?;
    ensure!(output.status.success(), "Unreadable signing entitlements");
    Ok(serde_json::from_slice(&output.stdout)?)
}

pub(super) fn check(app: &Path, inspect: bool) -> Result<()> {
    ensure!(cfg!(target_os = "macos"), "Run notary-check on macOS");
    let app = app.canonicalize().context("Missing app bundle")?;
    ensure!(
        app.extension().is_some_and(|ext| ext == "app")
            && app.join("Contents/MacOS/SpaceScanner").is_file(),
        "Expected a Space Scanner app bundle"
    );
    let codesign = |args: &[&str]| {
        Command::new("/usr/bin/codesign")
            .args(args)
            .arg(&app)
            .env("LC_ALL", "C")
            .output()
    };
    ensure!(
        codesign(&["--verify", "--deep", "--strict"])?
            .status
            .success(),
        "Bundle integrity check failed"
    );
    let info = codesign(&["--display", "--verbose=4"])?;
    let ent = codesign(&["--display", "--entitlements", "-", "--xml"])?;
    ensure!(
        info.status.success() && ent.status.success(),
        "Cannot read code signature"
    );
    let mut blockers = issues(
        &String::from_utf8(info.stderr)?,
        &read_entitlements(&ent.stdout)?,
    );
    for tool in ["notarytool", "stapler"] {
        if !Command::new("/usr/bin/xcrun")
            .args(["--find", tool])
            .output()?
            .status
            .success()
        {
            blockers.push(if tool == "notarytool" {
                "Missing notarytool"
            } else {
                "Missing stapler"
            });
        }
    }
    let ready = blockers.is_empty();
    println!(
        "{}",
        json!({"ready":ready,"submitted":false,"blockers":blockers})
    );
    ensure!(inspect || ready, "Local notary checks failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const SIGNED:&str="Identifier=com.themoretheless.space-scanner\nTeamIdentifier=ABCDEF1234\nAuthority=Developer ID Application: Fixture\nCodeDirectory v=20500 size=123 flags=0x10000(runtime)\nTimestamp=2026-12-22";
    #[test]
    fn notary_demands_identity_runtime_timestamp_and_non_debug_entitlements() {
        assert!(issues(SIGNED, &json!({})).is_empty());
        assert!(issues(SIGNED, &json!({"com.apple.security.get-task-allow":false})).is_empty());
        for bad in [
            "com.themoretheless",
            "Developer ID Application: ",
            "ABCDEF1234",
            "runtime",
            "Timestamp=",
        ] {
            assert_eq!(
                issues(&SIGNED.replace(bad, "invalid"), &json!({})).len(),
                1,
                "{bad}"
            );
        }
        for enabled in [json!(true), json!(1), json!("true")] {
            assert_eq!(
                issues(
                    SIGNED,
                    &json!({"com.apple.security.get-task-allow":enabled})
                )
                .len(),
                1
            );
        }
        assert_eq!(issues("Identifier=com.themoretheless.space-scanner\nSignature=adhoc\nTeamIdentifier=not set",&json!({})).len(),3);
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn notary_plist_rejects_unreadable_or_debug_entitlements() {
        let ent=read_entitlements(br#"<plist version="1.0"><dict><key>com.apple.security.get-task-allow</key><true/></dict></plist>"#).unwrap();
        assert_eq!(issues(SIGNED, &ent), ["Remove the debugging entitlement"]);
        assert!(read_entitlements(b"not a plist").is_err());
    }
}
