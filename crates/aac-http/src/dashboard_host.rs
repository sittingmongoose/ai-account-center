use serde_json::Value;
use std::sync::LazyLock;

pub(crate) const ENV: &str = "AAC_DASHBOARD_COMPUTER";

pub(crate) fn this_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

pub(crate) fn this_computer() -> Option<&'static str> {
    static HERE: LazyLock<Option<&'static str>> =
        LazyLock::new(|| resolve(std::env::var(ENV).ok().as_deref(), this_os()));
    *HERE
}

fn rows() -> impl Iterator<Item = (&'static str, &'static Value)> {
    aac_status::computers::registry()
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, row)| (id.as_str(), row))
}

pub(crate) fn resolve(explicit: Option<&str>, os: &str) -> Option<&'static str> {
    if let Some(value) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        return rows()
            .find(|(id, row)| {
                row["os"] == os
                    && (id.eq_ignore_ascii_case(value)
                        || row["machineId"]
                            .as_str()
                            .is_some_and(|machine| machine.eq_ignore_ascii_case(value)))
            })
            .map(|(id, _)| id);
    }
    rows()
        .find(|(_, row)| row["os"] == os && row["legacy"] == Value::Bool(true))
        .map(|(id, _)| id)
}

pub(crate) fn names(here: Option<&str>, alias: &str) -> bool {
    let Some(here) = here else {
        return false;
    };
    rows().any(|(id, row)| {
        id == here
            && (id.eq_ignore_ascii_case(alias)
                || row["sshAlias"].as_str() == Some(alias)
                || row["machineId"].as_str() == Some(alias))
    })
}

pub(crate) fn route_from<'a>(
    here: Option<&str>,
    id: &str,
    alias: Option<&'a str>,
) -> Option<&'a str> {
    if here == Some(id) { None } else { alias }
}

pub(crate) fn codex_t3_target(
    here: Option<&str>,
    os: &str,
) -> (&'static str, Option<&'static str>) {
    if here.is_some() {
        let platform = match os {
            "mac" => "mac",
            "windows" => "windows",
            _ => "ubuntu",
        };
        return (platform, None);
    }
    (
        "ubuntu",
        Some(aac_status::computers::t3_codex_computer_id()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_keeps_todays_placement() {
        assert_eq!(resolve(None, "linux"), Some("ubuntu"));
        assert_eq!(resolve(Some(""), "linux"), Some("ubuntu"));
        assert_eq!(resolve(Some(" "), "linux"), Some("ubuntu"));
        assert_eq!(resolve(None, "mac"), Some("mac"));
        assert_eq!(resolve(None, "windows"), Some("windows"));
    }

    #[test]
    fn the_switch_names_a_computer_or_none() {
        assert_eq!(resolve(Some("none"), "linux"), None);
        assert_eq!(resolve(Some("not-a-computer"), "linux"), None);
        assert_eq!(resolve(Some("ubuntu"), "linux"), Some("ubuntu"));
        assert_eq!(resolve(Some("VM"), "linux"), Some("ubuntu"));
        assert_eq!(resolve(Some("nas1"), "linux"), Some("nas1"));
        assert_eq!(resolve(Some("mac"), "linux"), None);
    }

    #[test]
    fn the_vm_is_remote_only_when_the_dashboard_runs_elsewhere() {
        let vm = aac_status::computers::registry()["ubuntu"]["sshAlias"].as_str();
        assert_eq!(vm, Some("ubuntu-vm"), "the VM has a packaged SSH alias");
        let on_vm = resolve(None, "linux");
        assert_eq!(
            route_from(on_vm, "ubuntu", vm),
            None,
            "the VM reads itself in place"
        );
        assert_eq!(
            route_from(on_vm, "nas1", Some("nas1-agent")),
            Some("nas1-agent")
        );
        let elsewhere = resolve(Some("none"), "linux");
        assert_eq!(route_from(elsewhere, "ubuntu", vm), Some("ubuntu-vm"));
        assert!(names(on_vm, "ubuntu-vm"));
        assert!(names(on_vm, "ubuntu"));
        assert!(!names(elsewhere, "ubuntu-vm"));
        assert!(!names(on_vm, "nas1-agent"));
        assert_eq!(codex_t3_target(on_vm, "linux"), ("ubuntu", None));
        assert_eq!(codex_t3_target(Some("nas1"), "linux"), ("ubuntu", None));
        assert_eq!(codex_t3_target(Some("mac"), "mac"), ("mac", None));
        assert_eq!(
            codex_t3_target(Some("windows"), "windows"),
            ("windows", None)
        );
        assert_eq!(
            codex_t3_target(elsewhere, "linux"),
            ("ubuntu", Some("ubuntu"))
        );
    }
}
