//! HAL core: the agent loop, session log, prompts and events.
//! Headless by design: the TUI, the headless printer and the eval runner are
//! all clients of `Agent` via `AgentEvent`s.

pub mod agent;
pub mod bridge;
pub mod events;
pub mod fit;
pub mod prompt;
pub mod routing;
pub mod session;

pub use agent::{Agent, AgentConfig};
pub use events::{AgentEvent, ApprovalAnswer, Check, EndReason, FileStat, NoticeLevel, TurnFacts};
pub use session::{Record, SessionLog};

#[cfg(test)]
mod tests;
