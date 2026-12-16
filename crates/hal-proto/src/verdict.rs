//! Verdicts (findings/10 R1, from mstack and gstack's "honest work"): a step,
//! check, finding or adapter test ends in one of four states, decided by a
//! script or a run, never by the model's say-so. `Unverified` never counts
//! as `Pass`. Each verdict is pinned to what it checked (a commit plus a
//! hash of uncommitted changes, an input hash, an adapter config hash).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    /// Ran, but couldn't establish the claim (e.g. a check exited 77).
    Unverified,
    /// Couldn't run (no sandbox, missing tool, no access).
    Blocked,
}

impl Verdict {
    /// From a check's exit code: 0 pass, 77 unverified (the autotools "skip"
    /// convention), 126/127 blocked (not runnable / not found), else fail.
    pub fn from_exit(code: i32) -> Verdict {
        match code {
            0 => Verdict::Pass,
            77 => Verdict::Unverified,
            126 | 127 => Verdict::Blocked,
            _ => Verdict::Fail,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Fail => "fail",
            Verdict::Unverified => "unverified",
            Verdict::Blocked => "blocked",
        }
    }
    pub fn is_pass(self) -> bool {
        self == Verdict::Pass
    }
}

/// One check's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub verdict: Verdict,
    /// What it was checked against, e.g. "git:1a2b3c4+wip:9f3e2d1a".
    pub pinned: Option<String>,
    /// The command or method, and the short evidence (exit code, output tail).
    pub evidence: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes() {
        assert_eq!(Verdict::from_exit(0), Verdict::Pass);
        assert_eq!(Verdict::from_exit(1), Verdict::Fail);
        assert_eq!(Verdict::from_exit(77), Verdict::Unverified);
        assert_eq!(Verdict::from_exit(127), Verdict::Blocked);
        assert_eq!(Verdict::from_exit(-1), Verdict::Fail);
        assert!(!Verdict::Unverified.is_pass());
        assert_eq!(
            serde_json::to_string(&Verdict::Unverified).unwrap(),
            "\"unverified\""
        );
    }
}
