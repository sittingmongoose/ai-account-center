use aac_core::{Cause, Failure, UtcMs};
use aac_files::antigravity_store::{UbuntuFileStore, execute_native_packet, runtime_health};
use serde_json::Value;
use std::path::PathBuf;

fn refused(reason: &'static str) -> Failure {
    Failure::new(Cause::Refused, reason)
}

/// Dispatch one `"antigravity"` verb request.
pub async fn run(args: &Value) -> Result<Value, Failure> {
    let Some(obj) = args.as_object() else {
        return Err(refused("invalid antigravity args"));
    };
    let Some(action) = obj.get("action").and_then(Value::as_str) else {
        return Err(refused("missing antigravity action"));
    };
    match action {
        "runtime-health" => {
            if obj
                .keys()
                .any(|k| !matches!(k.as_str(), "action" | "bundle" | "python"))
            {
                return Err(refused("unexpected antigravity runtime-health field"));
            }
            let Some(bundle_str) = obj.get("bundle").and_then(Value::as_str) else {
                return Err(refused("missing bundle path"));
            };
            let bundle = PathBuf::from(bundle_str);
            if !bundle.is_absolute() {
                return Err(refused("bundle path must be absolute"));
            }
            let python = match obj.get("python") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err(refused("invalid python minor")),
            };
            crate::blocking(move || Ok(runtime_health::check_bundle(&bundle, python.as_deref())))
                .await
        }
        "native-credential" => {
            if obj
                .keys()
                .any(|k| !matches!(k.as_str(), "action" | "home" | "packet"))
            {
                return Err(refused("unexpected antigravity native-credential field"));
            }
            let Some(home_str) = obj.get("home").and_then(Value::as_str) else {
                return Err(refused("missing home path"));
            };
            let home = PathBuf::from(home_str);
            if !home.is_absolute() {
                return Err(refused("home path must be absolute"));
            }
            let packet = obj
                .get("packet")
                .filter(|v| v.is_object())
                .cloned()
                .ok_or_else(|| refused("missing native credential packet"))?;
            let now_ms = i64::try_from(UtcMs::now()?.get()).unwrap_or(0);
            crate::blocking(move || {
                let store = UbuntuFileStore::new(&home);
                execute_native_packet(&packet, &store, now_ms).map_err(|_| {
                    Failure::new(
                        Cause::Refused,
                        "Antigravity private store request failed safely.",
                    )
                })
            })
            .await
        }
        _ => Err(refused("unsupported antigravity action")),
    }
}
