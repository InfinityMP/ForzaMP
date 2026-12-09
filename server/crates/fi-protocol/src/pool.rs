//! The lobby data pool's row schema v1 and its `/local/v1/pool` bodies (docs/contracts/
//! LOCAL_SERVER.md §3; OD-253 Q13, Q16, Q-S4; CR-S117). Rows are untrusted peer input: the local
//! server validates each one (bounds below plus the server's existing upload validation for
//! liveries) before it becomes visible. Blobs are standard base64 (padded). Mirror:
//! `packages/contracts/src/pool.ts`.

use serde::{Deserialize, Serialize};

/// The row kinds, in the pool channel's `kind` byte order (1-based). Kinds 2 (`score`) and 3
/// (`ghost`) went with the dropped leaderboards and ghosts (owner, 2026-12-04): they keep their
/// byte, no row of theirs is a [`PoolBatch`].
pub const KINDS: [&str; 4] = ["card", "score", "ghost", "livery"];
/// Rows per batch.
pub const BATCH_ROWS_MAX: usize = 256;
/// A batch's JSON (bytes).
pub const BATCH_BYTES_MAX: usize = 4 * 1024 * 1024;
/// An export page's JSON (bytes).
pub const EXPORT_PAGE_BYTES_MAX: usize = 256 * 1024;
/// A livery design, decoded (bytes).
pub const LIVERY_DESIGN_BYTES_MAX: usize = 512 * 1024;
/// A livery thumbnail, decoded (bytes): a PNG, before and after the local server's re-encode
/// (LOCAL_SERVER.md §3 "Thumbnails", CR-S138, CR-S140: the game's field ceiling;
/// `fi_peerdata::THUMBNAIL_MAX`).
pub const LIVERY_THUMBNAIL_BYTES_MAX: usize = 409_600;
/// Liveries per member per lobby.
pub const LIVERIES_PER_MEMBER: usize = 128;
/// All rows of one member per lobby (bytes).
pub const MEMBER_BYTES_MAX: u64 = 32 * 1024 * 1024;
/// One pool file (bytes).
pub const POOL_FILE_BYTES_MAX: u64 = 256 * 1024 * 1024;
/// `PoolRefusal.reason` values.
pub const REFUSAL_REASONS: [&str; 5] = ["schema", "member", "range", "blob", "cap"];
/// The first line of a pool batch's signed message (LOCAL_SERVER.md §3.2).
pub const SIGNATURE_DOMAIN: &str = "fi-pool-v1\n";

/// The signed message of a batch: [`SIGNATURE_DOMAIN`] ‖ lobbyId ‖ LF ‖ senderXuid ‖ LF ‖
/// lowercase hex SHA-256 of the exact batch bytes; no trailing LF.
pub fn signed_message(lobby_id: &str, sender_xuid: &str, batch_sha256_hex: &str) -> String {
    format!("{SIGNATURE_DOMAIN}{lobby_id}\n{sender_xuid}\n{batch_sha256_hex}")
}

/// Highest row `rev`: 2^53 - 1 (`Number.MAX_SAFE_INTEGER`, exact in the TypeScript mirror).
pub const REV_MAX: u64 = 9_007_199_254_740_991;

/// Highest card level.
pub const LEVEL_MAX: u32 = 999;

/// A member's card (one per member).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PoolCard {
    /// The member, decimal.
    pub xuid: String,
    /// Registered case.
    pub gamertag: String,
    /// 1..=[`LEVEL_MAX`].
    pub level: u32,
    /// The sender's item revision (LOCAL_SERVER.md §3a.2): 1..=[`REV_MAX`], else `range`. Inside
    /// the signed batch bytes.
    pub rev: u64,
}

