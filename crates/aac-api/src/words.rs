//! What an account's row says it is, and what the person has to do about it. The server's rows
//! (`aac-views`, `aac-snapshot`, `aac-http`) and the Leptos page both draw these, so the decision
//! lives here, where both can read it without the server feature.

/// The badge an account's row carries when its credential was refused.
pub const NEW_KEY_BADGE: &str = "New key needed";

/// What the person has to do about an account, decided from its whole row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextStep {
    /// Nothing is wrong with the account.
    Nothing,
    /// The account has to be signed in again; no key was refused.
    SignIn,
    /// The account's credential was refused and has to be replaced.
    ReplaceKey,
}

/// The step an account's row asks for: the badge of a refused credential wins over the status,
/// because a status of `needs_sign_in` cannot say whether the key or the sign-in is the problem.
pub fn next_step(status: &str, badge: &str) -> NextStep {
    if badge == NEW_KEY_BADGE {
        NextStep::ReplaceKey
    } else if status == "needs_sign_in" {
        NextStep::SignIn
    } else {
        NextStep::Nothing
    }
}
