// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0: the answer of the ForzaMP launcher's GET /local/v1/overlay/view (the launcher's
// docs/contracts/LAUNCHER_API.md "In-game overlay"), read into what the overlay page draws. Header only, no Windows and no ImGui,
// so a host-side test reads the same bytes the same way. The launcher decides everything (which entries, every text in the
// player's language, the colours, what can be done now); unknown keys are ignored, a missing one keeps its default.
#pragma once

#include "toast_model.h"

#include <cstdint>
#include <string>
#include <utility>
#include <vector>

namespace fi::v4 {

struct OverlayPalette {
    // 0xAARRGGBB, the launcher's light theme (Themes/Colors.Light.xaml) until it says otherwise
    uint32_t background = 0xFFEBEBEB, surface = 0xFFFFFFFF, surface_alt = 0xFFF6F6F6, modal = 0xFFF0F0F0, text = 0xFF2B2B2B,
             text_muted = 0xFF6C6C6C, text_faint = 0xFFAEAEAE, accent = 0xFF1E64E6, accent_soft = 0x1F1E64E6, on_accent = 0xFFFFFFFF,
             rule = 0xFFC6C6C6, bar = 0xFF2B2B2B, good = 0xFF16A34A, warn = 0xFFD98200, bad = 0xFFE0352B, dim = 0x73000000,
             focus_fill = 0xFFFFFFFF, track = 0xFFCFCFCF, knob = 0xFFFFFFFF, hover = 0x0D000000, pressed = 0x1A000000, glyph = 0xFF2B2B2B,
             on_glyph = 0xFFEBEBEB, toast = 0xFFFFFFFF, outline = 0xFF8A8A8A;
};

struct OverlayTexts {
    std::string title = "ForzaMP", live = "LIVE", soon = "Coming soon", soon_body, type_hint, ok = "OK", back = "Back",
                back_to_game = "Back to Game", friends = "Friends", invite = "Invite", join = "Join", decline = "Decline", done = "Done",
                cancel = "Cancel", select = "Select";
};

struct OverlayEntry {
    std::string key, title, icon;
    bool separator = false, locked = false, soon = false;
};

struct Confirm { // a question asked first (Quit Game, Leave Lobby): ConfirmAsync's modal
    bool present = false;
    std::string label, title, body, yes, no;
};

struct GamePane {
    std::string name, status, back_to_game = "Back to Game";
    Confirm quit;
};

struct LobbyPlayer {
    // xuid: the player's XUID (decimal) when the launcher knows it (the game's PLAYER DETAILS names a player by XUID only); optional
    std::string name, initials, relation, relation_tone, friend_label, kick_title, kick_body, xuid;
    uint32_t disc = 0xFF2F6BFF;
    bool you = false, can_friend = false, can_kick = false;
};

struct LobbyPane {
    // note: out of a lobby, the one line the pane shows ("Load your game…", or "You're not in a lobby…": lobbies are made and found in
    // the game, owner 2026-11-24; the launcher sends no lobby to make or list)
    std::string title, subtitle, kind, note, you = "You";
    bool seated = false, in_lobby = false, leader = false;
    bool has_invite = false, invite_enabled = false;
    std::string invite_label, invite_why;
    bool has_pin = false; // a private lobby's PIN, as it is shown ("048 291")
    std::string pin_label, pin_text, pin_caption;
    Confirm join_pin; // Join with a PIN: the question is the number pad (absent: not offered)
    std::string pin_erase;
    std::vector<LobbyPlayer> players;
    bool has_settings = false, invited_only = false;
    std::string settings_header, name_label, name, rename, io_label, io_caption;
    Confirm leave;
    std::string kick, kick_caption, kick_yes, no;
};

// kind: friend, request, join (an ask into the player's lobby), sent, invite (an invite to the player, pinned on top while valid:
// accept is its button's label when it can be taken here, the game being played; empty: only the message)
// xuid: a friend's XUID (decimal) for the game being played, when the launcher knows it (CR-S176; the game's PLAYER DETAILS names a
// player by XUID only); optional
struct FriendRow {
    std::string kind, id, name, initials, note, accept, decline, presence, state, join_label, join_action, pill_text, pill_state, remove_body,
        xuid;
    uint32_t disc = 0xFF2F6BFF;
    bool has_join = false, show_pill = false, can_invite = false;
};

struct FriendSection {
    std::string key, title;
    std::vector<FriendRow> rows;
};

struct FriendsPane {
    std::string title, subtitle, locked_title, locked_text, empty, add_placeholder, add_label, add_title, note, note_tone;
    bool locked = false, signed_in = false, loading = false;
    std::string invite_title, invite_subtitle, invite_empty, invite_search = "Search", invite_no_match;
    bool invite_warns = false;
    std::string card_join, card_ask_join, card_invite, card_remove, remove_title, remove_yes, card_close, card_no, card_add = "Add Friend",
                card_accept_request = "Accept Request", card_sent = "Request sent";
    std::vector<FriendSection> sections;
};

// The gamercard column's Report (absent off a server): the reasons to pick from, then Send Report asked first.
struct ReportTexts {
    bool present = false, enabled = false;
    std::string label, caption, title, what, send, no = "Cancel", why;
    std::vector<std::pair<std::string, std::string>> reasons; // code, label
};

// The header after the clock: the launcher's top bar's network and battery (its "status"; absent: only the clock is drawn).
struct HeaderStatus {
    bool present = false;
    std::string network = "wifi"; // wifi, wired, offline
    int wifi_bars = 3;            // 0..3
    bool has_battery = false;
    int battery = 100;            // 0..100
    bool charging = false, plugged_in = false;
};

struct OverlayView {
    uint64_t seq = 0;
    std::string shortcut, clock;
    HeaderStatus status;
    OverlayPalette palette;
    OverlayTexts text;
    std::vector<OverlayEntry> entries;
    std::vector<std::string> busy;
    GamePane game;
    LobbyPane lobby;
    FriendsPane friends;
    ReportTexts report;

