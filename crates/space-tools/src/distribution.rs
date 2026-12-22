//! Assemble distribution files locally without replacing prior artifacts.
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn destination(path: &Path, extension: &str) -> Result<PathBuf> {
    ensure!(
        path.extension().is_some_and(|e| e == extension),
        "Expected a .{extension} output file"
    );
    let path = std::path::absolute(path)?;
    ensure!(
        !path.try_exists()? && !path.is_symlink(),
        "Output already exists: {}",
        path.display()
    );
    let parent = path.parent().context("Missing output directory")?;
    ensure!(parent.is_dir(), "Create the output directory first");
    Ok(path)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn dmg(_app: &Path, output: &Path) -> Result<()> {
    destination(output, "dmg")?;
    anyhow::bail!("Creating a disk image requires macOS")
}

#[cfg(target_os = "macos")]
pub(super) fn dmg(app: &Path, output: &Path) -> Result<()> {
    use std::{os::unix::fs::symlink, process::Command};
    let out = destination(output, "dmg")?;
    let app = app.canonicalize().context("Missing app bundle")?;
    ensure!(
        app.extension().is_some_and(|e| e == "app")
            && app.join("Contents/MacOS/SpaceScanner").is_file()
            && app.join("Contents/rules").is_dir(),
        "Expected a Space Scanner app with bundled rules"
    );
    let parent = out.parent().context("Missing output directory")?;
    ensure!(
        !parent.canonicalize()?.starts_with(&app),
        "Keep the image outside the app"
    );
    let work = tempfile::tempdir_in(parent)?;
    let contents = work.path().join("contents");
    fs::create_dir(&contents)?;
    let staged = contents.join("SpaceScanner.app");
    let image = work.path().join("image.dmg");
    ensure!(
        Command::new("/usr/bin/ditto")
            .arg(&app)
            .arg(&staged)
            .status()?
            .success(),
        "Could not stage the app"
    );
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&staged)
            .status()?
            .success(),
        "Invalid staged signature"
    );
    symlink("/Applications", contents.join("Applications"))?;
    ensure!(
        Command::new("/usr/bin/hdiutil")
            .args([
                "create",
                "-quiet",
                "-format",
                "UDZO",
                "-fs",
                "HFS+",
                "-volname",
                "Space Scanner",
                "-srcfolder"
            ])
            .arg(contents)
            .arg(&image)
            .status()?
            .success(),
        "Disk image creation failed"
    );
    ensure!(
        Command::new("/usr/bin/hdiutil")
            .args(["verify", "-quiet"])
            .arg(&image)
            .status()?
            .success(),
        "Disk image verification failed"
    );
    // Publish atomically within the output filesystem, never overwriting a
    // file that appeared while hdiutil was working.
    fs::hard_link(image, &out)?;
    println!("Created {}", out.display());
    Ok(())
}

pub(super) const MINIMUM_SYSTEM: &str = "13.0";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "https://github.com/themoretheless/space-scanner";

fn image_arch(path: &Path) -> Result<&'static str> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() != 0,
        "Expected a nonempty regular disk image"
    );
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Missing image name")?;
    ["arm64", "x86_64", "universal"]
        .into_iter()
        .find(|arch| name == format!("SpaceScanner-{VERSION}-{arch}.dmg"))
        .with_context(|| format!("Expected SpaceScanner-{VERSION}-<arm64|x86_64|universal>.dmg"))
}

fn sha256(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(text, "{byte:02x}")?;
    }
    Ok(text)
}

