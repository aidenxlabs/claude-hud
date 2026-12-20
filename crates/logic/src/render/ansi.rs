use regex::Regex;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
pub const RESET: &str = "\x1b[0m";
pub const CLOSE: &str = "\x1b]8;;\x1b\\";
static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))").unwrap()
});
static PICT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Extended_Pictographic}").unwrap());
pub fn strip_ansi(s: &str) -> String {
    ANSI.replace_all(s, "").into_owned()
}
pub fn clean(s: &str) -> String {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\x1b[@-Z\\-_]|[\p{Cc}\x{61c}\x{200e}\x{200f}\x{202a}-\x{202e}\x{2066}-\x{206f}]",
        )
        .unwrap()
    });
    UNSAFE.replace_all(&strip_ansi(s), "").into_owned()
}
pub fn cut(s: &str, n: usize, end: &str) -> String {
    if s.encode_utf16().count() <= n {
        return s.into();
    }
    let mut left = n.saturating_sub(end.encode_utf16().count());
    let mut out = String::new();
    for g in s.graphemes(true) {
        let Some(next) = left.checked_sub(g.encode_utf16().count()) else {
            break;
        };
        left = next;
        out.push_str(g)
    }
    out + end
}
fn cells(g: &str, cjk: bool) -> usize {
    if g.chars().all(char::is_control) {
        return 0;
    }
    let ambiguous = cjk && g.chars().any(|c| {
        matches!(c as u32, 0x2010..=0x2027 | 0x2030..=0x205e | 0x2190..=0x23ff | 0x2460..=0x24ff | 0x2500..=0x27bf)
    });
    if ambiguous || (!g.is_ascii() && PICT.is_match(g)) {
        2
    } else {
        g.width()
    }
}
pub fn measure(s: &str, cjk: bool) -> usize {
    ANSI.replace_all(s, "")
        .graphemes(true)
        .map(|g| cells(g, cjk))
        .sum()
}
pub fn width(s: &str) -> usize {
    measure(s, false)
}
pub fn truncate(s: &str, n: usize) -> String {
    clip(s, n, false)
}
fn link(token: &str, old: bool) -> bool {
    token
        .strip_prefix("\x1b]8;;")
        .map_or(old, |uri| !uri.starts_with(['\x07', '\x1b']))
}
fn clip(s: &str, n: usize, cjk: bool) -> String {
    if measure(s, cjk) <= n {
        return s.into();
    }
    let mut left = n.saturating_sub(3);
    let mut at = 0;
    let mut open = false;
    if left > 0 {
        'outer: for esc in ANSI.find_iter(s).map(Some).chain([None]) {
            let end = esc.map_or(s.len(), |m| m.start());
            for g in s[at..end].graphemes(true) {
                let Some(next) = left.checked_sub(cells(g, cjk)) else {
                    break 'outer;
                };
                left = next;
                at += g.len();
            }
            if let Some(m) = esc {
                open = link(m.as_str(), open);
                at = m.end()
            }
        }
    }
    format!(
        "{}{}{}{RESET}",
        &s[..at],
        if open { CLOSE } else { "" },
        ".".repeat(n.min(3))
    )
}
pub fn wrap(s: &str, n: usize, cjk: bool) -> Vec<String> {
    static SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(" [│|] ").unwrap());
    if measure(s, cjk) <= n {
        return vec![s.into()];
    }
    let mut out = vec![];
    let mut start = 0;
    let mut at = 0;
    let mut open = false;
    let plain = strip_ansi(s);
    let badge_end = if plain.trim_start().starts_with('[') {
        s.find(']').unwrap_or(s.len())
    } else {
        0
    };
    let mut last = 0;
    let mut used = 0;
    for esc in ANSI.find_iter(s).map(Some).chain([None]) {
        let end = esc.map_or(s.len(), |m| m.start());
        if !open {
            for sep in SEP.find_iter(&s[at..end]) {
                let pos = at + sep.start();
                if pos < badge_end {
                    continue;
                }

                let next = at + sep.end();
                let part = measure(&s[last..pos], cjk);
                if used > 0 && used + part > n {
                    out.push(clip(&s[start..before_sep(s, last)], n, cjk));
                    start = last;
                    used = 0;
                }
                used += part + measure(sep.as_str(), cjk);
                last = next;
            }
        }
        if let Some(m) = esc {
            open = link(m.as_str(), open);
            at = m.end()
        }
    }
    if used > 0 && used + measure(&s[last..], cjk) > n {
        out.push(clip(&s[start..before_sep(s, last)], n, cjk));
        start = last;
    }
    if start < s.len() {
        out.push(clip(&s[start..], n, cjk))
    }
    out
}
fn before_sep(s: &str, at: usize) -> usize {
    at - if s[..at].ends_with(" │ ") { 5 } else { 3 }
}
