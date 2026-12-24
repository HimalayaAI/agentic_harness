//! Test cases from real work: after a turn that taught something, the CLI
//! ([`CaseSource`]) checks in the background whether it makes a test case,
//! and the app mentions it once. Nothing is saved until you say so.

use async_trait::async_trait;
use hal_core::TurnFacts;

/// A turn worth keeping: the lines say what would be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub lines: Vec<String>,
}

#[async_trait]
pub trait CaseSource: Send + Sync {
    /// A turn is about to start; its files are noted. True when it takes
    /// back an offer made before (you said the work was wrong).
    async fn begin(&self, request: &str) -> bool;
    /// The turn ended (`done`: normally). Quick.
    async fn end(&self, done: bool, facts: &TurnFacts);
    /// Whether that turn makes a case. Slow: it runs the check.
    async fn offer(&self) -> Option<Offer>;
    /// Save the last one; says what was saved, or why nothing was.
    async fn save(&self) -> Result<String, String>;
    /// Another conversation starts.
    fn reset(&self);
}
