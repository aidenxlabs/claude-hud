//! The isolated status line. The only access to the host is the request callback.
mod commands;
pub mod config;
pub mod metrics;
pub mod render;
pub mod transcript;
pub mod vcs;
#[cfg(target_arch = "wasm32")]
mod wasm;

use protocol::{Input, Output, Request, Response};
use serde_json::Value;
type Ask<'a> = dyn FnMut(Request) -> Response + 'a;

fn lines(lines: Vec<String>) -> Output {
    Output {
        lines,
        failed: false,
        config: None,
        snapshot: None,
    }
}

fn draw(input: &Input, config: &Value, ask: &mut Ask<'_>) -> Output {
    let mut ctx = metrics::gather(input, config, ask);
    ctx["stdin"] = input.stdin.clone();
    ctx["config"] = config.clone();
    for k in ["env", "platform", "timezoneOffset", "tz"] {
        ctx[k] = input.facts[k].clone();
    }
    let mut out = lines(render::render(&ctx, input.columns, input.now));
    out.snapshot = ctx.get("snapshot").filter(|v| !v.is_null()).cloned();
    out
}

pub fn run(input: Input, ask: &mut Ask<'_>) -> Output {
    let loaded = config::Loaded::new(
        ask(Request::Read("config".into())),
        ask(Request::Read("override".into())),
    );
    if !input.command.is_empty() {
        return commands::dispatch(input, loaded, ask);
    }
    if input.stdin.is_null() {
        return lines(render::init(
            loaded.config["language"].as_str().unwrap_or("en"),
            input.facts["platform"] == "darwin",
        ));
    }
    let mut out = draw(&input, &loaded.config, ask);
    if let Some(first) = loaded.problems.first() {
        let n = loaded.problems.len() - 1;
        let more = if n > 0 {
            format!(" (and {n} more)")
        } else {
            String::new()
        };
        let advice = ". Type /hud to fix it.";
        let msg = format!("claude-hud: {first}{more}");
        let width = input.columns.unwrap_or(usize::MAX);
        let line = if render::width(&msg) + advice.len() > width {
            let s = render::truncate(&msg, width.saturating_sub(advice.len()).max(1));
            render::truncate(&(s + advice), width)
        } else {
            msg + advice
        };
        out.lines.push(line);
    }
    out
}
