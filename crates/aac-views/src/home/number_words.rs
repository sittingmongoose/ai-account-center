//! Home's words for the numbers the trays round, kept in `tests/fixtures/tray-number-words.txt`.

use crate::home::Ctx;
use crate::home::windows::unit_amount;
use crate::js::{Fmt, Ranks, STYLES, Zone};

fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn scale(power: i32) -> f64 {
    let mut value = 1.0;
    for _ in 0..power.abs() {
        if power > 0 {
            value *= 10.0;
        } else {
            value /= 10.0;
        }
    }
    value
}

fn numbers() -> Vec<f64> {
    let mut seed: u64 = 0x5eed_2024_1224;
    let mut numbers: Vec<f64> = vec![
        0.0,
        -0.0,
        1e-7,
        5e-5,
        -0.005,
        0.005,
        0.015,
        0.125,
        1.005,
        2.675,
        8.345,
        1.045,
        0.575,
        999.995,
        999.999,
        1000.005,
        9999.995,
        999_999.995,
        1_000_000.005,
        999_994_999.0,
        999_995_000.0,
        1e15,
        -1e15,
        1e-22,
        1.0,
    ];
    for _ in 0..40_000 {
        numbers.push((next(&mut seed) % 2_000_000) as f64 / 1000.0);
        let power = (next(&mut seed) % 16) as i32 - 3;
        let digits = (next(&mut seed) % 1_000_000) as f64;
        numbers.push(digits / 1000.0 * scale(power));
        numbers.push(-((next(&mut seed) % 1_000_000) as f64) / 1000.0);
    }
    numbers
}

fn words(cx: &Ctx, x: f64) -> [String; 6] {
    [
        aac_num::intl::usd(x).expect("dollars"),
        aac_num::intl::compact(x).expect("compact"),
        aac_num::intl::decimal2(x).expect("a plain number"),
        unit_amount(Some(x), Some("credits")).expect("counted credits"),
        unit_amount(Some(x), Some("packs")).expect("counted packs"),
        cx.nf2(x).expect("a percent") + "%",
    ]
}

const WRITERS: [&str; 6] = ["usd", "compact", "decimal2", "counted", "packs", "percent"];

fn digest<'a>(words: impl Iterator<Item = &'a str>) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for word in words {
        for byte in word.as_bytes().iter().chain(b"\x1f") {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}

fn sample(index: usize) -> bool {
    index < 25 || index.is_multiple_of(4000)
}

fn list() -> String {
    let zone = Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
    let cx = Ctx {
        fmt: Fmt::fed(
            std::sync::Arc::new(Ranks::new()),
            STYLES[0],
            zone,
            1_796_840_000_000,
        ),
        computers: vec![],
        updated_at: None,
        memo: None,
        partial_quota_numbers: false,
    };
    let rows: Vec<(usize, [String; 6])> = numbers()
        .into_iter()
        .enumerate()
        .map(|(index, x)| (index, words(&cx, x)))
        .collect();
    let mut text = format!("numbers\t{}\n", rows.len());
    for (column, name) in WRITERS.iter().enumerate() {
        let hash = digest(rows.iter().map(|(_, words)| words[column].as_str()));
        text.push_str(&format!("{name} {hash:016x}\n"));
    }
    for (index, words) in rows.iter().filter(|(index, _)| sample(*index)) {
        text.push_str(&format!("sample\t{index}"));
        for word in words {
            text.push('\t');
            text.push_str(word);
        }
        text.push('\n');
    }
    text
}

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/tray-number-words.txt")
}

#[test]
fn the_writers_write_what_home_writes() {
    let ones = numbers().into_iter().filter(|x| *x == 1.0).count();
    assert_eq!(
        ones, 1,
        "the list holds exactly one 1, and it is the singular both counted units ride on"
    );
    let made = list();
    if std::env::var_os("AAC_WRITE_TRAY_NUMBER_WORDS").is_some() {
        std::fs::write(fixture(), &made).expect("write the words");
        return;
    }
    let saved = std::fs::read_to_string(fixture()).unwrap_or_default();
    assert!(
        !saved.is_empty(),
        "tests/fixtures/tray-number-words.txt is missing; write it with AAC_WRITE_TRAY_NUMBER_WORDS=1"
    );
    let mut made_lines = made.lines();
    let mut different = Vec::new();
    let mut counted = 0;
    for (index, line) in saved.lines().enumerate() {
        counted += 1;
        let is_lines = made_lines.next().unwrap_or("nothing");
        if line != is_lines {
            different.push(format!(
                "#{index}: Home writes {is_lines:?}, the file says {line:?}"
            ));
        }
    }
    assert!(
        counted > WRITERS.len(),
        "tests/fixtures/tray-number-words.txt holds {counted} lines, and the writers need their digests"
    );
    for line in made_lines {
        different.push(format!(
            "Home writes {line:?}, and the file stops before it"
        ));
    }
    assert!(
        different.is_empty(),
        "tests/fixtures/tray-number-words.txt is not what Home writes:\n{}",
        different
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
