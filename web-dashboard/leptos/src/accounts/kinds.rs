#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    pub kind: &'static str,
    pub kind_label: &'static str,
    pub icon: &'static str,
    pub src: &'static str,
    pub slots: u8,
    pub acts_min: u16,
    pub how: &'static str,
}

const fn kind(
    kind: &'static str,
    kind_label: &'static str,
    icon: &'static str,
    src: &'static str,
    slots: u8,
    acts_min: u16,
    how: &'static str,
) -> Kind {
    Kind {
        kind,
        kind_label,
        icon,
        src,
        slots,
        acts_min,
        how,
    }
}

pub const KINDS: &[(&str, Kind)] = &[
    (
        "claude",
        kind(
            "desktop",
            "Desktop profile",
            "laptop",
            "Claude desktop profile",
            3,
            206,
            "Each account is its own Claude desktop profile; open it on Mac or Windows to sign in.",
        ),
    ),
    (
        "codex",
        kind(
            "device",
            "Device-code sign-in",
            "code",
            "Codex CLI device login",
            2,
            156,
            "Device-code sign-in: approve a short code in any browser.",
        ),
    ),
    (
        "antigravity",
        kind(
            "cli",
            "Supervised CLI login",
            "terminal",
            "Antigravity CLI, supervised",
            2,
            156,
            "The computer that keeps the login runs the CLI sign-in.",
        ),
    ),
    (
        "cursor",
        kind(
            "app",
            "Desktop app session",
            "app-window",
            "Cursor desktop app",
            2,
            150,
            "Sign in inside Cursor on any computer the dashboard reads. Re-check uses whichever of those computers is signed in.",
        ),
    ),
    (
        "muse",
        kind(
            "app",
            "Device-code sign-in",
            "app-window",
            "Muse Code session",
            2,
            150,
            "Device-code sign-in on the Mac; then Sync in the Brave extension for quota.",
        ),
    ),
    (
        "kimi-code",
        kind(
            "apikey",
            "API key",
            "key",
            "API key",
            2,
            156,
            "Usage is read with an API key.",
        ),
    ),
    (
        "qwen",
        kind(
            "browser",
            "Console session by browser extension",
            "globe",
            "Console session",
            2,
            156,
            "Packs and plan come from the Qwen console session that the browser extension syncs.",
        ),
    ),
    (
        "zai",
        kind(
            "apikey",
            "API key",
            "key",
            "API key",
            2,
            156,
            "Usage is read with an API key.",
        ),
    ),
    (
        "opencode-go",
        kind(
            "apikey",
            "API key",
            "key",
            "API key",
            2,
            156,
            "Paste a console session on a key\u{2019}s row for its wallet balance.",
        ),
    ),
    (
        "mistral",
        kind(
            "apikey",
            "API key",
            "key",
            "API key",
            2,
            156,
            "Usage is read with the Mistral Vibe key: the monthly Vibe budget and API budget.",
        ),
    ),
    (
        "nexus",
        kind(
            "apikey",
            "API key",
            "key",
            "API key",
            2,
            156,
            "Usage is read with a Fireworks Nexus API key: the 5-hour rolling window and monthly usage.",
        ),
    ),
];

pub fn account_kind(provider: &str) -> Option<&'static Kind> {
    KINDS
        .iter()
        .find(|(id, _)| *id == provider)
        .map(|(_, kind)| kind)
}

pub fn first_column() -> &'static [&'static str] {
    &["claude", "codex", "antigravity"]
}

#[cfg(test)]
mod tests {}
