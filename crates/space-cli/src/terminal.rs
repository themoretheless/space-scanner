//! Only decorate human-readable results on a terminal. Progress goes to
//! stderr and never includes user-controlled filenames.
use space_core::{format_bytes, ScanProgress};
use std::io::{self, IsTerminal, Write};

use std::borrow::Cow;
use std::fmt;
use std::sync::LazyLock;

static INTERACTIVE: LazyLock<bool> = LazyLock::new(|| io::stdout().is_terminal());
static COLOR: LazyLock<bool> = LazyLock::new(|| {
    allow_color(
        *INTERACTIVE,
        std::env::var_os("NO_COLOR").is_some(),
        std::env::var_os("TERM").as_deref() == Some("dumb".as_ref()),
    )
});

fn allow_color(tty: bool, disabled: bool, dumb: bool) -> bool {
    tty && !disabled && !dumb
}

struct Size {
    text: String,
    color: bool,
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.color {
            f.write_str("\x1b[36m")?;
        }
        f.pad(&self.text)?;
        if self.color {
            f.write_str("\x1b[0m")?;
        }
        Ok(())
    }
}

pub(super) fn size(bytes: u64) -> impl fmt::Display {
    Size {
        text: format_bytes(bytes),
        color: *COLOR,
    }
}

fn safe_label(text: &str, tty: bool) -> Cow<'_, str> {
    if tty && text.chars().any(char::is_control) {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if c.is_control() {
                out.extend(c.escape_default());
            } else {
                out.push(c);
            }
        }
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}
pub(super) fn label(text: &str) -> Cow<'_, str> {
    safe_label(text, *INTERACTIVE)
}

#[derive(Default)]
pub(super) struct Progress {
    width: usize,
}

impl Progress {
    pub(super) fn start(label: &str) -> Option<Self> {
        if !io::stderr().is_terminal() {
            return None;
        }
        let mut progress = Self::default();
        progress.line(&format!("{label} …"));
        Some(progress)
    }

    pub(super) fn line(&mut self, text: &str) {
        let mut err = io::stderr().lock();
        let _ = write!(err, "\r{text:<width$}", width = self.width);
        self.width = text.chars().count();
        let _ = err.flush();
    }

    pub(super) fn scan(&mut self, p: &ScanProgress) {
        let rate = p
            .files_per_second()
            .map(|r| format!(" · {r:.0} files/s"))
            .unwrap_or_default();
        let eta = p
            .eta()
            .map(|eta| format!(" · ~{}s", eta.as_secs().max(1)))
            .unwrap_or_default();
        self.line(&format!(
            "scan {} files · {}{rate}{eta}",
            p.files_seen,
            format_bytes(p.bytes_seen)
        ));
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        let _ = writeln!(io::stderr());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_is_conditional_and_ansi_does_not_change_width() {
        assert!(allow_color(true, false, false));
        for args in [
            (true, true, false),
            (false, false, false),
            (true, false, true),
        ] {
            assert!(!allow_color(args.0, args.1, args.2));
        }
        let mut n = Size {
            text: "1 B".into(),
            color: true,
        };
        assert_eq!(format!("{n:>6}"), "\x1b[36m   1 B\x1b[0m");
        n.color = false;
        assert_eq!(format!("{n:>6}"), "   1 B");
        let raw = "Сеть\x1b[31m\n";
        assert_eq!(safe_label(raw, false), raw);
        assert_eq!(safe_label(raw, true), "Сеть\\u{1b}[31m\\n");
    }
}
