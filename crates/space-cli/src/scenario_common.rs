use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct SizeStats {
    pub disk_bytes: u64,
    pub apparent_bytes: u64,
    pub files: u64,
}

#[derive(Default)]
struct HardlinkSet {
    #[cfg(unix)]
    seen: HashSet<(u64, u64)>,
}

impl HardlinkSet {
    fn count(&mut self, meta: &fs::Metadata) -> (u64, u64) {
        let len = meta.len();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() > 1 && !self.seen.insert((meta.dev(), meta.ino())) {
                return (0, 0);
            }
            let allocated = meta.blocks().saturating_mul(512);
            let disk = if allocated == 0 && len <= 4096 {
                len
            } else {
                len.min(allocated)
            };
            (disk, len)
        }
        #[cfg(not(unix))]
        {
            (len, len)
        }
    }
}

pub fn user_home() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let raw = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .ok_or("HOME/USERPROFILE is not set")?;
    Ok(PathBuf::from(raw))
}

#[derive(Debug, Serialize)]
struct Warning {
    path: String,
    error: String,
}

/// IO failures are counted even when the affected entry is below the reporting
/// threshold. Keep the sample small on machines with many restricted folders.
#[derive(Debug, Default, Serialize)]
pub struct Coverage {
    incomplete: bool,
    pub errors: u64,
    warnings: Vec<Warning>,
}

impl Coverage {
    pub fn print_warnings(&self) {
        if self.incomplete {
            println!(
                "Incomplete inventory ({} I/O errors). Totals are lower bounds.",
                self.errors
            );
            for warning in &self.warnings {
                println!("  {} — {}", warning.path.escape_debug(), warning.error);
            }
        }
    }
}

#[derive(Default)]
pub struct Inventory {
    seen: HashSet<PathBuf>,
    pub coverage: Coverage,
}

impl Inventory {
    fn checked<T>(&mut self, path: &Path, result: std::io::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.coverage.incomplete = true;
                self.coverage.errors = self.coverage.errors.saturating_add(1);
                if self.coverage.warnings.len() < 8 {
                    self.coverage.warnings.push(Warning {
                        path: path.to_string_lossy().into_owned(),
                        error: error.to_string(),
                    });
                }
                None
            }
        }
    }

    // Missing optional software is normal. After discovery, an entry going
    // missing during traversal is a real gap in the inventory.
    fn candidate(&mut self, path: &Path) -> Option<fs::Metadata> {
        match fs::symlink_metadata(path) {
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                None
            }
            result => self.checked(path, result),
        }
    }

    pub fn is_dir(&mut self, path: &Path) -> bool {
        self.candidate(path).is_some_and(|meta| meta.is_dir())
    }

    pub fn read_dir(&mut self, dir: &Path) -> Option<fs::ReadDir> {
        self.checked(dir, fs::read_dir(dir))
    }

    pub fn next_entry(&mut self, dir: &Path, read: &mut fs::ReadDir) -> Option<fs::DirEntry> {
        read.find_map(|result| self.checked(dir, result))
    }

    pub fn file_type(&mut self, entry: &fs::DirEntry) -> Option<fs::FileType> {
        match entry.file_type() {
            Ok(ft) => Some(ft),
            Err(e) => self.checked(&entry.path(), Err(e)),
        }
    }

    pub fn dev_project_roots(&mut self, home: &Path) -> Vec<PathBuf> {
        let rels = [
            "Projects",
            "Source",
            "Sources",
            "Developer",
            "src",
            "repos",
            "code",
            "work",
            "workspace",
            "Documents/Projects",
            "Documents/Source",
            "Documents/Sources",
            "RiderProjects",
            "IdeaProjects",
            "WebstormProjects",
            "PycharmProjects",
            "CLionProjects",
            "GolandProjects",
        ];
        let mut seen = HashSet::new();
        let mut roots = Vec::new();
        for rel in rels {
            let p = home.join(rel);
            if !self.is_dir(&p) {
                continue;
            }
            let key = p.canonicalize().unwrap_or_else(|_| p.clone());
            if seen.insert(key) {
                roots.push(p);
            }
        }
        roots
    }

    /// Measure allocated on-disk bytes (with hardlink dedup) and apparent bytes
    /// without following symlinks.
    pub fn measure_path(&mut self, path: &Path) -> Option<SizeStats> {
        let meta = self.candidate(path)?;
        if meta.file_type().is_symlink() {
            return None;
        }
        let key = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        if !self.seen.insert(key) {
            return None;
        }
        let mut hardlinks = HardlinkSet::default();
        let mut stats = SizeStats::default();
        if meta.is_file() {
            let (disk, apparent) = hardlinks.count(&meta);
            return Some(SizeStats {
                disk_bytes: disk,
                apparent_bytes: apparent,
                files: 1,
            });
        }
        if !meta.is_dir() {
            return None;
        }

        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Some(mut entries) = self.read_dir(&dir) else {
                continue;
            };
            while let Some(entry) = self.next_entry(&dir, &mut entries) {
                let Some(ft) = self.file_type(&entry) else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    stack.push(entry.path());
                } else if ft.is_file() {
                    let m = match entry.metadata() {
                        Ok(m) if m.is_file() => m,
                        Ok(_) => continue,
                        Err(error) => {
                            self.checked::<()>(&entry.path(), Err(error));
                            continue;
                        }
                    };
                    let (disk, apparent) = hardlinks.count(&m);
                    stats.disk_bytes = stats.disk_bytes.saturating_add(disk);
                    stats.apparent_bytes = stats.apparent_bytes.saturating_add(apparent);
                    stats.files = stats.files.saturating_add(1);
                }
            }
        }
        Some(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_sample_is_bounded_but_count_includes_all_failures() {
        let mut inventory = Inventory::default();
        for i in 0..20 {
            inventory.checked::<()>(
                &PathBuf::from(i.to_string()),
                Err(std::io::ErrorKind::PermissionDenied.into()),
            );
        }
        assert_eq!(inventory.coverage.errors, 20);
        assert!(inventory.coverage.incomplete);
        assert_eq!(inventory.coverage.warnings.len(), 8);
        assert_eq!(inventory.coverage.warnings[0].path, "0");
    }
}
