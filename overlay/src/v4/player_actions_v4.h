// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0: the game's own PLAYER ACTIONS popup (the FH2 hook's player_actions.c adds ADD / REMOVE / ACCEPT / CANCEL
// FRIEND and REPORT PLAYER to it and asks through fi_overlay_player_state / _action / _result, include/fi_overlay.h). In 3.x those
// exports went to the launcher's UI pipe (frames 0x21 / 0x22); in 4.0 they read the launcher's overlay view (GET
// /local/v1/overlay/view: its lobby players and friends, with their XUIDs) and send the launcher's own overlay actions (POST
// /local/v1/overlay/action: befriend, addFriend, acceptFriend, removeFriend, cancelRequest, report), the ones the gamercard column
// sends. The launcher's notice toast (drawn by this overlay, over the game) says how a 200 went, so a sent action answers
// FI_PLAYER_RESULT_NONE and the game shows no box of its own; only what the launcher refused or never took gets the game's box.
// Header only, no Windows and no ImGui, so the overlay host's --selftest reads it the same way.
#pragma once

#include "overlay_model.h"

#include <cstdint>
#include <map>
#include <string>

namespace fi::v4 {

// fi_overlay.h's values (the hook keeps its own copy: player_actions.c)
constexpr uint32_t kPlayerUnknown = 0, kPlayerNone = 1, kPlayerFriend = 2, kPlayerIncoming = 3, kPlayerOutgoing = 4, kPlayerOwn = 5;
constexpr uint32_t kActAdd = 1, kActRemove = 2, kActAccept = 3, kActCancel = 4, kActReport = 5;
constexpr uint32_t kResultNone = 0, kResultReportFailed = 2, kResultTryLater = 3, kResultNotFound = 8, kResultFailed = 10;

inline bool SameGamertag(const std::string &a, const std::string &b) {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        char x = a[i], y = b[i];
        if (x >= 'A' && x <= 'Z') x = static_cast<char>(x + 32);
        if (y >= 'A' && y <= 'Z') y = static_cast<char>(y + 32);
        if (x != y) return false;
    }
    return true;
}

// A XUID as the view writes it: decimal, no sign, no leading zero.
inline std::string XuidText(uint64_t xuid) { return xuid ? std::to_string(xuid) : std::string(); }

// The player the game names by XUID, as the launcher's view knows them (a lobby player, else a friend: the gamercard's lookup,
// fi_overlay_v4_open), and the friend item to offer them (the gamercard column's friend row, DrawCardColumn). name is empty when
// the view does not know the XUID (then kPlayerUnknown: the hook offers REPORT PLAYER only, and it cannot go).
struct PlayerSeen {
    std::string name;
    uint32_t state = kPlayerUnknown;
    bool in_lobby_can_friend = false; // a lobby player the launcher offers to befriend (its "befriend": a request, or the accept)
};

inline PlayerSeen SeePlayer(const OverlayView &v, uint64_t xuid) {
    PlayerSeen seen;
    const std::string id = XuidText(xuid);
    if (id.empty()) return seen;
    const LobbyPlayer *pl = nullptr;
    for (const LobbyPlayer &x : v.lobby.players)
        if (!x.xuid.empty() && x.xuid == id) pl = &x;
    if (pl) seen.name = pl->name;
    else
        for (const FriendSection &s : v.friends.sections)
            for (const FriendRow &r : s.rows)
                if (seen.name.empty() && r.kind == "friend" && !r.xuid.empty() && r.xuid == id) seen.name = r.name;
    if (seen.name.empty()) return seen;
    if (pl && pl->you) {
        seen.state = kPlayerOwn;
        return seen;
    }
    const FriendRow *fr = nullptr, *incoming = nullptr, *outgoing = nullptr;
    for (const FriendSection &s : v.friends.sections)
        for (const FriendRow &r : s.rows) {
            if (!SameGamertag(r.name, seen.name)) continue;
            if (r.kind == "friend") fr = &r;
            else if (r.kind == "request") incoming = &r;
            else if (r.kind == "sent") outgoing = &r;
        }
    if (fr) seen.state = kPlayerFriend;
    else if (incoming) seen.state = kPlayerIncoming;
    else if (pl && pl->can_friend) seen.state = kPlayerNone, seen.in_lobby_can_friend = true;
    else if (outgoing || (pl && pl->relation_tone.empty() && !pl->relation.empty())) seen.state = kPlayerOutgoing;
    else if (pl && pl->relation_tone == "good") seen.state = kPlayerUnknown; // a friend the list has not loaded yet: report only
    else if (v.friends.signed_in && !v.friends.locked) seen.state = kPlayerNone;
    return seen;
}

