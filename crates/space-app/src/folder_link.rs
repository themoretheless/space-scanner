use std::path::PathBuf;

pub fn parse_link(value: &str) -> Option<PathBuf> {
    if value.len() > 32_768 || value.chars().any(char::is_control) {
        return None;
    }
    let url = url::Url::parse(value).ok()?;
    if url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let path = match url.scheme() {
        "space-scanner" if url.host_str() == Some("open") && matches!(url.path(), "" | "/") => {
            let mut query = url.query_pairs();
            let (key, value) = query.next()?;
            if key != "path" || query.next().is_some() {
                return None;
            }
            PathBuf::from(value.as_ref())
        }
        "file" if url.host_str().is_none() && url.query().is_none() => url.to_file_path().ok()?,
        _ => return None,
    };
    let raw = path.to_str()?;
    if !path.is_absolute()
        || raw.starts_with("//")
        || raw.starts_with(r"\\")
        || raw.chars().any(char::is_control)
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    Some(path)
}
