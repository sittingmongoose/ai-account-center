use serde_json::{Map, Value as Json};
use std::collections::HashSet;

pub struct Model<'a> {
    pub model: &'a str,
    pub efforts: &'a [String],
}

pub struct AliasTable<'a> {
    pub aliases: &'a Map<String, Json>,
    pub effort_suffixes: &'a [String],
}

#[derive(Debug, PartialEq)]
pub struct Resolved {
    pub id: String,
    pub effort: Option<String>,
    pub resolved: bool,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

pub fn normalize_model(
    id: &str,
    effort: Option<&str>,
    models: &[Model<'_>],
    table: Option<&AliasTable<'_>>,
) -> Resolved {
    let known: HashSet<&str> = models.iter().map(|model| model.model).collect();
    let aliased = |written: &str| -> Option<String> {
        let target = table?.aliases.get(written)?.as_str()?;
        known.contains(target).then(|| target.to_string())
    };
    let exact = |written: &str| -> Option<String> {
        models
            .iter()
            .find(|model| model.model == written)
            .map(|model| model.model.to_string())
    };
    let bare = |written: &str| -> Option<String> {
        if written.contains('/') || written.contains('\\') || written.contains(':') {
            return None;
        }
        let suffix = format!("/{written}");
        let mut found = models.iter().filter(|model| model.model.ends_with(&suffix));
        let first = found.next()?;
        found.next().is_none().then(|| first.model.to_string())
    };
    let base_of =
        |written: &str| -> Option<String> { exact(written).or_else(|| aliased(written)).or_else(|| bare(written)) };
    if let Some(direct) = base_of(id) {
        return Resolved {
            id: direct,
            effort: effort.map(str::to_string),
            resolved: true,
        };
    }
    let mut suffixes: Vec<String> = Vec::new();
    let mut push = |suffix: String| {
        if !suffixes.contains(&suffix) {
            suffixes.push(suffix);
        }
    };
    if let Some(table) = table {
        for suffix in table.effort_suffixes {
            push(suffix.clone());
        }
    }
    for model in models {
        for effort in model.efforts {
            push(format!("-{effort}"));
        }
    }
    suffixes.sort_by_key(|suffix| std::cmp::Reverse(utf16_len(suffix)));
    let mut candidates: Vec<Resolved> = Vec::new();
    for suffix in &suffixes {
        if !id.ends_with(suffix.as_str()) || utf16_len(id) <= utf16_len(suffix) {
            continue;
        }
        let base = &id[..id.len() - suffix.len()];
        if let Some(base) = base_of(base) {
            candidates.push(Resolved {
                id: base,
                effort: Some(effort.map(str::to_string).unwrap_or_else(|| suffix[1..].to_string())),
                resolved: true,
            });
        }
    }
    if candidates.len() == 1 {
        return candidates.remove(0);
    }
    Resolved {
        id: id.to_string(),
        effort: effort.map(str::to_string),
        resolved: false,
    }
}
