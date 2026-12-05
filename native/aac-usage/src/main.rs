use std::io::Read;

fn main() {
    let mut args = std::env::args().skip(1);
    let output_budget = match args.next().as_deref() {
        Some("--version") => {
            println!("{}", aac_usage::protocol::version_json());
            return;
        }
        Some("--max-output-bytes") => match args
            .next()
            .and_then(|text| text.parse::<usize>().ok())
            .filter(|bytes| *bytes > 0)
        {
            Some(bytes) => Some(bytes),
            None => {
                eprintln!("aac-usage-scan: output byte budget must be a positive integer");
                std::process::exit(1);
            }
        },
        _ => None,
    };
    let mut raw = Vec::new();
    if std::io::stdin()
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut raw)
        .is_err()
    {
        eprintln!("aac-usage-scan: request could not be read");
        std::process::exit(1);
    }
    let request = match aac_usage::protocol::parse_request(&raw) {
        Ok(request) => request,
        Err(message) => {
            eprintln!("aac-usage-scan: {message}");
            std::process::exit(1);
        }
    };
    drop(raw);
    aac_usage::lower_priority();
    let env = aac_usage::discover::env_from(
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))),
    );
    let Some(home) = aac_usage::home_dir(&env).filter(|h| h.is_dir()) else {
        eprintln!("aac-usage-scan: home directory is unavailable");
        std::process::exit(1);
    };
    let scan = |request| match output_budget {
        Some(bytes) => aac_usage::protocol::scan_persistent_bounded_bytes(request, &home, &env, bytes),
        None => aac_usage::protocol::scan_persistent_owned_bytes(request, &home, &env),
    };
    #[cfg(feature = "fixture-clock")]
    if std::env::var_os("AAC_USAGE_FIXTURE_CLOCK").as_deref() == Some(std::ffi::OsStr::new("1")) {
        aac_usage::protocol::answer_bytes(&aac_usage::with_fixture_clock(|| scan(request)));
        return;
    }
    aac_usage::protocol::watchdog(&request);
    aac_usage::protocol::answer_bytes(&scan(request));
}
