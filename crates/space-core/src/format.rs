use humansize::{format_size, BINARY};

pub fn format_bytes(bytes: u64) -> String {
    format_size(bytes, BINARY)
}

/// Howard Hinnant's civil-from-days conversion (days since 1970-01-01).
pub fn utc_date(unix: u64) -> (i64, u32, u32) {
    let days = (unix / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y, m as u32, d as u32)
}

pub(crate) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        // Strip XML 1.0 illegal control characters and noncharacters.
        if (c < '\x20' && !matches!(c, '\t' | '\n' | '\r'))
            || c == '\x7F'
            || matches!(c, '\u{FFFE}' | '\u{FFFF}')
        {
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}
