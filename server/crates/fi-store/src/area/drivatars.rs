//! The drivatars area (S6; [`super`]): each player's Drivatar for every player of the server
//! (production's `fi_db::drivatars` `save_in`, `candidates_in`, `own_in`, `drivatar_in`,
//! translated to SQLite; DESIGN.md §5.3 "Drivatars of other players", §7.5). The model is opaque
//! here: the game plane's checked model in the game's own encoding (`model`, bytes).
//!
//! - [`save`]: Drivatar.SaveDrivatarInformation, the latest upload of a player replacing the
//!   previous one (the caller records the request's fact first and writes only a new one).
//! - [`candidates`]: other players' drivatars for a race grid or the game's cache: the viewer's
//!   friends first, then everyone else, each group most recently trained first (ties by XUID).
//! - [`own`]: the caller's own drivatar, XP and difficulty (its race's `playerData`).
//!
//! **Served to others only when trained and with real progression (BUG-0001).** A candidate is
//! `trained` (decided by the writer), never the viewer's, not in the request's skip list nor
//! hidden (the registry's banned players, production's `VISIBLE`; their rows are kept), named
//! (`game_player`: the game plane served its owner), and its owner's online profile
//! (`game_profile`, OnlineProfile.UpdateAll) or Logon yields an XP total above 0: `wristbandLevel`
//! = `compareStats[0].wristbandLevel`, or `playerRaceHistory[0].xp` when that is 0 or absent,
//! else the Logon's career level (OD-131), truncated and capped at `u32::MAX`. One rule for
//! every player (no profile modes, DESIGN.md §5.3): production's XP chain. The car is the
//! owner's garage car (`game_profile_table` `garageCars`) among the asked `cars` with the most
//! `numRaces` (ties: the lowest car id, then the garage key), else [`GAME_PICKS_CAR`].
//!
//! **Bounded work.** A query looks at no more than the [`SCAN`] most recently trained drivatars
//! (the partial index `game_drivatar_recent`, walked in order), keeps the first that pass the
//! cheap checks: at most `limit`, cut where the models' bytes (plus the caller's per-drivatar
//! `overhead`) pass `budget`, nothing after a drivatar that does not fit taken instead. Only that
//! window's garages and models are read. A model's size costs no read (`length` of a BLOB).
//! Serving fewer than asked is the price of the bound.

use super::Area;
use rusqlite::{Connection, OptionalExtension, params};

/// The area.
pub const AREA: Area = Area {
    name: "drivatars",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- drivatars (S6): each player's Drivatar, the checked model in the game's encoding.

CREATE TABLE game_drivatar (
    xuid INTEGER PRIMARY KEY,
    model BLOB NOT NULL CHECK (length(model) BETWEEN 1 AND 16384),
    trained INTEGER NOT NULL CHECK (trained IN (0, 1)),
    saves INTEGER NOT NULL DEFAULT 1 CHECK (saves >= 1),
    trained_at INTEGER NOT NULL,
    -- The SaveDrivatarInformation fact that wrote the row, and its game session.
    event_id BLOB NOT NULL CHECK (length(event_id) = 16),
    session_id BLOB CHECK (session_id IS NULL OR length(session_id) = 16)
) STRICT;
CREATE INDEX game_drivatar_recent ON game_drivatar (trained_at DESC, xuid) WHERE trained = 1;
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[("game_drivatar", "xuid")];

fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    super::delete_by(conn, xuid, PLAYER_TABLES)
}

/// The most curves a drivatar holds (`DrivatarRacingInfo.Curves`).
pub const MAX_CURVES: usize = 20;

/// The most segments a drivatar holds (`DrivatarRacingInfo.Segments`).
pub const MAX_SEGMENTS: usize = 200;

/// The largest stored model (the `model` CHECK); a full one is under 10 KB.
pub const MAX_MODEL_BYTES: usize = 16_384;

/// The most XUIDs of a request's `cachedDrivatars` honoured (any beyond these are not excluded).
pub const MAX_SKIPPED: usize = 1024;

