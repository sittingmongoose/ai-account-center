use serde::{
    Deserializer,
    de::{self, DeserializeOwned, IgnoredAny, MapAccess, Visitor},
};
use std::{collections::BTreeSet, fmt};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KeyError {
    Unexpected(Option<String>),
    Duplicate(Option<String>),
    Missing(&'static str),
    NotObject,
    Malformed,
}

fn safe_key(key: &str) -> Option<&str> {
    (!key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
    .then_some(key)
}

struct ObjectKeys<'a> {
    required: &'a [&'static str],
    optional: &'a [&'static str],
    outcome: Option<&'a mut Option<KeyError>>,
}
impl<'de> Visitor<'de> for ObjectKeys<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object with the required keys and no unexpected or duplicate keys")
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<(), A::Error> {
        let mut seen = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            let allowed =
                self.required.contains(&key.as_str()) || self.optional.contains(&key.as_str());
            if !allowed {
                let label = safe_key(&key).map(str::to_owned);
                let message = match &label {
                    Some(name) => format!("unexpected object key `{name}`"),
                    None => "unexpected object key".to_owned(),
                };
                if let Some(slot) = self.outcome.as_deref_mut() {
                    *slot = Some(KeyError::Unexpected(label));
                }
                return Err(de::Error::custom(message));
            }
            if !seen.insert(key.clone()) {
                let label = safe_key(&key).map(str::to_owned);
                let message = match &label {
                    Some(name) => format!("duplicate object key `{name}`"),
                    None => "duplicate object key".to_owned(),
                };
                if let Some(slot) = self.outcome.as_deref_mut() {
                    *slot = Some(KeyError::Duplicate(label));
                }
                return Err(de::Error::custom(message));
            }
            map.next_value::<IgnoredAny>()?;
        }
        if let Some(&missing) = self.required.iter().find(|&&key| !seen.contains(key)) {
            if let Some(slot) = self.outcome.as_deref_mut() {
                *slot = Some(KeyError::Missing(missing));
            }
            return Err(de::Error::custom(format!("missing object key `{missing}`")));
        }
        Ok(())
    }
}

pub(crate) fn validate_keys(
    bytes: &[u8],
    required: &[&'static str],
    optional: &[&'static str],
) -> Result<(), KeyError> {
    let mut outcome = None;
    let mut raw = serde_json::Deserializer::from_slice(bytes);
    match raw.deserialize_map(ObjectKeys {
        required,
        optional,
        outcome: Some(&mut outcome),
    }) {
        Ok(()) => match raw.end() {
            Ok(()) => Ok(()),
            Err(_) => Err(KeyError::Malformed),
        },
        Err(error) => {
            if let Some(recorded) = outcome {
                return Err(recorded);
            }
            if error.is_data() {
                Err(KeyError::NotObject)
            } else {
                Err(KeyError::Malformed)
            }
        }
    }
}

pub(crate) fn from_slice<T: DeserializeOwned>(
    bytes: &[u8],
    keys: &[&'static str],
) -> serde_json::Result<T> {
    from_slice_with_optional(bytes, keys, &[])
}

pub(crate) fn from_slice_with_optional<T: DeserializeOwned>(
    bytes: &[u8],
    required: &[&'static str],
    optional: &[&'static str],
) -> serde_json::Result<T> {
    let mut raw = serde_json::Deserializer::from_slice(bytes);
    raw.deserialize_map(ObjectKeys {
        required,
        optional,
        outcome: None,
    })?;
    raw.end()?;
    serde_json::from_slice(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DTO_CALLS: AtomicUsize = AtomicUsize::new(0);
    struct Counted;
    impl<'de> Deserialize<'de> for Counted {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            DTO_CALLS.fetch_add(1, Ordering::SeqCst);
            IgnoredAny::deserialize(d)?;
            Ok(Self)
        }
    }
    #[test]
    fn invalid_object_envelopes_never_reach_the_dto_deserializer() {
        for bytes in [
            r#"[90]"#,
            r#"[[90]]"#,
            "90",
            "null",
            "true",
            r#""90""#,
            "{}",
            r#"{"v":90,"extra":0}"#,
            r#"{"v":30,"v":90}"#,
            r#"{"v":30,"\u0076":90}"#,
            r#"{"v":90} []"#,
        ] {
            assert!(
                from_slice::<Counted>(bytes.as_bytes(), &["v"]).is_err(),
                "{bytes}"
            );
        }
        assert_eq!(DTO_CALLS.load(Ordering::SeqCst), 0);
        assert!(from_slice::<Counted>(b" {\"v\":90} \n", &["v"]).is_ok());
        assert_eq!(DTO_CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn optional_boot_keys_do_not_replace_required_keys_or_admit_duplicates() {
        let admit = |raw: &str| {
            from_slice_with_optional::<serde_json::Value>(
                raw.as_bytes(),
                &["bootId"],
                &["owned", "renewal"],
            )
        };
        assert!(admit(r#"{"bootId":"fixture"}"#).is_ok());
        assert!(admit(r#"{"bootId":"fixture","owned":null,"renewal":null}"#).is_ok());
        assert!(admit(r#"{"owned":null,"renewal":null}"#).is_err());
        assert!(admit(r#"{"bootId":"fixture","renewal":null,"renewal":null}"#).is_err());
        assert!(admit(r#"{"bootId":"fixture","unknown":null}"#).is_err());
    }

    #[test]
    fn validate_keys_names_unexpected_duplicate_and_missing_keys_safely() {
        let check = |raw: &str| validate_keys(raw.as_bytes(), &["bootId"], &["files"]);
        assert_eq!(check(r#"{"bootId":"ok"}"#), Ok(()));
        assert_eq!(
            check(r#"{"bootId":"ok","futureKey":1}"#),
            Err(KeyError::Unexpected(Some("futureKey".to_owned())))
        );
        assert_eq!(
            check(r#"{"bootId":"ok","bad key\n":1}"#),
            Err(KeyError::Unexpected(None))
        );
        assert_eq!(
            check(r#"{"bootId":"ok","files":{},"files":{}}"#),
            Err(KeyError::Duplicate(Some("files".to_owned())))
        );
        assert_eq!(check(r#"{"files":{}}"#), Err(KeyError::Missing("bootId")));
        assert_eq!(check(r#"["bootId"]"#), Err(KeyError::NotObject));
        assert_eq!(check(r#"{"bootId": "#), Err(KeyError::Malformed));
    }
}
