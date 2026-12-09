// UI pipe protocol 2 (OD-112) golden vectors: the same hex strings as UiFrameTests.cs (which checks
// that this file still carries them), byte for byte with the launcher's UiFrame codec.
#include "../src/ui_frames.h"

#include <algorithm>
#include <cstdio>
#include <string>
#include <vector>

namespace {

int g_failures = 0;

void Check(bool ok, const char *what) {
    if (!ok) {
        std::printf("FAIL: %s\n", what);
        ++g_failures;
    }
}

std::vector<uint8_t> Hex(const char *text) {
    std::vector<uint8_t> out;
    for (const char *p = text; *p;) {
        if (*p == ' ') { ++p; continue; }
        out.push_back(static_cast<uint8_t>(std::stoul(std::string(p, 2), nullptr, 16)));
        p += 2;
    }
    return out;
}

// the body of a whole golden frame, after its length and type
std::vector<uint8_t> Body(const std::vector<uint8_t> &frame) { return {frame.begin() + 5, frame.end()}; }

constexpr const char *kPlayer = "08 00 00 00 17 02 00 34 32 01 00 67";
constexpr const char *kClick = "07 00 00 00 18 01 00 70 01 00 61";
constexpr const char *kPane = "33 00 00 00 16 08 00 70 6c 61 79 65 72 3a 31 01 00 54 01 00 73 00 00 01 01 01 00 48 01 01 00 70 01 00 71 01 01 0a 00 66 72 69 65 6e 64 2e 61 64 64 03 00 41 64 64 00";
// CR-L40 §1.3
constexpr const char *kServerStatus = "17 00 00 00 19 01 00 68 0f 0c 00 32 00 05 00 07 00 03 00 d2 00 00 00 54 01 00 00";
constexpr const char *kAvatar = "09 00 00 00 1a 01 00 01 00 01 02 03 04";
constexpr const char *kAvatarClear = "05 00 00 00 1a 00 00 00 00";
constexpr const char *kMine = "1d 00 00 00 0e 03 01 00 69 01 00 6e 01 00 68 01 00 63 02 03 08 01 01 01 00 31 01 00 67 01 00 04 01";
// OD-160: the connection in use (1 the official relay) and its notice ("r") after anyMode, only when known
constexpr const char *kMineTransport = "21 00 00 00 0e 03 01 00 69 01 00 6e 01 00 68 01 00 63 02 03 08 01 01 01 00 31 01 00 67 01 00 04 01 01 01 00 72";
// OD-204 (T-L6): the private flag after the official flag (written only when true, only with official)
constexpr const char *kMinePrivate = "23 00 00 00 0e 03 01 00 69 01 00 6e 01 00 68 01 00 63 02 03 08 01 01 01 00 31 01 00 67 01 00 04 01 01 01 00 72 01 01";
// Protocol 4 (OD-181, CR-L48): RosterMods{"w", [{"42", [{"A", "2"}]}]} and the empty one (no world)
constexpr const char *kRosterMods = "10 00 00 00 1e 01 00 77 01 02 00 34 32 01 01 00 41 01 00 32";
constexpr const char *kRosterModsNone = "04 00 00 00 1e 00 00 00";
// Protocol 5 (OD-193 F-2): the game's PLAYER ACTIONS. PlayerStateQuery{"42"}, PlayerState{"42", friend},
// PlayerActionRequest{7, "42", report, abuse}, PlayerActionDone{7, "42", report submitted, friend}
constexpr const char *kPlayerStateQuery = "05 00 00 00 1f 02 00 34 32";
constexpr const char *kPlayerState = "06 00 00 00 20 02 00 34 32 02";
constexpr const char *kPlayerActionRequest = "0b 00 00 00 21 07 00 00 00 02 00 34 32 05 02";
constexpr const char *kPlayerActionDone = "0b 00 00 00 22 07 00 00 00 02 00 34 32 01 02";
// PlayerActionRequest{0x01020304, "42", add, no reason}
constexpr const char *kPlayerActionAdd = "0b 00 00 00 21 04 03 02 01 02 00 34 32 01 00";
// Protocol 6 (OD-204 T-L3): InvitePrompt{"i1", "g", "freeroam", 120 s}, its withdrawal {"i1", "", "", 0}, InviteAnswer{"i1", accept}
constexpr const char *kInvitePrompt = "14 00 00 00 23 02 00 69 31 01 00 67 08 00 66 72 65 65 72 6f 61 6d 78 00";
constexpr const char *kInviteWithdraw = "0b 00 00 00 23 02 00 69 31 00 00 00 00 00 00";
constexpr const char *kInviteNotice = "15 00 00 00 23 02 00 69 31 01 00 67 08 00 66 72 65 65 72 6f 61 6d 78 00 01"; // OD-223 revised
constexpr const char *kInviteAnswer = "06 00 00 00 24 02 00 69 31 01";
// T-L3: the toast's additive flags (always), and MyWorld's additive leader ("1") after the private flag
constexpr const char *kToastPlainHex = "08 00 00 00 03 01 02 32 00 01 00 74";
constexpr const char *kToastAlwaysHex = "09 00 00 00 03 01 02 32 00 01 00 74 01";
constexpr const char *kMineLeader = "26 00 00 00 0e 03 01 00 69 01 00 6e 01 00 68 01 00 63 02 03 08 01 01 01 00 31 01 00 67 01 00 04 01 01 01 00 72 01 01 01 00 31";

// Protocol 7 (OD-204 T-L4): FriendPicker{open, list, [{"1", "g", available}]}, FriendPicker{refresh, unavailable, []},
// FriendPickerAsk{}, InviteSend{"1"} (UiFrameTests.GoldenFriendPicker* / GoldenPickerAsk / GoldenInviteSend)
constexpr const char *kPickerOpenHex = "0b 00 00 00 25 01 00 01 01 00 31 01 00 67 00";
constexpr const char *kPickerUnavailableHex = "04 00 00 00 25 00 01 00";
constexpr const char *kPickerAsk = "01 00 00 00 26";
constexpr const char *kInviteSend = "04 00 00 00 27 01 00 31";

// Protocol 8 (OD-210, CR-S101, W14): LobbyJoinModes{"w1", Hardcore only, all offered}, LobbyJoinModes{none}, JoinModesSet{Noob only}
// (UiFrameTests.W14_golden_*)
constexpr const char *kJoinModesHex = "07 00 00 00 28 02 00 77 31 01 07";
constexpr const char *kJoinModesNoneHex = "05 00 00 00 28 00 00 00 00";
constexpr const char *kJoinModesSetHex = "02 00 00 00 29 02";

// Protocol 10 (OD-211, CR-S102, W15): the friends sidebar (FriendsSidebarTests.The_friends_frames_are_byte_for_byte_the_overlays)
constexpr const char *kFriendsStateHex = "88 00 00 00 2a 03 01 01 00 37 03 00 41 6e 61 19 00 03 00 46 48 32 02 00 05 00 61 6e 61 5f 64 05 00 41 6e 61 20 44 90 01 00 00 37 00 68 74 74 70 73 3a 2f 2f 70 6c 61 79 2e 69 6e 66 69 6e 69 74 79 2d 68 6f 72 69 7a 6f 6e 2e 63 6f 6d 2f 66 68 32 2f 6e 6f 6f 62 2f 70 72 6f 66 69 6c 65 73 2f 41 6e 61 02 03 00 41 6e 61 01 03 00 46 48 32 04 00 41 6e 61 48 00 03 00 46 48 32 01 01 00 39 02 00 42 6f 01 02 00 72 31 02 00 43 79";
constexpr const char *kFriendsStateNoneHex = "05 00 00 00 2a 00 00 00 00";
constexpr const char *kFriendsAddHex = "0b 00 00 00 2b 02 00 00 05 00 41 6e 61 20 48";
constexpr const char *kFriendsAskHex = "07 00 00 00 2b 06 01 00 37 00 00";
constexpr const char *kFriendsResultHex = "1e 00 00 00 2c 02 01 19 00 41 73 6b 65 64 20 41 6e 61 20 74 6f 20 6c 65 74 20 79 6f 75 20 6a 6f 69 6e";
// Protocol 11 (OD-211, CR-S102): FriendAvatar (FriendsSidebarTests.The_friend_avatar_frame_is_byte_for_byte_the_overlays): a clear, and a
// 96 x 96 image whose byte i is (i * 7 + 3) & 0xFF, held by its header and the FNV-1a 32 of the whole frame
constexpr const char *kFriendAvatarClearHex = "06 00 00 00 2d 01 00 37 00 00";
constexpr const char *kFriendAvatarHeadHex = "06 90 00 00 2d 01 00 37 60 00";
constexpr uint32_t kFriendAvatarFnv = 0x1460847cu;
// Protocol 12 (INVITE_UX): FriendsOpen{invite}, FriendsOpen{list}, and a FriendsState row in this lobby (flags online | in lobby, 0x0101)
// (InviteUxTests.Golden*): byte-built by hand, the same bytes the launcher writes
constexpr const char *kFriendsOpenInviteHex = "02 00 00 00 2e 01";
constexpr const char *kFriendsOpenListHex = "02 00 00 00 2e 00";
constexpr const char *kFriendsInLobbyHex = "1c 00 00 00 2a 03 01 01 00 37 01 00 41 01 01 00 00 02 00 00 00 00 00 ff ff ff ff 00 00 00 00 00";

// Protocol 13 (OD-253, LOBBY_API §3-§6): the host's join requests, the answer, the lobby notices, MyWorld role 1 and WorldAction 1/3
// (OverlayLobbyTests.Golden*): byte-built by hand, the same bytes the launcher writes
constexpr const char *kLobbyRequestsHex = "16 00 00 00 2f 02 02 00 72 31 01 00 41 00 2c 01 02 00 72 32 01 00 42 01 01 00";
constexpr const char *kLobbyRequestsNoneHex = "02 00 00 00 2f 00";
constexpr const char *kLobbyAcceptHex = "06 00 00 00 30 02 00 72 31 01";
constexpr const char *kLobbyDeclineHex = "06 00 00 00 30 02 00 72 31 00";
constexpr const char *kLobbyWaitingHex = "07 00 00 00 31 01 01 00 48 2c 01";
constexpr const char *kLobbyHostLeftHex = "06 00 00 00 31 07 00 00 00 00";
constexpr const char *kMineHostingHex = "25 00 00 00 0e 01 01 00 77 01 00 4e 01 00 48 09 00 34 38 32 30 2d 31 35 37 33 00 02 08 01 01 01 00 31 01 00 48 00 00 04 00";
constexpr const char *kWorldKickHex = "09 00 00 00 0f 03 01 00 32 01 00 42 00";
constexpr const char *kWorldEndHex = "07 00 00 00 0f 01 00 00 00 00 00";

} // namespace