/// The most recently trained drivatars one candidates query looks at.
pub const SCAN: usize = 1024;

/// `DrivatarRacingInfo.CarId` of a drivatar whose owner's garage holds none of the asked cars:
/// the game picks the car for the event, as for the drivatars of its own shipped cache.
pub const GAME_PICKS_CAR: i64 = -1;

/// One upload as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    /// The checked model in the game's encoding (1 to [`MAX_MODEL_BYTES`] bytes).
    pub model: Vec<u8>,
    /// Whether the model holds trained data (served to others only then).
    pub trained: bool,
}

/// Another player's drivatar for a race or the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The owner's XUID (as SQLite stores it).
    pub xuid: i64,
    /// The owner's registered gamertag (`game_player`).
    pub name: String,
    /// Whether the owner is one of the viewer's friends.
    pub friend: bool,
    /// The car it brings: its owner's garage car among the asked ones, else [`GAME_PICKS_CAR`].
    pub car_id: i64,
    /// `wristbandLevel`: the owner's XP total (the module's rule).
    pub wristband: u32,
    /// The trained model, as stored.
    pub model: Vec<u8>,
}

/// What a race or the cache asks for.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    /// The viewer's XUID (left out).
    pub viewer: i64,
    /// The viewer's friends' XUIDs, offered first.
    pub friends: &'a [i64],
    /// The garage cars a drivatar may bring; one whose garage holds none brings
    /// [`GAME_PICKS_CAR`].
    pub cars: &'a [i64],
    /// XUIDs left out (the game's cached drivatars without a new car); the first
    /// [`MAX_SKIPPED`] honoured.
    pub skip: &'a [i64],
    /// XUIDs never offered (the registry's banned players, production's `VISIBLE`), all of them.
    pub hidden: &'a [i64],
    /// At most this many.
    pub limit: usize,
    /// At most this many bytes of models, each counted with `overhead`.
    pub budget: usize,
    /// What a served drivatar takes beyond its stored model (its gamertag, ids, levels).
    pub overhead: usize,
}

/// The caller's side of a race grid or of the cache.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Own {
    /// Its stored model, trained or not.
    pub model: Option<Vec<u8>>,
    /// Its XP total by the module's `wristbandLevel` rule, when above 0.
    pub wristband: Option<u32>,
    /// The drivatar difficulty it races at (`assists[0].aiDiff`), when it synced an integer one
    /// within `i32` (the caller bounds it).
    pub difficulty: Option<i32>,
}

/// A number of the online profile `gp.data` at `path` (a JSON path), NULL when it is absent or
/// not a number.
fn number(path: &str) -> String {
    format!(
        "(CASE WHEN json_type(gp.data, '{path}') IN ('integer', 'real') \
           THEN json_extract(gp.data, '{path}') END)"
    )
}

/// The XP total over the joined `game_profile` `gp` and `game_logon` `gl` (production's XP
/// chain, OD-131): `compareStats[0].wristbandLevel`, else `playerRaceHistory[0].xp`, else the
/// Logon's career level, each only when not 0; NULL without any.
fn xp_total() -> String {
    format!(
        "COALESCE(NULLIF({}, 0), NULLIF({}, 0), NULLIF(gl.career_level, 0))",
        number("$.compareStats[0].wristbandLevel"),
        number("$.playerRaceHistory[0].xp"),
    )
}

/// `wristbandLevel` of an XP total above 0: truncated, at most `u32::MAX`.
fn wristband_of(xp: f64) -> u32 {
    let t = xp.trunc();
    if t >= f64::from(u32::MAX) {
        u32::MAX
    } else if t <= 0.0 {
        0
    } else {
        // Within 0..u32::MAX and integral: exact.
        t as u32
    }
}

