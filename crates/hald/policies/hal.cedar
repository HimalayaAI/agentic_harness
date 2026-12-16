// HAL gateway policy (findings/00 §9). Deny by default; forbid beats permit.
// Override with HALD_POLICY=/path/to/policy.cedar (checked at startup).
//
// What a role may do is decided by the org: each role grants HAL's
// functions on / off / hidden (hal_proto::functions; `hal admin role …` or
// the console's Roles page). `principal.functions` holds the functions the
// principal's role has on, and `context.function` is the one this action
// needs. The forbids below are floors no role setting can lift.

permit (principal, action, resource)
when { principal.functions.contains(context.function) };

// The org's Claude also needs the account's own Claude access. Guests start
// without it (hal admin user claude <email> on grants it).
forbid (principal, action == Hal::Action::"use_claude", resource)
unless { principal.claude_access };

// Guests never administer, never write to the Commons, and their sessions
// stay on their machine.
forbid (principal, action in [Hal::Action::"admin", Hal::Action::"sync_session", Hal::Action::"commons_write"], resource)
when { principal.role == "guest" };

// A runner's own token only claims and reports runs; each run spends through
// a short-lived token minted for the job's owner and team. Only runners claim runs.
forbid (principal, action in [Hal::Action::"use_claude", Hal::Action::"admin",
                              Hal::Action::"commons_read", Hal::Action::"commons_write",
                              Hal::Action::"sync_session", Hal::Action::"use_jobs"], resource)
when { principal.role == "runner" };
forbid (principal, action == Hal::Action::"run_jobs", resource)
unless { principal.role == "runner" };
