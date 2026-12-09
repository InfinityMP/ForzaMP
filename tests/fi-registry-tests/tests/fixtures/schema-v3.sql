
CREATE TABLE profile (
    name_key TEXT PRIMARY KEY,
    gamertag TEXT NOT NULL,
    pin_hash TEXT NOT NULL,
    pepper_id INTEGER NOT NULL,
    ip_hash TEXT,
    known_ip_hashes TEXT NOT NULL DEFAULT '[]',
    banned INTEGER NOT NULL DEFAULT 0,
    fail_times TEXT NOT NULL DEFAULT '[]',
    backoff_last_wrong_ms INTEGER,
    backoff_window_secs INTEGER NOT NULL DEFAULT 0,
    backoff_next_ms INTEGER NOT NULL DEFAULT 0,
    seeded INTEGER NOT NULL DEFAULT 0,
    created_ms INTEGER NOT NULL,
    last_seen_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE profile_game (
    name_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    game TEXT NOT NULL,
    xuid INTEGER NOT NULL UNIQUE,
    profile_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY (name_key, game)
) STRICT;
CREATE TABLE pin_lock (
    name_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    ip_hash TEXT NOT NULL,
    failures INTEGER NOT NULL,
    locks INTEGER NOT NULL,
    locked_until_ms INTEGER NOT NULL,
    PRIMARY KEY (name_key, ip_hash)
) STRICT;
CREATE TABLE friend_edge (
    lo TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    hi TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    since_ms INTEGER NOT NULL,
    PRIMARY KEY (lo, hi),
    CHECK (lo < hi)
) STRICT;
CREATE INDEX friend_edge_hi ON friend_edge (hi);
CREATE TABLE friend_request (
    from_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    to_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    since_ms INTEGER NOT NULL,
    PRIMARY KEY (from_key, to_key)
) STRICT;
CREATE INDEX friend_request_to ON friend_request (to_key);
CREATE TABLE banned_ip_hash (
    ip_hash TEXT PRIMARY KEY,
    at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE retired_id (
    xuid INTEGER PRIMARY KEY,
    profile_id TEXT NOT NULL UNIQUE,
    at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE counter (
    name TEXT PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT;


CREATE TABLE pin_handout (
    xuid INTEGER PRIMARY KEY,
    pin_sealed BLOB NOT NULL,
    viewed_at INTEGER
) STRICT;


CREATE TABLE profile_game_v3 (
    name_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    game TEXT NOT NULL,
    xuid INTEGER NOT NULL,
    profile_id TEXT NOT NULL,
    PRIMARY KEY (name_key, game),
    UNIQUE (game, xuid),
    UNIQUE (game, profile_id)
) STRICT;
INSERT INTO profile_game_v3 (name_key, game, xuid, profile_id)
    SELECT name_key, game, xuid, profile_id FROM profile_game;
DROP TABLE profile_game;
ALTER TABLE profile_game_v3 RENAME TO profile_game;
CREATE INDEX profile_game_xuid ON profile_game (xuid);
CREATE INDEX profile_game_profile_id ON profile_game (profile_id);
CREATE TABLE retired_id_v3 (
    xuid INTEGER NOT NULL,
    profile_id TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    PRIMARY KEY (xuid, profile_id)
) STRICT;
INSERT INTO retired_id_v3 (xuid, profile_id, at_ms) SELECT xuid, profile_id, at_ms FROM retired_id;
DROP TABLE retired_id;
ALTER TABLE retired_id_v3 RENAME TO retired_id;
CREATE INDEX retired_id_profile_id ON retired_id (profile_id);