/// Drivatar.SaveDrivatarInformation: replaces `xuid`'s drivatar with `upload`, written by the
/// fact `event_id` of game session `session_id` at `now_ms` (its `trained_at`). One statement.
pub fn save(
    conn: &Connection,
    xuid: i64,
    upload: &Upload,
    event_id: &[u8; 16],
    session_id: Option<&[u8; 16]>,
    now_ms: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO game_drivatar (xuid, model, trained, saves, trained_at, event_id, session_id)
         VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6)
         ON CONFLICT (xuid) DO UPDATE SET model = excluded.model, trained = excluded.trained,
             saves = game_drivatar.saves + 1, trained_at = excluded.trained_at,
             event_id = excluded.event_id, session_id = excluded.session_id",
        params![
            xuid,
            upload.model,
            i64::from(upload.trained),
            now_ms,
            event_id.as_slice(),
            session_id.map(|s| s.as_slice()),
        ],
    )?;
    Ok(())
}

/// `xuid`'s stored model, whether it is trained and how many uploads it took (support and
/// tests).
pub fn drivatar(conn: &Connection, xuid: i64) -> rusqlite::Result<Option<(Vec<u8>, bool, i64)>> {
    conn.query_row(
        "SELECT model, trained, saves FROM game_drivatar WHERE xuid = ?1",
        params![xuid],
        |r| Ok((r.get(0)?, r.get::<_, i64>(1)? == 1, r.get(2)?)),
    )
    .optional()
}

/// One drivatar of the scan window that passed the cheap checks.
#[derive(Clone)]
struct Seen {
    xuid: i64,
    name: String,
    size: usize,
    wristband: u32,
}

