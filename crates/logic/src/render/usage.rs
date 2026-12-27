use super::*;
use chrono::{DateTime, NaiveDateTime, Offset, Timelike};
pub(super) fn tokens(n: f64) -> String {
    if n >= 1e6 {
        format!("{}M", fixed(n / 1e6, 1))
    } else if n >= 1000. {
        format!("{}k", (n / 1000.).round())
    } else {
        n.to_string()
    }
}
pub(super) fn duration(m: i64) -> String {
    if m < 60 {
        return format!("{m}m");
    }
    let (n, r, a, b) = if m >= 1440 {
        (m / 1440, m / 60 % 24, "d", "h")
    } else {
        (m / 60, m % 60, "h", "m")
    };
    if r > 0 {
        format!("{n}{a} {r}{b}")
    } else {
        format!("{n}{a}")
    }
}
struct Window<'a> {
    label: &'a str,
    p: Option<f64>,
    reset: Option<i64>,
    span: i64,
    pace: &'static str,
}
impl Frame<'_> {
    pub(super) fn local(&self, ms: i64) -> NaiveDateTime {
        let Some(utc) = DateTime::from_timestamp_millis(ms) else {
            return NaiveDateTime::default();
        };
        let seconds = s(&self.ctx["tz"])
            .parse::<chrono_tz::Tz>()
            .map(|zone| utc.with_timezone(&zone).offset().fix().local_minus_utc())
            .unwrap_or_else(|_| num(&self.ctx["timezoneOffset"]) as i32);
        utc.naive_utc()
            .checked_add_signed(chrono::TimeDelta::seconds(seconds.into()))
            .unwrap_or_default()
    }
    pub(super) fn clock(&self, ms: i64, key: &'static str) -> String {
        let at = self.local(ms);
        let mut fmt = String::new();
        if at.date() != self.local(self.now).date() {
            fmt.push_str("%b %-d ")
        }
        let cycle = s(&self.display["hourCycle"]);
        let am = !matches!(cycle, "h23" | "h24");
        fmt.push_str(match (cycle, at.hour()) {
            ("h11", 0 | 12) => "00:%M",
            ("h24", 0) => "24:%M",
            _ if am => "%I:%M",
            _ => "%H:%M",
        });
        if self.on("showClockSeconds") {
            fmt.push_str(":%S")
        }
        if am {
            fmt.push_str(" %p")
        }
        self.t(key).replace("{time}", &at.format(&fmt).to_string())
    }
    pub(super) fn context(&self) -> (String, String) {
        let w = &self.stdin["context_window"];
        let u = &w["current_usage"];
        let input = num(&u["input_tokens"]);
        let cache = num(&u["cache_creation_input_tokens"]) + num(&u["cache_read_input_tokens"]);
        let live = input + cache;
        let total = if live > 0. {
            live
        } else {
            num(&self.transcript["contextTokens"])
        };
        let auto = num(&self.display["autoCompactWindow"]);
        let size = if auto > 0. {
            auto
        } else {
            num(&w["context_window_size"])
        };
        let native = if auto > 0. {
            0.
        } else {
            num(&w["used_percentage"])
        };
        let full = if size > 0. { total / size * 100. } else { 0. };
        let p = if native > 0. { native } else { full }
            .round()
            .clamp(0., 100.);
        // Claude Code measures its percent against the auto-compact window, which can be
        // smaller than the model limit. Beside that limit, show the limit's own percent.
        let both = self.display["contextValue"] == "both" && full > 0.;
        let shown = if both {
            full.round().clamp(0., 100.)
        } else {
            p
        };
        let compact = if both && native - full >= 1. {
            format!(
                " · {}",
                self.t("format.autoCompact")
                    .replace("{value}", &p.to_string())
            )
        } else {
            String::new()
        };
        let ratio = if size > 0. {
            format!("{}/{}", tokens(total), tokens(size))
        } else {
            tokens(total)
        };
        let value = match s(&self.display["contextValue"]) {
            "tokens" => ratio,
            "remaining" => format!("{}%", 100. - p),
            "both" if size > 0. => format!("{shown}% ({ratio}){compact}"),
            _ => format!("{p}%"),
        };
        let crit = p >= self.threshold("contextCriticalThreshold", 85.);
        let key = if crit {
            "critical"
        } else if p >= self.threshold("contextWarningThreshold", 70.) {
            "warning"
        } else {
            "context"
        };
        let mut val = self.tint(key, value);
        if self.display["showContextBar"] != false {
            val = format!("{} {val}", self.bar(shown, key))
        }
        let tail = if crit && !u.is_null() && self.display["showTokenBreakdown"] != false {
            self.label(format!(
                " ({}: {}, {}: {})",
                self.t("format.in"),
                tokens(input),
                self.t("format.cache"),
                tokens(cache)
            ))
        } else {
            String::new()
        };
        (val, tail)
    }
    fn window<'a>(&self, label: &'a str, p: &V, r: &V, span: i64) -> Window<'a> {
        let reset = r.as_f64().map(|v| v as i64);
        let left = reset.unwrap_or(self.now).saturating_sub(self.now);
        let pace = if self.on("usagePace") && num(p) >= 10. && left > 0 && left < span {
            let projected = num(p) / ((span - left) as f64 / span as f64);
            if projected > 100. {
                "critical"
            } else if projected >= 90. {
                "usageWarning"
            } else {
                ""
            }
        } else {
            ""
        };
        Window {
            label,
            p: p.as_f64(),
            reset,
            span,
            pace,
        }
    }
    fn reset(&self, w: &Window, mode: &str, wording: bool) -> String {
        let Some(at) = w.reset else {
            return String::new();
        };
        let left = at.saturating_sub(self.now);
        let elapsed = matches!(mode, "elapsed" | "elapsedAndAbsolute");
        if left <= 0 && !elapsed {
            return String::new();
        }
        let mut parts = vec![];
        if elapsed {
            let p = ((w.span.saturating_sub(left)) as f64 / w.span as f64 * 100.)
                .round()
                .clamp(0., 100.);
            parts.push(self.t("format.elapsed").replace("{value}", &p.to_string()));
        } else if mode != "absolute" {
            parts.push(duration(left.saturating_add(59999) / 60000))
        }
        if left > 0 && matches!(mode, "absolute" | "both" | "elapsedAndAbsolute") {
            parts.push(self.clock(at, "format.absoluteTime"))
        }
        let text = parts.join(", ");
        if wording && !elapsed && self.display["showResetLabel"] != false {
            format!(
                "{} {text}",
                self.t(if mode == "absolute" {
                    "format.resets"
                } else {
                    "format.resetsIn"
                })
            )
        } else {
            text
        }
    }
    fn format_window(&self, w: &Window, align: usize, force: bool, weekly: bool) -> String {
        let mini = self.on("usageCompact");
        let bar = self.display["usageBarEnabled"] != false;
        let mode = self.display["timeFormat"].as_str().unwrap_or("relative");
        let slash = self.compact && bar && mode == "relative" && !mini;
        let mut reset = self.reset(w, mode, !mini && !slash);
        if !reset.is_empty() {
            if slash {
                reset += if w.span == 18000000 {
                    " / 5h"
                } else if weekly {
                    " / "
                } else {
                    " / 7d"
                };
                if weekly {
                    reset += w.label
                }
            }
            reset = format!("({reset})");
            if mini {
                reset = self.label(reset)
            }
        }
        let p = w.p.unwrap_or_default();
        let caution = num(&self.display["usageCautionThreshold"]);
        let key = if p >= self.threshold("usageCriticalThreshold", 90.) || w.pace == "critical" {
            "critical"
        } else if p >= self.threshold("usageWarningThreshold", 75.) || !w.pace.is_empty() {
            "usageWarning"
        } else if caution > 0. && p >= caution {
            "usageCaution"
        } else {
            "usage"
        };
        let shown = if self.display["usageValue"] == "remaining" {
            (100. - p).max(0.)
        } else {
            p
        };
        let mut percent = if w.p.is_none() {
            self.label("--")
        } else {
            self.tint(key, format!("{shown}%"))
        };
        if !w.pace.is_empty() {
            percent += &format!(" {}", self.tint(w.pace, "▲"))
        }
        let mut parts = vec![];
        if mini {
            parts.push(self.label(format!("{}:", w.label)))
        } else {
            if force || !bar {
                parts.push(if weekly {
                    self.bar_label("label.weekly", align)
                } else {
                    self.label(w.label)
                })
            }
            if bar {
                parts.push(self.bar(p, key))
            }
        }
        parts.extend([percent, reset]);
        join(parts, " ")
    }
    pub(super) fn usage(&self, align: usize) -> String {
        let u = &self.ctx["usageData"];
        if u.is_null() || self.display["showUsage"] == false {
            return String::new();
        }
        let mini = self.on("usageCompact");
        let five = self.window("5h", &u["fiveHour"], &u["fiveHourResetAt"], 18000000);
        let seven = self.window(
            if mini { "7d" } else { self.t("label.weekly") },
            &u["sevenDay"],
            &u["sevenDayResetAt"],
            604800000,
        );
        let scoped: Vec<_> = arr(&u["scopedWindows"])
            .iter()
            .filter(|_| self.display["showModelScopedUsage"] != false)
            .map(|v| self.window(s(&v["label"]), &v["percent"], &v["resetAt"], 604800000))
            .collect();
        let balance = clean(s(&u["balanceLabel"]));
        let prefix = self.bar_label("label.usage", align);
        if five.p.is_none() && seven.p.is_none() && scoped.is_empty() {
            return if balance.is_empty() {
                balance
            } else {
                format!("{prefix} {balance}")
            };
        }
        let mut parts = vec![];
        let limit = five.p == Some(100.) || seven.p == Some(100.);
        if limit {
            let mode = match s(&self.display["timeFormat"]) {
                "elapsedAndAbsolute" => "absolute",
                "elapsed" | "" => "relative",
                v => v,
            };
            let reset = self.reset(
                if five.p == Some(100.) { &five } else { &seven },
                mode,
                !mini,
            );
            let mut msg = format!(
                "⚠ {}",
                if mini {
                    "Limit"
                } else {
                    self.t("status.limitReached")
                }
            );
            if !reset.is_empty() {
                msg += &format!(" ({reset})")
            }
            parts.push(self.tint("critical", msg))
        } else {
            if [&five, &seven].into_iter().chain(scoped.iter()).all(|w| {
                w.p.unwrap_or_default() < num(&self.display["usageThreshold"]) && w.pace.is_empty()
            }) {
                return if self.compact || balance.is_empty() {
                    balance
                } else {
                    format!("{prefix} {balance}")
                };
            }
            let weekly = seven.p.is_some_and(|p| {
                five.p.is_none()
                    || p >= self.threshold("sevenDayThreshold", 80.)
                    || !seven.pace.is_empty()
            });
            if five.p.is_some() {
                parts.push(self.format_window(
                    &five,
                    align,
                    !self.compact && align == 0 && (weekly || !scoped.is_empty()),
                    false,
                ))
            }
            if weekly {
                parts.push(self.format_window(&seven, align, true, true))
            }
        }
        for w in scoped {
            parts.push(self.format_window(&w, align, true, false))
        }
        if !mini
            && (!self.compact || !limit && (five.p.is_some() || seven.p.is_none()))
            && let Some(first) = parts.first_mut()
        {
            *first = format!("{prefix} {first}")
        }
        parts.push(balance);
        join(parts, " | ")
    }
    pub(super) fn memory(&self, align: usize) -> String {
        let m = &self.ctx["memoryUsage"];
        if !self.on("showMemoryUsage") || m.is_null() {
            return String::new();
        }
        let bytes = |mut n: f64| {
            let mut unit = 0;
            while n >= 1024. && unit < 4 {
                n /= 1024.;
                unit += 1
            }
            format!(
                "{} {}",
                fixed(n.max(0.), usize::from(n < 10. && unit > 0)),
                ["B", "KB", "MB", "GB", "TB"][unit]
            )
        };
        let p = num(&m["usedPercent"]);
        let key = if p >= 90. {
            "critical"
        } else if p >= 75. {
            "usageWarning"
        } else {
            "usage"
        };
        format!(
            "{} {} {} / {} ({})",
            self.bar_label("label.approxRam", align),
            self.bar(p, key),
            bytes(num(&m["usedBytes"])),
            bytes(num(&m["totalBytes"])),
            self.tint(key, format!("{p}%"))
        )
    }
}
