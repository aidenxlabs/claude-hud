//! Final policy is enforced independently of the renderer.
use regex::{Captures, Regex};
use serde_json::Value;
use std::sync::LazyLock;
use url::Url;
pub fn filter(text: &str, stdin: &Value) -> String {
    static CONTROL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)?|\x1b[ -/]*[0-~]?|[\p{Cc}\x{61c}\x{200e}\x{200f}\x{202a}-\x{202e}\x{2066}-\x{206f}]").unwrap()
    });
    let repo = &stdin["workspace"]["repo"];
    let prefix = (|| {
        let owner = repo["owner"].as_str()?;
        let name = repo["name"].as_str()?;
        let valid = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        (repo["host"] == "github.com" && valid(owner) && valid(name))
            .then(|| format!("https://github.com/{owner}/{name}/"))
    })();
    CONTROL
        .replace_all(text, |cap: &Captures<'_>| {
            let s = &cap[0];
            let sgr = s
                .strip_prefix("\x1b[")
                .and_then(|s| s.strip_suffix('m'))
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit() || b == b';'));
            let link = s
                .strip_prefix("\x1b]8;;")
                .and_then(|s| s.strip_suffix("\x1b\\"))
                .is_some_and(|target| {
                    if target.is_empty() {
                        return true;
                    }
                    if CONTROL.is_match(target) {
                        return false;
                    }
                    Url::parse(target).is_ok_and(|url| {
                        url.scheme() == "file"
                            || prefix
                                .as_ref()
                                .is_some_and(|p| url.as_str() == target && target.starts_with(p))
                    })
                });
            if sgr || link {
                s.to_string()
            } else {
                String::new()
            }
        })
        .into_owned()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_policy() {
        let v =
            serde_json::json!({"workspace":{"repo":{"owner":"a","name":"b","host":"github.com"}}});
        assert_eq!(
            filter("\x1b[2J\u{202e}hi\x1b[35m\x1b]52;;oops\x07", &v),
            "hi\x1b[35m"
        );
        for page in ["https://github.com/a/b/pull/1", "file:///tmp/c"] {
            let s = format!("\x1b]8;;{page}\x1b\\");
            assert_eq!(filter(&s, &v), s);
        }
        for page in [
            "https://github.com/a/b/../../c",
            "file:///tmp/\n",
            "https://github.com/a/ba/",
            "http://example.com",
        ] {
            assert!(filter(&format!("\x1b]8;;{page}\x1b\\"), &v).is_empty());
        }
    }
}