/// The [`SCAN`] most recently trained drivatars, the viewer's left out, with a name and an XP
/// total above 0, in the order served (most recent first, ties by XUID).
fn window(conn: &Connection, viewer: i64) -> rusqlite::Result<Vec<Seen>> {
    let sql = format!(
        "SELECT d.xuid, p.gamertag, d.size, {xp} AS xp
         FROM (SELECT r.xuid, r.trained_at, length(r.model) AS size FROM game_drivatar r
               WHERE r.trained = 1 ORDER BY r.trained_at DESC, r.xuid LIMIT {SCAN}) d
         JOIN game_player p ON p.xuid = d.xuid
         LEFT JOIN game_profile gp ON gp.xuid = d.xuid
         LEFT JOIN game_logon gl ON gl.xuid = d.xuid
         WHERE d.xuid <> ?1
         ORDER BY d.trained_at DESC, d.xuid",
        xp = xp_total(),
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(params![viewer], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<f64>>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (xuid, name, size, xp) = row?;
        let Some(xp) = xp.filter(|x| x.is_finite() && *x > 0.0) else {
            continue;
        };
        out.push(Seen {
            xuid,
            name,
            size: usize::try_from(size).unwrap_or(usize::MAX),
            wristband: wristband_of(xp),
        });
    }
    Ok(out)
}

/// The car `xuid` brings among `cars` (a JSON array of car ids): its most-raced garage car of
/// them (a `numRaces` that is no number counts 0; ties: the lowest car id, then the garage key),
/// else [`GAME_PICKS_CAR`].
fn car_of(conn: &Connection, xuid: i64, cars: &str) -> rusqlite::Result<i64> {
    let mut stmt = conn.prepare_cached(
        "SELECT json_extract(e.value, '$.carId') AS car
         FROM game_profile_table t, json_each(t.data) e
         WHERE t.xuid = ?1 AND t.name = 'garageCars'
           AND json_type(e.value, '$.carId') = 'integer'
           AND json_extract(e.value, '$.carId') IN (SELECT value FROM json_each(?2))
         ORDER BY (CASE WHEN json_type(e.value, '$.numRaces') IN ('integer', 'real')
                     THEN json_extract(e.value, '$.numRaces') ELSE 0 END) DESC,
           car, e.key
         LIMIT 1",
    )?;
    Ok(stmt
        .query_row(params![xuid, cars], |r| r.get::<_, i64>(0))
        .optional()?
        .unwrap_or(GAME_PICKS_CAR))
}

/// Other players' drivatars for `wanted`: the viewer's friends first, then everyone else, each
/// group most recently trained first (ties by XUID), at most `wanted.limit` in all and their
/// models' bytes (each with `wanted.overhead`) within `wanted.budget`. Only trained drivatars,
/// never the viewer's own, none in `wanted.skip` or `wanted.hidden`, each with an XP total and
/// a car (the module's rules), within the module's bounded work.
pub fn candidates(conn: &Connection, wanted: &Wanted<'_>) -> rusqlite::Result<Vec<Candidate>> {
    let mut out: Vec<Candidate> = Vec::new();
    if wanted.limit == 0 {
        return Ok(out);
    }
    let skip: std::collections::HashSet<i64> = wanted
        .skip
        .iter()
        .copied()
        .take(MAX_SKIPPED)
        .chain(wanted.hidden.iter().copied())
        .collect();
    let friends: std::collections::HashSet<i64> = wanted.friends.iter().copied().collect();
    let seen: Vec<Seen> = window(conn, wanted.viewer)?
        .into_iter()
        .filter(|s| !skip.contains(&s.xuid))
        .collect();
    let mut chosen: Vec<(Seen, bool)> = Vec::new();
    let mut used = 0usize;
    for group in [true, false] {
        let room = wanted.limit.saturating_sub(chosen.len());
        let bytes = wanted.budget.saturating_sub(used);
        if room == 0 || bytes == 0 || (group && friends.is_empty()) {
            continue;
        }
        // The group's leading drivatars while their running bytes stay within what is left.
        let mut upto = 0usize;
        for s in seen
            .iter()
            .filter(|s| friends.contains(&s.xuid) == group)
            .take(room)
        {
            upto = upto.saturating_add(s.size.saturating_add(wanted.overhead));
            if upto > bytes {
                break;
            }
            chosen.push((s.clone(), group));
        }
        // What both groups took so far (the drivatar that did not fit is not counted).
        used = chosen
            .iter()
            .map(|(s, _)| s.size.saturating_add(wanted.overhead))
            .fold(0usize, usize::saturating_add);
    }
    let cars = format!(
        "[{}]",
        wanted
            .cars
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut model = conn.prepare_cached("SELECT model FROM game_drivatar WHERE xuid = ?1")?;
    for (s, friend) in chosen {
        let car_id = car_of(conn, s.xuid, &cars)?;
        let bytes: Vec<u8> = model.query_row(params![s.xuid], |r| r.get(0))?;
        out.push(Candidate {
            xuid: s.xuid,
            name: s.name,
            friend,
            car_id,
            wristband: s.wristband,
            model: bytes,
        });
    }
    Ok(out)
}

/// `xuid`'s own drivatar (trained or not), XP and difficulty.
pub fn own(conn: &Connection, xuid: i64) -> rusqlite::Result<Own> {
    let sql = format!(
        "SELECT d.model, {xp} AS xp, {ai} AS ai
         FROM (SELECT ?1 AS xuid) me
         LEFT JOIN game_drivatar d ON d.xuid = me.xuid
         LEFT JOIN game_profile gp ON gp.xuid = me.xuid
         LEFT JOIN game_logon gl ON gl.xuid = me.xuid",
        xp = xp_total(),
        ai = number("$.assists[0].aiDiff"),
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let (model, xp, ai) = stmt.query_row(params![xuid], |r| {
        Ok((
            r.get::<_, Option<Vec<u8>>>(0)?,
            r.get::<_, Option<f64>>(1)?,
            r.get::<_, Option<f64>>(2)?,
        ))
    })?;
    let wristband = xp.filter(|x| x.is_finite() && *x > 0.0).map(wristband_of);
    let difficulty = ai
        .filter(|a| a.is_finite() && a.fract() == 0.0)
        .filter(|a| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(a))
        // Integral and within i32: exact.
        .map(|a| a as i32);
    Ok(Own {
        model,
        wristband,
        difficulty,
    })
}
