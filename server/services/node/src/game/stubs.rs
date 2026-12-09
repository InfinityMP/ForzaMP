// Copied from fi-surfaces src/game/proxy/stubs.rs at fork e7566ea (OD-253 B3a debt: shared
// game-plane module, moved to one crate when fi-surfaces' SQL path is deleted, SERVER_PLAN §5).
//! Stub answers, the last step of the dispatch (GAME_PLATFORM.md §3a (4)): the Beta's
//! `server/responses/hosts/<host>/_default.json` files, embedded (OD-32 allows game-derived stubs
//! in this private repository; these four are the Beta's own empty answers). Every path and method
//! of a stubbed host gets the host's answer, as in the Beta. The free-roam hosts' stubs
//! (gameserverds, sessiondirectory) answer only what `crate::game::freeroam::handle` leaves
//! (`None`), as the Beta's stubs answered while its free roam was off.

/// The stubbed hosts and their JSON answers (status 200).
const STUBS: [(&str, &str); 4] = [
    (
        "achievements.xboxlive.com",
        r#"{"achievements":[],"pagingInfo":{"continuationToken":null,"totalRecords":0}}"#,
    ),
    (
        "gameserverds.xboxlive.com",
        r#"{"variants":[],"variantSchemas":[]}"#,
    ),
    (
        "music.xboxlive.com",
        r#"{"HasSubscription":false,"IsSubscriptionAvailableForPurchase":false,"Culture":"pt-BR"}"#,
    ),
    ("sessiondirectory.xboxlive.com", r#"{"results":[]}"#),
];

/// One of a game's own stubbed hosts (after the shared [`STUBS`]), which another game keeps
/// refusing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stub {
    /// The host, lower case.
    pub host: &'static str,
    /// Its JSON answer (status 200) to every path and method.
    pub answer: &'static str,
    /// The largest body accepted (larger: 413).
    pub body_limit: usize,
    /// Whether the body is read and dropped frame by frame, never held whole (telemetry).
    pub discard: bool,
}

/// A game's own stubbed hosts (`super::data::GameData`'s: none for FH2, [`FH3`] for FH3).
pub type Stubs = &'static [Stub];

/// FH3's own stubbed hosts (OD-254 FH3, S-FH3-2), both seen at boot in the lab capture:
/// `inventory.xboxlive.com` (`GET /users/me/inventory`: no items) and the Maelstrom telemetry
/// endpoint `fh3.rtep.msgamestudios.com` (`POST /tenants/fh3/routes/game/<id>`: acknowledged, its
/// event batch up to 1 MiB read and dropped, never kept or logged; the hook may answer it itself).
pub const FH3: Stubs = &[
    Stub {
        host: "inventory.xboxlive.com",
        answer: r#"{"items":[],"pagingInfo":{"continuationToken":null,"totalItems":0}}"#,
        body_limit: super::JSON_BODY,
        discard: false,
    },
    Stub {
        host: "fh3.rtep.msgamestudios.com",
        answer: "{}",
        body_limit: TELEMETRY_BODY,
        discard: true,
    },
];

/// The body limit of a telemetry stub.
pub const TELEMETRY_BODY: usize = 1 << 20;

/// The game's own stub of `host`, if it has one.
pub fn own(own: Stubs, host: &str) -> Option<&'static Stub> {
    own.iter().find(|s| s.host == host)
}

/// The stub JSON of `host` (lower case), if it has one: a shared stub, else one of the game's
/// own (`own`).
pub fn for_host(own: Stubs, host: &str) -> Option<&'static str> {
    STUBS
        .iter()
        .find(|(h, _)| *h == host)
        .map(|(_, body)| *body)
        .or_else(|| self::own(own, host).map(|s| s.answer))
}

/// Reads `body` frame by frame and drops each, refusing it (413) past `limit` bytes: nothing
/// is kept beyond the frame at hand.
pub async fn drain(
    mut body: axum::body::Body,
    limit: usize,
) -> Result<(), super::errors::ApiError> {
    use axum::body::HttpBody;
    let mut seen = 0usize;
    while let Some(frame) =
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await
    {
        let frame = frame.map_err(|_| super::errors::ApiError::too_large())?;
        if let Ok(data) = frame.into_data() {
            seen = seen.saturating_add(data.len());
            if seen > limit {
                return Err(super::errors::ApiError::too_large());
            }
        }
    }
    Ok(())
}
