//! Home's compact words over the numbers the trays must copy, kept in `tests/fixtures/tray-compact-numbers.txt`.

fn numbers() -> Vec<f64> {
    let mut numbers: Vec<f64> = (0..=1_200).map(|k| k as f64).collect();
    for power in 0..=15 {
        let base = 10f64.powi(power);
        for step in [-1.0, -0.5, -0.01, -0.005, 0.005, 0.01, 0.5, 0.9, 1.0] {
            let x = base + step;
            if x > 0.0 {
                numbers.push(x);
            }
        }
        for part in [0.1, 0.2, 0.3, 0.4, 0.6, 0.7, 0.8, 0.9] {
            numbers.push(base * part);
        }
    }
    for k in 0..200 {
        numbers.push(0.005 + 0.01 * k as f64);
        numbers.push(999.995 + k as f64);
        numbers.push(1_234.565 + k as f64);
        numbers.push(999_999.005 + 1_000.0 * k as f64);
    }
    numbers.extend([
        79_938_587_900.0,
        4_323_329_364_180.0,
        1_600_000_000_000.0,
        4_800_000_000_000.0,
        45_109.83,
        180_000.0,
        999_999.0,
        1_000_000.0,
        21.0,
        100.0,
        1.005,
        45.0,
        7.5,
        999_999_999_999_999.0,
    ]);
    numbers
}

fn list() -> String {
    let mut text = String::new();
    for x in numbers() {
        if let Some(word) = aac_num::intl::compact(x) {
            text.push_str(&format!("{x}\t{word}\n"));
        }
    }
    text
}

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/tray-compact-numbers.txt")
}

#[test]
fn the_committed_list_is_what_home_writes() {
    let made = list();
    if std::env::var_os("AAC_WRITE_TRAY_COMPACT_NUMBERS").is_some() {
        std::fs::write(fixture(), &made).expect("write the list");
        return;
    }
    let saved = std::fs::read_to_string(fixture()).unwrap_or_default();
    assert!(
        !saved.is_empty(),
        "tests/fixtures/tray-compact-numbers.txt is missing; write it with AAC_WRITE_TRAY_COMPACT_NUMBERS=1"
    );
    let saved_lines: Vec<&str> = saved.lines().collect();
    let made_lines: Vec<&str> = made.lines().collect();
    assert!(
        made_lines.len() >= 1_000,
        "the list holds {} numbers, and the bars need at least 1,000",
        made_lines.len()
    );
    let mut different = Vec::new();
    for index in 0..saved_lines.len().max(made_lines.len()) {
        let (was, is) = (
            saved_lines.get(index).copied().unwrap_or("nothing"),
            made_lines.get(index).copied().unwrap_or("nothing"),
        );
        if was != is {
            different.push(format!(
                "#{index}: Home writes {is:?}, the file says {was:?}"
            ));
        }
    }
    assert!(
        different.is_empty(),
        "tests/fixtures/tray-compact-numbers.txt is not what Home writes:\n{}",
        different
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