fn write_new(out: &Path, data: &str) -> Result<()> {
    use std::io::Write;
    let mut tmp =
        tempfile::NamedTempFile::new_in(out.parent().context("Missing output directory")?)?;
    tmp.write_all(data.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(out)?;
    println!("Created {}", out.display());
    Ok(())
}

pub(super) fn cask(image: &Path, output: &Path) -> Result<()> {
    let out = destination(output, "rb")?;
    ensure!(
        out.file_name().is_some_and(|f| f == "space-scanner.rb"),
        "Cask filename must match the space-scanner token"
    );
    let arch = image_arch(image)?;
    let restriction = if arch == "universal" {
        String::new()
    } else {
        format!("  depends_on arch: :{arch}\n")
    };
    let digest = sha256(image)?;
    let text = format!(
        r#"cask "space-scanner" do
  version "{VERSION}"
  sha256 "{digest}"

  url "{REPO}/releases/download/v#{{version}}/SpaceScanner-#{{version}}-{arch}.dmg"
  name "Space Scanner"
  desc "Disk usage visualizer and local cleanup tool"
  homepage "{REPO}"

{restriction}  depends_on macos: :ventura

  app "SpaceScanner.app"
end
"#
    );
    write_new(&out, &text)
}

/// Generate an unsigned local draft. All interpolated data is constrained to
/// workspace version numbers, a known architecture and fixed-format metadata.
pub(super) fn appcast(image: &Path, output: &Path) -> Result<()> {
    let out = destination(output, "xml")?;
    let arch = image_arch(image)?;
    let meta = fs::metadata(image)?;
    let length = meta.len();
    let when: chrono::DateTime<chrono::Utc> = meta.modified()?.into();
    let date = when.to_rfc2822();
    let hardware = if arch == "arm64" {
        "      <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>\n"
    } else {
        ""
    };
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Unsigned local draft. Sign the final enclosure before distribution. -->
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Space Scanner for macOS</title>
    <link>{REPO}/releases</link>
    <description>Space Scanner releases for {arch}</description>
    <item>
      <title>Space Scanner {VERSION}</title>
      <sparkle:version>{VERSION}</sparkle:version>
      <sparkle:shortVersionString>{VERSION}</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>{MINIMUM_SYSTEM}</sparkle:minimumSystemVersion>
{hardware}      <pubDate>{date}</pubDate>
      <enclosure url="{REPO}/releases/download/v{VERSION}/SpaceScanner-{VERSION}-{arch}.dmg" length="{length}" type="application/octet-stream"/>
    </item>
  </channel>
</rss>
"#
    );
    write_new(&out, &text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appcast_uses_actual_size_architecture_and_matching_versions_without_fake_signature() {
        for arch in ["arm64", "universal", "x86_64"] {
            let dir = tempfile::tempdir().unwrap();
            let image = dir
                .path()
                .join(format!("SpaceScanner-{VERSION}-{arch}.dmg"));
            let output = dir.path().join("appcast.xml");
            fs::write(&image, b"test image").unwrap();
            appcast(&image, &output).unwrap();
            let text = fs::read_to_string(&output).unwrap();
            assert!(text.contains(&format!("<sparkle:version>{VERSION}</sparkle:version>")));
            assert!(text.contains(&format!(
                "/v{VERSION}/SpaceScanner-{VERSION}-{arch}.dmg\" length=\"10\""
            )));
            assert!(text.contains(&format!(
                "<sparkle:minimumSystemVersion>{MINIMUM_SYSTEM}</sparkle:minimumSystemVersion>"
            )));
            assert_eq!(text.contains("hardwareRequirements>arm64"), arch == "arm64");
            assert!(text.contains("Unsigned local draft") && !text.contains("edSignature"));
            assert!(appcast(&image, &output).is_err());
            assert_eq!(fs::read_to_string(output).unwrap(), text);
        }
    }
    #[test]
    fn cask_binds_the_digest_version_arch_and_install_name() {
        for arch in ["arm64", "x86_64", "universal"] {
            let dir = tempfile::tempdir().unwrap();
            let image = dir
                .path()
                .join(format!("SpaceScanner-{VERSION}-{arch}.dmg"));
            let out = dir.path().join("space-scanner.rb");
            fs::write(&image, b"abc").unwrap();
            cask(&image, &out).unwrap();
            let text = fs::read_to_string(&out).unwrap();
            assert!(
                text.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
            );
            assert!(text.contains(&format!("version \"{VERSION}\"")));
            assert!(text.contains("app \"SpaceScanner.app\""));
            assert_eq!(text.contains("depends_on arch:"), arch != "universal");
            assert!(text.contains("depends_on macos: :ventura"));
            assert!(text.contains(&format!("-{arch}.dmg")));
            assert!(cask(&image, &out).is_err());
        }
    }
    #[test]
    fn cask_rejects_changed_version_blank_input_and_wrong_name() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("SpaceScanner-0.0.0-arm64.dmg");
        let out = dir.path().join("space-scanner.rb");
        fs::write(&image, b"abc").unwrap();
        assert!(cask(&image, &out).is_err());
        let expected = dir.path().join(format!("SpaceScanner-{VERSION}-arm64.dmg"));
        fs::write(&expected, b"").unwrap();
        assert!(cask(&expected, &out).is_err());
        assert!(!out.exists());
    }
    #[test]
    fn dmg_refuses_missing_input_existing_images_and_wrong_extension() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("release.dmg");
        assert!(dmg(&tmp.path().join("missing.app"), &path).is_err());
        assert!(!path.exists());
        assert!(destination(&tmp.path().join("release.zip"), "dmg").is_err());
        fs::write(&path, b"existing").unwrap();
        assert!(destination(&path, "dmg").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"existing");
        #[cfg(unix)]
        {
            let link = tmp.path().join("link.dmg");
            std::os::unix::fs::symlink(tmp.path().join("missing"), &link).unwrap();
            assert!(destination(&link, "dmg").is_err());
        }
    }
}