int main() {
    using namespace fi;
    Check(wire::Frame(0x17, EncodePlayerDetailsQuery("42", "g")) == Hex(kPlayer), "PlayerDetailsQuery");
    Check(wire::Frame(0x18, EncodePaneActionClick("p", "a")) == Hex(kClick), "PaneActionClick");

    const auto pane_bytes = Body(Hex(kPane));
    DetailPane pane;
    Check(DecodeDetailPane(pane_bytes.data(), pane_bytes.size(), pane), "DetailPane decodes");
    Check(pane.id == "player:1" && pane.title == "T" && pane.subtitle == "s" && pane.avatar.empty(), "pane header");
    Check(pane.sections.size() == 1 && pane.sections[0].kind == 1 && pane.sections[0].heading == "H" && pane.sections[0].entries.size() == 1
              && pane.sections[0].entries[0].primary == "p" && pane.sections[0].entries[0].secondary == "q" && pane.sections[0].entries[0].icon == PaneIcon::Player,
          "pane section");
    Check(pane.actions.size() == 1 && pane.actions[0].id == "friend.add" && pane.actions[0].label == "Add" && !pane.actions[0].enabled, "pane action");
    Check(wire::Frame(0x16, EncodeDetailPane(pane)) == Hex(kPane), "DetailPane re-encodes");

    // malformed: every truncation, a trailing byte, a flag that is not 0/1, counts past their bound, unknown icons
    for (size_t cut = 0; cut < pane_bytes.size(); ++cut) {
        DetailPane p;
        Check(!DecodeDetailPane(pane_bytes.data(), cut, p), "truncated pane refused");
    }
    // Protocol 4 (OD-181, CR-L48): each lobby player's declared mods; mods never block a join
    {
        Check(kUiProtocol >= 4, "protocol 4 or later (5 since OD-193 F-2)");
        const auto bytes = Body(Hex(kRosterMods));
        RosterMods m;
        Check(DecodeRosterMods(bytes.data(), bytes.size(), m), "RosterMods decodes");
        Check(m.world == "w" && m.members.size() == 1 && m.members[0].xuid == "42" && m.members[0].mods.size() == 1
                  && m.members[0].mods[0].id == "A" && m.members[0].mods[0].version == "2", "RosterMods member");
        Check(m.Of("w", "42") != nullptr && m.Of("w", "7") == nullptr && m.Of("other", "42") == nullptr, "RosterMods lookup by world and XUID");
        Check(wire::Frame(0x1E, EncodeRosterMods(m)) == Hex(kRosterMods), "RosterMods re-encodes");
        const auto none = Body(Hex(kRosterModsNone));
        RosterMods empty;
        Check(DecodeRosterMods(none.data(), none.size(), empty) && empty.world.empty() && empty.members.empty(), "RosterMods none");
        Check(wire::Frame(0x1E, EncodeRosterMods(empty)) == Hex(kRosterModsNone), "RosterMods none re-encodes");
        for (size_t cut = 0; cut < bytes.size(); ++cut) {
            RosterMods r;
            Check(!DecodeRosterMods(bytes.data(), cut, r), "truncated RosterMods refused");
        }
        auto b = bytes;
        b.push_back(0);
        RosterMods r;
        Check(!DecodeRosterMods(b.data(), b.size(), r), "RosterMods trailing byte refused");
        b = bytes;
        b[3] = 17; // 17 members
        Check(!DecodeRosterMods(b.data(), b.size(), r), "RosterMods 17 members refused");
        b = bytes;
        b[6] = 'x'; // a XUID that is not decimal
        Check(!DecodeRosterMods(b.data(), b.size(), r), "RosterMods bad XUID refused");
        b = bytes;
        b[8] = 0; // a listed player without mods
        Check(!DecodeRosterMods(b.data(), b.size(), r), "RosterMods member without mods refused");
        const std::vector<uint8_t> nobody = {0, 0, 1, 2, 0, '4', '2', 1, 1, 0, 'A', 1, 0, '2'}; // no world, one player
        Check(!DecodeRosterMods(nobody.data(), nobody.size(), r), "RosterMods without a world lists nobody");
    }
    // CR-L43 (OD-141): MyWorld carries anyMode
    {
        const auto mine_bytes = Body(Hex(kMine));
        MyWorld m;
        Check(DecodeMyWorld(mine_bytes.data(), mine_bytes.size(), m), "MyWorld decodes");
        Check(m.role == 3 && m.world == "i" && m.name == "n" && m.host == "h" && m.code == "c" && m.audience == 2 && m.players == 3 && m.max == 8 && m.named,
              "MyWorld header");
        Check(m.members.size() == 1 && m.members[0].xuid == "1" && m.members[0].gamertag == "g" && m.members[0].tier == 1 && m.members[0].role == 0
                  && m.members[0].friend_state == 4, "MyWorld member");
        Check(m.any_mode, "MyWorld open to Hardcore and Noob");
        Check(wire::Frame(0x0E, EncodeMyWorld(m)) == Hex(kMine), "MyWorld re-encodes");
        auto older = mine_bytes;
        older.pop_back(); // an older launcher's frame: no anyMode
        MyWorld o;
        Check(DecodeMyWorld(older.data(), older.size(), o) && !o.any_mode && o.members.size() == 1, "an older launcher's MyWorld decodes");
        auto bad = mine_bytes;
        bad.back() = 2;
        Check(!DecodeMyWorld(bad.data(), bad.size(), o), "MyWorld anyMode 2 refused");
        for (size_t cut = 0; cut + 1 < mine_bytes.size(); ++cut) {
            MyWorld t;
            Check(!DecodeMyWorld(mine_bytes.data(), cut, t), "truncated MyWorld refused");
        }
        Check(m.transport == kTransportUnknown && m.notice.empty(), "a MyWorld without OD-160's fields is unknown");
        // OD-160: the connection in use and its notice
        const auto relayed = Body(Hex(kMineTransport));
        MyWorld r;
        Check(DecodeMyWorld(relayed.data(), relayed.size(), r) && r.any_mode && r.transport == kTransportRelay && r.notice == "r",
              "MyWorld with the relay and its notice");
        Check(wire::Frame(0x0E, EncodeMyWorld(r)) == Hex(kMineTransport), "MyWorld with a transport re-encodes");
        for (uint8_t wrong : {static_cast<uint8_t>(0), static_cast<uint8_t>(3)}) {
            auto tampered = relayed;
            tampered[tampered.size() - 4] = wrong;
            Check(!DecodeMyWorld(tampered.data(), tampered.size(), o), "MyWorld transport 0 or 3 refused");
        }
        for (size_t cut = mine_bytes.size() + 1; cut < relayed.size(); ++cut) {
            MyWorld t;
            Check(!DecodeMyWorld(relayed.data(), cut, t), "truncated OD-160 fields refused");
        }
        Check(!r.official && !m.official, "a MyWorld without OD-192's flag is not official");
        // OD-192: the official flag after the notice (written only when true), the transport then written even when unknown
        auto official = relayed;
        official.push_back(1);
        MyWorld of;
        Check(DecodeMyWorld(official.data(), official.size(), of) && of.official && of.transport == kTransportRelay && of.notice == "r",
              "an official MyWorld with the relay");
        Check(EncodeMyWorld(of) == official, "an official MyWorld re-encodes");
        auto unknown = official;
        unknown[unknown.size() - 5] = kTransportUnknown;
        MyWorld ou;
        Check(DecodeMyWorld(unknown.data(), unknown.size(), ou) && ou.official && ou.transport == kTransportUnknown, "an official MyWorld, transport unknown");
        Check(EncodeMyWorld(ou) == unknown, "an official MyWorld with an unknown transport re-encodes");
        MyWorld plain = m;
        plain.official = true;
        auto expect = mine_bytes;
        for (uint8_t b : std::initializer_list<uint8_t>{0, 0, 0, 1}) expect.push_back(b); // transport 0, an empty notice, official
        Check(EncodeMyWorld(plain) == expect, "official alone writes the unknown transport and an empty notice");
        auto off = official;
        off.back() = 0;
        Check(!DecodeMyWorld(off.data(), off.size(), ou) || !ou.official, "official 0 is not official");
        auto off_unknown = unknown;
        off_unknown.back() = 0;
        Check(!DecodeMyWorld(off_unknown.data(), off_unknown.size(), ou), "an unknown transport without the official flag refused");
        // OD-204 (T-L6): the private flag after the official one, byte for byte the launcher's; never without the official flag
        const auto private_bytes = Body(Hex(kMinePrivate));
        MyWorld pv;
        Check(DecodeMyWorld(private_bytes.data(), private_bytes.size(), pv) && pv.official && pv.is_private, "a private official MyWorld");
        Check(wire::Frame(0x0E, EncodeMyWorld(pv)) == Hex(kMinePrivate), "a private MyWorld re-encodes");
        Check(!of.is_private, "an official MyWorld without the private flag is not private");
        auto private_alone = private_bytes;
        private_alone[private_alone.size() - 2] = 0;
        Check(!DecodeMyWorld(private_alone.data(), private_alone.size(), pv), "a private flag without the official flag refused");
        MyWorld not_official = of;
        not_official.official = false;
        not_official.is_private = true;
        Check(EncodeMyWorld(not_official) == relayed,
              "a private flag alone is never written");
        // OD-204 (T-L3): the leader's XUID after the private flag, only when private and known; an older reader ignores it
        const auto leader_bytes = Body(Hex(kMineLeader));
        MyWorld ld;
        Check(DecodeMyWorld(leader_bytes.data(), leader_bytes.size(), ld) && ld.is_private && ld.leader == "1", "a private MyWorld with its leader");
        Check(wire::Frame(0x0E, EncodeMyWorld(ld)) == Hex(kMineLeader), "a private MyWorld with its leader re-encodes");
        Check(pv.leader.empty(), "a private MyWorld without the field: the leader is unknown");
        MyWorld no_leader = ld;
        no_leader.leader.clear();
        Check(wire::Frame(0x0E, EncodeMyWorld(no_leader)) == Hex(kMinePrivate), "an unknown leader keeps T-L6's bytes");
        MyWorld official_leader = of;
        official_leader.leader = "1";
        Check(EncodeMyWorld(official_leader) == official, "a leader is never written without the private flag");
        auto bad_leader = leader_bytes;
        bad_leader.back() = 'x';
        Check(!DecodeMyWorld(bad_leader.data(), bad_leader.size(), ld), "a leader that is not a decimal XUID refused");
        for (size_t cut = private_bytes.size() + 1; cut < leader_bytes.size(); ++cut) {
            MyWorld t;
            Check(!DecodeMyWorld(leader_bytes.data(), cut, t), "a truncated leader refused");
        }
        auto empty_leader = private_bytes;
        empty_leader.push_back(0);
        empty_leader.push_back(0);
        Check(!DecodeMyWorld(empty_leader.data(), empty_leader.size(), ld), "an empty leader on the wire refused (unknown is no field)");
    }
    // T-L3: the toast's additive flags; an older launcher's toast has none
    {
        const auto plain = Body(Hex(kToastPlainHex));
        ToastFrame t;
        Check(DecodeToast(plain.data(), plain.size(), t) && t.level == 1 && t.icon == 2 && t.ttl == 50 && t.text == "t" && !t.always(), "a toast without flags");
        Check(wire::Frame(0x03, EncodeToast(t)) == Hex(kToastPlainHex), "a toast without flags re-encodes");
        const auto always = Body(Hex(kToastAlwaysHex));
        Check(DecodeToast(always.data(), always.size(), t) && t.always(), "a toast always shown");
        Check(wire::Frame(0x03, EncodeToast(t)) == Hex(kToastAlwaysHex), "a toast always shown re-encodes");
        auto unknown = always;
        unknown.back() = 0xFE; // a newer launcher's bits: ignored, never "always"
        Check(DecodeToast(unknown.data(), unknown.size(), t) && !t.always() && t.text == "t", "unknown toast flags ignored");
        for (size_t cut = 0; cut + 1 < plain.size(); ++cut) {
            ToastFrame c;
            Check(!DecodeToast(plain.data(), cut, c), "a truncated toast refused");
        }
    }
    // Protocol 7 (OD-204 T-L4): the friend picker, its ask and the invite
    {
        Check(kUiProtocol >= 7, "this overlay speaks protocol 7 or later (8 since OD-210)");
        auto bytes = Body(Hex(kPickerOpenHex));
        FriendPickerFrame p;
        Check(DecodeFriendPicker(bytes.data(), bytes.size(), p) && p.open() && p.status == kPickerList && p.friends.size() == 1
                  && p.friends[0].xuid == "1" && p.friends[0].gamertag == "g" && p.friends[0].state == kPickerAvailable,
              "FriendPicker decodes");
        Check(wire::Frame(0x25, EncodeFriendPicker(p)) == Hex(kPickerOpenHex), "FriendPicker re-encodes");
        bytes = Body(Hex(kPickerUnavailableHex));
        FriendPickerFrame u;
        Check(DecodeFriendPicker(bytes.data(), bytes.size(), u) && !u.open() && u.status == kPickerUnavailable && u.friends.empty(),
              "FriendPicker unavailable decodes");
        Check(wire::Frame(0x25, EncodeFriendPicker(u)) == Hex(kPickerUnavailableHex), "FriendPicker unavailable re-encodes");
        Check(wire::Frame(0x26, {}) == Hex(kPickerAsk), "FriendPickerAsk");
        Check(wire::Frame(0x27, EncodeInviteSend("1")) == Hex(kInviteSend), "InviteSend");
        std::string x;
        auto send = Body(Hex(kInviteSend));
        Check(DecodeInviteSend(send.data(), send.size(), x) && x == "1", "InviteSend decodes");
        // strict: flags 2, status 2, rows with an unavailable list, a non-decimal XUID, state 4, an empty gamertag, trailing bytes
        auto bad = [&](size_t at, uint8_t value) {
            auto b = Body(Hex(kPickerOpenHex));
            b[at] = value;
            FriendPickerFrame f;
            return !DecodeFriendPicker(b.data(), b.size(), f);
        };
        Check(bad(0, 2), "picker flags 2 refused");
        Check(bad(1, 2), "picker status 2 refused");
        Check(bad(1, 1), "an unavailable list with rows refused");
        Check(bad(5, 'x'), "a picker XUID that is not decimal refused");
        Check(bad(9, 4), "picker state 4 refused");
        FriendPickerFrame e;
        e.friends = {{"1", "", kPickerAvailable}};
        const auto eb = EncodeFriendPicker(e);
        FriendPickerFrame f;
        Check(!DecodeFriendPicker(eb.data(), eb.size(), f), "a picker row without a gamertag refused");
        auto longer = Body(Hex(kPickerOpenHex));
        longer.push_back(0);
        Check(!DecodeFriendPicker(longer.data(), longer.size(), f), "trailing bytes refused");
        FriendPickerFrame many;
        many.friends.assign(kMaxPickerFriends + 1, PickerFriend{"1", "g", kPickerAvailable});
        const auto mb = EncodeFriendPicker(many);
        Check(!DecodeFriendPicker(mb.data(), mb.size(), f), "more than 100 rows refused");
        std::string y;
        const auto sb = EncodeInviteSend("12a");
        Check(!DecodeInviteSend(sb.data(), sb.size(), y), "InviteSend of a non-decimal XUID refused");
    }
    // Protocol 8 (OD-210, CR-S101, W14): the private lobby's "Who can join" and the leader's choice
    {
        Check(kUiProtocol == 13, "this overlay speaks protocol 13 (8 since OD-210; 9 since OD-208; 10 since OD-211: the friends sidebar; 11: friend avatars; 12: FriendsOpen, invite flags; 13 since OD-253: player-hosted lobbies)");
        auto bytes = Body(Hex(kJoinModesHex));
        LobbyJoinModesFrame j;
        Check(DecodeLobbyJoinModes(bytes.data(), bytes.size(), j) && j.world == "w1" && j.modes == kJoinHardcoreOnly && j.offered == kOfferAll,
              "LobbyJoinModes decodes");
        Check(wire::Frame(0x28, EncodeLobbyJoinModes(j)) == Hex(kJoinModesHex), "LobbyJoinModes re-encodes");
        bytes = Body(Hex(kJoinModesNoneHex));
        LobbyJoinModesFrame none;
        none.world = "x";
        Check(DecodeLobbyJoinModes(bytes.data(), bytes.size(), none) && none.world.empty() && none.offered == 0, "LobbyJoinModes none decodes");
        Check(wire::Frame(0x29, EncodeJoinModesSet(kJoinNoobOnly)) == Hex(kJoinModesSetHex), "JoinModesSet");
        uint8_t m = 9;
        auto set = Body(Hex(kJoinModesSetHex));
        Check(DecodeJoinModesSet(set.data(), set.size(), m) && m == kJoinNoobOnly, "JoinModesSet decodes");
        Check(EncodeJoinModesSet(7) == std::vector<uint8_t>{kJoinEveryone}, "an unknown choice is never sent: Everyone");
        // strict: modes 3, offered 8, a world without Everyone offered, no world with a value, trailing bytes
        auto bad = [&](size_t at, uint8_t value) {
            auto b = Body(Hex(kJoinModesHex));
            b[at] = value;
            LobbyJoinModesFrame f;
            return !DecodeLobbyJoinModes(b.data(), b.size(), f);
        };
        Check(bad(4, 3), "join modes 3 refused");
        Check(bad(5, 8), "offered bit 3 refused");
        Check(bad(5, kOfferHardcore | kOfferNoob), "a lobby without Everyone offered refused");
        auto empty = Body(Hex(kJoinModesNoneHex));
        empty[2] = kJoinNoobOnly;
        LobbyJoinModesFrame f;
        Check(!DecodeLobbyJoinModes(empty.data(), empty.size(), f), "no world with a value refused");
        auto longer = Body(Hex(kJoinModesHex));
        longer.push_back(0);
        Check(!DecodeLobbyJoinModes(longer.data(), longer.size(), f), "trailing bytes refused");
        const std::vector<uint8_t> three{3};
        Check(!DecodeJoinModesSet(three.data(), three.size(), m), "JoinModesSet 3 refused");
    }
    // Protocol 10 (OD-211, CR-S102, W15): the friends sidebar
    {
        auto bytes = Body(Hex(kFriendsStateHex));
        FriendsStateFrame f;
        Check(DecodeFriendsState(bytes.data(), bytes.size(), f) && f.loaded() && f.have_lobby() && f.friends.size() == 1 && f.requests.size() == 1 && f.joins.size() == 1,
              "FriendsState decodes");
        const auto &ana = f.friends[0];
        Check(ana.id == "7" && ana.name == "Ana" && ana.Has(kFriendOnline) && ana.Has(kFriendCanAsk) && ana.Has(kFriendCanInvite) && !ana.Has(kFriendExcluded) &&
                  ana.game == "FH2" && ana.activity == kActFreeRoam && ana.discord_user == "ana_d" && ana.discord_name == "Ana D" && ana.account_days == 400 &&
                  ana.profile_url == "https://play.infinity-horizon.com/fh2/noob/profiles/Ana" && ana.profiles.size() == 2 && ana.profiles[1].name == "AnaH" &&
                  ana.profiles[1].mode == 0 && f.requests[0].name == "Bo" && f.joins[0].id == "r1" && f.joins[0].name == "Cy",
              "FriendsState fields");
        Check(wire::Frame(0x2A, EncodeFriendsState(f)) == Hex(kFriendsStateHex), "FriendsState re-encodes");
        bytes = Body(Hex(kFriendsStateNoneHex));
        FriendsStateFrame none;
        none.flags = 3;
        Check(DecodeFriendsState(bytes.data(), bytes.size(), none) && !none.loaded() && none.friends.empty(), "an unloaded FriendsState decodes");
        Check(wire::Frame(0x2B, EncodeFriendsAction(kFriendsAdd, "", "Ana H")) == Hex(kFriendsAddHex), "FriendsAction add");
        Check(wire::Frame(0x2B, EncodeFriendsAction(kFriendsAsk, "7", "")) == Hex(kFriendsAskHex), "FriendsAction ask");
        uint8_t kind = 0;
        std::string id, text;
        auto add = Body(Hex(kFriendsAddHex));
        Check(DecodeFriendsAction(add.data(), add.size(), kind, id, text) && kind == kFriendsAdd && id.empty() && text == "Ana H", "FriendsAction decodes");
        Check(FriendsActionValid(kFriendsRefresh, "", "") && !FriendsActionValid(kFriendsRefresh, "7", "") && !FriendsActionValid(kFriendsAdd, "7", "x") &&
                  !FriendsActionValid(kFriendsAdd, "", "") && !FriendsActionValid(kFriendsUnfriend, "", "") && !FriendsActionValid(kFriendsUnfriend, "7", "x") &&
                  !FriendsActionValid(10, "7", "") && FriendsActionValid(kFriendsDeclineJoin, "r1", ""),
              "FriendsAction validity matches the launcher's");
        auto res = Body(Hex(kFriendsResultHex));
        FriendsResultFrame r;
        Check(DecodeFriendsResult(res.data(), res.size(), r) && r.kind == kFriendsAdd && r.result == kResultRequested && r.message == "Asked Ana to let you join",
              "FriendsResult decodes");
        Check(wire::Frame(0x2C, EncodeFriendsResult(r)) == Hex(kFriendsResultHex), "FriendsResult re-encodes");
        // strict: flags 4, activity 6, an unloaded list with rows, trailing bytes, a result past 5
        auto bad = [&](size_t at, uint8_t value) {
            auto b = Body(Hex(kFriendsStateHex));
            b[at] = value;
            FriendsStateFrame g;
            return !DecodeFriendsState(b.data(), b.size(), g);
        };
        Check(bad(0, 4), "friends flags 4 refused");
        Check(bad(0, 0), "an unloaded list with rows refused");
        Check(bad(1 + 1 + 3 + 5 + 2 + 5, 6), "activity 6 refused");
        auto longer = Body(Hex(kFriendsStateHex));
        longer.push_back(0);
        FriendsStateFrame g;
        Check(!DecodeFriendsState(longer.data(), longer.size(), g), "trailing bytes refused");
        res[1] = 6;
        Check(!DecodeFriendsResult(res.data(), res.size(), r), "result 6 refused");
    }
    // Protocol 12 (INVITE_UX): FriendsOpen, and the row flags in this lobby / invited
    {
        uint8_t mode = 9;
        auto open = Body(Hex(kFriendsOpenInviteHex));
        Check(DecodeFriendsOpen(open.data(), open.size(), mode) && mode == kFriendsOpenInvite, "FriendsOpen invite decodes");
        Check(wire::Frame(0x2E, EncodeFriendsOpen(kFriendsOpenInvite)) == Hex(kFriendsOpenInviteHex), "FriendsOpen invite encodes");
        auto list = Body(Hex(kFriendsOpenListHex));
        Check(DecodeFriendsOpen(list.data(), list.size(), mode) && mode == kFriendsOpenList, "FriendsOpen list decodes");
        Check(wire::Frame(0x2E, EncodeFriendsOpen(kFriendsOpenList)) == Hex(kFriendsOpenListHex), "FriendsOpen list encodes");
        open[0] = 2;
        Check(!DecodeFriendsOpen(open.data(), open.size(), mode), "FriendsOpen mode 2 refused");
        auto longer = Body(Hex(kFriendsOpenInviteHex));
        longer.push_back(0);
        Check(!DecodeFriendsOpen(longer.data(), longer.size(), mode), "FriendsOpen trailing byte refused");
        Check(!DecodeFriendsOpen(nullptr, 0, mode), "an empty FriendsOpen refused");
        auto row = Body(Hex(kFriendsInLobbyHex));
        FriendsStateFrame st;
        Check(DecodeFriendsState(row.data(), row.size(), st) && st.friends.size() == 1 && st.friends[0].Has(kFriendInLobby) &&
                  !st.friends[0].Has(kFriendInvited) && st.friends[0].Has(kFriendOnline),
              "a row in this lobby decodes");
        Check(wire::Frame(0x2A, EncodeFriendsState(st)) == Hex(kFriendsInLobbyHex), "a row in this lobby re-encodes");
        auto invited = row;
        invited[9] = 0x02; // flags high byte: invited instead of in this lobby
        Check(DecodeFriendsState(invited.data(), invited.size(), st) && st.friends[0].Has(kFriendInvited), "an invited row decodes");
        auto both = row;
        both[8] = 0x11; // online | can invite, with in this lobby
        Check(!DecodeFriendsState(both.data(), both.size(), st), "can invite with in this lobby refused");
        auto past = row;
        past[9] = 0x04; // bit 10: none yet
        Check(!DecodeFriendsState(past.data(), past.size(), st), "friend flag bit 10 refused");
    }
    // Protocol 11 (OD-211, CR-S102): a friend's Discord avatar
    {
        FriendAvatarFrame image;
        image.id = "7";
        image.side = kFriendAvatarSide;
        image.rgba.resize(static_cast<size_t>(kFriendAvatarSide) * kFriendAvatarSide * 4);
        for (size_t i = 0; i < image.rgba.size(); ++i) image.rgba[i] = static_cast<uint8_t>((i * 7 + 3) & 0xFF);
        const auto frame = wire::Frame(0x2D, EncodeFriendAvatar(image));
        const auto head = Hex(kFriendAvatarHeadHex);
        uint32_t fnv = 2166136261u;
        for (uint8_t b : frame) fnv = (fnv ^ b) * 16777619u;
        Check(frame.size() == 36874 && std::equal(head.begin(), head.end(), frame.begin()) && fnv == kFriendAvatarFnv, "FriendAvatar golden (header and FNV-1a)");
        const auto body = Body(frame);
        FriendAvatarFrame back;
        Check(DecodeFriendAvatar(body.data(), body.size(), back) && back.id == "7" && back.side == 96 && back.rgba == image.rgba, "FriendAvatar decodes");
        FriendAvatarFrame clear;
        clear.id = "7";
        Check(wire::Frame(0x2D, EncodeFriendAvatar(clear)) == Hex(kFriendAvatarClearHex), "FriendAvatar clear");
        auto cb = Body(Hex(kFriendAvatarClearHex));
        FriendAvatarFrame c2;
        Check(DecodeFriendAvatar(cb.data(), cb.size(), c2) && c2.id == "7" && c2.side == 0 && c2.rgba.empty(), "FriendAvatar clear decodes");
        // strict: another side, a short or long image, a bad id
        auto bad_side = body;
        bad_side[3] = 64;
        Check(!DecodeFriendAvatar(bad_side.data(), bad_side.size(), c2), "FriendAvatar side 64 refused");
        Check(!DecodeFriendAvatar(body.data(), body.size() - 1, c2), "a short FriendAvatar refused");
        auto longer = body;
        longer.push_back(0);
        Check(!DecodeFriendAvatar(longer.data(), longer.size(), c2), "a long FriendAvatar refused");
        auto bad_id = cb;
        bad_id[2] = ' ';
        Check(!DecodeFriendAvatar(bad_id.data(), bad_id.size(), c2), "FriendAvatar id outside PaneKey refused");
    }
    // Protocol 6 (OD-204 T-L3): the invite prompt and its answer
    {
        Check(kUiProtocol >= 6, "this overlay speaks protocol 6 or later (7 since T-L4)");
        const auto bytes = Body(Hex(kInvitePrompt));
        InvitePromptFrame p;
        Check(DecodeInvitePrompt(bytes.data(), bytes.size(), p) && p.id == "i1" && p.from == "g" && p.activity == "freeroam" && p.expires == 120,
              "InvitePrompt decodes");
        Check(wire::Frame(0x23, EncodeInvitePrompt(p)) == Hex(kInvitePrompt), "InvitePrompt re-encodes");
        const auto withdraw = Body(Hex(kInviteWithdraw));
        InvitePromptFrame wd;
        Check(DecodeInvitePrompt(withdraw.data(), withdraw.size(), wd) && wd.id == "i1" && wd.expires == 0, "an InvitePrompt withdrawal");
        Check(wire::Frame(0x23, EncodeInvitePrompt(wd)) == Hex(kInviteWithdraw), "an InvitePrompt withdrawal re-encodes");
        Check(!p.notice && !wd.notice, "an accept prompt and a withdrawal are no notice");
        const auto notice = Body(Hex(kInviteNotice));
        InvitePromptFrame n;
        Check(DecodeInvitePrompt(notice.data(), notice.size(), n) && n.notice && n.id == "i1" && n.expires == 120, "an InvitePrompt notice (OD-223 revised)");
        Check(wire::Frame(0x23, EncodeInvitePrompt(n)) == Hex(kInviteNotice), "an InvitePrompt notice re-encodes");
        auto wd_notice = withdraw;
        wd_notice.push_back(1);
        Check(!DecodeInvitePrompt(wd_notice.data(), wd_notice.size(), n), "a withdrawal with the notice byte refused");
        auto notice2 = notice;
        notice2.back() = 2;
        Check(!DecodeInvitePrompt(notice2.data(), notice2.size(), n), "a notice byte past 1 refused");
        Check(wire::Frame(0x24, EncodeInviteAnswer("i1", true)) == Hex(kInviteAnswer), "InviteAnswer accept");
        auto decline = Hex(kInviteAnswer);
        decline.back() = 0;
        Check(wire::Frame(0x24, EncodeInviteAnswer("i1", false)) == decline, "InviteAnswer decline");
        const auto answer = Body(Hex(kInviteAnswer));
        InviteAnswerFrame a;
        Check(DecodeInviteAnswer(answer.data(), answer.size(), a) && a.id == "i1" && a.accept, "InviteAnswer decodes");
        for (size_t cut = 0; cut < bytes.size(); ++cut) {
            InvitePromptFrame t;
            Check(!DecodeInvitePrompt(bytes.data(), cut, t), "a truncated InvitePrompt refused");
        }
        auto b = bytes;
        b.push_back(0);
        Check(!DecodeInvitePrompt(b.data(), b.size(), p), "InvitePrompt trailing byte refused");
        b = bytes;
        b[2] = ' '; // the id outside [A-Za-z0-9:._-]
        Check(!DecodeInvitePrompt(b.data(), b.size(), p), "InvitePrompt id with a space refused");
        b = bytes;
        b[b.size() - 2] = 0x11; // 3601 s
        b[b.size() - 1] = 0x0E;
        Check(!DecodeInvitePrompt(b.data(), b.size(), p), "InvitePrompt past an hour refused");
        auto anonymous = EncodeInvitePrompt({"i1", "", "freeroam", 60});
        Check(!DecodeInvitePrompt(anonymous.data(), anonymous.size(), p), "an InvitePrompt without its inviter refused");
        auto empty_id = EncodeInvitePrompt({"", "g", "freeroam", 60});
        Check(!DecodeInvitePrompt(empty_id.data(), empty_id.size(), p), "an InvitePrompt without an id refused");
        auto long_name = EncodeInvitePrompt({"i1", std::string(kMaxGamertag + 1, 'g'), "freeroam", 60});
        Check(!DecodeInvitePrompt(long_name.data(), long_name.size(), p), "a 65 B gamertag refused");
        auto long_activity = EncodeInvitePrompt({"i1", "g", std::string(kMaxInviteActivity + 1, 'a'), 60});
        Check(!DecodeInvitePrompt(long_activity.data(), long_activity.size(), p), "a 17 B activity refused");
        auto bad_flag = answer;
        bad_flag.back() = 2;
        Check(!DecodeInviteAnswer(bad_flag.data(), bad_flag.size(), a), "InviteAnswer accept 2 refused");
    }
    {
        auto b = pane_bytes;
        b[30] = 7; // the entry's icon
        DetailPane p;
        Check(!DecodeDetailPane(b.data(), b.size(), p), "unknown icon refused");
        b = pane_bytes;
        b[18] = 9; // 9 sections
        Check(!DecodeDetailPane(b.data(), b.size(), p), "9 sections refused");
    }
    // the launcher's bounds, refused by the decoder as UiFrame.cs refuses them
    {
        auto refused_pane = [&](auto change, const char *what) {
            DetailPane p = pane;
            change(p);
            const auto body = EncodeDetailPane(p);
            DetailPane back;
            Check(!DecodeDetailPane(body.data(), body.size(), back), what);
        };
        refused_pane([](DetailPane &p) { p.sections[0].entries.assign(33, p.sections[0].entries[0]); }, "33 entries refused");
        refused_pane([](DetailPane &p) { p.actions.assign(5, p.actions[0]); }, "5 actions refused");
        refused_pane([](DetailPane &p) { p.actions[0].id.clear(); }, "empty action id refused");
        refused_pane([](DetailPane &p) { p.actions[0].id = "add friend"; }, "action id outside [A-Za-z0-9:._-] refused");
        refused_pane([](DetailPane &p) { p.id = "player 1"; }, "pane id outside [A-Za-z0-9:._-] refused");
        refused_pane([](DetailPane &p) { p.id.assign(kMaxPaneId + 1, 'p'); }, "65 B pane id refused");
        refused_pane([](DetailPane &p) { p.sections[0].kind = 2; }, "section kind 2 refused");
        refused_pane([](DetailPane &p) { p.title.assign(kMaxPaneText + 1, 't'); }, "513 B title refused");
        refused_pane([](DetailPane &p) { p.avatar.assign(kMaxPaneId + 1, 'a'); }, "65 B avatar refused");
        DetailPane closing = pane;
        closing.id.clear();
        const auto body = EncodeDetailPane(closing);
        DetailPane back;
        Check(DecodeDetailPane(body.data(), body.size(), back) && back.id.empty(), "an empty pane id (close) decodes");
    }
    // the game's gamertag never makes a frame the launcher refuses: cut on a code point, or dropped
    {
        std::string long_name;
        for (int i = 0; i < 300; ++i) long_name += "\xC3\xA9"; // 600 B of "é"
        const auto cut = Utf8Cut(long_name, kMaxPaneText);
        Check(cut.size() == 512 && Utf8(cut), "a long gamertag is cut to 512 B of whole code points");
        Check(Utf8Cut(std::string(511, 'a') + "\xC3\xA9", kMaxPaneText).size() == 511, "the cut never splits a code point");
        Check(Utf8Cut("\xFF" "abc", kMaxPaneText).empty(), "an invalid gamertag is dropped");
        const auto body = EncodePlayerDetailsQuery("42", long_name);
        Check(body.size() == 2 + 2 + 2 + 512, "PlayerDetailsQuery carries the cut gamertag");
        Check(PaneKey("player:2535100000000042") && PaneKey("friend.add") && !PaneKey("") && !PaneKey("a b") && !PaneKey(std::string(65, 'a')), "pane keys");
    }
    // CR-L40: the server status and the avatar
    {
        const auto bytes = Body(Hex(kServerStatus));
        ServerStatus st;
        Check(DecodeServerStatus(bytes.data(), bytes.size(), st), "ServerStatus decodes");
        Check(st.server == "h" && st.flags == ServerStatus::All && st.online == 12 && st.capacity == 50 && st.hardcore == 5 && st.noob == 7
                  && st.lobbies == 3 && st.profiles_hardcore == 210 && st.profiles_noob == 340, "ServerStatus fields");
        Check(wire::Frame(0x19, EncodeServerStatus(st)) == Hex(kServerStatus), "ServerStatus re-encodes");
        for (size_t cut = 0; cut < bytes.size(); ++cut) {
            ServerStatus s2;
            Check(!DecodeServerStatus(bytes.data(), cut, s2), "truncated ServerStatus refused");
        }
        auto b = bytes;
        b.push_back(0);
        Check(!DecodeServerStatus(b.data(), b.size(), st), "ServerStatus trailing byte refused");
        b = bytes;
        b[3] = 0x10; // an unknown flag
        Check(!DecodeServerStatus(b.data(), b.size(), st), "ServerStatus flag 16 refused");
        ServerStatus wide;
        wide.server.assign(kMaxServerHost + 1, 'h');
        const auto body = EncodeServerStatus(wide);
        Check(!DecodeServerStatus(body.data(), body.size(), st), "129 B host refused");
    }
    {
        const auto bytes = Body(Hex(kAvatar));
        AvatarImage a;
        Check(DecodeAvatar(bytes.data(), bytes.size(), a) && a.side == 1 && a.rgba == std::vector<uint8_t>{1, 2, 3, 4}, "Avatar decodes");
        Check(wire::Frame(0x1A, EncodeAvatar(a)) == Hex(kAvatar), "Avatar re-encodes");
        const auto clear = Body(Hex(kAvatarClear));
        Check(DecodeAvatar(clear.data(), clear.size(), a) && a.side == 0 && a.rgba.empty(), "Avatar {0,0} clears");
        auto b = bytes;
        b.push_back(0);
        Check(!DecodeAvatar(b.data(), b.size(), a), "Avatar with a byte too many refused");
        b = bytes;
        b.pop_back();
        Check(!DecodeAvatar(b.data(), b.size(), a), "Avatar with a byte too few refused");
        b = bytes;
        b[2] = 2; // width 1, height 2
        Check(!DecodeAvatar(b.data(), b.size(), a), "a non-square avatar refused");
        std::vector<uint8_t> big;
        wire::U16(big, 129);
        wire::U16(big, 129);
        big.resize(4 + 129 * 129 * 4);
        Check(!DecodeAvatar(big.data(), big.size(), a), "a 129 px avatar refused");
        AvatarImage side96{96, std::vector<uint8_t>(96 * 96 * 4, 0x7f)};
        const auto body = EncodeAvatar(side96);
        Check(body.size() + 1 <= 64 * 1024 && DecodeAvatar(body.data(), body.size(), a) && a.side == 96, "the launcher's 96 px avatar fits one frame");
    }
    {
        // Protocol 5 (OD-193 F-2): the game's PLAYER ACTIONS (protocol 6 since T-L3)
        Check(kUiProtocol >= 5, "this overlay speaks protocol 5 or later");
        Check(wire::Frame(0x1F, EncodePlayerStateQuery("42")) == Hex(kPlayerStateQuery), "PlayerStateQuery");
        Check(wire::Frame(0x21, EncodePlayerActionRequest(7, "42", kPlayerReport, kReportAbuse)) == Hex(kPlayerActionRequest), "PlayerActionRequest");
        Check(wire::Frame(0x21, EncodePlayerActionRequest(0x01020304, "42", kPlayerAdd, 0)) == Hex(kPlayerActionAdd), "PlayerActionRequest add");
        const auto state_bytes = Body(Hex(kPlayerState));
        PlayerStateFrame state;
        Check(DecodePlayerState(state_bytes.data(), state_bytes.size(), state) && state.xuid == "42" && state.state == kPlayerFriend, "PlayerState decodes");
        Check(wire::Frame(0x20, EncodePlayerState(state)) == Hex(kPlayerState), "PlayerState re-encodes");
        const auto done_bytes = Body(Hex(kPlayerActionDone));
        PlayerActionDone done;
        Check(DecodePlayerActionDone(done_bytes.data(), done_bytes.size(), done) && done.id == 7 && done.xuid == "42" && done.result == 1
                  && done.state == kPlayerFriend, "PlayerActionDone decodes");
        Check(wire::Frame(0x22, EncodePlayerActionDone(done)) == Hex(kPlayerActionDone), "PlayerActionDone re-encodes");
        for (size_t cut = 0; cut < state_bytes.size(); ++cut) {
            PlayerStateFrame s;
            Check(!DecodePlayerState(state_bytes.data(), cut, s), "truncated PlayerState refused");
        }
        for (size_t cut = 0; cut < done_bytes.size(); ++cut) {
            PlayerActionDone d;
            Check(!DecodePlayerActionDone(done_bytes.data(), cut, d), "truncated PlayerActionDone refused");
        }
        auto b = state_bytes;
        b.back() = 6;
        Check(!DecodePlayerState(b.data(), b.size(), state), "PlayerState 6 refused");
        b = state_bytes;
        b.push_back(0);
        Check(!DecodePlayerState(b.data(), b.size(), state), "PlayerState trailing byte refused");
        b = state_bytes;
        b[2] = 'x';
        Check(!DecodePlayerState(b.data(), b.size(), state), "PlayerState non-decimal xuid refused");
        b = done_bytes;
        b[0] = b[1] = b[2] = b[3] = 0;
        Check(!DecodePlayerActionDone(b.data(), b.size(), done), "PlayerActionDone id 0 refused");
        b = done_bytes;
        b[b.size() - 2] = 11;
        Check(!DecodePlayerActionDone(b.data(), b.size(), done), "PlayerActionDone result 11 refused");
        Check(PlayerActionValid(kPlayerAdd, 0) && PlayerActionValid(kPlayerReport, kReportOther) && !PlayerActionValid(kPlayerReport, 0)
                  && !PlayerActionValid(kPlayerAdd, 1) && !PlayerActionValid(0, 0) && !PlayerActionValid(6, 0),
              "the kind and reason rule");
    }
    // Protocol 13 (OD-253): player-hosted lobbies
    {
        auto bytes = Body(Hex(kLobbyRequestsHex));
        std::vector<LobbyRequestRow> rows;
        Check(DecodeLobbyRequests(bytes.data(), bytes.size(), rows) && rows.size() == 2 && rows[0].id == "r1" && rows[0].gamertag == "A" &&
                  !rows[0].via_code && rows[0].left_ds == 300 && rows[1].id == "r2" && rows[1].via_code && rows[1].left_ds == 1,
              "LobbyRequests decodes");
        Check(wire::Frame(0x2F, EncodeLobbyRequests(rows)) == Hex(kLobbyRequestsHex), "LobbyRequests re-encodes");
        auto none = Body(Hex(kLobbyRequestsNoneHex));
        Check(DecodeLobbyRequests(none.data(), none.size(), rows) && rows.empty(), "LobbyRequests none decodes");
        Check(wire::Frame(0x2F, EncodeLobbyRequests({})) == Hex(kLobbyRequestsNoneHex), "LobbyRequests none encodes");
        auto b = Body(Hex(kLobbyRequestsHex));
        b[b.size() - 2] = 0; // the second row's time left: 0
        Check(!DecodeLobbyRequests(b.data(), b.size(), rows), "a request with no time left refused");
        b = Body(Hex(kLobbyRequestsHex));
        b[b.size() - 2] = 0xB1; b[b.size() - 1] = 0x04; // 1201 ds
        Check(!DecodeLobbyRequests(b.data(), b.size(), rows), "a request past two minutes refused");
        b = Body(Hex(kLobbyRequestsHex));
        b[14] = '1'; // the second id is r1 again
        Check(!DecodeLobbyRequests(b.data(), b.size(), rows), "a repeated request id refused");
        b = Body(Hex(kLobbyRequestsHex));
        b.push_back(0);
        Check(!DecodeLobbyRequests(b.data(), b.size(), rows), "LobbyRequests trailing byte refused");
        b = Body(Hex(kLobbyRequestsNoneHex));
        b[0] = 9;
        Check(!DecodeLobbyRequests(b.data(), b.size(), rows), "nine requests refused (PENDING_MAX 8)");

        Check(wire::Frame(0x30, EncodeLobbyRequestAnswer("r1", true)) == Hex(kLobbyAcceptHex), "LobbyRequestAnswer accept");
        Check(wire::Frame(0x30, EncodeLobbyRequestAnswer("r1", false)) == Hex(kLobbyDeclineHex), "LobbyRequestAnswer decline");
        std::string id;
        bool accept = false;
        auto ans = Body(Hex(kLobbyAcceptHex));
        Check(DecodeLobbyRequestAnswer(ans.data(), ans.size(), id, accept) && id == "r1" && accept, "LobbyRequestAnswer decodes");

        LobbyNoticeFrame n;
        auto w = Body(Hex(kLobbyWaitingHex));
        Check(DecodeLobbyNotice(w.data(), w.size(), n) && n.kind == LobbyNoticeKind::Waiting && n.gamertag == "H" && n.left_ds == 300,
              "LobbyNotice waiting decodes");
        Check(wire::Frame(0x31, EncodeLobbyNotice(n)) == Hex(kLobbyWaitingHex), "LobbyNotice waiting re-encodes");
        auto left = Body(Hex(kLobbyHostLeftHex));
        Check(DecodeLobbyNotice(left.data(), left.size(), n) && n.kind == LobbyNoticeKind::HostLeft && n.gamertag.empty() && n.left_ds == 0,
              "LobbyNotice host left decodes");
        Check(wire::Frame(0x31, EncodeLobbyNotice(n)) == Hex(kLobbyHostLeftHex), "LobbyNotice host left re-encodes");
        left[0] = kLobbyNoticeMax + 1;
        Check(!DecodeLobbyNotice(left.data(), left.size(), n), "an unknown notice kind refused");
        left = Body(Hex(kLobbyHostLeftHex));
        left[3] = 1; // a time on a notice that is not Waiting
        Check(!DecodeLobbyNotice(left.data(), left.size(), n), "a notice with a time refused");
        w = Body(Hex(kLobbyWaitingHex));
        w[4] = 0; w[5] = 0;
        Check(!DecodeLobbyNotice(w.data(), w.size(), n), "a waiting card with no time refused");
        left = Body(Hex(kLobbyHostLeftHex));
        left[0] = static_cast<uint8_t>(LobbyNoticeKind::GuestLeft);
        Check(!DecodeLobbyNotice(left.data(), left.size(), n), "a guest notice names the guest");

        auto mine = Body(Hex(kMineHostingHex));
        MyWorld m;
        Check(DecodeMyWorld(mine.data(), mine.size(), m) && m.role == kMineHosting && m.code == "4820-1573" && m.host == "H" && !m.official &&
                  m.members.size() == 1 && m.members[0].role == 0 && m.members[0].friend_state == 4,
              "MyWorld hosting decodes");
        Check(wire::Frame(0x0E, EncodeMyWorld(m)) == Hex(kMineHostingHex), "MyWorld hosting re-encodes");
        Check(wire::Frame(0x0F, EncodeWorldAction(kWorldActionKick, "2", "B", 0)) == Hex(kWorldKickHex), "WorldAction kick");
        Check(wire::Frame(0x0F, EncodeWorldAction(kWorldActionEnd, "", "", 0)) == Hex(kWorldEndHex), "WorldAction end");
    }
    std::printf(g_failures ? "ui_frames_test: %d FAILED\n" : "ui_frames_test: all ok\n", g_failures);
    return g_failures ? 1 : 0;
}
