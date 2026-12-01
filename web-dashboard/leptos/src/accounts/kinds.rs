//! Each provider's place in the view (`public/accounts-view.mjs` `ACCOUNT_KINDS` and `COL_A`).
//!
//! How a provider signs in, the section's kind line, the words in a row's source column, how many action slots a
//! row keeps and how wide they need to be, and the card's own how-to sentence. `first_column` is the three
//! providers whose own sign-in flows sit in the first column on a wide screen.
//!
//! The table is data, so the test holds each row against the page's line character for character (a retyped
//! sentence, a slot count or a width would change a row's alignment), and counts the page's own rows so a provider
//! added there cannot be missed here.

/// One provider's row of that table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    /// `desktop` | `device` | `cli` | `app` | `apikey` | `browser`: the shape of the sign-in.
    pub kind: &'static str,
    /// The section's kind line ("Desktop profile", "Device-code sign-in", …).
    pub kind_label: &'static str,
    /// The glyph the row's source shows.
    pub icon: &'static str,
    /// The words in the row's source column.
    pub src: &'static str,
    /// How many action slots a row keeps.
    pub slots: u8,
    /// The width those slots need, in the page's own units.
    pub acts_min: u16,
    /// The card's how-to sentence.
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

/// The table, in the page's order (which is also the order the cards are laid out in).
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
            "The dashboard host runs and supervises the CLI login.",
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
];

/// One provider's row, or nothing for an id the page has no card for.
pub fn account_kind(provider: &str) -> Option<&'static Kind> {
    KINDS
        .iter()
        .find(|(id, _)| *id == provider)
        .map(|(_, kind)| kind)
}

/// The providers whose own sign-in flows sit in the first column on a wide screen (`COL_A`).
pub fn first_column() -> &'static [&'static str] {
    &["claude", "codex", "antigravity"]
}

#[cfg(test)]
mod tests {
    // The ACCOUNT_KINDS table is the Rust one now (`KINDS`): the JS copy it was pinned against was deleted with
    // accounts-view.mjs, and the rows' own behaviour is tested through the view (`accounts/view/rows.rs`).
}
