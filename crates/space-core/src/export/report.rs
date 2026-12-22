//! Portable, script-free reports for a single folder. No other folders are walked.
use crate::format::{format_bytes, utc_date, xml_escape};
use crate::tree::{NodeId, SizeMode, SpaceTree};
use std::fmt::Write as _;

#[derive(Clone, Copy)]
pub enum ReportLanguage {
    En,
    Ru,
}

impl ReportLanguage {
    fn text(self, en: &'static str, ru: &'static str) -> &'static str {
        match self {
            Self::En => en,
            Self::Ru => ru,
        }
    }
    fn mode(self, mode: SizeMode) -> &'static str {
        match mode {
            SizeMode::OnDisk => self.text("On disk", "На диске"),
            SizeMode::Apparent => self.text("Logical size", "Логический размер"),
        }
    }
}

fn timestamp(unix: u64) -> String {
    if unix == 0 {
        return "—".into();
    }
    let (year, month, day) = utc_date(unix);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        unix / 3600 % 24,
        unix / 60 % 60
    )
}

/// Plain text suitable for pasting into a message. Even skipped paths and
/// folder names can contain sensitive data, so include only aggregate facts.
pub fn email_body(
    tree: &SpaceTree,
    dir: NodeId,
    mode: SizeMode,
    language: ReportLanguage,
) -> String {
    let t = |en, ru| language.text(en, ru);
    let Some(folder) = tree.try_node(dir) else {
        return String::new();
    };
    let mut body = format!(
        "{} · {}\n{} · {}\n{} {}\n",
        t("Space Scanner summary", "Сводка Space Scanner"),
        timestamp(tree.scanned_at_unix),
        language.mode(mode),
        format_bytes(folder.size(mode)),
        t(
            "Files indexed in this folder and its subfolders",
            "Проиндексировано файлов в папке и её подпапках"
        ),
        folder.file_count
    );
    let largest = tree.top_children(dir, mode, 1);
    if let Some(child) = largest.first().and_then(|&id| tree.try_node(id)) {
        let _ = writeln!(
            body,
            "{} · {}",
            t("Largest direct entry", "Самый большой объект в папке"),
            format_bytes(child.size(mode))
        );
    }
    if tree.skipped_errors > 0 || tree.max_depth.is_some() || folder.permission_denied {
        let _ = writeln!(
            body,
            "{}",
            t(
                "The scan was incomplete. Actual totals may be higher.",
                "Сканирование неполное. Фактический объём может быть больше."
            )
        );
    }
    if tree.include_hidden == Some(false) {
        let _ = writeln!(
            body,
            "{}",
            t(
                "The scan excluded dot-prefixed names.",
                "Имена с точкой в начале пропущены."
            )
        );
    }
    body
}

/// Top direct children of the folder, by size. Use zero for all rows.
pub fn report_html(
    tree: &SpaceTree,
    dir: NodeId,
    mode: SizeMode,
    limit: usize,
    language: ReportLanguage,
) -> String {
    let t = |en, ru| language.text(en, ru);
    let title = t("Storage report", "Отчёт о занятом месте");
    let lang = t("en", "ru");
    let path = xml_escape(&tree.path_string(dir));
    let folder = tree.try_node(dir);
    let bytes = folder.map_or(0, |n| n.size(mode));
    let files = folder.map_or(0, |n| n.file_count);
    let count = tree.children(dir).len();
    let rows = tree.top_children(dir, mode, if limit == 0 { usize::MAX } else { limit });
    let mut out = format!(
        r#"<!doctype html>
<html lang="{lang}"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title} · Space Scanner</title><style>{}</style></head>
<body><main>
<header><strong><i></i>Space Scanner</strong><span>{}</span></header>
<h1>{title}</h1><p class="path"><bdi>{path}</bdi></p>
<dl><div><dt>{}</dt><dd title="{bytes} B">{}</dd></div>
<div><dt>{}</dt><dd>{files}</dd></div>
<div><dt>{}</dt><dd>{} / {count}</dd></div></dl>
"#,
        include_str!("report.css"),
        timestamp(tree.scanned_at_unix),
        language.mode(mode),
        format_bytes(bytes),
        t("Files", "Файлов"),
        t("Rows shown", "Показано строк"),
        rows.len()
    );
    if tree.skipped_errors > 0
        || tree.max_depth.is_some()
        || folder.is_some_and(|n| n.permission_denied)
    {
        let _ = write!(
            out,
            r#"<aside><strong>{}</strong> · {} {}"#,
            t("Partial scan", "Неполное сканирование"),
            t("Scan errors", "Ошибок сканирования"),
            tree.skipped_errors
        );
        if let Some(depth) = tree.max_depth {
            let _ = write!(
                out,
                " · {} {depth}",
                t("Depth limit", "Ограничение глубины")
            );
        }
        out.push_str("</aside>\n");
    }
    let visibility = match tree.include_hidden {
        Some(true) => t(
            "Dot-prefixed names allowed by the scan profile",
            "Профиль учитывает имена с точкой в начале",
        ),
        Some(false) => t(
            "Dot-prefixed names excluded by the scan profile",
            "Профиль пропускает имена с точкой в начале",
        ),
        None => t(
            "Hidden file policy is mixed or unknown",
            "Учёт скрытых файлов различается или неизвестен",
        ),
    };
    let _ = writeln!(out, "<small>{visibility}</small>");
    if rows.is_empty() {
        let _ = writeln!(
            out,
            "<p>{}</p>",
            t(
                "No indexed items in this folder.",
                "В этой папке нет проиндексированных объектов."
            )
        );
    } else {
        let _ = writeln!(
            out,
            r#"<table><caption>{}</caption><thead><tr><th scope="col">{}</th><th scope="col">{}</th><th scope="col">{}</th></tr></thead><tbody>"#,
            t("Folder contents by size", "Содержимое папки по размеру"),
            t("Name", "Имя"),
            t("Size", "Размер"),
            t("Share", "Доля")
        );
        for id in rows {
            let Some(node) = tree.try_node(id) else {
                continue;
            };
            let size = node.size(mode);
            let share = if bytes == 0 {
                0.
            } else {
                size as f64 * 100. / bytes as f64
            };
            let kind = if node.permission_denied {
                t("Access denied", "Нет доступа")
            } else if node.synthetic {
                t("Grouped files", "Группа файлов")
            } else if node.is_dir {
                t("Folder", "Папка")
            } else {
                t("File", "Файл")
            };
            let name = if node.synthetic {
                format!("{} {}", t("Small files", "Мелкие файлы"), node.file_count)
            } else {
                xml_escape(&node.name)
            };
            let _ = writeln!(
                out,
                r#"<tr><th scope="row"><bdi>{name}</bdi><small>{kind}</small></th><td title="{size} B">{}</td><td><span aria-hidden="true"><i style="width:{:.3}%"></i></span>{share:.1}%</td></tr>"#,
                format_bytes(size),
                share.clamp(0., 100.)
            );
        }
        out.push_str("</tbody></table>\n");
    }
    let _ = writeln!(
        out,
        "<footer>{}</footer></main></body></html>",
        t(
            "Sizes reflect the saved scan. Files may have changed.",
            "Размеры приведены на момент сканирования. Файлы могли измениться."
        )
    );
    out
}
