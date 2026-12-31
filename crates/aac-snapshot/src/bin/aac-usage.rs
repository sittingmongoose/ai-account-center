//! Standalone offline account usage reader.
use aac_snapshot::reader::{self, Options};
use std::io::Write;
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.iter().any(|s| s == "--help" || s == "-h") {
        println!(
            "aac-usage [history|signins|rules|install-rules] [--dir FOLDER] [--provider NAME] [--account TEXT] [--all] [--json]\nhistory: [--hours N] [--window TEXT]"
        );
        return;
    }
    let parsed = Options::parse(&args);
    let raw_rules = parsed.as_ref().is_ok_and(|o| o.command == "rules");
    let result = parsed.and_then(|o| {
        aac_core::UtcMs::now()
            .map_err(|_| "aac-usage: clock unavailable".to_string())
            .and_then(|now| reader::run(&o, now.get() as i64))
    });
    match result {
        Ok(outcome) if raw_rules => print!("{}", outcome.text),
        Ok(outcome) => {
            print!("{}", reader::ascii(&outcome.text));
            if outcome.failed {
                let _ = std::io::stdout().flush();
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("{}", reader::ascii(&e));
            std::process::exit(1);
        }
    }
}
