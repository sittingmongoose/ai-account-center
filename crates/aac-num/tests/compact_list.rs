//! Home's compact words over a list of numbers, printed for the trays' own writers to be compared with.

#[test]
fn the_list_home_writes_for_the_trays_to_copy() {
    let mut numbers: Vec<f64> = (0..=2_000).map(|k| k as f64).collect();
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
    for k in 0..500 {
        numbers.push(0.005 + 0.01 * k as f64);
        numbers.push(1234.565 + k as f64);
        numbers.push(999.995 + k as f64);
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
    let mut printed = 0;
    println!("COMPACT-LIST-BEGIN");
    for x in numbers {
        if let Some(word) = aac_num::intl::compact(x) {
            println!("{x}\t{word}");
            printed += 1;
        }
    }
    println!("COMPACT-LIST-END");
    assert!(printed >= 1_000, "the list holds {printed} numbers");
}
