//! Shared sign-in job identifiers and public errors for the service and agent.
use serde_json::{Value, json};

/// The step a Windows Claude Desktop login needs after its key store changed.
pub const CLAUDE_DESKTOP_UNREADABLE_STEP: &str = "Open Claude desktop on that computer once";
/// The one line a sign-in writes when its private staged home could not be removed.
pub const LEFT_STAGED_HOME: &str = "a sign-in clean-up did not finish here; its private staged home stays until the next sign-in sweeps it";

/// The job error codes (`SignInJobErrorCode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// The sign-in tool is absent.
    ToolMissing,
    /// An unrecognized answer.
    UnexpectedOutput,
    /// Another account's sign-in.
    IdentityMismatch,
    /// An account already saved elsewhere.
    DuplicateIdentity,
    /// The overall timeout.
    Timeout,
    /// The CLI refused or its code expired.
    ProviderDenied,
    /// A safe save failed.
    WriteFailed,
    /// The live login could not be updated.
    LiveLoginNotUpdated,
    /// The server restarted.
    ServerRestarted,
    /// A sign-in tool has not confirmed its end.
    StillRunning,
    /// The computer that keeps the login did not answer.
    ComputerUnreachable,
    /// The Codex CLI is absent on the computer that keeps the login.
    CodexMissing,
    /// No single tool instance on that computer can be told to be this account's.
    InstanceMissing,
    /// The logins on that computer could not be read.
    LoginsUnreadable,
    /// The helper on that computer predates this sign-in.
    AgentOutdated,
    /// The computer stopped answering while the login was being saved.
    InstallUnconfirmed,
    /// The Antigravity CLI is absent on the computer that runs the sign-in.
    AgyMissing,
    /// Google gave no verified account for the new sign-in.
    AccountUnconfirmed,
    /// The saved Antigravity logins on that computer could not be read.
    AgyLoginsUnreadable,
    /// The computer's login was renewed but the dashboard's saved copy was not.
    SavedCopyNotUpdated,
    /// The record could not be told apart from another program, so nothing was ended.
    EndUnconfirmed,
    /// A sign-in tool wrote its own new login and AAC could not confirm whose it is.
    SignInUnconfirmed,
}

impl ErrorCode {
    /// Convert the public failure code to its fixed message class.
    pub fn from_word(word: &str) -> Option<Self> {
        [
            Self::ToolMissing,
            Self::UnexpectedOutput,
            Self::IdentityMismatch,
            Self::DuplicateIdentity,
            Self::Timeout,
            Self::ProviderDenied,
            Self::WriteFailed,
            Self::LiveLoginNotUpdated,
            Self::ServerRestarted,
            Self::StillRunning,
            Self::ComputerUnreachable,
            Self::CodexMissing,
            Self::InstanceMissing,
            Self::LoginsUnreadable,
            Self::AgentOutdated,
            Self::InstallUnconfirmed,
            Self::AgyMissing,
            Self::AccountUnconfirmed,
            Self::AgyLoginsUnreadable,
            Self::SavedCopyNotUpdated,
            Self::EndUnconfirmed,
            Self::SignInUnconfirmed,
        ]
        .into_iter()
        .find(|kind| kind.word() == word)
    }

