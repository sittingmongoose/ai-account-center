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
    use super::*;

    const PAGE: &str = include_str!("../../../public/accounts-view.mjs");

    /// The page's `ACCOUNT_KINDS` block, from its first row to the closing brace.
    fn page_block() -> &'static str {
        let start = PAGE
            .find("export const ACCOUNT_KINDS = {")
            .expect("ACCOUNT_KINDS");
        let block = &PAGE[start..];
        let end = block.find("\n};").expect("the end of the table");
        &block[..end]
    }

    /// Every `{ kind: '…', kindLabel: '…', … slots: n, actsMin: n,` row the page has, as written.
    fn page_rows() -> Vec<&'static str> {
        page_block()
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("kindLabel:") && line.contains("actsMin:"))
            .collect()
    }

    #[test]
    fn every_row_is_the_pages_own_line_and_none_is_missing() {
        let rows = page_rows();
        assert_eq!(rows.len(), KINDS.len(), "the page's rows: {rows:#?}");
        for (id, kind) in KINDS {
            // The page writes an id with a dash in quotes; a plain one bare.
            let key = if id.contains('-') {
                format!("'{id}': {{")
            } else {
                format!("{id}: {{")
            };
            let expected = format!(
                "{key} kind: '{}', kindLabel: '{}', icon: '{}', src: '{}', slots: {}, actsMin: {},",
                kind.kind, kind.kind_label, kind.icon, kind.src, kind.slots, kind.acts_min
            );
            assert!(PAGE.contains(&expected), "{id}: {expected}");
            let how = format!("how: '{}' }},", kind.how);
            assert!(PAGE.contains(&how), "{id}: {how}");
        }
        // And the ids themselves are the page's, in its order.
        for (id, _) in KINDS {
            let quoted = format!("'{id}':");
            assert!(
                PAGE.contains(&quoted) || PAGE.contains(&format!("\n  {id}: {{")),
                "{id}"
            );
        }
    }

    #[test]
    fn a_provider_the_page_has_no_card_for_has_no_kind() {
        assert_eq!(account_kind("mystery"), None);
        assert_eq!(account_kind("").map(|kind| kind.kind), None);
        assert_eq!(account_kind("claude").map(|kind| kind.slots), Some(3));
        assert_eq!(account_kind("codex").map(|kind| kind.acts_min), Some(156));
        // Claude is the one row with three slots and the widest action area; the API-key rows share one shape.
        for id in ["kimi-code", "zai", "opencode-go", "mistral"] {
            let kind = account_kind(id).expect("a row");
            assert_eq!(
                (kind.kind, kind.icon, kind.src),
                ("apikey", "key", "API key"),
                "{id}"
            );
        }
    }

    #[test]
    fn the_first_column_is_the_pages_three_and_in_its_order() {
        assert_eq!(first_column(), &["claude", "codex", "antigravity"]);
        assert!(
            PAGE.contains("const COL_A = ['claude', 'codex', 'antigravity'];"),
            "the page's first-column order"
        );
    }
}