// The launcher's overlay action for one of the hook's (POST /local/v1/overlay/action {"action", "args": {"name"[, "reason"]}}).
struct PlayerAction {
    std::string action, name, reason; // reason: report only
};

// The report reasons the hook offers (fi_overlay.h FI_REPORT_*), as the server's codes.
inline const char *ReportCode(uint32_t reason) {
    return reason == 1 ? "cheating" : reason == 2 ? "abuse" : reason == 3 ? "other" : nullptr;
}

// false: it cannot go (bad arguments, a player the view does not know, one's own profile, a reason the launcher does not offer).
inline bool PlayerActionFor(const OverlayView &v, uint64_t xuid, uint32_t kind, uint32_t reason, PlayerAction &out) {
    const PlayerSeen seen = SeePlayer(v, xuid);
    if (seen.name.empty() || seen.state == kPlayerOwn) return false;
    if ((kind == kActReport) != (reason != 0)) return false;
    out = PlayerAction{};
    out.name = seen.name;
    switch (kind) {
    case kActAdd: out.action = seen.in_lobby_can_friend ? "befriend" : "addFriend"; return true;
    case kActRemove: out.action = "removeFriend"; return true;
    case kActAccept: out.action = "acceptFriend"; return true;
    case kActCancel: out.action = "cancelRequest"; return true;
    case kActReport: {
        const char *code = ReportCode(reason);
        if (!code) return false;
        bool offered = false;
        for (const auto &r : v.report.reasons) offered = offered || r.first == code;
        if (!v.report.present || !offered) return false;
        out.action = "report";
        out.reason = code;
        return true;
    }
    default: return false;
    }
}

// The launcher's answer, as the hook's result: 200 (done) and 202 (still at it): nothing (the launcher's notice toast says how it
// went); 409 refused now (busy, the friends list loading, one report at a time); 404 the player is not where it was; anything
// else (400, 500, 503, no answer) failed.
inline uint32_t PlayerResultFor(uint32_t kind, unsigned status) {
    if (status == 200 || status == 202) return kResultNone;
    if (kind == kActReport) return kResultReportFailed;
    return status == 409 ? kResultTryLater : status == 404 ? kResultNotFound : kResultFailed;
}

// The actions sent and their answers, by the id the hook holds (non-zero). An answer is read once; an action not read within
// kLifetimeMs of being sent is forgotten (fi_overlay.h: 60 s). Not thread-safe: the caller holds a lock.
class PlayerActionTable {
public:
    static constexpr uint64_t kLifetimeMs = 60000;
    static constexpr size_t kMax = 32;

    uint32_t Begin(uint32_t kind, uint64_t now_ms) {
        Expire(now_ms);
        if (entries_.size() >= kMax) return 0;
        if (++next_ == 0) ++next_;
        entries_[next_] = Entry{kind, 0, now_ms, false};
        return next_;
    }

    void Done(uint32_t id, unsigned status) {
        auto it = entries_.find(id);
        if (it == entries_.end()) return;
        it->second.status = status;
        it->second.done = true;
    }

    // 1 answered (*result set, the id forgotten), 0 still waiting, -1 unknown (never made, already read, or too old)
    int32_t Take(uint32_t id, uint64_t now_ms, uint32_t *result) {
        Expire(now_ms);
        auto it = entries_.find(id);
        if (it == entries_.end()) return -1;
        if (!it->second.done) return 0;
        if (result) *result = PlayerResultFor(it->second.kind, it->second.status);
        entries_.erase(it);
        return 1;
    }

private:
    struct Entry {
        uint32_t kind;
        unsigned status;
        uint64_t sent_ms;
        bool done;
    };
    void Expire(uint64_t now_ms) {
        for (auto it = entries_.begin(); it != entries_.end();) {
            if (now_ms - it->second.sent_ms > kLifetimeMs) it = entries_.erase(it);
            else ++it;
        }
    }
    std::map<uint32_t, Entry> entries_;
    uint32_t next_ = 0;
};

} // namespace fi::v4
