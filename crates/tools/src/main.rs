mod benchmark;
mod e2e;
mod maintainer;
mod package;
mod verify;
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("maintain") => maintainer::run(&args[1..]),
        Some("benchmark") => benchmark::run(&args[1..]),
        Some("verify") => verify::run(&args[1..]),
        Some("package") => package::run(&args[1..]),
        _ => anyhow::bail!("expected a tool subcommand"),
    }
}
