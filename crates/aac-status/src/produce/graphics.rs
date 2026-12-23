use super::browsers::short_text;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

pub const QUERY_ARGS: [&str; 2] = [
    "--query-gpu=name,utilization.gpu,memory.total,memory.free,temperature.gpu",
    "--format=csv,noheader,nounits",
];

const MIB: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsCard {
    pub name: Option<String>,
    pub busy_percent: Option<i64>,
    pub memory_free_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<i64>,
}

#[must_use]
pub fn quoted_query() -> String {
    QUERY_ARGS.map(|argument| format!("'{argument}'")).join(" ")
}

#[must_use]
pub fn parse_cards(answer: &str) -> Option<Vec<GraphicsCard>> {
    answer
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(parse_card)
        .collect()
}

fn parse_card(line: &str) -> Option<GraphicsCard> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let [name, busy, total, free, temperature] = fields[..] else {
        return None;
    };
    Some(GraphicsCard {
        name: reported(name).and_then(|name| short_text(Some(&Json::from(name)), 80)),
        busy_percent: whole(busy).filter(|percent| (0..=100).contains(percent)),
        memory_free_bytes: mebibytes(free),
        memory_total_bytes: mebibytes(total),
        temperature_c: whole(temperature),
    })
}

fn reported(field: &str) -> Option<&str> {
    let unknown =
        field.starts_with('[') || field.eq_ignore_ascii_case("N/A") || field.eq_ignore_ascii_case("Not Supported");
    (!unknown).then_some(field)
}

fn whole(field: &str) -> Option<i64> {
    field.parse().ok()
}

fn mebibytes(field: &str) -> Option<u64> {
    field.parse::<u64>().ok()?.checked_mul(MIB)
}

#[cfg(test)]
mod tests {
    use super::{GraphicsCard, parse_cards};

    #[test]
    fn every_card_keeps_its_own_name_load_memory_and_temperature() {
        assert_eq!(
            parse_cards("NVIDIA GeForce RTX 3090, 1, 24576, 22229, 34\r\nQuadro P1000, 100, 4096, 0, 71\r\n"),
            Some(vec![
                GraphicsCard {
                    name: Some("NVIDIA GeForce RTX 3090".to_owned()),
                    busy_percent: Some(1),
                    memory_free_bytes: Some(22_229 * 1_048_576),
                    memory_total_bytes: Some(24_576 * 1_048_576),
                    temperature_c: Some(34),
                },
                GraphicsCard {
                    name: Some("Quadro P1000".to_owned()),
                    busy_percent: Some(100),
                    memory_free_bytes: Some(0),
                    memory_total_bytes: Some(4_294_967_296),
                    temperature_c: Some(71),
                },
            ])
        );
    }

    #[test]
    fn a_value_the_card_does_not_report_is_unknown_and_never_zero() {
        assert_eq!(
            parse_cards("[N/A], [N/A], [Not Supported], [N/A], [GPU requires reset]\n"),
            Some(vec![GraphicsCard {
                name: None,
                busy_percent: None,
                memory_free_bytes: None,
                memory_total_bytes: None,
                temperature_c: None,
            }])
        );
        assert_eq!(
            parse_cards("GRID, 101, -1, 99999999999999999999, x\n").map(|cards| (
                cards[0].busy_percent,
                cards[0].memory_total_bytes,
                cards[0].memory_free_bytes,
                cards[0].temperature_c,
            )),
            Some((None, None, None, None))
        );
    }

    #[test]
    fn an_empty_answer_is_no_card_and_an_unknown_answer_is_no_reading() {
        assert_eq!(parse_cards("\n"), Some(Vec::new()));
        assert_eq!(parse_cards("No devices were found\n"), None);
        assert_eq!(
            parse_cards("Quadro P1000, 3, 4096, 3412, 44\nUnable to determine the device handle\n"),
            None
        );
    }
}
