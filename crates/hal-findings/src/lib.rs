//! What a finding is, independent of where it's stored (findings/06 §5).
//!
//! - [`ident`]: the identity rules: question normalisation, the context hash
//!   that defines an exact match, and the content hash.
//! - [`rules`]: write-time scanning (secrets refused, injection quarantined)
//!   and the REUSE / VERIFY / MISS decision.
//!
//! hald (the org's Postgres Commons) and the hal client's local store
//! (SQLite, individual plan) both use these, so the same finding gets the
//! same id hash and the same decision on either plan.

pub mod ident;
pub mod rules;

/// Trust levels, by index (0..=3).
pub const TRUST: [&str; 4] = [
    "t0_unverified",
    "t1_agent_checked",
    "t2_test_or_rubric",
    "t3_human_verified",
];