/// A livery the member shares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PoolLivery {
    /// The livery's UUID.
    pub id: String,
    /// The member, decimal.
    pub xuid: String,
    /// The car.
    pub car_id: u32,
    /// The design, base64, ≤ [`LIVERY_DESIGN_BYTES_MAX`] decoded.
    pub design: String,
    /// The big thumbnail (`VersionedLiveryData.liveryThumbnail`, 816 × 459), base64: `""` or a PNG
    /// ≤ [`LIVERY_THUMBNAIL_BYTES_MAX`] decoded, kept only as the receiver's own re-encode
    /// (LOCAL_SERVER.md §3 "Thumbnails", CR-S138); one that fails is dropped, the row stays.
    /// Receivers parse leniently only here: unknown `thumbnail…` fields are ignored and a bad
    /// thumbnail value is `""` (`fi_worlddb` row decoding); every other field stays strict.
    pub thumbnail: String,
    /// The small thumbnail (`liveryThumbnailSmall`, 192 × 108), as [`Self::thumbnail`]; omitted
    /// when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thumbnail_small: String,
    /// The sender's item revision (LOCAL_SERVER.md §3a.2): 1..=[`REV_MAX`], else `range`. Inside
    /// the signed batch bytes.
    pub rev: u64,
}

/// `{kind, rows}`: one batch of one kind (`POST /local/v1/pool/{xuid}/rows` body, the pool
/// channel's decompressed transfer, an export page's `batch`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "rows",
    rename_all = "lowercase",
    deny_unknown_fields
)]
pub enum PoolBatch {
    /// `card` rows.
    Card(Vec<PoolCard>),
    /// `livery` rows.
    Livery(Vec<PoolLivery>),
}

impl PoolBatch {
    /// The kind's wire name.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Card(_) => "card",
            Self::Livery(_) => "livery",
        }
    }

    /// Rows in the batch.
    pub fn len(&self) -> usize {
        match self {
            Self::Card(r) => r.len(),
            Self::Livery(r) => r.len(),
        }
    }

    /// No rows.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `GET /local/v1/pool/export` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolExportPage {
    /// The player's own rows of the asked kind.
    pub batch: PoolBatch,
    /// Opaque cursor of the next page; absent on the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// One refused row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolRefusal {
    /// The row's position in the batch.
    pub index: u32,
    /// One of [`REFUSAL_REASONS`].
    pub reason: String,
}

/// `POST /local/v1/pool/{xuid}/rows` → 201.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolIngestAnswer {
    /// Rows written.
    pub accepted: u32,
    /// Rows refused.
    pub refused: Vec<PoolRefusal>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn batches_are_kind_and_rows() {
        let b = json!({"kind": "card", "rows": [{"xuid": "1", "gamertag": "G", "level": 3,
            "rev": 1}]});
        let batch: PoolBatch = serde_json::from_value(b.clone()).unwrap();
        assert_eq!(batch.kind(), "card");
        assert_eq!(batch.len(), 1);
        assert_eq!(serde_json::to_value(&batch).unwrap(), b);
        for bad in [
            json!({"kind": "drivatar", "rows": []}),
            json!({"kind": "score", "rows": []}),
            json!({"kind": "ghost", "rows": []}),
            json!({"kind": "card", "rows": [{"xuid": "1", "gamertag": "G", "level": 3, "rev": 1, "x": 1}]}),
            json!({"kind": "card", "rows": [{"xuid": "1", "gamertag": "G", "level": 3}]}),
            json!({"kind": "card", "rows": [], "extra": 1}),
        ] {
            assert!(
                serde_json::from_value::<PoolBatch>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        for k in [KINDS[0], KINDS[3]] {
            let v = json!({"kind": k, "rows": []});
            let batch: PoolBatch = serde_json::from_value(v).unwrap();
            assert_eq!(k, batch.kind());
            assert!(batch.is_empty());
        }
    }

    #[test]
    fn the_signed_message_is_exact() {
        assert_eq!(
            signed_message("l1", "1001", &"ab".repeat(32)),
            format!("fi-pool-v1\nl1\n1001\n{}", "ab".repeat(32))
        );
    }

    #[test]
    fn export_and_ingest_round_trip() {
        let page = json!({"batch": {"kind": "livery", "rows": [{"id": "6c1b", "xuid": "1",
            "carId": 7, "design": "AAEC", "thumbnail": "AA==", "rev": 9_007_199_254_740_991_u64}]}, "next": "c2"});
        let p: PoolExportPage = serde_json::from_value(page.clone()).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), page);
        let ans = json!({"accepted": 3, "refused": [{"index": 1, "reason": "blob"}]});
        let a: PoolIngestAnswer = serde_json::from_value(ans.clone()).unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), ans);
    }
}