    bool Busy(const std::string &action) const {
        for (const auto &b : busy)
            if (b == action) return true;
        return false;
    }
};

namespace detail {

inline std::string S(const Json *o, const char *key, const char *fallback = "") { return o ? Cut(o->Str(key, fallback)) : std::string(fallback); }
inline bool B(const Json *o, const char *key, bool fallback = false) { return o ? o->Bool(key, fallback) : fallback; }
inline const Json *O(const Json *o, const char *key) {
    const Json *v = o ? o->Get(key) : nullptr;
    return v && v->type == Json::Type::Object ? v : nullptr;
}
inline const Json *A(const Json *o, const char *key) {
    const Json *v = o ? o->Get(key) : nullptr;
    return v && v->type == Json::Type::Array ? v : nullptr;
}
inline uint32_t C(const Json *o, const char *key, uint32_t fallback) {
    uint32_t c = fallback;
    if (o) ParseColour(o->Str(key), c);
    return c;
}
inline Confirm ReadConfirm(const Json *o) {
    Confirm c;
    if (!o) return c;
    c.present = true;
    c.label = S(o, "label");
    c.title = S(o, "title");
    c.body = S(o, "body");
    c.yes = S(o, "yes", "OK");
    c.no = S(o, "no", "Cancel");
    return c;
}

} // namespace detail

constexpr size_t kMaxRows = 200; // per list (a friends list is at most 100; a lobby at most a few dozen)

// false: not an answer this overlay reads (then nothing changes)
inline bool ParseView(const char *data, size_t size, OverlayView &out) {
    using namespace detail;
    Json root;
    if (!JsonReader::Parse(data, size, root) || root.type != Json::Type::Object) return false;
    const Json *seq = root.Get("seq");
    const Json *entries = A(&root, "entries");
    if (!seq || seq->type != Json::Type::Number || seq->number < 0 || !entries) return false;
    OverlayView v;
    v.seq = static_cast<uint64_t>(seq->number);
    v.shortcut = S(&root, "shortcut");
    v.clock = S(&root, "clock");
    if (const Json *st = O(&root, "status")) {
        HeaderStatus &h = v.status;
        h.present = true;
        const std::string net = st->Str("network", "wifi");
        h.network = net == "wired" || net == "offline" ? net : "wifi";
        const double bars = st->Num("wifiBars", 3);
        h.wifi_bars = bars < 0 ? 0 : bars > 3 ? 3 : static_cast<int>(bars);
        if (const Json *b = O(st, "battery")) {
            const double percent = b->Num("percent", 100);
            h.has_battery = true;
            h.battery = percent < 0 ? 0 : percent > 100 ? 100 : static_cast<int>(percent);
            h.charging = B(b, "charging");
            h.plugged_in = B(b, "pluggedIn");
        }
    }
    if (const Json *p = O(&root, "palette")) {
        struct Role { const char *name; uint32_t OverlayPalette::*field; };
        static const Role roles[] = {
            {"background", &OverlayPalette::background}, {"surface", &OverlayPalette::surface}, {"surfaceAlt", &OverlayPalette::surface_alt},
            {"modal", &OverlayPalette::modal}, {"text", &OverlayPalette::text}, {"textMuted", &OverlayPalette::text_muted},
            {"textFaint", &OverlayPalette::text_faint}, {"accent", &OverlayPalette::accent}, {"accentSoft", &OverlayPalette::accent_soft},
            {"onAccent", &OverlayPalette::on_accent}, {"rule", &OverlayPalette::rule}, {"bar", &OverlayPalette::bar}, {"good", &OverlayPalette::good},
            {"warn", &OverlayPalette::warn}, {"bad", &OverlayPalette::bad}, {"dim", &OverlayPalette::dim}, {"focusFill", &OverlayPalette::focus_fill},
            {"track", &OverlayPalette::track}, {"knob", &OverlayPalette::knob}, {"hover", &OverlayPalette::hover}, {"pressed", &OverlayPalette::pressed},
            {"glyph", &OverlayPalette::glyph}, {"onGlyph", &OverlayPalette::on_glyph}, {"toast", &OverlayPalette::toast}, {"outline", &OverlayPalette::outline}};
        for (const Role &r : roles) ParseColour(p->Str(r.name), v.palette.*r.field);
    }
    if (const Json *t = O(&root, "text")) {
        OverlayTexts d;
        v.text.title = S(t, "title", d.title.c_str());
        v.text.live = S(t, "live", d.live.c_str());
        v.text.soon = S(t, "soon", d.soon.c_str());
        v.text.soon_body = S(t, "soonBody");
        v.text.type_hint = S(t, "typeHint");
        v.text.ok = S(t, "ok", d.ok.c_str());
        v.text.back = S(t, "back", d.back.c_str());
        v.text.back_to_game = S(t, "backToGame", d.back_to_game.c_str());
        v.text.friends = S(t, "friends", d.friends.c_str());
        v.text.invite = S(t, "invite", d.invite.c_str());
        v.text.join = S(t, "join", d.join.c_str());
        v.text.decline = S(t, "decline", d.decline.c_str());
        v.text.done = S(t, "done", d.done.c_str());
        v.text.cancel = S(t, "cancel", d.cancel.c_str());
        v.text.select = S(t, "select", d.select.c_str());
    }
    for (const Json &e : entries->items) {
        if (e.type != Json::Type::Object || v.entries.size() >= 12) continue;
        OverlayEntry x;
        x.key = S(&e, "key");
        if (x.key.empty()) continue;
        x.title = S(&e, "title");
        x.icon = S(&e, "icon");
        x.separator = B(&e, "separator");
        x.locked = B(&e, "locked");
        x.soon = B(&e, "soon");
        v.entries.push_back(std::move(x));
    }
    if (v.entries.empty()) return false;
    if (const Json *busy = A(&root, "busy"))
        for (const Json &b : busy->items)
            if (b.type == Json::Type::String && v.busy.size() < 64) v.busy.push_back(Cut(b.text));
    if (const Json *g = O(&root, "game")) {
        v.game.name = S(g, "name");
        v.game.status = S(g, "status");
        v.game.back_to_game = S(g, "backToGame", "Back to Game");
        v.game.quit = ReadConfirm(O(g, "quit"));
    }
    if (const Json *l = O(&root, "lobby")) {
        LobbyPane &p = v.lobby;
        p.title = S(l, "title");
        p.subtitle = S(l, "subtitle");
        p.kind = S(l, "kind");
        p.note = S(l, "note");
        p.you = S(l, "you", "You");
        p.seated = B(l, "seated");
        p.in_lobby = B(l, "inLobby");
        p.leader = B(l, "leader");
        if (const Json *i = O(l, "invite")) {
            p.has_invite = true;
            p.invite_label = S(i, "label");
            p.invite_enabled = B(i, "enabled");
            p.invite_why = S(i, "why");
        }
        if (const Json *pin = O(l, "pin")) {
            p.pin_label = S(pin, "label");
            p.pin_text = S(pin, "text");
            p.pin_caption = S(pin, "caption");
            p.has_pin = !p.pin_text.empty();
        }
        if (const Json *join = O(l, "joinPin")) {
            p.join_pin = ReadConfirm(join);
            p.pin_erase = S(join, "erase", "Backspace");
        }
        if (const Json *players = A(l, "players")) {
            for (const Json &e : players->items) {
                if (e.type != Json::Type::Object || p.players.size() >= kMaxRows) continue;
                LobbyPlayer x;
                x.name = S(&e, "name");
                if (x.name.empty()) continue;
                x.initials = S(&e, "initials", "?");
                x.disc = C(&e, "disc", x.disc);
                x.you = B(&e, "you");
                x.relation = S(&e, "relation");
                x.relation_tone = S(&e, "relationTone");
                x.can_friend = B(&e, "canFriend");
                x.friend_label = S(&e, "friendLabel");
                x.can_kick = B(&e, "canKick");
                x.kick_title = S(&e, "kickTitle");
                x.kick_body = S(&e, "kickBody");
                x.xuid = S(&e, "xuid");
                p.players.push_back(std::move(x));
            }
        }
        if (const Json *s = O(l, "settings")) {
            p.has_settings = true;
            p.settings_header = S(s, "header");
            p.name_label = S(s, "nameLabel");
            p.name = S(s, "name");
            p.rename = S(s, "rename");
            const Json *io = O(s, "invitedOnly");
            p.io_label = S(io, "label");
            p.io_caption = S(io, "caption");
            p.invited_only = B(io, "on");
        }
        p.leave = ReadConfirm(O(l, "leave"));
        const Json *pl = O(l, "player");
        p.kick = S(pl, "kick");
        p.kick_caption = S(pl, "kickCaption");
        p.kick_yes = S(pl, "kickYes", "Remove");
        p.no = S(pl, "no", "Cancel");
    }
    if (const Json *f = O(&root, "friends")) {
        FriendsPane &p = v.friends;
        p.title = S(f, "title");
        p.subtitle = S(f, "subtitle");
        if (const Json *locked = O(f, "locked")) {
            p.locked = true;
            p.locked_title = S(locked, "title");
            p.locked_text = S(locked, "text");
        }
        p.signed_in = B(f, "signedIn");
        p.loading = B(f, "loading");
        p.empty = S(f, "empty");
        const Json *add = O(f, "add");
        p.add_placeholder = S(add, "placeholder");
        p.add_label = S(add, "label", "Add");
        p.add_title = S(add, "title");
        p.note = S(f, "note");
        p.note_tone = S(f, "noteTone", "muted");
        const Json *inv = O(f, "invite");
        p.invite_title = S(inv, "title");
        p.invite_subtitle = S(inv, "subtitle");
        p.invite_warns = B(inv, "warns");
        p.invite_empty = S(inv, "empty");
        p.invite_search = S(inv, "search", "Search");
        p.invite_no_match = S(inv, "noMatch");
        const Json *card = O(f, "card");
        p.card_join = S(card, "join");
        p.card_ask_join = S(card, "askJoin");
        p.card_invite = S(card, "invite");
        p.card_remove = S(card, "remove");
        p.remove_title = S(card, "removeTitle");
        p.remove_yes = S(card, "removeYes", "Remove");
        p.card_close = S(card, "close", "Close");
        p.card_no = S(card, "no", "Cancel");
        p.card_add = S(card, "add", "Add Friend");
        p.card_accept_request = S(card, "acceptRequest", "Accept Request");
        p.card_sent = S(card, "sent", "Request sent");
        if (const Json *sections = A(f, "sections")) {
            for (const Json &e : sections->items) {
                if (e.type != Json::Type::Object || p.sections.size() >= 8) continue;
                FriendSection s;
                s.key = S(&e, "key");
                s.title = S(&e, "title");
                if (const Json *rows = A(&e, "rows")) {
                    for (const Json &r : rows->items) {
                        if (r.type != Json::Type::Object || s.rows.size() >= kMaxRows) continue;
                        FriendRow x;
                        x.kind = S(&r, "kind");
                        x.id = S(&r, "id");
                        x.name = S(&r, "name");
                        if (x.kind.empty() || x.name.empty()) continue;
                        x.initials = S(&r, "initials", "?");
                        x.disc = C(&r, "disc", x.disc);
                        x.note = S(&r, "note");
                        x.accept = S(&r, "accept");
                        x.decline = S(&r, "decline");
                        x.presence = S(&r, "presence");
                        x.state = S(&r, "state");
                        if (const Json *join = O(&r, "join")) {
                            x.has_join = true;
                            x.join_label = S(join, "label");
                            x.join_action = S(join, "action");
                        }
                        const Json *pill = O(&r, "pill");
                        x.pill_text = S(pill, "text");
                        x.pill_state = S(pill, "state");
                        x.show_pill = B(&r, "showPill");
                        x.can_invite = B(&r, "canInvite");
                        x.remove_body = S(&r, "removeBody");
                        x.xuid = S(&r, "xuid");
                        s.rows.push_back(std::move(x));
                    }
                }
                p.sections.push_back(std::move(s));
            }
        }
    }
    if (const Json *r = O(&root, "report")) {
        ReportTexts &x = v.report;
        x.present = true;
        x.enabled = B(r, "enabled");
        x.label = S(r, "label", "Report");
        x.caption = S(r, "caption");
        x.title = S(r, "title");
        x.what = S(r, "what");
        x.send = S(r, "send", "Send Report");
        x.no = S(r, "no", "Cancel");
        x.why = S(r, "why");
        if (const Json *reasons = A(r, "reasons"))
            for (const Json &e : reasons->items) {
                if (e.type != Json::Type::Object || x.reasons.size() >= 16) continue;
                std::string code = S(&e, "code"), label = S(&e, "label");
                if (!code.empty()) x.reasons.emplace_back(std::move(code), label.empty() ? code : std::move(label));
            }
        if (x.reasons.empty()) x.enabled = false;
    }
    out = std::move(v);
    return true;
}

} // namespace fi::v4
