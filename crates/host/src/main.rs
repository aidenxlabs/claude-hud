use std::{
    env,
    io::{self, IsTerminal},
    process::ExitCode,
    time::{Duration, Instant},
};
fn main() -> ExitCode {
    let deadline = Instant::now() + Duration::from_secs(10);
    std::thread::spawn(move || {
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        std::process::exit(1)
    });
    let args: Vec<_> = env::args().skip(1).collect();
    let command = args.first().is_some_and(|a| {
        matches!(
            a.as_str(),
            "schema" | "set" | "doctor" | "report" | "preview" | "install"
        )
    });
    if !command
        && env::var("CLAUDE_HUD_DISABLE").is_ok_and(|s| {
            !matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "" | "0" | "no" | "false" | "off"
            )
        })
    {
        return ExitCode::SUCCESS;
    }
    let root = host::storage::root();
    if args.first().is_some_and(|s| s == "install") {
        return match host::install::install(&root, &args[1..]) {
            Ok(report) => {
                println!("{report:#}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!(
                    "claude-hud install: {}",
                    host::terminal::filter(&e.to_string(), &serde_json::Value::Null)
                );
                ExitCode::FAILURE
            }
        };
    }
    if let Some(code) = host::launcher::launch(&root, deadline) {
        std::process::exit(code);
    }
    let input = if command || io::stdin().is_terminal() {
        serde_json::Value::Null
    } else {
        host::input_stream(io::stdin())
    };
    let verbs = if command { args.clone() } else { vec![] };
    match host::run(
        verbs,
        &args,
        input,
        host::columns(host::launcher::stable(&root)),
    ) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            let error = host::terminal::filter(&e.to_string(), &serde_json::Value::Null);
            println!("[claude-hud] Error: {error}. Type /hud to fix it.");
            ExitCode::FAILURE
        }
    }
}
