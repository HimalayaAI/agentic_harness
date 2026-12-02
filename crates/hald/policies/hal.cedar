// HAL gateway policy (findings/00 §9). Deny by default; forbid beats permit.
// Override with HALD_POLICY=/path/to/policy.cedar (checked at startup).

// The lab's Claude: anyone whose account has Claude access. Guests start
// without it (hal admin user claude <email> on grants it).
permit (principal, action == Hal::Action::"use_claude", resource)
when { principal.claude_access };

// The admin API and the console's admin pages.
permit (principal, action == Hal::Action::"admin", resource)
when { principal.role == "admin" };

// Session sync to the session store: members and admins.
permit (principal, action == Hal::Action::"sync_session", resource)
when { principal.role == "member" || principal.role == "admin" };

// The Commons: everyone known reads (row-level security decides which
// findings; guests see only the org-wide shelf); members and admins write.
permit (principal, action == Hal::Action::"commons_read", resource)
when { principal.role == "member" || principal.role == "admin" || principal.role == "guest" };
permit (principal, action == Hal::Action::"commons_write", resource)
when { principal.role == "member" || principal.role == "admin" };

// Guests never administer, never write to the Commons, and their sessions
// stay on their machine.
forbid (principal, action in [Hal::Action::"admin", Hal::Action::"sync_session", Hal::Action::"commons_write"], resource)
when { principal.role == "guest" };
