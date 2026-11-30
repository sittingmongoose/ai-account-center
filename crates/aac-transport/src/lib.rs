//! One bounded child/SSH transport. No live connections occur until an explicit call.
mod process;
mod shipping;

pub use process::{
    CallOptions, Computer, InteractiveCommand, ProcessOutput, SshPolicy, Stdin, StdinPart,
    windows_remote_command,
};
pub use shipping::{
    AgentArtifact, AgentClient, RawTerminal, artifact_cap, shipping_argv, shipping_script,
    shipping_swap_script,
};
pub use tokio_util::sync::CancellationToken;
