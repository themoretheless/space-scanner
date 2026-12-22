use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

pub(super) fn compile_globs(patterns: &[String]) -> Result<Option<GlobSet>, String> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut globs = GlobSetBuilder::new();
    for raw in patterns {
        let pattern = raw.strip_prefix("./").unwrap_or(raw);
        if pattern.is_empty() || pattern.starts_with('/') || pattern.split('/').any(|s| s == "..") {
            return Err(format!("expected a root-relative glob: {raw}"));
        }
        let anchored = if raw.contains('/') {
            pattern.to_owned()
        } else {
            format!("**/{pattern}")
        };
        globs.add(
            GlobBuilder::new(&anchored)
                .literal_separator(true)
                .backslash_escape(true)
                .build()
                .map_err(|e| format!("invalid exclusion {raw}: {e}"))?,
        );
    }
    globs.build().map(Some).map_err(|e| e.to_string())
}
