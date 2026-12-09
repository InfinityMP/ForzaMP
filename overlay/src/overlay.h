// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay (OD-38, OD-50): shared declarations. C++20, MSVC, x64.
#pragma once

#include <windows.h>

#include <cstdint>
#include <functional>
#include <string>
#include <vector>

#include "ui_frames.h"

struct ImDrawList;
struct ImVec2;

namespace fi {

// --- log and lifetime (main.cpp)
void Log(const char *format, ...);
// Turns the overlay off for good: hooks disabled, the game runs untouched (any fault).
void Passthrough(const char *why);
bool InPassthrough();
bool DevHost();
// OD-118: started by the launcher's Play offline: online-only tabs show "Offline mode".
bool OfflineSession();
void SetGameReadiness(bool ready);
bool GameReady();
void SetWorldAccess(bool allowed, const std::string &message);
void InitToastSound(HMODULE self);
void PlayToastSound();

// --- the model the UI shows (ui.cpp); every setter is thread-safe
enum class Tier : uint8_t { Unknown, Free, Supporter }; // Free: a ForzaMP Racer; the tier is a badge only (CR-S69)
enum class Link : uint8_t { Connecting, Online, Offline, Reconnecting };
enum class ToastKind : uint8_t { Info, Success, Warning, Error, Achievement, Update, Friend };

void SetProfile(const std::string &gamertag, Tier tier);
std::string ProfileGamertag(); // the gamertag the guide shows ("ForzaMP" before the launcher's Status)
void SetLink(Link link, const std::string &detail);
// CR-L40 §1.3: the connected server's figures for the guide's bottom block (0x19 ServerStatus)
void SetServerStatus(const ServerStatus &status);
void SetConnectionDetails(uint8_t state, const std::string &text);
// ttl is the fully open hold time in tenths of a second; 0 uses the default, bounded to 1..30 s. `always` (T-L3, the launcher's
// toast flag kToastAlways): shown even in an official lobby; any other notice follows OD-192 (lobby_policy.h ToastShows).
void PushToast(ToastKind kind, const std::string &title, const std::string &body, uint16_t ttl = 0, bool always = false);

// --- drawing (ui.cpp), called on the render thread inside an ImGui frame
void LoadFonts(float scale);
void DrawUi(float width, float height, float dt);
bool SidebarOpen();
void ToggleSidebar();
// 4.0: the player's overlay shortcut, by its launcher name (lb_rb_hold, l3_r3, guide, ...; LAUNCHER_API.md "In-game overlay")
void SetOverlayShortcut(const char *name);
void CloseSidebar();

// Navigation from the controller or the keyboard, edge-triggered (input.cpp feeds ui.cpp).
enum class Nav : uint8_t { None, Up, Down, Left, Right, Accept, Back, X, Y, Menu, TabLeft, TabRight };
void Navigate(Nav nav);

// --- the lobby tab (lobby_tab.cpp, OD-63, OD-192, OD-204 T-L3): one roster pane of the lobby this player is in; the launcher talks
// to matchmaking and answers through the pipe. No list, code or create (OD-204 item 2: the game's own menus do that).
// "My world": MemberRow and MyWorld are in ui_frames.h (CR-L43 adds any_mode, T-L6 is_private, T-L3 leader).
void SetMyWorld(MyWorld mine);
// OD-181 (protocol 4, 0x1E): the mods each player of my world declared (RosterMods in ui_frames.h).
void SetRosterMods(RosterMods mods);
void SetLobbyJoinModes(LobbyJoinModesFrame modes); // any thread (0x28, OD-210 W14): the private lobby's "Who can join"
void SetActionResult(uint8_t action, uint8_t status, const std::string &message); // status 0 done
void LobbyReset();
bool LobbyNavigate(Nav nav); // false: the guide handles it (tabs, close)
bool LobbyCanRefresh();      // Y refreshes what the tab shows (the footer's hint)
bool LobbyOfficial();        // OD-192: the player is in an official lobby, a private one included (any thread): no notices
bool LobbyPrivate();         // OD-204: the player is in a private official lobby (any thread): the tab is the Private Lobby

// --- the invite toasts (invite.cpp, INVITE_UX 2026-11-08, WORLDS_OFFICIAL §12.5): top right, "Hold (Y) to accept"
// The keyboard's hold key when no pad is there (or besides it): F6, never passed to the game while a toast shows.
constexpr unsigned kHoldKey = VK_F6;
constexpr const char *kHoldKeyName = "F6";
void SetInvitePrompt(const InvitePromptFrame &prompt); // any thread (0x23); expires 0 withdraws that id
void InvitesDisconnected();                             // any thread: the launcher went away, every toast goes
bool InvitePromptOpen();                                // any thread: an invite is pending (shown or queued)
bool InviteToastsOnScreen();                            // any thread: a live toast shows now (input.cpp holds Y and F6 back from the game)
void SetInviteHold(bool held);                          // render thread, every frame before DrawUi: the pad's Y or F6 is down
void DrawInviteToasts(float width, float height, float dt); // render thread, every frame: draws, runs the hold ring, accepts
void DevHoldInvite();                                   // the dev host only (command 28): as if Y were held from now on
bool PadPresent();                                      // input.cpp: a controller was read (the toast shows Y, else the F6 key)
// Shared with the lobby request toasts (lobby_requests.cpp): the disc (avatar or initials) and the face button with its hold ring.
void ToastAvatar(ImDrawList *dl, ImVec2 c, float r, const std::string &name, float alpha);
void ToastHoldGlyph(ImDrawList *dl, ImVec2 c, float r, float progress, bool pad, float alpha, const char *letter, uint32_t color, const char *key);
float InviteStackBottom(); // render thread: the y under this frame's invite toasts (0: none)

// --- player-hosted lobbies (lobby_requests.cpp, OD-253, UI protocol 13, LOBBY_API.md §4): the host's join requests are toasts under the
// invite toasts, hold (Y) to accept and hold (X) to decline (keyboard F6 / F7), no answer declines (the VM's 30 s); the joiner's
// "waiting for the host" card; the lobby's notices (host left, kicked, a guest joined or left) in the overlay's own words.
constexpr unsigned kDeclineKey = VK_F7;
constexpr const char *kDeclineKeyName = "F7";
void SetLobbyRequests(std::vector<LobbyRequestRow> rows); // any thread (0x2F): the host's whole pending list
void SetLobbyNotice(const LobbyNoticeFrame &notice);       // any thread (0x31)
void LobbyDisconnected();                                  // any thread: the launcher went away: every request and card goes
bool LobbyRequestsOnScreen();                              // any thread: a live request toast shows (input.cpp holds Y, X, F6, F7 back)
void SetLobbyHolds(bool accept, bool decline);             // render thread, every frame before DrawUi: Y or F6, X or F7 is down
void DrawLobbyToasts(float width, float height, float dt); // render thread, every frame, after DrawInviteToasts
void DevLobbyRequests(int command);                        // the dev host only (commands 40-44): synthetic requests, a waiting card, holds
void DevHostedLobby();                                     // the dev host only (command 45, lobby_tab.cpp): the lobby tab as a hosted lobby's host
void DrawLobbyTab(ImDrawList *dl, float x, float y, float w, float bottom, float dt);
// A player's details in my lobby (their moderation, friend, report) fill the second column beside the
// guide while open; the tab keeps showing the lobby. Drawn after DrawLobbyTab, x..x + w.
bool LobbyColumnOpen();
void DrawLobbyColumn(ImDrawList *dl, float x, float w, float height, float alpha);

// --- the friends sidebar (friends.cpp, OD-211, CR-S102, W15): pinned to the right of the guide, for every game
void SetFriendsState(FriendsStateFrame state);       // any thread (0x2A)
void SetFriendsResult(FriendsResultFrame result);    // any thread (0x2C): shown as a notice
void FriendsDisconnected();                          // any thread: the launcher went away
float FriendsSidebarWidth();                         // render thread: the sidebar's width, so the guide's columns stop short of it
bool FriendsFocused();                               // render thread: the controller is in the sidebar
bool FriendsTyping();                                // render thread: the on-screen keyboard is up (the game window's keys type there)
// Protocol 12 (0x2E FriendsOpen, or an older launcher's 0x25 with the open flag): open the guide with the sidebar focused; `invite`: each
// friend row offers Invite (the game's Invite friends, the Private Lobby pane's button). Any thread; applied by FriendsTick.
void FriendsOpen(bool invite);
std::string FriendIdByName(const std::string &name); // any thread: the FRIENDS row whose shown or profile name it is (its avatar), or ""
void FriendsEnter();
void FriendsLeave();
void FriendsChar(char16_t c);                        // any thread: WM_CHAR from the game window while the guide is open
bool FriendsKeyDown(unsigned vk);                    // the game window's key while the guide is open (true: consumed)
bool FriendsNavigate(Nav nav);                       // render thread, while the guide is open (true: used)
void FriendsTick();                                  // render thread, every frame: applies what arrived, asks for the list while the guide is open
void DrawFriendsSidebar(ImDrawList *dl, float width, float height, float alpha); // render thread, inside the guide

// --- the right pane (pane.cpp, OD-112): one component for every detail view, drawn beside the guide
// The launcher's pane (DetailPane frame; any thread): a non-empty id opens it (and the guide), empty closes it.
void SetDetailPane(DetailPane pane);
// The game's player card (any thread): opens the guide on that player's pane at once (name, avatar
// placeholder, a disabled "Add friend") and asks the launcher for the rest.
void OpenPlayerCard(const std::string &xuid, const std::string &gamertag);
// Render thread, every frame: what the focused or hovered lobby row shows (null: nothing).
void SetHoverPane(const DetailPane *pane);
void PaneTick(float dt);      // render thread, before the guide: applies what arrived (may open the guide)
bool PaneModal();             // a launcher or player pane is open: it takes the controller
bool PaneNavigate(Nav nav);   // true: the pane used it
void ClosePane();
void DrawPane(ImDrawList *dl, float x, float y, float w, float height, float alpha); // render thread

// --- input (input.cpp)
bool InstallWindowHook(HWND hwnd);
void PollController(); // on the render thread, once per frame
bool InstallGamepadHook(); // Windows.Gaming.Input: the game sees an idle pad while the sidebar is open

// --- D3D12 (dx12.cpp)
bool InstallRenderHooks();
// CR-L40 §1.3 (0x1A Avatar): any thread; the render thread uploads it at its next frame. Side 0 clears it.
void SetAvatar(AvatarImage avatar);
// Render thread: the avatar's texture for ImDrawList::AddImageRounded, or 0 (draw the initials).
uint64_t AvatarTexture();
// OD-211 (CR-S102, 0x2D FriendAvatar): any thread; kept for at most 64 friends (the oldest goes), uploaded by the render thread into one
// atlas of 96 x 96 slots. Side 0 drops that friend's image.
void SetFriendAvatar(FriendAvatarFrame avatar);
// Render thread: the atlas texture and the uv rectangle of a friend's avatar once uploaded, else 0 (draw the initials).
uint64_t FriendAvatarTexture(const std::string &id, float &u0, float &v0, float &u1, float &v1);

// --- the UI pipe to the launcher (pipe.cpp)
void StartPipe(const wchar_t *name);
void SendEvent(uint8_t kind, const std::string &detail); // UiEventKind: 1 first frame, 5 passthrough, 7 quit
void SendPanel(bool open);
void SendPlayerDetailsQuery(const std::string &xuid, const std::string &gamertag);
void SendPaneAction(const std::string &pane, const std::string &action);
void SendMyWorldQuery();
// action: 1 end this player's hosted lobby and 3 kick a player of it (protocol 13, OD-253), 2 leave, 4 add friend, 5 report (reason
// 1 cheating, 2 abuse, 3 other).
void SendWorldAction(uint8_t action, const std::string &xuid, const std::string &gamertag, uint8_t reason);
void SendLobbyRequestAnswer(const std::string &request, bool accept); // 0x30 (protocol 13, OD-253)
void SetClipboardText(const std::string &utf8);                       // lobby_requests.cpp: the host's Copy code
void SendInviteAnswer(const std::string &invite, bool accept); // 0x24 (protocol 6, T-L3)
void SendFriendPickerAsk();                                   // 0x26 (protocol 7, T-L4): the pane's Invite friends (answered by 0x2E)
void SendFriendsAction(uint8_t kind, const std::string &id, const std::string &text); // 0x2B (protocol 10, W15)
void SendJoinModesSet(uint8_t modes);                         // 0x29 (protocol 8, OD-210 W14): the leader's "Who can join"

} // namespace fi
