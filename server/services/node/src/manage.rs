//! The owner's operations behind both the CLI (`forzamp-server admin …`, [`crate::admin`]) and
//! the management API (`/admin/v1`, [`crate::admin_api`]): one implementation of each registry
//! change (SEAT_API.md §9.3, §11; ADMIN_API.md §4.3-§4.5). The API then ends what the running
//! server holds in memory; the CLI's change is seen at the name's next request.

use fi_registry::{Profile, Registry, StoreError};

/// `ban <gamertag> [--with-ip-hash]` (SEAT_API.md §9.3): bans the name (and, with
/// `with_ip_hash`, its last keyed IP hash) and ends its stored game sessions. `None` when nobody
/// holds the name.
pub fn ban(
    registry: &mut Registry,
    gamertag: &str,
    with_ip_hash: bool,
    now: i64,
) -> Result<Option<Profile>, StoreError> {
    let Some(p) = registry.ban(gamertag, with_ip_hash, now)? else {
        return Ok(None);
    };
    // SEAT_API.md v1.5 §11: a ban also ends the name's game session.
    registry.session_delete_name(&p.key)?;
    Ok(Some(p))
}

/// `kick <gamertag>` on the registry: the name's stored game sessions end (their keys stop
/// working). Answers whether there was one.
pub fn kick(registry: &mut Registry, key: &str) -> Result<bool, StoreError> {
    Ok(!registry.session_delete_name(key)?.is_empty())
}

/// Whether `outcome` is one of ADMIN_API.md §4.5's fixed codes.
pub fn outcome_ok(outcome: &str) -> bool {
    fi_protocol::admin::REPORT_OUTCOMES.contains(&outcome)
}