    /// The wire word.
    pub fn word(self) -> &'static str {
        match self {
            ErrorCode::ToolMissing => "tool_missing",
            ErrorCode::UnexpectedOutput => "unexpected_output",
            ErrorCode::IdentityMismatch => "identity_mismatch",
            ErrorCode::DuplicateIdentity => "duplicate_identity",
            ErrorCode::Timeout => "timeout",
            ErrorCode::ProviderDenied => "provider_denied",
            ErrorCode::WriteFailed => "write_failed",
            ErrorCode::LiveLoginNotUpdated => "live_login_not_updated",
            ErrorCode::ServerRestarted => "server_restarted",
            ErrorCode::StillRunning => "still_running",
            ErrorCode::ComputerUnreachable => "computer_unreachable",
            ErrorCode::CodexMissing => "codex_missing",
            ErrorCode::InstanceMissing => "instance_missing",
            ErrorCode::LoginsUnreadable => "logins_unreadable",
            ErrorCode::AgentOutdated => "agent_outdated",
            ErrorCode::InstallUnconfirmed => "install_unconfirmed",
            ErrorCode::AgyMissing => "agy_missing",
            ErrorCode::AccountUnconfirmed => "account_unconfirmed",
            ErrorCode::AgyLoginsUnreadable => "agy_logins_unreadable",
            ErrorCode::SavedCopyNotUpdated => "saved_copy_not_updated",
            ErrorCode::EndUnconfirmed => "end_unconfirmed",
            ErrorCode::SignInUnconfirmed => "sign_in_unconfirmed",
        }
    }

    /// The fixed message (`SIGNIN_ERROR_MESSAGES`).
    pub fn message(self) -> String {
        self.message_on("that computer")
    }

    /// The fixed message for a sign-in that ran on `computer`, named as it reads in a sentence.
    pub fn message_on(self, computer: &str) -> String {
        match self {
            ErrorCode::ToolMissing => "The sign-in tool is not installed on this server.".into(),
            ErrorCode::UnexpectedOutput => {
                "The sign-in tool answered in a way this page does not recognize. Nothing was changed."
                    .into()
            }
            ErrorCode::IdentityMismatch => {
                "That sign-in belongs to a different account. Nothing was changed.".into()
            }
            ErrorCode::DuplicateIdentity => {
                "That account is already saved in another profile. Nothing was changed.".into()
            }
            ErrorCode::Timeout => {
                "The sign-in was not finished in time. Nothing was changed.".into()
            }
            ErrorCode::ProviderDenied => {
                "The sign-in was not approved, or its code expired. Nothing was changed.".into()
            }
            ErrorCode::WriteFailed => {
                "The new sign-in could not be saved safely. Nothing was changed.".into()
            }
            ErrorCode::LiveLoginNotUpdated => format!(
                "The new sign-in was saved to its profile, but the live login on {computer} could not be updated. Sign in again."
            ),
            ErrorCode::ServerRestarted => {
                "The server restarted, so this sign-in stopped. Start it again.".into()
            }
            ErrorCode::StillRunning => {
                "A sign-in tool is still running or being stopped. Nothing was changed. Try again in a moment."
                    .into()
            }
            ErrorCode::ComputerUnreachable => {
                format!("AAC could not reach {computer}. Nothing was changed.")
            }
            ErrorCode::CodexMissing => {
                format!("Codex is not installed on {computer}. Nothing was changed.")
            }
            ErrorCode::InstanceMissing => format!(
                "AAC could not tell which T3 Codex instance on {computer} is this account's. Sign in to it in T3 once. Nothing was changed."
            ),
            ErrorCode::LoginsUnreadable => {
                format!("The Codex logins on {computer} could not be read. Nothing was changed.")
            }
            ErrorCode::AgentOutdated => format!(
                "The AI Account Center helper on {computer} is too old for this. Update it there. Nothing was changed."
            ),
            ErrorCode::InstallUnconfirmed => format!(
                "The sign-in was being saved when {computer} stopped answering. Check the account before signing in again."
            ),
            ErrorCode::AgyMissing => {
                format!("agy is not installed on {computer}. Nothing was changed.")
            }
            ErrorCode::AccountUnconfirmed => {
                "Google did not confirm which account that sign-in is. Nothing was changed.".into()
            }
            ErrorCode::AgyLoginsUnreadable => format!(
                "The Antigravity logins on {computer} could not be read. Nothing was changed."
            ),
            ErrorCode::SavedCopyNotUpdated => format!(
                "The login on {computer} was renewed, but the saved copy here was not. Sign in again."
            ),
            ErrorCode::EndUnconfirmed => {
                "AAC can't tell whether it still runs; it was not ended.".into()
            }
            ErrorCode::SignInUnconfirmed => format!(
                "The sign-in tool has replaced the login on {computer}, and AAC could not confirm whose it is. Check the account before signing in again."
            ),
        }
    }
}

/// What a sign-in that succeeded still has to tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remark {
    /// The account was renewed but agy's own login on the computer could not be written.
    AgyOwnLoginNotUpdated,
    /// The account was renewed, but the login its row reads belongs to a tool AAC does not write.
    OtherLoginKept,
}

impl Remark {
    /// Convert the wire word of a remark.
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::AgyOwnLoginNotUpdated, Self::OtherLoginKept]
            .into_iter()
            .find(|remark| remark.word() == word)
    }

    /// The wire word.
    pub fn word(self) -> &'static str {
        match self {
            Self::AgyOwnLoginNotUpdated => "agy_own_login_not_updated",
            Self::OtherLoginKept => "other_login_kept",
        }
    }

    /// The fixed sentence for a sign-in that ran on `computer`, named as it reads in a sentence.
    pub fn message_on(self, computer: &str) -> String {
        match self {
            Self::AgyOwnLoginNotUpdated => format!(
                "The account is signed in again in AAC, but agy's own login on {computer} could not be updated and still holds the old sign-in."
            ),
            Self::OtherLoginKept => format!(
                "The account is signed in again in AAC, but the tool on {computer} that this row reads keeps its own old login until you sign in there."
            ),
        }
    }
}

/// The authorization code grammar (`SIGNIN_CODE_PATTERN`): URL-safe plus `/`, one line.
pub fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 2048
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~/-".contains(&b))
}

/// The longest one argument of a sign-in command may be.
pub const MAX_COMMAND_ARGUMENT_BYTES: usize = 16_384;

/// Whether `value` may be an argument of a sign-in command, for the dashboard that sends it and the
/// helper that runs it: printable ASCII and line breaks (the relay program and the sign-in scripts
/// have several lines), not empty and at most [`MAX_COMMAND_ARGUMENT_BYTES`].
pub fn command_argument(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COMMAND_ARGUMENT_BYTES
        && value
            .bytes()
            .all(|b| b == b'\n' || (0x20..=0x7e).contains(&b))
}

/// The job id grammar (`JOB_ID_PATTERN`).
pub fn valid_job_id(id: &str) -> bool {
    id.len() == 20
        && id.starts_with("job_")
        && id[4..]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Public job DTO for a valid id unknown to the current boot.
pub fn restarted_placeholder(id: &str, updated_at: Option<String>) -> Value {
    json!({
        "id": id,
        "provider": Value::Null,
        "kind": Value::Null,
        "mode": Value::Null,
        "accountId": Value::Null,
        "profileName": Value::Null,
        "platform": Value::Null,
        "state": "failed",
        "verification": Value::Null,
        "result": Value::Null,
        "error": {
            "code": ErrorCode::ServerRestarted.word(),
            "message": ErrorCode::ServerRestarted.message(),
        },
        "startedAt": Value::Null,
        "updatedAt": updated_at,
        "expiresAt": Value::Null,
    })
}
