// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0: the ForzaMP launcher's overlay page, drawn in the game's own
// frames (the launcher's docs/contracts/LAUNCHER_API.md "In-game overlay"), on Windows and under Proton. The game keeps the screen,
// the focus and its full screen; while the page is open the game reads an idle pad (input.cpp's gate), and the pad and the keyboard
// drive the page.
//
// - The launcher decides: the entries, every text in the player's language, the colours, what can be done now. This file asks it
//   (GET /local/v1/overlay/view, a long poll on seq) once the game's first frame was drawn, draws what it answered, and sends what
//   the player chooses (POST /local/v1/overlay/action). The outcomes are the launcher's notice toasts (toasts_v4.cpp draws them,
//   over the page).
// - The look is the launcher's overlay page (Views/OverlayPage.xaml, Settings' shape: the entries at the left, the pane at the
//   right, the hint bar), in its stage units (1080 high) scaled to the back buffer: the same metrics, colours, Nunito, line icons
//   and the focus card (c:FocusRing: the turning blue / cyan / violet / pink border).
// - Opened by LB + RB held for a second or the Xbox button (input.cpp, the 3.x shortcut), Shift+Tab on the keyboard; B on the
//   list or the Game pane, the same shortcut or Esc close it. A without a launcher that answers the view: it does not open.
// - The navigation is the launcher's FocusNav: the D-pad / left stick (or the arrows) move to the nearest stop that way, A (Enter)
//   activates, B (Esc) goes back, X and Y are the friends list's (join, invite); Y elsewhere is Friends.
// - The mouse, as on the launcher's page: the cursor (drawn here: the game hides the system's) shows once the mouse moves or a key
//   is pressed, and hides again with the pad (InputKind); Brush.Hover under it; a tap (pressed and let go on the same stop, never
//   a drag) focuses it and does what A does (a list entry is selected); a tap on a hint presses its button; a tap beside a modal
//   dismisses it; the wheel and a drag scroll the viewer under it (and the focus no longer pulls it back until it moves); the back
//   button is B. input.cpp keeps all of it from the game.
// - Text: the game window's keyboard types into a field while it is being edited (A or Enter on it). The on-screen keyboard is
//   step 2; with only a pad, a field says that typing needs a keyboard for now. A lobby's PIN has its own number pad: the controller
//   and the mouse press its keys (X erases), the keyboard types the digits.
// - The columns (owner, 2026-11-24): Invite friend and a player's gamercard, half the screen wide over the dimmed game, sliding up
//   from below the screen to its top edge (and back down on B), the content on top and the page's rule and hint bar at the bottom.
//   The game's own Invite friends and PLAYER DETAILS open them alone over the game (the 4.0 hook: fi_overlay_v4_open; B closes the
//   overlay with them); the Lobby pane's Invite Friends, a lobby card and a friend open them over the page (B comes back to it).
#include "../overlay.h"
#include "kit_v4.h"
#include "overlay_model.h"
#include "player_actions_v4.h"
#include "toasts_v4.h"

#include <algorithm>
#include <atomic>
#include <cfloat>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <deque>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

#include "fi_overlay_v4.h"
#include "imgui.h"

namespace fi {

namespace {

using namespace v4;

// ================================================================ the launcher's answer (the view thread)
std::mutex g_vlock;
std::shared_ptr<const OverlayView> g_view; // the last answer read (null: none, or the launcher stopped answering)
uint64_t g_vpolls = 0;
unsigned g_vstatus = 0;
std::atomic<bool> g_available{false}; // the launcher answers GET /local/v1/overlay/view

std::shared_ptr<const OverlayView> View() {
    std::lock_guard<std::mutex> lock(g_vlock);
    return g_view;
}

DWORD WINAPI ViewThread(void *) {
    // only once the overlay draws: a game whose swapchain the overlay cannot use keeps the launcher's own overlay
    while (!GameDrawn() && !InPassthrough()) Sleep(250);
    uint64_t seq = 0;
    bool waiting = false;
    unsigned failures = 0, logged = 1;
    std::string body;
    while (!InPassthrough()) {
        wchar_t path[96];
        if (waiting) swprintf_s(path, L"/local/v1/overlay/view?wait=10&seq=%llu", static_cast<unsigned long long>(seq));
        else wcscpy_s(path, L"/local/v1/overlay/view");
        const unsigned status = Request(L"GET", path, std::string(), body, 30000);
        auto view = std::make_shared<OverlayView>();
        const bool ok = status == 200 && ParseView(body.data(), body.size(), *view);
        {
            std::lock_guard<std::mutex> lock(g_vlock);
            ++g_vpolls;
            g_vstatus = status;
            if (ok) {
                SetOverlayShortcut(view->shortcut.c_str());
                seq = view->seq;
                g_view = std::move(view);
            } else if (++failures >= 3 && g_view) {
                g_view.reset(); // the launcher stopped answering: the page closes (the pad goes back to the game)
            }
        }
        if (ok) {
            if (logged != 200) Log("4.0 overlay: the launcher answers GET /local/v1/overlay/view: LB + RB held (or Guide) opens its overlay page in the game");
            logged = 200;
            failures = 0;
            g_available = true;
            waiting = true;
            Sleep(50); // never more than twenty answers a second
            continue;
        }
        waiting = false;
        if (failures >= 3) g_available = false;
        if (status != logged) {
            logged = status;
            Log("4.0 overlay: %s (HTTP %u)", status == 404 ? "this launcher has no in-game overlay page; its own window is the overlay"
                                             : status == 401 ? "the launcher refused the session file's token"
                                             : status == 429 ? "asked too often; slowing down"
                                             : status == 0   ? "the launcher's local API does not answer"
                                                             : "the launcher's answer is not one this overlay reads",
                status);
        }
        Sleep(status == 404 || status == 401 ? 30000 : status == 429 ? 1000 : 2000);
    }
    return 0;
}

// ================================================================ the player's actions (the action thread)
struct Job {
    std::string action, args; // args: a JSON object
    uint32_t player_id = 0;   // the game's PLAYER ACTIONS (fi_overlay_player_action): its answer goes to g_player_actions
};
struct Result {
    std::string action;
    unsigned status = 0;
    std::string message;
};
std::mutex g_jlock;
std::condition_variable g_jcv;
std::deque<Job> g_jobs;
std::deque<Result> g_results;   // the last ones (the tests' state)
std::string g_refusal;           // the last refused addFriend's message (the friends pane's note line)
uint64_t g_refusal_seq = 0;
PlayerActionTable g_player_actions; // under g_jlock

void Act(const std::string &action, const std::string &args = "{}", uint32_t player_id = 0) {
    {
        std::lock_guard<std::mutex> lock(g_jlock);
        if (action == "show") // only the last pane shown matters
            g_jobs.erase(std::remove_if(g_jobs.begin(), g_jobs.end(), [](const Job &j) { return j.action == "show"; }), g_jobs.end());
        g_jobs.push_back({action, args, player_id});
    }
    g_jcv.notify_one();
}

std::string Str(const char *key, const std::string &value) { return "\"" + std::string(key) + "\":\"" + JsonText(value) + "\""; }
std::string Args(std::initializer_list<std::string> fields) {
    std::string out = "{";
    for (const auto &f : fields) {
        if (out.size() > 1) out += ",";
        out += f;
    }
    return out + "}";
}

DWORD WINAPI ActionThread(void *) {
    for (;;) {
        Job job;
        {
            std::unique_lock<std::mutex> lock(g_jlock);
            g_jcv.wait(lock, [] { return !g_jobs.empty() || InPassthrough(); });
            if (InPassthrough()) return 0;
            job = std::move(g_jobs.front());
            g_jobs.pop_front();
        }
        std::string answer;
        const std::string body = "{\"action\":\"" + JsonText(job.action) + "\",\"args\":" + job.args + "}";
        const unsigned status = Request(L"POST", L"/local/v1/overlay/action", body, answer, 20000);
        std::string message;
        Json parsed;
        if (JsonReader::Parse(answer.data(), answer.size(), parsed)) message = Cut(parsed.Str("message"));
        Log("4.0 overlay: %s sent to the launcher (HTTP %u%s)", job.action.c_str(), status,
            status == 200 ? "" : status == 202 ? ": still at it" : status == 404 ? ": gone" : status == 409 ? ": refused" : "");
        std::lock_guard<std::mutex> lock(g_jlock);
        if (job.action == "addFriend" && status == 409) {
            g_refusal = message;
            ++g_refusal_seq;
        }
        if (job.player_id) g_player_actions.Done(job.player_id, status);
        g_results.push_back({job.action, status, message});
        while (g_results.size() > 24) g_results.pop_front();
    }
}

// ================================================================ input (any thread) to the render thread
struct Input {
    enum Kind : uint8_t { NavIn, CharIn, KeyIn, PointerIn } kind;
    int value;
    bool keyboard;
    Pointer pointer = Pointer::Move; // PointerIn: what the mouse did, at (x, y) (the client area's fraction; kNoPoint: where it was)
    float x = 0, y = 0;
};
constexpr float kNoPoint = -1e9f;
std::mutex g_ilock;
std::vector<Input> g_inputs;
std::atomic<bool> g_open{false};
std::atomic<bool> g_typing{false};
thread_local bool t_from_key = false; // the window thread's: the Navigate that follows came from a key

void Push(Input in) {
    std::lock_guard<std::mutex> lock(g_ilock);
    if (g_inputs.size() < 64) g_inputs.push_back(in);
}

// ================================================================ the page's state (render thread)
enum Area : uint8_t { kList, kPane, kModal };
enum class Column : uint8_t { None, Invite, Card };

// A column asked for from another thread (fi_overlay_v4_open: the hook, on the game's UI thread): the render thread opens it at its
// next frame. opened: that request opened the overlay (the column is then alone over the game).
struct ColumnRequest {
    Column column = Column::None;
    std::string card;
    bool opened = false;
};
std::mutex g_column_lock; // guards g_column_request
ColumnRequest g_column_request;
std::atomic<bool> g_column_pending{false};

struct Stop {
    std::string id;
    float x0 = 0, y0 = 0, x1 = 0, y1 = 0; // stage units, as drawn
    float vy0 = -FLT_MAX, vy1 = FLT_MAX;  // what of it can be seen (a scroll viewer's clip): the mouse reaches only that
    Area area = kPane;
    std::function<void()> activate, on_x, on_y;
    std::function<bool(Nav)> keys; // a slider's left / right (true: used)
    std::function<bool(float)> click_at; // a click at x (stage units) does something of its own (a slider's track); true: done
};

// The mouse's places that are not stops: a hint of the hint bar (a button for the mouse, never a focus stop), a scroll viewer.
struct HintBox {
    float x0, y0, x1, y1;
    char button;
};
struct RegionBox {
    std::string key;
    float x0, y0, x1, y1, max; // max: how far it scrolls
};
// What the player touched last (the launcher's InputKind): the pad hides the cursor, the keyboard and the mouse show it and key caps.
enum class Hands : uint8_t { Gamepad, Keyboard, Mouse };

struct Modal {
    bool open = false;
    std::string title, body;
    std::vector<std::pair<std::string, std::function<void()>>> actions;
    std::string bottom;
    std::function<void()> on_bottom;
    std::string back_focus; // where the focus goes when it closes
    // Join with a PIN: the number pad (actions is empty then)
    bool pad = false, pad_typed = false; // pad_typed: the last key was a digit of the keyboard (Enter then never presses the focused key)
    std::string pin, pad_yes, pad_erase;
};
constexpr size_t kPinDigits = 6;

struct Scroll {
    float offset = 0, target = 0;
};

struct Ui {
    bool was_open = false;
    uint64_t changed_at = 0;
    std::string entry = "game";
    std::string focus = "game.back";
    uint64_t focus_at = 0;
    std::map<std::string, std::string> remembered; // the pane's last focus, per entry (FocusNav.IsGroup)
    // the column (Invite friend, a gamercard): over the dimmed game, sliding up from below the screen to its top edge
    Column column = Column::None;
    bool column_closing = false; // sliding back down (no stops; then gone, and the page is back or the overlay closes)
    bool column_alone = false;   // opened over the game (the game's own button): B closes the overlay with it
    uint64_t column_at = 0;      // when it began to slide (in or out)
    float column_top = 0;        // where its top is drawn now (stage units; 0: at the screen's top edge)
    float column_x0 = 0, column_x1 = 0; // its sides (a tap beside it is B, as beside a modal)
    std::string card;            // the gamercard's player (a gamertag)
    std::string column_focus;    // the page's focus to come back to
    std::string search;          // the Invite column's search (a gamertag's start or part)
    Modal modal;
    // a text field being typed into
    std::string edit_id, edit_text, edit_before;
    size_t edit_max = 32;
    bool edit_gamertag = false;
    std::function<void(const std::string &, bool)> edit_commit; // the text, and "Enter" (submit)
    bool edit_by_pad = false;
    // the fields' own values (the launcher's view model keeps them the same way)
    std::string rename_text, rename_seen, add_text;
    bool rename_known = false;
    std::string local_note; // a refused add (bad), until the field changes
    uint64_t refusal_seen = 0;
    bool keyboard = false; // the last input was not the pad (the keyboard or the mouse): key caps in the hints
    Hands hands = Hands::Gamepad;
    std::map<std::string, Scroll> scroll;
    std::vector<Stop> stops; // this frame's (the next frame's navigation reads them)
    std::string shown;       // the pane the launcher was told
    float ring_angle = 0;
    // the mouse (stage units): where it is, the press under way (a tap acts when it is let go, a drag scrolls and never clicks)
    bool mouse_known = false, pressed = false, dragged = false;
    float mx = 0, my = 0, moved_x = 0, moved_y = 0, press_x = 0, press_y = 0, drag_y = 0;
    std::string press_id, drag_region, hover; // press_id "@scrim": beside the modal
    char press_hint = 0, hover_hint = 0;
    uint64_t scrolled_at = 0; // the wheel or a drag moved a viewer: the focus no longer pulls it back until it moves
    std::vector<HintBox> hints;
    std::vector<RegionBox> regions;
    float modal_x0 = 0, modal_y0 = 0, modal_x1 = 0, modal_y1 = 0;
};
Ui g_ui;

// the game's own picture (dx12.cpp copies the back buffer while the page is up)
uint64_t g_game_texture = 0;
unsigned g_game_w = 0, g_game_h = 0;


// ================================================================ drawing (stage units, 1080 high, to pixels)
struct Paint {
    ImDrawList *dl = nullptr;
    float s = 1, alpha = 1;
    float W = 1920, H = 1080;
    OverlayPalette pal;
} g_p;

ImVec2 P(float x, float y) { return ImVec2(x * g_p.s, y * g_p.s); }
ImU32 C(uint32_t argb, float a = 1) { return Col(argb, a * g_p.alpha); }

float TextW(Weight w, float em, const std::string &t) {
    if (t.empty()) return 0;
    return FontFor(w, em)->CalcTextSizeA(Px(em, g_p.s), FLT_MAX, 0, t.c_str()).x / g_p.s;
}

void Text(Weight w, float em, float x, float y, uint32_t col, const std::string &t, float a = 1, const char *end = nullptr) {
    if (t.empty()) return;
    g_p.dl->AddText(FontFor(w, em), Px(em, g_p.s), P(x, y), C(col, a), t.c_str(), end);
}

// One line, cut with "…" to fit `max` units.
void TextFit(Weight w, float em, float x, float y, uint32_t col, const std::string &t, float max, float a = 1) {
    ImFont *f = FontFor(w, em);
    Text(w, em, x, y, col, Trim(f, Px(em, g_p.s), t, max * g_p.s), a);
}

std::vector<std::string> Lines(Weight w, float em, const std::string &t, float max) {
    std::vector<std::string> out;
    if (t.empty()) return out;
    for (const auto &line : Wrap(FontFor(w, em), Px(em, g_p.s), t, max * g_p.s)) out.emplace_back(line.first, line.second);
    return out;
}

// Wrapped text, each line `line_h` high (WPF's LineHeight: the text at the top of its line); its height.
float TextWrap(Weight w, float em, float x, float y, uint32_t col, const std::string &t, float max, float line_h, float a = 1) {
    const auto lines = Lines(w, em, t, max);
    for (size_t i = 0; i < lines.size(); ++i) Text(w, em, x, y + i * line_h, col, lines[i], a);
    return lines.size() * line_h;
}

void RectFill(float x0, float y0, float x1, float y1, uint32_t col, float r = 0, float a = 1) {
    g_p.dl->AddRectFilled(P(x0, y0), P(x1, y1), C(col, a), r * g_p.s);
}

// WPF's Border: the outline inside the edge.
void RectLine(float x0, float y0, float x1, float y1, uint32_t col, float r, float w, float a = 1) {
    const float h = w / 2;
    g_p.dl->AddRect(P(x0 + h, y0 + h), P(x1 - h, y1 - h), C(col, a), std::max(0.0f, r - h) * g_p.s, 0, w * g_p.s);
}

void Disc(float cx, float cy, float r, uint32_t col, float a = 1) { g_p.dl->AddCircleFilled(P(cx, cy), r * g_p.s, C(col, a), 64); }

void Icon(const std::string &name, float x, float y, float size, uint32_t col, float stroke = 2.0f, float a = 1) {
    DrawIcon(g_p.dl, name, P(x, y), size * g_p.s, C(col, a), stroke);
}

// The game's live picture in a box, cropped to fill it (WPF's UniformToFill) with rounded corners; false when there is none yet.
bool GamePicture(float x0, float y0, float x1, float y1, float radius) {
    if (!g_game_texture || !g_game_w || !g_game_h) return false;
    const float box = (x1 - x0) / (y1 - y0), pic = static_cast<float>(g_game_w) / static_cast<float>(g_game_h);
    ImVec2 uv0(0, 0), uv1(1, 1);
    if (pic > box) { const float keep = box / pic; uv0.x = (1 - keep) / 2; uv1.x = 1 - uv0.x; }
    else if (pic < box) { const float keep = pic / box; uv0.y = (1 - keep) / 2; uv1.y = 1 - uv0.y; }
    g_p.dl->AddImageRounded(static_cast<ImTextureID>(g_game_texture), P(x0, y0), P(x1, y1), uv0, uv1, C(0xFFFFFFFF), radius * g_p.s);
    return true;
}

// ---------------------------------------------------------------- the focus card (c:FocusRing)
// The gradient of the ring (blue, cyan, blue, violet, pink, blue) over the card's box, turned once every 5 s.
ImU32 RingColour(float u, float v, float alpha) {
    const float a = g_ui.ring_angle, c = std::cos(a), s = std::sin(a);
    const float x = u - 0.5f, y = v - 0.5f;
    const float bx = x * c + y * s + 0.5f, by = -x * s + y * c + 0.5f; // the brush's own point (its RotateTransform undone)
    float t = (bx + by) / 2;
    t = t < 0 ? 0 : t > 1 ? 1 : t;
    struct StopC { float at; float r, g, b; };
    static const StopC stops[] = {{0, 0x2F, 0x74, 0xFF}, {0.22f, 0x58, 0xD3, 0xFF}, {0.42f, 0x2F, 0x74, 0xFF},
                                  {0.62f, 0x9A, 0x6B, 0xFF}, {0.82f, 0xFF, 0x8B, 0xC2}, {1, 0x2F, 0x74, 0xFF}};
    size_t i = 0;
    while (i + 2 < std::size(stops) && t > stops[i + 1].at) ++i;
    const float k = (t - stops[i].at) / (stops[i + 1].at - stops[i].at);
    const float r = stops[i].r + (stops[i + 1].r - stops[i].r) * k, g = stops[i].g + (stops[i + 1].g - stops[i].g) * k,
                b = stops[i].b + (stops[i + 1].b - stops[i].b) * k;
    return IM_COL32(static_cast<int>(r), static_cast<int>(g), static_cast<int>(b), static_cast<int>(255 * alpha));
}

void GradientStroke(float x0, float y0, float x1, float y1, float r, float width, float alpha, float bx0, float by0, float bx1, float by1) {
    ImDrawList *dl = g_p.dl;
    const int start = dl->VtxBuffer.Size;
    dl->AddRect(P(x0, y0), P(x1, y1), IM_COL32_WHITE, std::max(0.0f, r) * g_p.s, 0, width * g_p.s);
    const float w = std::max(1.0f, (bx1 - bx0) * g_p.s), h = std::max(1.0f, (by1 - by0) * g_p.s);
    for (int i = start; i < dl->VtxBuffer.Size; ++i) {
        ImDrawVert &vert = dl->VtxBuffer[i];
        const float va = static_cast<float>((vert.col >> IM_COL32_A_SHIFT) & 0xFF) / 255.0f;
        vert.col = RingColour((vert.pos.x - bx0 * g_p.s) / w, (vert.pos.y - by0 * g_p.s) / h, va * alpha * g_p.alpha);
    }
}

// The card over the focused stop: a faint halo, the fill, the turning ring (5 thick), fading in over 140 ms.
void FocusRing(float x0, float y0, float x1, float y1, float radius, uint32_t fill) {
    const float t = static_cast<float>(GetTickCount64() - g_ui.focus_at);
    const float a = 0.2f + 0.8f * std::min(1.0f, t / 140.0f);
    const float r = std::min(radius, std::min(x1 - x0, y1 - y0) / 2);
    const float th = 5;
    GradientStroke(x0, y0, x1, y1, r, th + 14, 0.13f * a, x0, y0, x1, y1);
    GradientStroke(x0, y0, x1, y1, r, th + 6, 0.22f * a, x0, y0, x1, y1);
    if (fill) RectFill(x0, y0, x1, y1, fill, r, a);
    GradientStroke(x0 + th / 2, y0 + th / 2, x1 - th / 2, y1 - th / 2, std::max(0.0f, r - th / 2), th, a, x0, y0, x1, y1);
}

// ---------------------------------------------------------------- stops
bool Focused(const std::string &id) { return g_ui.focus == id && !g_ui.modal.open; }
bool ModalFocused(const std::string &id) { return g_ui.focus == id && g_ui.modal.open; }

float g_clip_y0 = -FLT_MAX, g_clip_y1 = FLT_MAX; // the scroll viewer being drawn (BeginScroll .. EndScroll)

// Brush.Hover under the mouse (Brush.Pressed while pressed there), never on the focused stop (its ring is there): the launcher's
// "Hover" border of a button, a row, a list entry.
void HoverFill(const std::string &id, float x0, float y0, float x1, float y1, float r, ImDrawFlags flags = 0) {
    if (g_ui.hover.empty() || g_ui.hover != id || g_ui.focus == id) return;
    const bool down = g_ui.pressed && !g_ui.dragged && g_ui.press_id == id;
    g_p.dl->AddRectFilled(P(x0, y0), P(x1, y1), C(down ? g_p.pal.pressed : g_p.pal.hover), r * g_p.s, flags);
}

Stop &AddStop(const std::string &id, float x0, float y0, float x1, float y1, Area area, std::function<void()> activate) {
    Stop s;
    s.id = id;
    s.x0 = x0, s.y0 = y0, s.x1 = x1, s.y1 = y1;
    s.vy0 = g_clip_y0, s.vy1 = g_clip_y1;
    s.area = area;
    s.activate = std::move(activate);
    g_ui.stops.push_back(std::move(s));
    return g_ui.stops.back();
}

const Stop *FindStop(const std::string &id) {
    for (const Stop &s : g_ui.stops)
        if (s.id == id) return &s;
    return nullptr;
}

// ---------------------------------------------------------------- controls
enum class Kind : uint8_t { Outline, Primary, Secondary, Danger, Bottom };

struct ButtonSpec {
    std::string id, icon, label;
    Kind kind = Kind::Outline;
    float height = 88, pad = 44, min_width = 280, em = 30, width = 0; // width 0: from the content
    bool enabled = true;
    Weight weight = Weight::SemiBold;
    float radius = 12;
    Area area = kPane;
};

float ButtonWidth(const ButtonSpec &b) {
    if (b.width > 0) return b.width;
    const float content = TextW(b.weight, b.em, b.label) + (b.icon.empty() ? 0 : 38 + 16);
    return std::max(b.min_width, content + 2 * b.pad);
}

// c:ConsoleButton at (x, y): its width.
float Button(const ButtonSpec &b, float x, float y, std::function<void()> activate) {
    const float w = ButtonWidth(b), h = b.height;
    const bool focused = (b.area == kModal ? ModalFocused(b.id) : Focused(b.id)) && b.enabled;
    const float a = b.enabled ? 1 : 0.38f;
    const OverlayPalette &p = g_p.pal;
    uint32_t fg = p.accent, border = p.accent, bg = 0;
    switch (b.kind) {
    case Kind::Primary: fg = p.on_accent; bg = p.accent; break;
    case Kind::Secondary: fg = p.text; border = p.outline; break;
    case Kind::Danger: fg = p.bad; border = p.bad; break;
    case Kind::Bottom: border = 0; bg = p.surface; break;
    default: break;
    }
    if (b.kind == Kind::Bottom) {
        g_p.dl->AddRectFilled(P(x, y), P(x + w, y + h), C(bg, a), 14 * g_p.s, ImDrawFlags_RoundCornersBottom);
        if (b.enabled) HoverFill(b.id, x, y, x + w, y + h, 14, ImDrawFlags_RoundCornersBottom);
        if (focused) FocusRing(x - 3, y - 3, x + w + 3, y + h + 3, 14, p.focus_fill);
    } else {
        if (bg) RectFill(x, y, x + w, y + h, bg, b.radius, a);
        if (b.enabled) HoverFill(b.id, x, y, x + w, y + h, b.radius);
        if (border) RectLine(x, y, x + w, y + h, border, b.radius, 2.5f, a);
        if (focused) FocusRing(x, y, x + w, y + h, b.radius, b.kind == Kind::Primary ? p.accent : p.focus_fill);
    }
    const float tw = TextW(b.weight, b.em, b.label), iw = b.icon.empty() ? 0.0f : 38.0f + 16;
    float cx = x + (w - tw - iw) / 2;
    if (!b.icon.empty()) {
        Icon(b.icon, cx, y + (h - 38) / 2, 38, fg, 2, a);
        cx += iw;
    }
    Text(b.weight, b.em, cx, y + (h - b.em * kLine) / 2, fg, b.label, a);
    if (b.enabled) AddStop(b.id, x, y, x + w, y + h, b.area, std::move(activate));
    return w;
}

// c:ToggleSwitch (76 x 42) at (x, y).
void Switch(float x, float y, bool on, float a) {
    RectFill(x, y, x + 76, y + 42, on ? g_p.pal.accent : g_p.pal.track, 21, a);
    Disc(x + 5 + 16 + (on ? 34 : 0), y + 21, 16, g_p.pal.knob, a);
}

enum class RowKind : uint8_t { Plain, Toggle, Chevron };

struct RowSpec {
    std::string id, icon, label, value, caption;
    RowKind kind = RowKind::Plain;
    bool on = false, enabled = true, destructive = false;
};

// c:SettingsRow from x0 to x1 at y: its height (the row, 104 at least, and its caption).
float Row(const RowSpec &r, float x0, float y, float x1, std::function<void()> activate) {
    const OverlayPalette &p = g_p.pal;
    const float h0 = 104;
    const bool focused = Focused(r.id) && r.enabled;
    const uint32_t fg = !r.enabled ? p.text_faint : r.destructive ? p.bad : p.text;
    // the rule under the row (under the ring while focused)
    RectFill(x0, y + h0 - 1.5f + (focused ? 11 : 0), x1, y + h0 + (focused ? 11 : 0), p.rule);
    if (r.enabled) HoverFill(r.id, x0 - 10, y + 2, x1 + 10, y + h0 - 2, 12); // the row's Hover: Margin -10,2
    if (focused) FocusRing(x0 - 10, y - 3, x1 + 10, y + h0 + 3, 12, p.focus_fill);
    float x = x0 + 20;
    if (!r.icon.empty()) {
        Icon(r.icon, x, y + (h0 - 44) / 2, 44, fg);
        x += 44 + 24;
    }
    float right = x1 - 20;
    if (r.kind == RowKind::Toggle) {
        Switch(right - 76, y + (h0 - 42) / 2, r.on, r.enabled ? 1 : 0.4f);
        right -= 76 + 32;
    } else if (r.kind == RowKind::Chevron) {
        Icon("chevronRight", right - 34 + 6, y + (h0 - 34) / 2, 34, p.text_muted);
        right -= 34 - 6 + 14;
        if (!r.value.empty()) {
            const float vw = std::min(560.0f, TextW(Weight::Regular, 32, r.value));
            TextFit(Weight::Regular, 32, right - vw, y + (h0 - 32 * kLine) / 2, r.enabled ? p.accent : p.text_faint, r.value, 560);
            right -= vw;
        }
        right -= 32;
    }
    TextFit(Weight::Regular, 32, x, y + (h0 - 32 * kLine) / 2, fg, r.label, std::max(10.0f, right - x));
    float h = h0;
    if (!r.caption.empty()) h += 14 + TextWrap(Weight::Regular, 25, x0 + 20, y + h0 + 14, p.text_muted, r.caption, x1 - x0 - 40, 36) + 20;
    if (r.enabled) AddStop(r.id, x0, y, x1, y + h0, kPane, std::move(activate));
    return h;
}

// c:SectionHeader from x0 to x1 with its top margin: its height.
float Section(const std::string &text, float x0, float y, float x1, float top = 44) {
    y += top;
    const float line = 28 * kLine;
    RectFill(x0, y + (line - 34) / 2, x0 + 5, y + (line + 34) / 2, g_p.pal.bar, 1.5f);
    TextFit(Weight::Regular, 28, x0 + 5 + 16, y, g_p.pal.text, text, x1 - x0 - 21);
    RectFill(x0, y + line + 16, x1, y + line + 17.5f, g_p.pal.rule);
    return top + line + 17.5f;
}

// A TextBox: the field from x0 to x1 at y, `h` high.
struct FieldSpec {
    std::string id, text, placeholder;
    float h = 88, em = 30, pad_left = 26, pad_right = 26;
    bool enabled = true;
};

void Field(const FieldSpec &f, float x0, float y, float x1, std::function<void()> activate) {
    const OverlayPalette &p = g_p.pal;
    const bool focused = Focused(f.id) && f.enabled;
    const float a = f.enabled ? 1 : 0.45f;
    RectFill(x0, y, x1, y + f.h, p.surface, 12, a);
    RectLine(x0, y, x1, y + f.h, p.outline, 12, 2.5f, a);
    if (f.enabled) HoverFill(f.id, x0, y, x1, y + f.h, 12);
    if (focused) FocusRing(x0, y, x1, y + f.h, 12, p.focus_fill);
    const bool editing = g_ui.edit_id == f.id;
    const std::string &shown = editing ? g_ui.edit_text : f.text;
    const float ty = y + (f.h - f.em * kLine) / 2, tx = x0 + f.pad_left + 2, max = x1 - f.pad_right - tx;
    if (shown.empty()) {
        const std::string hint = editing && g_ui.edit_by_pad && !g_ui.keyboard && View() && !View()->text.type_hint.empty() ? View()->text.type_hint : f.placeholder;
        if (!editing || !hint.empty()) TextFit(Weight::Regular, f.em, tx, ty, p.text_faint, hint, max, a);
    } else {
        // the end of the text stays in view while it is typed
        std::string t = shown;
        ImFont *font = FontFor(Weight::Regular, f.em);
        while (editing && t.size() > 1 && font->CalcTextSizeA(Px(f.em, g_p.s), FLT_MAX, 0, t.c_str()).x > (max - 4) * g_p.s) {
            size_t n = 1;
            while (n < t.size() && (static_cast<unsigned char>(t[n]) & 0xC0) == 0x80) ++n;
            t.erase(0, n);
        }
        if (editing) Text(Weight::Regular, f.em, tx, ty, p.text, t, a);
        else TextFit(Weight::Regular, f.em, tx, ty, p.text, t, max, a);
    }
    if (editing && (GetTickCount64() / 530) % 2 == 0) { // the caret (Brush.Accent)
        const float cx = tx + (shown.empty() ? 0 : std::min(max - 2, TextW(Weight::Regular, f.em, shown)));
        RectFill(cx, ty + 4, cx + 2, ty + f.em * kLine - 4, p.accent);
    }
    if (f.enabled) AddStop(f.id, x0, y, x1, y + f.h, kPane, std::move(activate));
}

// c:Avatar: the disc of a name (its colour, its initials) at the centre (cx, cy), `size` across.
void Avatar(float cx, float cy, float size, const std::string &initials, uint32_t disc, const std::string &presence, float a = 1) {
    const OverlayPalette &p = g_p.pal;
    const float r = size / 2;
    const bool offline = presence == "offline";
    Disc(cx, cy, r, offline ? p.track : disc, a);
    g_p.dl->AddCircle(P(cx, cy), (r - 1.5f) * g_p.s, C(p.surface, a), 64, 3 * g_p.s);
    const float box = size - 36;
    if (box > 0 && !initials.empty()) {
        ImFont *f = FontFor(Weight::ExtraBold, 60);
        const ImVec2 m = f->CalcTextSizeA(Px(30, 1), FLT_MAX, 0, initials.c_str()); // 30 units, the TextBlock's size
        const float k = std::min(box / std::max(1.0f, m.x), box / std::max(1.0f, m.y));
        const float em = 30 * k;
        g_p.dl->AddText(f, Px(em, g_p.s), P(cx - m.x * k / 2, cy - m.y * k / 2), C(0xFFFFFFFF, a * (offline ? 0.75f : 1)), initials.c_str());
    }
    if (presence == "online" || presence == "playing") { // the dot (26 in a Viewbox of 26 at the bottom right)
        const float dx = cx + r - 13, dy = cy + r - 13;
        Disc(dx, dy, 13, p.background, a);
        Disc(dx, dy, 9, presence == "playing" ? p.accent : p.good, a);
    }
}

// c:HintGlyph (42 high): a disc with the letter, or a key cap with the key's name.
float Glyph(char button, float x, float cy, float scale = 1) {
    const OverlayPalette &p = g_p.pal;
    const float size = 42 * scale;
    if (g_ui.keyboard) {
        const char *key = button == 'A' ? "Enter" : button == 'B' ? "Esc" : button == 'Y' ? "F" : "X";
        const float w = std::max(size, (TextW(Weight::ExtraBold, 22, key) + 26) * scale);
        RectLine(x, cy - size / 2, x + w, cy + size / 2, p.glyph, 9 * scale, 2.5f * scale);
        const float em = 22 * scale;
        Text(Weight::ExtraBold, em, x + (w - TextW(Weight::ExtraBold, em, key)) / 2, cy - em * kLine / 2, p.glyph, key);
        return w;
    }
    Disc(x + size / 2, cy, size / 2, p.glyph);
    const std::string letter(1, button);
    const float em = 26 * scale;
    Text(Weight::ExtraBold, em, x + (size - TextW(Weight::ExtraBold, em, letter)) / 2, cy - em * kLine / 2, p.on_glyph, letter);
    return size;
}

// ---------------------------------------------------------------- scrolling (c:SmoothScrollViewer)
struct Region {
    std::string key;
    float top, bottom, right;
    size_t first_stop;
    float left; // where the mouse's wheel and drag reach it from
};

Region BeginScroll(const std::string &key, float top, float bottom, float right, float left = 593.5f) {
    g_p.dl->PushClipRect(P(0, top), P(g_p.W, bottom), true);
    g_clip_y0 = top, g_clip_y1 = bottom;
    return Region{key, top, bottom, right, g_ui.stops.size(), left};
}

float ScrollOffset(const std::string &key) { return g_ui.scroll[key].offset; }

// The content was `content` high: keep the focused stop in view (90 from the edges), glide there, draw the bar. As the launcher's
// BringIntoView on a focus change, not while the mouse is in use: the wheel or a drag moved the viewer, the focus no longer pulls it
// back until it moves (by the pad or the keys).
void EndScroll(const Region &r, float content, float dt) {
    g_p.dl->PopClipRect();
    g_clip_y0 = -FLT_MAX, g_clip_y1 = FLT_MAX;
    Scroll &sc = g_ui.scroll[r.key];
    const float view = r.bottom - r.top, max = std::max(0.0f, content - view);
    g_ui.regions.push_back({r.key, r.left, r.top, r.right, r.bottom, max});
    const bool chase = g_ui.hands != Hands::Mouse && g_ui.focus_at >= g_ui.scrolled_at;
    for (size_t i = chase ? r.first_stop : g_ui.stops.size(); i < g_ui.stops.size(); ++i) {
        const Stop &s = g_ui.stops[i];
        if (s.id != g_ui.focus) continue;
        const float edge = std::min(90.0f, view / 4);
        if (s.y0 < r.top + edge) sc.target -= (r.top + edge) - s.y0;
        else if (s.y1 > r.bottom - edge) sc.target += s.y1 - (r.bottom - edge);

    }
    sc.target = std::clamp(sc.target, 0.0f, max);
    sc.offset += (sc.target - sc.offset) * std::min(1.0f, dt * 14);
    if (std::fabs(sc.target - sc.offset) < 0.5f) sc.offset = sc.target;
    sc.offset = std::clamp(sc.offset, 0.0f, max);
    // stops scrolled out of the viewer are not stops (the launcher's FocusNav moves within what can be scrolled to, so they stay)
    if (max > 0) {
        const float track0 = r.top + 12, track1 = r.bottom - 12, th = std::max(40.0f, (track1 - track0) * view / content);
        const float ty = track0 + (track1 - track0 - th) * (sc.offset / max);
        RectFill(r.right - 8, ty, r.right, ty + th, g_p.pal.text_faint, 4);
    }
}

// ================================================================ the page
bool ColumnUp() { return g_ui.column != Column::None && !g_ui.column_closing; }

// The pane the launcher is told (show): a column over the game is the Friends pane's (Invite) or the Lobby's / Friends' (a
// gamercard), the panes the launcher knows.
std::string ShownPane() {
    if (!g_ui.was_open) return "";
    if (g_ui.column == Column::None || !g_ui.column_alone) return g_ui.entry;
    return g_ui.column == Column::Invite ? "friends" : "lobby";
}

void SendShow() {
    const std::string pane = ShownPane();
    if (pane != g_ui.shown) {
        g_ui.shown = pane;
        Act("show", Args({Str("pane", pane)}));
    }
}

void SetFocus(const std::string &id, Area area);

// The view lists the entry `key` (the hook's own view, on Infinity Launcher's start, has no Friends pane).
bool HasEntry(const std::string &key) {
    const auto view = View();
    if (!view) return false;
    for (const OverlayEntry &e : view->entries)
        if (e.key == key) return true;
    return false;
}

void SelectEntry(const std::string &key) {
    if (key == g_ui.entry) return;
    g_ui.entry = key;
    SendShow();
}

void SetFocus(const std::string &id, Area area) {
    if (id != g_ui.focus) g_ui.focus_at = GetTickCount64();
    g_ui.focus = id;
    if (area == kList && id.rfind("list:", 0) == 0) SelectEntry(id.substr(5));
    if (area == kPane && !ColumnUp()) g_ui.remembered[g_ui.entry] = id;
}

bool InPane() {
    const Stop *s = FindStop(g_ui.focus);
    return s ? s->area == kPane : g_ui.focus.rfind("list:", 0) != 0;
}

void FocusList() { SetFocus("list:" + g_ui.entry, kList); }

// The first stop of the pane in reading order (top, then left).
const Stop *FirstPaneStop() {
    const Stop *best = nullptr;
    for (const Stop &s : g_ui.stops) {
        if (s.area != kPane) continue;
        if (!best || s.y0 < best->y0 - 1 || (std::fabs(s.y0 - best->y0) <= 1 && s.x0 < best->x0)) best = &s;
    }
    return best;
}

void EnterPane() {
    const auto it = g_ui.remembered.find(g_ui.entry);
    if (it != g_ui.remembered.end()) {
        if (const Stop *s = FindStop(it->second); s && s->area == kPane) {
            SetFocus(s->id, kPane);
            return;
        }
    }
    if (const Stop *s = FirstPaneStop()) SetFocus(s->id, kPane);
}

// The nearest stop of `area` that way from `from` (FocusNav.Move: wholly that way first; sideways, the same line first).
const Stop *Nearest(const Stop &from, Nav dir, Area area) {
    const Stop *best = nullptr;
    float best_score = FLT_MAX;
    for (int pass = 0; pass < 2 && !best; ++pass) {
        for (const Stop &s : g_ui.stops) {
            if (s.area != area || s.id == from.id) continue;
            float primary = 0, secondary = 0;
            const float fcx = (from.x0 + from.x1) / 2, fcy = (from.y0 + from.y1) / 2, cx = (s.x0 + s.x1) / 2, cy = (s.y0 + s.y1) / 2;
            const float hgap = std::max(0.0f, std::max(s.x0 - from.x1, from.x0 - s.x1));
            const float vgap = std::max(0.0f, std::max(s.y0 - from.y1, from.y0 - s.y1));
            bool ok = false;
            switch (dir) {
            case Nav::Down: ok = pass == 0 ? s.y0 >= from.y1 - 1 : cy > fcy + 1; primary = s.y0 - from.y1; secondary = hgap * 2 + std::fabs(cx - fcx) * 0.05f; break;
            case Nav::Up: ok = pass == 0 ? s.y1 <= from.y0 + 1 : cy < fcy - 1; primary = from.y0 - s.y1; secondary = hgap * 2 + std::fabs(cx - fcx) * 0.05f; break;
            case Nav::Right: ok = pass == 0 ? s.x0 >= from.x1 - 1 : cx > fcx + 1; primary = s.x0 - from.x1; secondary = vgap * 4 + std::fabs(cy - fcy) * 0.5f; break;
            case Nav::Left: ok = pass == 0 ? s.x1 <= from.x0 + 1 : cx < fcx - 1; primary = from.x0 - s.x1; secondary = vgap * 4 + std::fabs(cy - fcy) * 0.5f; break;
            default: break;
            }
            if (!ok) continue;
            const float score = std::max(0.0f, primary) + secondary;
            if (score < best_score) { best_score = score; best = &s; }
        }
    }
    return best;
}

void CloseModal() {
    if (!g_ui.modal.open) return;
    g_ui.modal.open = false;
    const std::string back = g_ui.modal.back_focus;
    g_ui.focus = back;
    g_ui.focus_at = GetTickCount64();
}

// ConfirmAsync's modal: the question, the yes (Outline) and the no (the bottom, focused first).
void Ask(const std::string &title, const std::string &body, const std::string &yes, const std::string &no, std::function<void()> on_yes) {
    Modal m;
    m.open = true;
    m.title = title;
    m.body = body;
    m.back_focus = g_ui.focus;
    m.actions.push_back({yes, [on_yes] { CloseModal(); on_yes(); }});
    m.bottom = no;
    m.on_bottom = [] { CloseModal(); };
    g_ui.modal = std::move(m);
    g_ui.focus = "modal.bottom";
    g_ui.focus_at = GetTickCount64();
}

// ---------------------------------------------------------------- the number pad (Join with a PIN)
void FocusPad(const std::string &id) {
    if (g_ui.focus == id) return;
    g_ui.focus = id;
    g_ui.focus_at = GetTickCount64();
}

void PadDigit(char digit) {
    Modal &m = g_ui.modal;
    if (!m.open || !m.pad || m.pin.size() >= kPinDigits) return;
    m.pin += digit;
    if (m.pin.size() == kPinDigits) FocusPad("pad.join"); // the last digit: the next A (or Enter) joins
}

void PadErase() {
    Modal &m = g_ui.modal;
    if (!m.open || !m.pad || m.pin.empty()) return;
    m.pin.pop_back();
    if (g_ui.focus == "pad.join") FocusPad("pad.key:5"); // Join takes nothing until the PIN is whole again
}

void PadJoin() {
    if (!g_ui.modal.open || !g_ui.modal.pad || g_ui.modal.pin.size() != kPinDigits) return;
    const std::string pin = g_ui.modal.pin;
    CloseModal();
    g_ui.modal.pin.clear();
    Act("joinPin", Args({Str("pin", pin)})); // how it went is the launcher's toast, and its view
}

void OpenPad(const Confirm &q, const std::string &erase) {
    Modal m;
    m.open = m.pad = true;
    m.title = q.title;
    m.body = q.body;
    m.back_focus = g_ui.focus;
    m.pad_yes = q.yes;
    m.pad_erase = erase;
    m.bottom = q.no;
    m.on_bottom = [] { CloseModal(); };
    g_ui.modal = std::move(m);
    g_ui.focus = "pad.key:1";
    g_ui.focus_at = GetTickCount64();
}

void EndEdit(bool keep, bool submit) {
    if (g_ui.edit_id.empty()) return;
    const std::string text = keep ? g_ui.edit_text : g_ui.edit_before;
    auto commit = std::move(g_ui.edit_commit);
    g_ui.edit_id.clear();
    g_ui.edit_text.clear();
    g_typing = false;
    if (commit) commit(text, keep && submit);
}

void StartEdit(const std::string &id, const std::string &text, size_t max, bool gamertag, std::function<void(const std::string &, bool)> commit) {
    g_ui.edit_id = id;
    g_ui.edit_text = text;
    g_ui.edit_before = text;
    g_ui.edit_max = max;
    g_ui.edit_gamertag = gamertag;
    g_ui.edit_commit = std::move(commit);
    g_ui.edit_by_pad = !g_ui.keyboard;
    g_typing = true;
}

size_t Utf8Count(const std::string &s) {
    size_t n = 0;
    for (unsigned char c : s)
        if ((c & 0xC0) != 0x80) ++n;
    return n;
}

void TypeChar(uint32_t c) {
    if (g_ui.edit_id.empty() || c < 0x20 || c == 0x7F) return;
    if (g_ui.edit_gamertag && !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-')) return;
    if (Utf8Count(g_ui.edit_text) >= g_ui.edit_max) return;
    std::string &t = g_ui.edit_text;
    if (c < 0x80) t += static_cast<char>(c);
    else if (c < 0x800) { t += static_cast<char>(0xC0 | (c >> 6)); t += static_cast<char>(0x80 | (c & 0x3F)); }
    else { t += static_cast<char>(0xE0 | (c >> 12)); t += static_cast<char>(0x80 | ((c >> 6) & 0x3F)); t += static_cast<char>(0x80 | (c & 0x3F)); }
}

void Backspace() {
    std::string &t = g_ui.edit_text;
    if (t.empty()) return;
    size_t n = t.size() - 1;
    while (n > 0 && (static_cast<unsigned char>(t[n]) & 0xC0) == 0x80) --n;
    t.resize(n);
}

void CloseOverlay() {
    HoldPadUntilReleased(); // the A or B that closed it never reaches the game
    g_open = false;
}

// ---------------------------------------------------------------- the columns (Invite friend, a gamercard)
constexpr float kColumnIn = 280, kColumnOut = 220; // ms: the slide up from below the screen, and back down

// Opens a column: over the page (B comes back to the focus it had there), or alone over the game (B closes the overlay).
void OpenColumn(Column column, const std::string &card, bool alone) {
    Ui &u = g_ui;
    if (!u.edit_id.empty()) EndEdit(true, false);
    const bool was_up = u.column != Column::None && !u.column_closing;
    if (!was_up) {
        u.column_focus = u.modal.open ? u.modal.back_focus : u.focus;
        u.column_at = GetTickCount64();
        u.column_alone = alone;
    }
    u.modal = Modal{};
    u.column = column;
    u.column_closing = false;
    u.card = card;
    if (column == Column::Invite) u.search.clear();
    u.scroll.erase("column");
    u.focus = column == Column::Invite ? "col.pending.invite" : "col.pending.card"; // its first stop, once drawn
    u.focus_at = GetTickCount64();
    SendShow();
}

// B on a column: it slides back down; the page's focus comes back at once (its stops are drawn again as it fades in).
void CloseColumn() {
    Ui &u = g_ui;
    if (u.column == Column::None || u.column_closing) return;
    if (!u.edit_id.empty()) EndEdit(false, false);
    u.column_closing = true;
    u.column_at = GetTickCount64();
    if (!u.column_alone) {
        u.focus = u.column_focus.empty() ? "list:" + u.entry : u.column_focus;
        u.focus_at = GetTickCount64();
    }
}

// B: the top layer closes, else back toward the list, else back to the game (OverlayViewModel.OnBack).
void Back() {
    if (g_ui.modal.open) {
        if (g_ui.modal.on_bottom) g_ui.modal.on_bottom();
        else CloseModal();
        return;
    }
    if (g_ui.column != Column::None) {
        CloseColumn();
        return;
    }
    if (InPane() && g_ui.entry != "game") {
        FocusList();
        return;
    }
    CloseOverlay();
}

void HandleNav(Nav nav) {
    if (g_ui.column_closing) return; // sliding away: nothing in it to press
    if (!g_ui.edit_id.empty()) { // a pad while typing: A keeps the text, B puts it back, a move keeps it and moves
        if (nav == Nav::Accept) { EndEdit(true, false); return; }
        if (nav == Nav::Back) { EndEdit(false, false); return; }
        EndEdit(true, false);
    }
    const Stop *cur = FindStop(g_ui.focus);
    switch (nav) {
    case Nav::Back: Back(); return;
    case Nav::Accept:
        if (!cur) return;
        if (cur->area == kList) { EnterPane(); return; }
        if (cur->activate) cur->activate();
        return;
    case Nav::X:
        if (cur && cur->on_x) cur->on_x();
        return;
    case Nav::Y:
        if (cur && cur->on_y) { cur->on_y(); return; }
        if (!g_ui.modal.open && !ColumnUp() && !(g_ui.entry == "friends" && InPane()) && HasEntry("friends")) { // Y: Friends (when listed)
            SelectEntry("friends");
            FocusList();
        }
        return;
    case Nav::Up: case Nav::Down: case Nav::Left: case Nav::Right: break;
    default: return; // LB, RB, Menu: the launcher's overlay page has no use for them
    }
    if (!cur) {
        if (g_ui.modal.open) SetFocus("modal.bottom", kModal);
        else if (const Stop *first = FirstPaneStop(); first && (InPane() || ColumnUp())) SetFocus(first->id, kPane);
        else if (!ColumnUp()) FocusList();
        return;
    }
    if (cur->keys && cur->keys(nav)) return;
    if (const Stop *next = Nearest(*cur, nav, cur->area)) {
        SetFocus(next->id, next->area);
        return;
    }
    if (cur->area == kList && nav == Nav::Right) EnterPane();
    else if (cur->area == kPane && nav == Nav::Left && !ColumnUp()) FocusList();
}

// ---------------------------------------------------------------- the mouse (Input/Tap.cs: everything acts when the press is let
// go, and only if it was a tap; a drag scrolls the viewer it began in). It reads the stops, hints and viewers of the last frame drawn.
const Stop *StopAt(float x, float y) {
    const Stop *hit = nullptr;
    for (const Stop &s : g_ui.stops)
        if (x >= s.x0 && x < s.x1 && y >= std::max(s.y0, s.vy0) && y < std::min(s.y1, s.vy1)) hit = &s; // the last drawn is on top
    return hit;
}

char HintAt(float x, float y) {
    for (const HintBox &h : g_ui.hints)
        if (x >= h.x0 && x < h.x1 && y >= h.y0 && y < h.y1) return h.button;
    return 0;
}

const RegionBox *RegionAt(float x, float y) {
    for (const RegionBox &r : g_ui.regions)
        if (x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1) return &r;
    return nullptr;
}

bool BesideModal(float x, float y) {
    return g_ui.modal.open && (x < g_ui.modal_x0 || x >= g_ui.modal_x1 || y < g_ui.modal_y0 || y >= g_ui.modal_y1);
}

// The dimmed game beside a column (no modal over it).
bool BesideColumn(float x) { return !g_ui.modal.open && ColumnUp() && (x < g_ui.column_x0 || x >= g_ui.column_x1); }

void UseMouse() {
    g_ui.hands = Hands::Mouse;
    g_ui.keyboard = true; // HintGlyph: key caps whenever it is not the pad
}

// A tap on a stop: it takes the focus (a list entry is selected, as the launcher's tap on a ListBoxItem) and does what A does.
void Tapped(const Stop &stop) {
    const Stop s = stop; // what it does may change what the next frame draws
    if (!g_ui.edit_id.empty() && g_ui.edit_id != s.id) EndEdit(true, false); // the field loses the keyboard: its text stays
    if (s.area == kList) {
        SetFocus(s.id, kList);
        return;
    }
    if (s.area == kModal) {
        if (g_ui.focus != s.id) g_ui.focus_at = GetTickCount64();
        g_ui.focus = s.id;
    } else {
        SetFocus(s.id, kPane);
    }
    if (s.click_at && s.click_at(g_ui.mx)) return;
    if (s.id == g_ui.edit_id) return; // already typing into it
    if (s.activate) s.activate();
}

void HandlePointer(const Input &in) {
    Ui &u = g_ui;
    const float slop = 10 / g_p.s; // TapTracker.Slop, 10 pixels of the window
    if (in.x > kNoPoint / 2) {
        const float x = in.x * g_p.W, y = in.y * g_p.H;
        if (!u.mouse_known) {
            u.mouse_known = true;
            u.moved_x = x, u.moved_y = y;
        } else if (std::fabs(x - u.moved_x) + std::fabs(y - u.moved_y) > 6 / g_p.s) { // only a real movement (MainWindow's 6)
            u.moved_x = x, u.moved_y = y;
            if (u.hands == Hands::Gamepad) UseMouse(); // the cursor comes back
        }
        u.mx = x, u.my = y;
    }
    switch (in.pointer) {
    case Pointer::Move:
        if (u.pressed && !u.dragged && std::max(std::fabs(u.mx - u.press_x), std::fabs(u.my - u.press_y)) > slop) {
            u.dragged = true; // no click when it is let go
            u.drag_y = u.press_y;
            const RegionBox *r = RegionAt(u.press_x, u.press_y);
            u.drag_region = r && !u.modal.open ? r->key : "";
        }
        if (u.pressed && u.dragged) {
            for (const RegionBox &r : u.regions) {
                if (r.key != u.drag_region) continue;
                Scroll &sc = u.scroll[r.key];
                sc.target = sc.offset = std::clamp(sc.target + (u.drag_y - u.my), 0.0f, r.max); // the content follows the pointer
                u.scrolled_at = GetTickCount64();
            }
            u.drag_y = u.my;
        }
        break;
    case Pointer::LeftDown: {
        UseMouse();
        if (u.pressed) break; // the same press, told twice (the raw input and the window's own message)
        u.pressed = true;
        u.dragged = false;
        u.press_x = u.mx, u.press_y = u.my;
        const Stop *s = StopAt(u.mx, u.my);
        u.press_id = s ? s->id : BesideModal(u.mx, u.my) ? "@scrim" : BesideColumn(u.mx) ? "@column" : "";
        u.press_hint = s || u.modal.open ? 0 : HintAt(u.mx, u.my);
        break;
    }
    case Pointer::LeftUp: {
        if (!u.pressed) break;
        u.pressed = false;
        if (u.dragged) break;
        const Stop *s = StopAt(u.mx, u.my);
        if (s && s->id == u.press_id) Tapped(*s);
        else if (!s && u.press_hint && HintAt(u.mx, u.my) == u.press_hint) { // a hint: that button pressed (HintBar.OnHint)
            const char b = u.press_hint;
            HandleNav(b == 'A' ? Nav::Accept : b == 'B' ? Nav::Back : b == 'X' ? Nav::X : Nav::Y);
        } else if ((u.press_id == "@scrim" && BesideModal(u.mx, u.my)) || (u.press_id == "@column" && BesideColumn(u.mx))) {
            Back(); // ModalHost's backdrop: the modal is dismissed (its no); beside a column: it slides away
        }
        break;
    }
    case Pointer::Wheel:
        if (const RegionBox *r = u.modal.open ? nullptr : RegionAt(u.mx, u.my)) { // ScrollMotion.WheelDistance: 80 a notch
            Scroll &sc = u.scroll[r->key];
            sc.target = std::clamp(sc.target - in.value / 120.0f * 80.0f, 0.0f, r->max);
            u.scrolled_at = GetTickCount64();
        }
        break;
    case Pointer::Back: // the mouse's back button: B
        UseMouse();
        HandleNav(Nav::Back);
        break;
    }
}

void ProcessInputs() {
    std::vector<Input> inputs;
    {
        std::lock_guard<std::mutex> lock(g_ilock);
        inputs.swap(g_inputs);
    }
    for (const Input &in : inputs) {
        if (in.kind == Input::PointerIn) {
            HandlePointer(in);
            continue;
        }
        g_ui.keyboard = in.keyboard;
        g_ui.hands = in.keyboard ? Hands::Keyboard : Hands::Gamepad;
        if (g_ui.modal.open && g_ui.modal.pad && in.kind != Input::NavIn) { // the number pad has the keyboard
            if (in.kind == Input::CharIn) {
                if (in.value < '0' || in.value > '9') continue;
                PadDigit(static_cast<char>(in.value));
                g_ui.modal.pad_typed = true;
                continue;
            }
            const bool typed = g_ui.modal.pad_typed;
            g_ui.modal.pad_typed = false;
            switch (in.value) {
            case VK_BACK: PadErase(); g_ui.modal.pad_typed = typed; break;
            case VK_ESCAPE: HandleNav(Nav::Back); break;
            case VK_RETURN:
                if (typed && g_ui.modal.pin.size() != kPinDigits) g_ui.modal.pad_typed = true; // not whole yet: nothing is pressed
                else HandleNav(Nav::Accept);
                break;
            case VK_UP: HandleNav(Nav::Up); break;
            case VK_DOWN: HandleNav(Nav::Down); break;
            case VK_LEFT: HandleNav(Nav::Left); break;
            case VK_RIGHT: HandleNav(Nav::Right); break;
            default: g_ui.modal.pad_typed = typed; break;
            }
            continue;
        }
        if (in.kind == Input::NavIn) HandleNav(static_cast<Nav>(in.value));
        else if (in.kind == Input::CharIn) TypeChar(static_cast<uint32_t>(in.value));
        else if (in.kind == Input::KeyIn && !g_ui.edit_id.empty()) {
            switch (in.value) {
            case VK_BACK: Backspace(); break;
            case VK_RETURN: EndEdit(true, true); break;
            case VK_ESCAPE: EndEdit(false, false); break;
            case VK_UP: EndEdit(true, false); HandleNav(Nav::Up); break;
            case VK_DOWN: EndEdit(true, false); HandleNav(Nav::Down); break;
            case VK_TAB: EndEdit(true, false); break;
            default: break;
            }
        }
    }
}

// ---------------------------------------------------------------- the header, the list, the hint bar
// A stroke with round caps (WPF's PenLineCap.Round), in stage units.
void RoundLine(ImVec2 a, ImVec2 b, uint32_t col, float w, float alpha = 1) {
    g_p.dl->AddLine(P(a.x, a.y), P(b.x, b.y), C(col, alpha), w * g_p.s);
    Disc(a.x, a.y, w / 2, col, alpha);
    Disc(b.x, b.y, w / 2, col, alpha);
}

// c:NetworkIcon (the top bar's link, 44 x 36 at x, y): Wi-Fi as a dot and three 90° arcs (those above the bars faded), wired as a
// network jack, offline as faded Wi-Fi with a slash.
void NetworkIcon(const HeaderStatus &h, float x, float y, uint32_t col) {
    constexpr float kFaded = 0.28f;
    if (h.network == "wired") {
        const ImVec2 body[] = {{9, 9}, {35, 9}, {35, 26}, {28, 26}, {28, 31}, {16, 31}, {16, 26}, {9, 26}};
        ImVec2 pts[std::size(body)];
        for (size_t i = 0; i < std::size(body); ++i) pts[i] = P(x + body[i].x, y + body[i].y);
        g_p.dl->AddPolyline(pts, static_cast<int>(std::size(pts)), C(col), ImDrawFlags_Closed, 3 * g_p.s);
        for (float px = 15; px <= 29; px += 7) RectFill(x + px - 1, y + 13, x + px + 1.5f, y + 18, col); // three contact pins
        return;
    }
    const bool offline = h.network == "offline";
    const int bars = offline ? 0 : std::clamp(h.wifi_bars, 0, 3);
    const float cx = x + 22, cy = y + 31;
    Disc(cx, cy, 3.2f, col, offline ? kFaded : 1);
    for (int i = 1; i <= 3; ++i) {
        const float r = 7.5f * i, a = i <= bars ? 1 : kFaded;
        constexpr float kPi = 3.14159265f;
        g_p.dl->PathArcTo(P(cx, cy), r * g_p.s, -0.75f * kPi, -0.25f * kPi, 24);
        g_p.dl->PathStroke(C(col, a), 0, 3.6f * g_p.s);
        const float d = r * 0.70710678f;
        Disc(cx - d, cy - d, 1.8f, col, a);
        Disc(cx + d, cy - d, 1.8f, col, a);
    }
    if (offline) RoundLine(ImVec2(x + 8, y + 4), ImVec2(x + 36, y + 33), col, 3.6f);
}

// A closed outline in stage units (x, y offset), filled (it may be concave) and stroked.
void Shape(const std::vector<ImVec2> &outline, float x, float y, uint32_t fill, uint32_t stroke, float w) {
    std::vector<ImVec2> pts;
    pts.reserve(outline.size());
    for (const ImVec2 &q : outline) pts.push_back(P(x + q.x, y + q.y));
    g_p.dl->AddConcavePolyFilled(pts.data(), static_cast<int>(pts.size()), C(fill));
    g_p.dl->AddPolyline(pts.data(), static_cast<int>(pts.size()), C(stroke), ImDrawFlags_Closed, w * g_p.s);
}

void Bezier(std::vector<ImVec2> &out, ImVec2 p0, ImVec2 p1, ImVec2 p2, ImVec2 p3) {
    for (int i = 1; i <= 10; ++i) {
        const float t = i / 10.0f, u = 1 - t;
        const float a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t;
        out.emplace_back(a * p0.x + b * p1.x + c * p2.x + d * p3.x, a * p0.y + b * p1.y + c * p2.y + d * p3.y);
    }
}

// c:BatteryIcon (52 x 28 at x, y): the frame, the tip, the fill after the level (bad at 15 % or less, good while charging), a bolt
// while charging, a plug on the charger without filling.
void BatteryIcon(const HeaderStatus &h, float x, float y, uint32_t col, uint32_t good, uint32_t low) {
    g_p.dl->AddRect(P(x + 1.3f, y + 1.3f), P(x + 45.7f, y + 26.7f), C(col), 6 * g_p.s, 0, 2.6f * g_p.s);
    RectFill(x + 47.5f, y + 9, x + 51.5f, y + 19, col, 1.5f);
    const float level = std::clamp(h.battery, 0, 100) / 100.0f;
    const uint32_t fill = h.charging ? good : h.battery <= 15 ? low : col;
    RectFill(x + 5.5f, y + 5.5f, x + 5.5f + std::max(4.0f, 36 * level), y + 22.5f, fill, 2.5f);
    if (h.charging) {
        // outlined in the frame colour so the bolt reads over the fill and over the empty part alike
        Shape({{26, 4.5f}, {17, 15}, {23.5f, 15}, {21, 23.5f}, {30, 13}, {23.5f, 13}}, x, y, 0xFFFFFFFF, col, 1.4f);
    } else if (h.plugged_in) {
        Shape({{19.5f, 5}, {21.5f, 5}, {21.5f, 9}, {19.5f, 9}}, x, y, 0xFFFFFFFF, fill, 1.2f);
        Shape({{25.5f, 5}, {27.5f, 5}, {27.5f, 9}, {25.5f, 9}}, x, y, 0xFFFFFFFF, fill, 1.2f);
        std::vector<ImVec2> body = {{17, 9}, {30, 9}, {30, 14}};
        Bezier(body, {30, 14}, {30, 17.5f}, {27.5f, 19}, {25, 19});
        body.insert(body.end(), {{25, 23}, {22, 23}, {22, 19}});
        Bezier(body, {22, 19}, {19.5f, 19}, {17, 17.5f}, {17, 14});
        Shape(body, x, y, 0xFFFFFFFF, fill, 1.2f);
    }
}

// The header (c:PageHeader): the icon and the title; at the right the top bar's right side (Controls/TopBar.xaml): the clock, the
// network icon, the battery's percent and icon (none without one), 30 apart, the texts in the header's size.
void DrawHeader(const OverlayView &v) {
    const OverlayPalette &p = g_p.pal;
    Icon("gamepad", 120, 68 - 25, 50, p.text, 1.8f);
    Text(Weight::Regular, 42, 188, 68 - 42 * kLine / 2, p.text, v.text.title);
    // the row is the clock's line high (34), centred on 68; right to left from the header's content edge
    const float row = 34 * kLine, top = 68 - row / 2;
    float x = g_p.W - 116;
    const HeaderStatus &h = v.status;
    if (h.present) {
        if (h.has_battery) {
            x -= 52;
            BatteryIcon(h, x, top + (row - 30) / 2 + 2, p.text, p.good, p.bad);
            x -= 18;
            const float sw = TextW(Weight::Regular, 22, "%");
            x -= sw;
            Text(Weight::Regular, 22, x, top + row - 6 - 22 * kLine, p.text, "%");
            x -= 2;
            const std::string percent = std::to_string(h.battery);
            x -= TextW(Weight::Regular, 34, percent);
            Text(Weight::Regular, 34, x, top, p.text, percent);
            x -= 30;
        }
        x -= 44;
        NetworkIcon(h, x, 68 - 18, p.text);
        x -= 30;
    }
    const float cw = TextW(Weight::Regular, 34, v.clock);
    Text(Weight::Regular, 34, x - cw, top, p.text, v.clock);
    RectFill(72, 124.5f, g_p.W - 72, 126, p.rule);
}

void DrawList(const OverlayView &v) {
    const OverlayPalette &p = g_p.pal;
    const float x0 = 112, x1 = x0 + 460;
    float y = 140;
    for (const OverlayEntry &e : v.entries) {
        if (e.separator) {
            RectFill(x0 + 38, y + 10, x1 - 38, y + 11.5f, p.rule);
            y += 21.5f;
        }
        const float top = y + 6, bottom = top + 110;
        const std::string id = "list:" + e.key;
        const bool selected = g_ui.entry == e.key, focused = Focused(id);
        HoverFill(id, x0, top, x1, bottom, 12);
        if (focused) FocusRing(x0, top, x1, bottom, 12, p.focus_fill);
        if (selected) RectFill(x0 + 32, top + 19, x0 + 38, top + 91, p.accent, 1.5f);
        const uint32_t fg = selected ? p.accent : p.text;
        float tx = x0 + 68;
        if (!e.icon.empty()) {
            Icon(e.icon, tx, top + 35, 40, fg, 1.8f);
            tx += 40 + 18;
        }
        float right = x1 - 24;
        if (e.locked) {
            Icon("lock", right - 30, top + 40, 30, fg, 2, 0.6f);
            right -= 30 + 14;
        }
        TextFit(Weight::Regular, 32, tx, top + (110 - 32 * kLine) / 2, fg, e.title, right - tx);
        AddStop(id, x0, top, x1, bottom, kList, nullptr);
        y = bottom + 6;
    }
    RectFill(592, 148, 593.5f, g_p.H - 112, p.rule);
}

// The hint bar (HintBar): the rule from x0 to x1, what is in the player's hands at icon_x, the hints right to left from `right`;
// dy: moved down that much (a column sliding).
void DrawHintBar(float x0, float x1, float icon_x, float right, const std::vector<std::pair<char, std::string>> &hints, float dy = 0) {
    const OverlayPalette &p = g_p.pal;
    const float top = g_p.H - 112 + dy, cy = top + 56;
    RectFill(x0, top, x1, top + 1.5f, p.rule);
    // what is in the player's hands: the gamepad (with the "connected" dot), else the keyboard
    if (g_ui.keyboard) {
        Icon("keyboard", icon_x, cy - 31, 62, p.glyph, 1.8f);
    } else {
        FillIcon(g_p.dl, "fill.gamepad", P(icon_x, cy - 33), 66 * g_p.s, C(p.glyph), C(p.background));
        if (PadPresent()) {
            Disc(icon_x + 66 + 6 - 11, cy + 33 - 4 - 11, 11, p.background);
            Disc(icon_x + 66 + 6 - 11, cy + 33 - 4 - 11, 7, p.good);
        }
    }
    // right to left: each hint is padding 14, the glyph, 14, the label (34), padding 14; 6 between
    float x = right;
    for (auto it = hints.rbegin(); it != hints.rend(); ++it) {
        const float lw = TextW(Weight::Regular, 34, it->second);
        const char *key = it->first == 'A' ? "Enter" : it->first == 'B' ? "Esc" : it->first == 'Y' ? "F" : "X";
        const float gw = g_ui.keyboard ? std::max(42.0f, TextW(Weight::ExtraBold, 22, key) + 26) : 42;
        const float w = 14 + gw + 14 + lw + 14;
        x -= w;
        // a hint is a button for the mouse (ChromeButton: Padding 14,10, Brush.Hover / Brush.Pressed), never a focus stop
        const float hy0 = cy - 21 - 10, hy1 = cy + 21 + 10;
        if (!g_ui.modal.open) {
            if (g_ui.hover_hint == it->first) {
                const bool down = g_ui.pressed && !g_ui.dragged && g_ui.press_hint == it->first;
                RectFill(x, hy0, x + w, hy1, down ? p.pressed : p.hover, 12);
            }
            g_ui.hints.push_back({x, hy0, x + w, hy1, it->first});
        }
        Glyph(it->first, x + 14, cy);
        Text(Weight::Regular, 34, x + 14 + gw + 14, cy - 34 * kLine / 2 - 1, p.text, it->second);
        x -= 6;
    }
}

void DrawHints(const OverlayView &v) {
    std::vector<std::pair<char, std::string>> hints;
    const bool friends_pane = g_ui.entry == "friends" && InPane() && !g_ui.modal.open;
    if (g_ui.modal.open && g_ui.modal.pad && !g_ui.keyboard) hints = {{'X', g_ui.modal.pad_erase}, {'B', v.text.back}, {'A', v.text.ok}};
    else if (g_ui.modal.open) hints = {{'B', v.text.back}, {'A', v.text.ok}};
    else if (!g_ui.edit_id.empty()) hints = {{'B', v.text.cancel}, {'A', v.text.ok}};
    else if (friends_pane) {
        // Y and X only for a friend that has them (the launcher decides: no hint, no button, where it would fail)
        const FriendRow *row = nullptr;
        for (const FriendSection &s : v.friends.sections)
            for (const FriendRow &r : s.rows)
                if (r.kind == "friend" && g_ui.focus == "friend:" + r.name) row = &r;
        if (row && row->can_invite) hints.push_back({'Y', v.text.invite});
        if (row && row->has_join) hints.push_back({'X', v.text.join});
        hints.push_back({'B', v.text.back});
        hints.push_back({'A', v.text.ok});
    }
    else hints = {{'Y', v.text.friends}, {'B', InPane() && g_ui.entry != "game" ? v.text.back : v.text.back_to_game}, {'A', v.text.ok}};
    DrawHintBar(72, g_p.W - 72, 98, g_p.W - 88, hints);
}

// The title row of every pane but Game: the title and its line, and the game small at the right (nothing beside it).
void DrawPaneTitle(const std::string &title, const std::string &subtitle, uint32_t subtitle_col, const OverlayView &) {
    const OverlayPalette &p = g_p.pal;
    const float x0 = 655.5f, x1 = g_p.W - 132, top = 156, h = 162;
    // the game, still there (its live picture is the game itself, around this page)
    const float tx0 = x1 - 288;
    RectFill(tx0, top, x1, top + h, p.surface_alt, 12);
    if (!GamePicture(tx0, top, x1, top + h, 12)) Icon("gamepad", tx0 + 144 - 32, top + 81 - 32, 64, p.text_faint, 1.8f);
    const float max = tx0 - 30 - x0;
    const float th = 42 * kLine, sh = subtitle.empty() ? 0.0f : 6.0f + 36;
    const float y = top + (h - th - sh) / 2;
    TextFit(Weight::SemiBold, 42, x0, y, p.text, title, max);
    if (!subtitle.empty()) TextFit(Weight::Regular, 25, x0, y + th + 6, subtitle_col, subtitle, max);
}

// ---------------------------------------------------------------- Game
void DrawGame(const OverlayView &v) {
    const OverlayPalette &p = g_p.pal;
    const float x0 = 655.5f, top = 156;
    RectFill(x0, top, x0 + 960, top + 540, p.surface_alt, 20);
    if (!GamePicture(x0, top, x0 + 960, top + 540, 20)) Icon("gamepad", x0 + 480 - 80, top + 270 - 80, 160, p.text_faint, 1.4f);
    const float ty = top + 540 + 24;
    TextFit(Weight::SemiBold, 42, x0 + 4, ty, p.text, v.game.name, g_p.W - 132 - x0);
    const float sy = ty + 42 * kLine + 8;
    Icon("globe", x0 + 4, sy + 4, 28, p.text_muted, 2);
    TextFit(Weight::Regular, 25, x0 + 4 + 28 + 12, sy, p.text_muted, v.game.status, g_p.W - 132 - x0 - 44);
    const float by = sy + 36 + 30;
    ButtonSpec back;
    back.id = "game.back";
    back.kind = Kind::Primary;
    back.icon = "play";
    back.label = v.game.back_to_game;
    back.em = 32;
    back.pad = 36;
    back.min_width = 340;
    float bx = x0 + Button(back, x0, by, [] { CloseOverlay(); });
    if (v.game.quit.present) {
        ButtonSpec quit;
        quit.id = "game.quit";
        quit.kind = Kind::Danger;
        quit.icon = "power";
        quit.label = v.game.quit.label;
        quit.pad = 30;
        quit.enabled = !v.Busy("quitGame");
        const Confirm q = v.game.quit;
        Button(quit, bx + 18, by, [q] { Ask(q.title, q.body, q.yes, q.no, [] { Act("quitGame"); }); });
    }
}

// ---------------------------------------------------------------- Lobby
void DrawCard(const LobbyPlayer &pl, float x, float y) {
    const OverlayPalette &p = g_p.pal;
    const std::string id = "lobby.card:" + pl.name;
    const bool focused = Focused(id);
    RectFill(x, y, x + 250, y + 280, p.surface, 14);
    HoverFill(id, x, y, x + 250, y + 280, 14);
    if (focused) FocusRing(x - 4, y - 4, x + 254, y + 284, 16, p.focus_fill);
    const float cx = x + 125, cy = y + 22 + 66;
    Avatar(cx, cy, 112, pl.initials, pl.disc, "");
    const float ty = y + 22 + 132 + 14;
    const float nw = std::min(220.0f, TextW(Weight::SemiBold, 28, pl.name));
    TextFit(Weight::SemiBold, 28, cx - nw / 2, ty, p.text, pl.name, 220);
    AddStop(id, x, y, x + 250, y + 280, kPane, [name = pl.name, you = pl.you] {
        if (you) return; // nothing to do to yourself here
        if (!HasEntry("friends")) return; // a view without the Friends pane (the hook's own) offers no gamercard
        OpenColumn(Column::Card, name, false); // their gamercard
    });
}

float DrawYouPill(const std::string &text, float cx, float y) {
    const float w = TextW(Weight::Bold, 20, text) + 32;
    RectFill(cx - w / 2, y, cx + w / 2, y + 34, g_p.pal.accent_soft, 17);
    Text(Weight::Bold, 20, cx - w / 2 + 16, y + (34 - 20 * kLine) / 2, g_p.pal.accent, text);
    return 34;
}

void DrawLobby(const OverlayView &v, float dt) {
    const OverlayPalette &p = g_p.pal;
    const LobbyPane &l = v.lobby;
    // the leader's rename field follows the lobby's name
    if (l.has_settings && (!g_ui.rename_known || l.name != g_ui.rename_seen)) {
        g_ui.rename_seen = l.name;
        g_ui.rename_known = true;
        if (g_ui.edit_id != "lobby.name") g_ui.rename_text = l.name;
    }
    const float top = 342, bottom = g_p.H - 112, cx0 = 593.5f + 50, cx1 = g_p.W - 72 - 48;
    Region r = BeginScroll("lobby", top, bottom, g_p.W - 72);
    const float off = ScrollOffset("lobby");
    float y = top + 6 - off;
    // a private lobby's PIN: its members pass it on
    if (l.has_pin) {
        const float x0 = cx0 + 12, h = 132, left = std::max(TextW(Weight::SemiBold, 22, l.pin_label), TextW(Weight::ExtraBold, 52, l.pin_text));
        const auto caption = Lines(Weight::Regular, 25, l.pin_caption, std::min(620.0f, cx1 - 12 - x0 - 30 - left - 36 - 30));
        float cw = 0;
        for (const auto &line : caption) cw = std::max(cw, TextW(Weight::Regular, 25, line));
        RectFill(x0, y, x0 + 30 + left + 36 + cw + 30, y + h, p.surface, 14);
        const float ty = y + (h - (22 + 52) * kLine) / 2;
        Text(Weight::SemiBold, 22, x0 + 30, ty, p.text_muted, l.pin_label);
        Text(Weight::ExtraBold, 52, x0 + 30, ty + 22 * kLine, p.accent, l.pin_text);
        float ly = y + (h - caption.size() * 36.0f) / 2;
        for (const auto &line : caption) {
            Text(Weight::Regular, 25, x0 + 30 + left + 36, ly, p.text_muted, line);
            ly += 36;
        }
        y += h + 18;
    }
    // Invite Friends: an FM5 private lobby, an FH2 lobby of any kind (the launcher says; greyed with the reason where only the leader can)
    float bx = cx0 + 12;
    if (l.has_invite) {
        ButtonSpec invite;
        invite.id = "lobby.invite";
        invite.kind = Kind::Secondary;
        invite.icon = "userPlus";
        invite.label = l.invite_label;
        invite.height = 80;
        invite.pad = 30;
        invite.enabled = l.invite_enabled;
        const float w = Button(invite, cx0 + 12, y, [] { OpenColumn(Column::Invite, "", false); });
        bx += w + 14;
        if (!l.invite_why.empty())
            TextFit(Weight::Regular, 25, cx0 + 12 + w + 24, y + (80 - 25 * kLine) / 2, p.text_muted, l.invite_why, cx1 - cx0 - w - 60);
    }
    // Join with a PIN: out of a private lobby, in a game that has them (the launcher says)
    if (l.join_pin.present) {
        ButtonSpec join;
        join.id = "lobby.joinPin";
        join.kind = Kind::Secondary;
        join.icon = "lock";
        join.label = l.join_pin.label;
        join.height = 80;
        join.pad = 30;
        join.enabled = !v.Busy("joinPin");
        const Confirm q = l.join_pin;
        Button(join, bx, y, [q, erase = l.pin_erase] { OpenPad(q, erase); });
    }
    if (l.has_invite || l.join_pin.present) y += 80 + 14;
    // the players as gamercards, the player first
    if (!l.players.empty()) {
        const int per_row = std::max(1, static_cast<int>((cx1 - cx0) / 274));
        for (size_t i = 0; i < l.players.size(); ++i) {
            const float x = cx0 + 12 + (i % per_row) * 274, cy = y + 12 + (i / per_row) * 304;
            DrawCard(l.players[i], x, cy);
            const LobbyPlayer &pl = l.players[i];
            float ty = cy + 22 + 132 + 14 + 28 * kLine;
            if (pl.you) {
                DrawYouPill(l.you, x + 125, ty + 8);
                ty += 8 + 34;
            }
            if (!pl.relation.empty()) {
                const uint32_t col = pl.relation_tone == "good" ? p.good : pl.relation_tone == "accent" ? p.accent : p.text_muted;
                const auto lines = Lines(Weight::Regular, 21, pl.relation, 220);
                float ly = ty + 8;
                for (const auto &line : lines) {
                    Text(Weight::Regular, 21, x + 125 - TextW(Weight::Regular, 21, line) / 2, ly, col, line);
                    ly += 21 * kLine;
                }
            }
        }
        y += ((l.players.size() + per_row - 1) / per_row) * 304;
    }
    // the leader's private lobby: its name, who can join
    if (l.has_settings) {
        const float x0 = cx0 + 12, x1 = cx1 - 12;
        y += Section(l.settings_header, x0, y, x1);
        y += 26;
        Text(Weight::Regular, 30, x0 + 4, y, p.text, l.name_label);
        y += 30 * kLine + 10;
        ButtonSpec rename;
        rename.id = "lobby.rename";
        rename.kind = Kind::Secondary;
        rename.label = l.rename;
        rename.height = 80;
        rename.pad = 30;
        const std::string text = g_ui.edit_id == "lobby.name" ? g_ui.edit_text : g_ui.rename_text;
        rename.enabled = !text.empty() && text != l.name && !v.Busy("renameLobby");
        const float rw = ButtonWidth(rename);
        FieldSpec field;
        field.id = "lobby.name";
        field.text = g_ui.rename_text;
        field.h = 80;
        field.em = 28;
        Field(field, x0, y, x1 - rw - 14, [] {
            StartEdit("lobby.name", g_ui.rename_text, 32, false, [](const std::string &t, bool) { g_ui.rename_text = t; });
        });
        Button(rename, x1 - rw, y, [] { Act("renameLobby", Args({Str("name", g_ui.rename_text)})); });
        y += 80 + 18;
        RowSpec io;
        io.id = "lobby.invitedOnly";
        io.icon = "lock";
        io.label = l.io_label;
        io.caption = l.io_caption;
        io.kind = RowKind::Toggle;
        io.on = l.invited_only;
        io.enabled = !v.Busy("setInvitedOnly");
        const bool on = l.invited_only;
        y += Row(io, x0, y, x1, [on] { Act("setInvitedOnly", Args({std::string("\"on\":") + (on ? "false" : "true")})); });
    }
    // any lobby: Leave Lobby (asked first), after the players
    if (l.leave.present) {
        y += 24;
        ButtonSpec leave;
        leave.id = "lobby.leave";
        leave.kind = Kind::Danger;
        leave.icon = "exit";
        leave.label = l.leave.label;
        leave.height = 80;
        leave.pad = 30;
        leave.enabled = !v.Busy("leaveLobby");
        const Confirm q = l.leave;
        Button(leave, cx0 + 12, y, [q] { Ask(q.title, q.body, q.yes, q.no, [] { Act("leaveLobby"); g_ui.focus = "lobby.pending"; }); });
        y += 80 + 10;
    }
    // out of a lobby: only that, or "Load your game" until seated (lobbies are made and found in the game; owner, 2026-11-24)
    if (!l.note.empty()) {
        const float x0 = cx0 + 12, x1 = cx1 - 12;
        y += TextWrap(Weight::Regular, 25, x0, y, p.text_muted, l.note, x1 - x0, 36) + 6;
    }
    EndScroll(r, y + off - top + 40, dt);
}

// ---------------------------------------------------------------- Friends
// The Invite pill's look by its state (FriendsPanel's pill: Invite filled, Invited / Inviting… soft, In lobby good, the rest muted).
void PillColours(const std::string &state, uint32_t &bg, uint32_t &fg) {
    const OverlayPalette &p = g_p.pal;
    bg = p.surface_alt, fg = p.text_muted;
    if (state == "available") bg = p.accent, fg = p.on_accent;
    else if (state == "invited" || state == "sending") bg = p.accent_soft, fg = p.accent;
    else if (state == "inLobby") fg = p.good;
}

float DrawFriendRow(const FriendRow &row, float x0, float y, float x1) {
    const OverlayPalette &p = g_p.pal;
    const std::string id = "friend:" + row.name;
    const bool focused = Focused(id);
    const float h = 92;
    HoverFill(id, x0, y, x1, y + h, 12);
    if (focused) FocusRing(x0 - 4, y - 4, x1 + 4, y + h + 4, 16, p.focus_fill);
    Avatar(x0 + 16 + 36, y + 10 + 36, 72, row.initials, row.disc, row.presence);
    float right = x1 - 16;
    // the Invite pill (where the player can invite: an FM5 private lobby, an FH2 lobby of any kind)
    if (row.show_pill) {
        const float pw = TextW(Weight::Bold, 22, row.pill_text) + 36;
        uint32_t bg, fg;
        PillColours(row.pill_state, bg, fg);
        RectFill(right - pw, y + 24, right, y + 68, bg, 22);
        Text(Weight::Bold, 22, right - pw + 18, y + 46 - 22 * kLine / 2, fg, row.pill_text);
        right -= pw;
    }
    // what X does (Join / Ask to join)
    if (row.has_join) {
        const float gw = 42 * 0.72f;
        const float jw = 8 + gw + 8 + TextW(Weight::SemiBold, 22, row.join_label) + 16;
        right -= 10;
        RectFill(right - jw, y + 24, right, y + 68, p.surface_alt, 22);
        Glyph('X', right - jw + 8, y + 46, 0.72f);
        Text(Weight::SemiBold, 22, right - jw + 8 + gw + 8, y + 46 - 22 * kLine / 2, p.text, row.join_label);
        right -= jw;
    }
    const float tx = x0 + 16 + 72 + 20, max = right - 12 - tx;
    const float block = 30 * kLine + 22 * kLine, ty = y + (h - block) / 2;
    TextFit(Weight::Regular, 30, tx, ty, p.text, row.name, max);
    const uint32_t sc = row.presence == "playing" ? p.accent : row.presence == "online" ? p.good : p.text_faint;
    TextFit(Weight::SemiBold, 22, tx, ty + 30 * kLine, sc, row.state, max);
    const std::string name = row.name;
    // A: their gamercard (the column)
    Stop &s = AddStop(id, x0, y, x1, y + h, kPane, [name] { OpenColumn(Column::Card, name, false); });
    // X and Y only where the launcher offers them (no button that would then fail; owner, 2026-11-24)
    if (row.has_join) s.on_x = [name] { Act("joinFriend", Args({Str("name", name)})); };
    if (row.can_invite) s.on_y = [name] { Act("invite", Args({Str("name", name)})); };
    return h + 4;
}

float DrawRequestRow(const OverlayView &v, const FriendRow &row, float x0, float y, float x1) {
    const OverlayPalette &p = g_p.pal;
    const float rx0 = x0 + 16, rx1 = x1 - 6, h = 72;
    y += 8;
    const float a = row.kind == "sent" ? 0.7f : 1;
    Avatar(rx0 + 36, y + 36, 72, row.initials, row.disc, "", a);
    // the buttons: Accept / Allow (Primary) and Decline, or Cancel (a request sent)
    // an invite to the player (pinned on top while valid): Accept only when it can be taken here, no decline (it lapses by itself)
    const bool invite = row.kind == "invite";
    const bool by_id = row.kind == "join" || invite;
    const std::string key = by_id ? row.id : row.name;
    const std::string accept_action = invite ? "acceptInvite" : row.kind == "join" ? "allowJoin" : "acceptFriend";
    const std::string decline_action = row.kind == "join" ? "declineJoin" : row.kind == "sent" ? "cancelRequest" : "declineFriend";
    const std::string arg = by_id ? Args({Str("id", row.id)}) : Args({Str("name", row.name)});
    float right = rx1;
    std::string accept_id;
    if (invite) {
        if (!row.accept.empty()) {
            ButtonSpec accept;
            accept.id = accept_id = "req.accept:invite:" + key;
            accept.kind = Kind::Primary;
            accept.label = row.accept;
            accept.height = 64;
            accept.pad = 24;
            accept.min_width = 0;
            accept.em = 24;
            accept.enabled = !v.Busy(accept_action + ":" + key);
            const float aw = ButtonWidth(accept);
            Button(accept, right - aw, y + 4, [accept_action, arg] { Act(accept_action, arg); });
            right -= aw;
        }
        const float tx = rx0 + 72 + 20, max = right - 12 - tx;
        const float block = 30 * kLine + 22 * kLine, ty = y + (h - block) / 2;
        TextFit(Weight::Regular, 30, tx, ty, p.text, row.name, max);
        TextFit(Weight::Regular, 22, tx, ty + 30 * kLine, p.text_muted, row.note, max);
        return 8 + h + 8;
    }
    ButtonSpec decline;
    decline.id = "req.decline:" + row.kind + ":" + key;
    decline.kind = Kind::Secondary;
    decline.label = row.decline;
    decline.height = 64;
    decline.pad = 24;
    decline.min_width = 0;
    decline.em = 24;
    decline.enabled = !v.Busy(decline_action + ":" + key);
    const float dw = ButtonWidth(decline);
    Button(decline, right - dw, y + 4, [decline_action, arg] { Act(decline_action, arg); });
    right -= dw;
    if (row.kind != "sent") {
        ButtonSpec accept;
        accept.id = accept_id = "req.accept:" + row.kind + ":" + key;
        accept.kind = Kind::Primary;
        accept.label = row.accept;
        accept.height = 64;
        accept.pad = 24;
        accept.min_width = 0;
        accept.em = 24;
        accept.enabled = !v.Busy(accept_action + ":" + key);
        const float aw = ButtonWidth(accept);
        right -= 10;
        Button(accept, right - aw, y + 4, [accept_action, arg] { Act(accept_action, arg); });
        right -= aw;
    }
    // X on the line declines (INVITES.md §4)
    for (Stop &s : g_ui.stops)
        if (s.id == decline.id || (!accept_id.empty() && s.id == accept_id)) s.on_x = [decline_action, arg] { Act(decline_action, arg); };
    const float tx = rx0 + 72 + 20, max = right - 12 - tx;
    const float block = 30 * kLine + 22 * kLine, ty = y + (h - block) / 2;
    TextFit(Weight::Regular, 30, tx, ty, p.text, row.name, max);
    TextFit(Weight::Regular, 22, tx, ty + 30 * kLine, p.text_muted, row.note, max);
    return 8 + h + 8;
}

void DrawFriends(const OverlayView &v, float dt) {
    const OverlayPalette &p = g_p.pal;
    const FriendsPane &f = v.friends;
    const float fx0 = 593.5f + 6, fx1 = g_p.W - 72 - 4, bottom = g_p.H - 112;
    if (f.locked) {
        const float cx = (fx0 + fx1) / 2, w = std::min(900.0f, fx1 - fx0 - 128);
        float y = 342 + (bottom - 342) / 2 - 120;
        Icon("friends", cx - 48, y, 96, p.text_muted, 1.6f);
        y += 96 + 24;
        const float tw = TextW(Weight::SemiBold, 34, f.locked_title);
        TextFit(Weight::SemiBold, 34, cx - std::min(tw, w) / 2, y, p.text, f.locked_title, w);
        y += 34 * kLine + 12;
        for (const auto &line : Lines(Weight::Regular, 25, f.locked_text, w)) {
            Text(Weight::Regular, 25, cx - TextW(Weight::Regular, 25, line) / 2, y, p.text_muted, line);
            y += 36;
        }
        return;
    }
    float list_top = 342;
    {
        // add a friend by gamertag, and the one message line
        const float x0 = fx0 + 56, x1 = fx1 - 56, y = 342 + 26;
        ButtonSpec add;
        add.id = "friends.add";
        add.kind = Kind::Primary;
        add.label = f.add_label;
        add.min_width = 140;
        add.pad = 26;
        add.enabled = f.signed_in && !v.Busy("addFriend");
        const float aw = ButtonWidth(add);
        FieldSpec field;
        field.id = "friends.field";
        field.text = g_ui.add_text;
        field.placeholder = f.add_placeholder;
        field.em = 27;
        field.pad_left = 72;
        field.pad_right = 22;
        field.enabled = f.signed_in;
        auto submit = [] {
            if (g_ui.add_text.empty()) return;
            Act("addFriend", Args({Str("name", g_ui.add_text)}));
            g_ui.add_text.clear();
        };
        Field(field, x0, y, x1 - aw - 14, [submit] {
            StartEdit("friends.field", g_ui.add_text, 15, true, [submit](const std::string &t, bool enter) {
                if (t != g_ui.add_text) g_ui.local_note.clear();
                g_ui.add_text = t;
                if (enter) submit();
            });
        });
        Icon("userPlus", x0 + 24, y + 44 - 17, 34, p.text_muted, 2, f.signed_in ? 1 : 0.45f);
        Button(add, x1 - aw, y, [submit] { submit(); });
        // the note: a refused add, the launcher's last outcome, loading, or what friends are
        const bool local = !g_ui.local_note.empty();
        const std::string &note = local ? g_ui.local_note : f.note;
        const uint32_t col = local || f.note_tone == "bad" ? p.bad : f.note_tone == "good" ? p.good : p.text_muted;
        const float nh = TextWrap(Weight::Regular, 23, x0 + 6, y + 88 + 14, col, note, x1 - x0 - 12, 36);
        list_top = y + 88 + 14 + std::max(62.0f, nh);
    }
    if (f.loading || !f.empty.empty()) {
        const float cy = list_top + (bottom - list_top - 60) / 2;
        if (f.loading) { // c:Spinner (56)
            const float t = static_cast<float>(GetTickCount64() % 900) / 900.0f * 6.2831853f;
            const float cx = (fx0 + fx1) / 2;
            g_p.dl->AddCircle(P(cx, cy), 25 * g_p.s, C(p.track), 48, 4 * 56 / 44.0f * g_p.s);
            g_p.dl->PathArcTo(P(cx, cy), 25 * g_p.s, t - 1.5708f, t, 16);
            g_p.dl->PathStroke(C(p.text_muted), 0, 4 * 56 / 44.0f * g_p.s);
        } else {
            const float w = fx1 - fx0 - 140;
            float y = cy - 18;
            for (const auto &line : Lines(Weight::Regular, 25, f.empty, w)) {
                Text(Weight::Regular, 25, (fx0 + fx1) / 2 - TextW(Weight::Regular, 25, line) / 2, y, p.text_muted, line);
                y += 36;
            }
        }
        return;
    }
    const float x0 = fx0 + 44, x1 = fx1 - 44;
    Region r = BeginScroll("friends", list_top, bottom, g_p.W - 72);
    const float off = ScrollOffset("friends");
    float y = list_top - off;
    for (const FriendSection &s : f.sections) {
        y += Section(s.title, x0 + 6, y, x1 - 6, 22) + 6;
        for (const FriendRow &row : s.rows) {
            if (row.kind == "friend") y += DrawFriendRow(row, x0, y, x1);
            else y += DrawRequestRow(v, row, x0, y, x1);
        }
    }
    EndScroll(r, y + off - list_top + 18, dt);
}

// ---------------------------------------------------------------- Connection, Settings: in the launcher for now
void DrawSoon(const OverlayView &v) {
    const OverlayPalette &p = g_p.pal;
    const float x0 = 593.5f + 62, x1 = g_p.W - 72 - 60, cx = (x0 + x1) / 2, w = std::min(900.0f, x1 - x0);
    float y = 342 + (g_p.H - 112 - 342) / 2 - 130;
    Icon("info", cx - 40, y, 80, p.text_muted, 1.6f);
    y += 80 + 24;
    const float tw = TextW(Weight::SemiBold, 34, v.text.soon);
    Text(Weight::SemiBold, 34, cx - tw / 2, y, p.text, v.text.soon);
    y += 34 * kLine + 12;
    for (const auto &line : Lines(Weight::Regular, 25, v.text.soon_body, w)) {
        Text(Weight::Regular, 25, cx - TextW(Weight::Regular, 25, line) / 2, y, p.text_muted, line);
        y += 36;
    }
}

// ---------------------------------------------------------------- the columns (owner, 2026-11-24)
// Half the screen wide, centred over the dimmed game; it slides up from below the screen until it reaches its top edge, and back
// down on B. Inside: the content, then the rule and the hint bar (the page's). Invite friend: the game's own Invite friends (the
// hook) and the Lobby pane's Invite Friends. A gamercard: the game's PLAYER DETAILS (the hook), a lobby card, a friend.
struct ColumnBox {
    float x0, x1, top; // its sides, where its top is now (stage units)
};

std::string Lower(const std::string &s) {
    std::string out = s;
    for (char &c : out)
        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
    return out;
}

bool SameName(const std::string &a, const std::string &b) { return Lower(a) == Lower(b); }

// A line centred on cx, cut with "…" to fit `max`.
void TextCentred(Weight w, float em, float cx, float y, uint32_t col, const std::string &t, float max, float a = 1) {
    TextFit(w, em, cx - std::min(max, TextW(w, em, t)) / 2, y, col, t, max, a);
}

// The first stop of a column in reading order, or a focus that waits (nothing to press there: your own card).
void FocusColumnFirst(const std::string &preferred = "") {
    if (!preferred.empty() && FindStop(preferred)) SetFocus(preferred, kPane);
    else if (const Stop *first = FirstPaneStop()) SetFocus(first->id, kPane);
    else g_ui.focus = "col.pending.none";
}

// One friend of the Invite column: the avatar, the gamertag, where they are (CR-S173's presence line); on the right their pill
// (Invited, Inviting…, In lobby, Can't join), or (X) Invite on the focused row that can be invited. Rows that cannot be invited
// (no lobby to invite into, can't join) are greyed; X and A invite only where the launcher offers it.
float DrawInviteRow(const OverlayView &v, const FriendRow &row, float x0, float y, float x1) {
    const OverlayPalette &p = g_p.pal;
    const std::string id = "col.inv:" + row.name, name = row.name;
    const bool focused = Focused(id);
    const bool invitable = row.can_invite && row.pill_state == "available" && !v.Busy("invite:" + name);
    const bool grey = !row.can_invite || row.pill_state == "cantJoin" || row.pill_state == "noLobby";
    const float a = grey ? 0.45f : 1, h = 92;
    HoverFill(id, x0, y, x1, y + h, 12);
    if (focused) FocusRing(x0 - 4, y - 4, x1 + 4, y + h + 4, 16, p.focus_fill);
    Avatar(x0 + 16 + 36, y + 10 + 36, 72, row.initials, row.disc, row.presence, a);
    float right = x1 - 16;
    if (focused && invitable) {
        // (X) Invite: the launcher's Invite pill with the button that does it
        const float gs = 0.72f, gw = 42 * gs;
        const float pw = 10 + gw + 10 + TextW(Weight::Bold, 22, row.pill_text) + 20;
        RectFill(right - pw, y + 24, right, y + 68, p.accent, 22);
        const uint32_t glyph = g_p.pal.glyph, on_glyph = g_p.pal.on_glyph;
        g_p.pal.glyph = p.on_accent, g_p.pal.on_glyph = p.accent; // the glyph in the pill's own colours
        Glyph('X', right - pw + 10, y + 46, gs);
        g_p.pal.glyph = glyph, g_p.pal.on_glyph = on_glyph;
        Text(Weight::Bold, 22, right - pw + 10 + gw + 10, y + 46 - 22 * kLine / 2, p.on_accent, row.pill_text);
        right -= pw;
    } else if (row.pill_state != "available" && !row.pill_text.empty() && row.can_invite) {
        const float pw = TextW(Weight::Bold, 22, row.pill_text) + 36;
        uint32_t bg, fg;
        PillColours(row.pill_state, bg, fg);
        RectFill(right - pw, y + 24, right, y + 68, bg, 22, a);
        Text(Weight::Bold, 22, right - pw + 18, y + 46 - 22 * kLine / 2, fg, row.pill_text, a);
        right -= pw;
    }
    const float tx = x0 + 16 + 72 + 20, max = right - 12 - tx;
    const float block = 30 * kLine + 22 * kLine, ty = y + (h - block) / 2;
    TextFit(Weight::Regular, 30, tx, ty, p.text, row.name, max, a);
    const uint32_t sc = row.presence == "playing" ? p.accent : row.presence == "online" ? p.good : p.text_faint;
    TextFit(Weight::SemiBold, 22, tx, ty + 30 * kLine, sc, row.state, max, a);
    std::function<void()> invite;
    if (invitable) invite = [name] { Act("invite", Args({Str("name", name)})); };
    Stop &s = AddStop(id, x0, y, x1, y + h, kPane, invite);
    s.on_x = invite;
    return h + 4;
}

void DrawInviteColumn(const OverlayView &v, const ColumnBox &c, float dt) {
    const OverlayPalette &p = g_p.pal;
    const FriendsPane &f = v.friends;
    const float x0 = c.x0 + 56, x1 = c.x1 - 56, bottom = c.top + g_p.H - 112;
    float y = c.top + 72;
    TextFit(Weight::SemiBold, 42, x0, y, p.text, f.invite_title, x1 - x0);
    y += 42 * kLine + 6;
    if (!f.invite_subtitle.empty() && !f.locked) y += TextWrap(Weight::Regular, 25, x0, y, f.invite_warns ? p.warn : p.text_muted, f.invite_subtitle, x1 - x0, 36);
    y += 26;
    // the search (a gamertag's characters only), filtering as it is typed
    const bool can_search = f.signed_in && !f.locked;
    FieldSpec field;
    field.id = "col.search";
    field.text = g_ui.search;
    field.placeholder = f.invite_search;
    field.em = 27;
    field.pad_left = 72;
    field.pad_right = 22;
    field.enabled = can_search;
    Field(field, x0, y, x1, [] { StartEdit("col.search", g_ui.search, 15, true, [](const std::string &t, bool) { g_ui.search = t; }); });
    Icon("search", x0 + 24, y + 44 - 17, 34, p.text_muted, 2, can_search ? 1 : 0.45f);
    y += 88 + 18;
    // the friends who are online (an offline friend cannot be invited: not listed), the launcher's order
    const std::string q = Lower(g_ui.edit_id == "col.search" ? g_ui.edit_text : g_ui.search);
    std::vector<const FriendRow *> rows;
    for (const FriendSection &s : f.sections) {
        if (s.key != "friends") continue;
        for (const FriendRow &row : s.rows)
            if (row.kind == "friend" && row.presence != "offline" && (q.empty() || Lower(row.name).find(q) != std::string::npos)) rows.push_back(&row);
    }
    std::string first, first_invitable;
    if (rows.empty()) {
        const std::string &say = f.locked ? f.locked_text : !q.empty() && !f.invite_no_match.empty() ? f.invite_no_match : f.invite_empty;
        float ly = y + 60;
        for (const auto &line : Lines(Weight::Regular, 25, say, x1 - x0)) {
            TextCentred(Weight::Regular, 25, (x0 + x1) / 2, ly, p.text_muted, line, x1 - x0);
            ly += 36;
        }
    } else {
        Region r = BeginScroll("column", y, bottom, c.x1 - 24, c.x0);
        const float off = ScrollOffset("column");
        float ry = y + 6 - off;
        for (const FriendRow *row : rows) {
            if (first.empty()) first = "col.inv:" + row->name;
            if (first_invitable.empty() && row->can_invite && row->pill_state == "available") first_invitable = "col.inv:" + row->name;
            ry += DrawInviteRow(v, *row, x0 - 8, ry, x1 + 8);
        }
        EndScroll(r, ry + off - y + 18, dt);
    }
    if (g_ui.focus == "col.pending.invite") FocusColumnFirst(!first_invitable.empty() ? first_invitable : !first.empty() ? first : "col.search");
    // the hints: B Back, X Invite on a row that can be invited; typing: Cancel, OK
    std::vector<std::pair<char, std::string>> hints;
    if (g_ui.modal.open) hints = {{'B', v.text.back}, {'A', v.text.ok}};
    else if (!g_ui.edit_id.empty()) hints = {{'B', v.text.cancel}, {'A', v.text.ok}};
    else {
        if (const Stop *s = FindStop(g_ui.focus); s && s->on_x && s->id.rfind("col.inv:", 0) == 0) hints.push_back({'X', v.text.invite});
        hints.push_back({'B', v.text.back});
    }
    DrawHintBar(c.x0 + 40, c.x1 - 40, c.x0 + 52, c.x1 - 44, hints, c.top);
}

// Report: the reason (Settings › Report Abuse's), then Send Report asked first.
void AskReport(const ReportTexts &r, const std::string &name) {
    Modal m;
    m.open = true;
    m.title = r.what;
    m.body = r.caption;
    m.back_focus = g_ui.focus;
    for (const auto &[code, label] : r.reasons) {
        m.actions.push_back({label, [r, name, code = code, label = label] {
                                 CloseModal();
                                 Ask(r.title, name + " \xC2\xB7 " + label, r.send, r.no,
                                     [name, code] { Act("report", Args({Str("name", name), Str("reason", code)})); });
                             }});
    }
    m.bottom = r.no;
    m.on_bottom = [] { CloseModal(); };
    g_ui.modal = std::move(m);
    g_ui.focus = "modal.bottom";
    g_ui.focus_at = GetTickCount64();
}

// The gamercard: the big avatar, the gamertag, what they are to the player; then what can be done (the launcher's friend card and
// lobby player pane): the friend action for their state, Join / Invite, Report, Remove Friend, Remove from Lobby.
void DrawCardColumn(const OverlayView &v, const ColumnBox &c, float dt) {
    const OverlayPalette &p = g_p.pal;
    const LobbyPane &l = v.lobby;
    const FriendsPane &f = v.friends;
    const LobbyPlayer *pl = nullptr;
    const FriendRow *fr = nullptr, *incoming = nullptr, *outgoing = nullptr;
    for (const LobbyPlayer &x : l.players)
        if (SameName(x.name, g_ui.card)) pl = &x;
    for (const FriendSection &s : f.sections)
        for (const FriendRow &x : s.rows) {
            if (!SameName(x.name, g_ui.card)) continue;
            if (x.kind == "friend") fr = &x;
            else if (x.kind == "request") incoming = &x;
            else if (x.kind == "sent") outgoing = &x;
        }
    const std::string name = pl ? pl->name : fr ? fr->name : incoming ? incoming->name : outgoing ? outgoing->name : g_ui.card;
    std::string initials = pl ? pl->initials : fr ? fr->initials : incoming ? incoming->initials : outgoing ? outgoing->initials : "";
    if (initials.empty() && !name.empty()) initials = std::string(1, static_cast<char>(name[0] >= 'a' && name[0] <= 'z' ? name[0] - 32 : name[0]));
    const uint32_t disc = pl ? pl->disc : fr ? fr->disc : incoming ? incoming->disc : outgoing ? outgoing->disc : 0xFF2F6BFF;
    const bool you = pl && pl->you;
    const float cx = (c.x0 + c.x1) / 2, x0 = c.x0 + 64, x1 = c.x1 - 64, bottom = c.top + g_p.H - 112;
    Region r = BeginScroll("column", c.top, bottom, c.x1 - 24, c.x0);
    const float off = ScrollOffset("column");
    float y = c.top + 84 - off;
    // the avatar (220), the gamertag, the line under it
    const float acy = y + 110;
    Avatar(cx, acy, 220, initials, disc, fr ? fr->presence : "");
    y += 220 + 26;
    TextCentred(Weight::SemiBold, 42, cx, y, p.text, name, x1 - x0);
    y += 42 * kLine + 4;
    std::string line;
    uint32_t line_col = p.text_muted;
    if (you) line = l.you, line_col = p.accent;
    else if (fr) line = fr->state, line_col = fr->presence == "playing" ? p.accent : fr->presence == "online" ? p.good : p.text_faint;
    else if (pl && !pl->relation.empty()) line = pl->relation, line_col = pl->relation_tone == "good" ? p.good : pl->relation_tone == "accent" ? p.accent : p.text_muted;
    else if (incoming) line = incoming->note;
    else if (outgoing) line = outgoing->note;
    if (!line.empty()) TextCentred(Weight::Regular, 25, cx, y, line_col, line, x1 - x0);
    y += 36 + 34;
    if (!you) {
        // the friend action for their state (the lobby player pane's and the friends panel's texts)
        RowSpec friend_row;
        friend_row.id = "col.card.friend";
        friend_row.icon = "userPlus";
        friend_row.kind = RowKind::Chevron;
        std::function<void()> befriend;
        if (fr) {
            friend_row.id.clear(); // a friend: Remove Friend, below
        } else if (incoming) {
            friend_row.label = f.card_accept_request;
            friend_row.enabled = !v.Busy("acceptFriend:" + name);
            befriend = [name] { Act("acceptFriend", Args({Str("name", name)})); };
        } else if (pl && pl->can_friend) {
            friend_row.label = pl->friend_label.empty() ? f.card_add : pl->friend_label;
            friend_row.enabled = !v.Busy("befriend:" + name);
            befriend = [name] { Act("befriend", Args({Str("name", name)})); };
        } else if (outgoing || (pl && pl->relation_tone.empty() && !pl->relation.empty())) {
            friend_row.label = f.card_sent; // asked already: nothing to press
            friend_row.icon = "check";
            friend_row.kind = RowKind::Plain;
            friend_row.enabled = false;
        } else if (pl && pl->relation_tone == "good") {
            friend_row.id.clear(); // a friend the list has not loaded yet
        } else {
            friend_row.label = f.card_add;
            friend_row.enabled = f.signed_in && !v.Busy("addFriend");
            befriend = [name] { Act("addFriend", Args({Str("name", name)})); };
        }
        if (!friend_row.id.empty()) y += Row(friend_row, x0, y, x1, befriend) + 8;
        // a friend: join them (where it works), invite them (where the player can)
        if (fr && fr->has_join) {
            RowSpec join;
            join.id = "col.card.join";
            join.icon = "play";
            join.label = fr->join_action == "join" ? f.card_join : f.card_ask_join;
            join.kind = RowKind::Chevron;
            join.enabled = !v.Busy("joinFriend:" + name);
            y += Row(join, x0, y, x1, [name] { Act("joinFriend", Args({Str("name", name)})); }) + 8;
        }
        if (fr && fr->can_invite && fr->pill_state == "available") {
            RowSpec invite;
            invite.id = "col.card.invite";
            invite.icon = "userPlus";
            invite.label = f.card_invite;
            invite.kind = RowKind::Chevron;
            invite.enabled = !v.Busy("invite:" + name);
            y += Row(invite, x0, y, x1, [name] { Act("invite", Args({Str("name", name)})); }) + 8;
        }
        // Report (asked first: the reason, then Send Report)
        if (v.report.present) {
            RowSpec report;
            report.id = "col.card.report";
            report.icon = "flag";
            report.label = v.report.label;
            report.caption = v.report.enabled ? v.report.caption : v.report.why;
            report.kind = RowKind::Chevron;
            report.enabled = v.report.enabled && !v.Busy("report");
            const ReportTexts texts = v.report;
            y += Row(report, x0, y, x1, [texts, name] { AskReport(texts, name); }) + 8;
        }
        // the destructive ones last, asked first: Remove Friend, Remove from Lobby (the leader)
        if (fr) {
            RowSpec remove;
            remove.id = "col.card.remove";
            remove.icon = "trash";
            remove.label = f.card_remove;
            remove.kind = RowKind::Chevron;
            remove.destructive = true;
            remove.enabled = !v.Busy("removeFriend:" + name);
            const std::string title = f.remove_title, body = fr->remove_body, yes = f.remove_yes, no = f.card_no;
            y += Row(remove, x0, y, x1, [=] { Ask(title, body, yes, no, [name] { Act("removeFriend", Args({Str("name", name)})); }); }) + 8;
        }
        if (pl && pl->can_kick) {
            RowSpec kick;
            kick.id = "col.card.kick";
            kick.icon = "block";
            kick.label = l.kick;
            kick.caption = l.kick_caption;
            kick.kind = RowKind::Chevron;
            kick.destructive = true;
            kick.enabled = !v.Busy("kick:" + name);
            const std::string title = pl->kick_title, body = pl->kick_body, yes = l.kick_yes, no = l.no;
            y += Row(kick, x0, y, x1, [=] {
                Ask(title, body, yes, no, [name] {
                    Act("kick", Args({Str("name", name)}));
                    CloseColumn(); // they are out of the lobby: back where the card was opened from
                });
            });
        }
    }
    EndScroll(r, y + off - c.top + 40, dt);
    if (g_ui.focus == "col.pending.card") FocusColumnFirst();
    std::vector<std::pair<char, std::string>> hints;
    if (g_ui.modal.open) hints = {{'B', v.text.back}, {'A', v.text.ok}};
    else {
        hints.push_back({'B', v.text.back});
        if (FindStop(g_ui.focus)) hints.push_back({'A', v.text.select});
    }
    DrawHintBar(c.x0 + 40, c.x1 - 40, c.x0 + 52, c.x1 - 44, hints, c.top);
}

// How far the column is in (0 below the screen .. 1 at its top edge); a column that finished sliding out is gone here (and the
// overlay closes with it when it was opened over the game).
float ColumnProgress(uint64_t now) {
    Ui &u = g_ui;
    if (u.column == Column::None) return 0;
    const float t = static_cast<float>(now - u.column_at);
    if (!u.column_closing) return EaseOut(std::min(1.0f, t / kColumnIn));
    if (t < kColumnOut) return 1 - EaseIn(t / kColumnOut);
    const bool alone = u.column_alone;
    u.column = Column::None;
    u.column_closing = false;
    u.card.clear();
    if (alone) CloseOverlay();
    else SendShow();
    return 0;
}

void DrawColumn(const OverlayView &v, float k, float dt) {
    Ui &u = g_ui;
    const OverlayPalette &p = g_p.pal;
    RectFill(0, 0, g_p.W, g_p.H, p.dim, 0, k); // the game, dimmed
    const float w = g_p.W * 0.5f;
    ColumnBox c{(g_p.W - w) / 2, (g_p.W + w) / 2, (1 - k) * g_p.H};
    u.column_top = c.top;
    u.column_x0 = c.x0, u.column_x1 = c.x1;
    for (int i = 1; i <= 6; ++i) RectFill(c.x0 - 3.0f * i, c.top, c.x1 + 3.0f * i, c.top + g_p.H, 0xFF000000, 0, 0.03f); // its shadow
    RectFill(c.x0, c.top, c.x1, c.top + g_p.H, p.background);
    const size_t first = u.stops.size(), first_hint = u.hints.size(), first_region = u.regions.size();
    if (u.column == Column::Invite) DrawInviteColumn(v, c, dt);
    else DrawCardColumn(v, c, dt);
    if (u.column_closing) { // sliding away: nothing in it to press or scroll
        u.stops.erase(u.stops.begin() + static_cast<std::ptrdiff_t>(first), u.stops.end());
        u.hints.erase(u.hints.begin() + static_cast<std::ptrdiff_t>(first_hint), u.hints.end());
        u.regions.erase(u.regions.begin() + static_cast<std::ptrdiff_t>(first_region), u.regions.end());
    }
}

// ---------------------------------------------------------------- the modal (c:ModalHost)
constexpr float kPadTop = 26, kPadBox = 92, kPadKey = 84, kPadGap = 12, kPadW = 200;

// The number pad under the modal's text: the six digits, 1 to 9, and erase, 0, Join. X erases from any of them.
void DrawPad(const Modal &m, float y) {
    const OverlayPalette &p = g_p.pal;
    const size_t first = g_ui.stops.size();
    y += kPadTop;
    const float bw = 76, gap = 12, split = 18; // the digits in two groups of three, as the PIN is shown
    float x = (g_p.W - (kPinDigits * bw + (kPinDigits - 1) * gap + split)) / 2;
    for (size_t i = 0; i < kPinDigits; ++i) {
        RectFill(x, y, x + bw, y + kPadBox, p.surface, 12);
        const bool next = i == m.pin.size();
        RectLine(x, y, x + bw, y + kPadBox, next ? p.accent : p.outline, 12, next ? 4.0f : 2.5f);
        if (i < m.pin.size()) {
            const std::string digit(1, m.pin[i]);
            Text(Weight::ExtraBold, 48, x + (bw - TextW(Weight::ExtraBold, 48, digit)) / 2, y + (kPadBox - 48 * kLine) / 2, p.text, digit);
        }
        x += bw + gap + (i == 2 ? split : 0);
    }
    y += kPadBox + kPadTop;
    const float left = (g_p.W - (3 * kPadW + 2 * kPadGap)) / 2;
    for (int i = 0; i < 12; ++i) {
        ButtonSpec b;
        b.width = kPadW;
        b.height = kPadKey;
        b.area = kModal;
        b.kind = Kind::Secondary;
        b.em = 38;
        std::function<void()> press;
        if (i == 9) {
            b.id = "pad.erase";
            b.label = m.pad_erase;
            b.em = 26;
            press = [] { PadErase(); };
        } else if (i == 11) {
            b.id = "pad.join";
            b.label = m.pad_yes;
            b.em = 30;
            b.kind = Kind::Primary;
            b.enabled = m.pin.size() == kPinDigits;
            press = [] { PadJoin(); };
        } else {
            const char digit = i == 10 ? '0' : static_cast<char>('1' + i);
            b.label = std::string(1, digit);
            b.id = "pad.key:" + b.label;
            press = [digit] { PadDigit(digit); };
        }
        Button(b, left + (i % 3) * (kPadW + kPadGap), y + (i / 3) * (kPadKey + kPadGap), press);
    }
    for (size_t i = first; i < g_ui.stops.size(); ++i) g_ui.stops[i].on_x = [] { PadErase(); };
}

void DrawModal() {
    const OverlayPalette &p = g_p.pal;
    Modal &m = g_ui.modal;
    RectFill(0, 0, g_p.W, g_p.H, p.dim);
    const float w = 1080, x0 = (g_p.W - w) / 2, x1 = x0 + w;
    const float inner = w - 224;
    const auto title = Lines(Weight::Regular, 34, m.title, inner);
    const auto body = Lines(Weight::Regular, 27, m.body, inner - 20);
    const float head = m.pad ? 48.0f : 88.0f; // the pad is tall: less air above its title
    float h = head + title.size() * 34 * kLine;
    if (!m.body.empty()) h += 12 + body.size() * 40;
    if (!m.actions.empty()) h += 40 + m.actions.size() * (88 + 16);
    if (m.pad) h += kPadTop + kPadBox + kPadTop + 4 * kPadKey + 3 * kPadGap;
    h += m.pad ? 40 : 56;
    const float bottom_h = m.bottom.empty() ? 0.0f : 112.0f;
    const float y0 = (g_p.H - h - bottom_h) / 2;
    RectFill(x0, y0, x1, y0 + h + bottom_h, p.modal, 14);
    g_ui.modal_x0 = x0, g_ui.modal_y0 = y0, g_ui.modal_x1 = x1, g_ui.modal_y1 = y0 + h + bottom_h; // a tap beside it dismisses it
    float y = y0 + head;
    for (const auto &line : title) {
        Text(Weight::Regular, 34, x0 + 112, y, p.text, line);
        y += 34 * kLine;
    }
    if (!m.body.empty()) {
        y += 12;
        for (const auto &line : body) {
            Text(Weight::Regular, 27, x0 + 112, y, p.text_muted, line);
            y += 40;
        }
    }
    if (m.pad) DrawPad(m, y);
    if (!m.actions.empty()) {
        y += 40;
        for (size_t i = 0; i < m.actions.size(); ++i) {
            ButtonSpec b;
            b.id = "modal.action:" + std::to_string(i);
            b.label = m.actions[i].first;
            b.width = 630;
            b.area = kModal;
            auto run = m.actions[i].second;
            Button(b, (g_p.W - 630) / 2, y + 8, run);
            y += 88 + 16;
        }
    }
    if (!m.bottom.empty()) {
        ButtonSpec b;
        b.id = "modal.bottom";
        b.kind = Kind::Bottom;
        b.label = m.bottom;
        b.width = w;
        b.height = 112;
        b.em = 34;
        b.weight = Weight::Regular;
        b.area = kModal;
        auto run = m.on_bottom;
        Button(b, x0, y0 + h, [run] { if (run) run(); else CloseModal(); });
    }
}

// ---------------------------------------------------------------- one frame
void OnOpened() {
    Ui &u = g_ui;
    u.entry = "game"; // a console's guide: the Game pane, Back to Game focused, whatever was open put away
    u.focus = "game.back";
    u.focus_at = GetTickCount64();
    u.column = Column::None; // a column the game asks for is opened after this (fi_overlay_v4_open)
    u.column_closing = false;
    u.card.clear();
    u.search.clear();
    u.modal = Modal{};
    u.edit_id.clear();
    u.edit_commit = nullptr;
    g_typing = false;
    u.scroll.clear();
    u.remembered.clear();
    u.stops.clear();
    u.local_note.clear();
    u.mouse_known = u.pressed = u.dragged = false; // where the mouse is: input.cpp tells it as the page opens
    u.hover.clear();
    u.hover_hint = 0;
    u.scrolled_at = 0;
    u.hints.clear();
    u.regions.clear();
    std::lock_guard<std::mutex> lock(g_ilock);
    // the press that opened it is not a press in the page (the mouse's place is kept)
    g_inputs.erase(std::remove_if(g_inputs.begin(), g_inputs.end(), [](const Input &in) { return in.kind != Input::PointerIn || in.pointer != Pointer::Move; }),
                   g_inputs.end());
}

// The cursor (the page draws its own: the game hides the system's), the arrow of a 32-pixel cursor at 1080, over everything.
void DrawCursor(float x, float y) {
    static const ImVec2 kArrow[] = {{0, 0}, {0, 25}, {6, 19.5f}, {10.5f, 29}, {14.5f, 27.2f}, {10.2f, 18}, {18, 18}};
    ImVec2 pts[std::size(kArrow)];
    for (size_t i = 0; i < std::size(kArrow); ++i) pts[i] = P(x + kArrow[i].x * 1.1f, y + kArrow[i].y * 1.1f);
    ImDrawList *dl = ImGui::GetForegroundDrawList();
    dl->AddConcavePolyFilled(pts, static_cast<int>(std::size(pts)), C(0xFFFFFFFF));
    dl->AddPolyline(pts, static_cast<int>(std::size(pts)), C(0xFF000000), ImDrawFlags_Closed, 1.6f * g_p.s);
}

void OnClosed() {
    g_ui.modal = Modal{};
    g_ui.column = Column::None;
    g_ui.column_closing = false;
    EndEdit(true, false);
    g_typing = false;
}


} // namespace

// ================================================================ what dx12.cpp and input.cpp call (overlay.h)

bool SidebarOpen() { return g_open.load(); }

void ToggleSidebar() {
    if (g_open.load()) {
        g_open = false;
        return;
    }
    if (InPassthrough() || !GameDrawn()) return;
    if (!g_available.load() || !View()) {
        Log("4.0 overlay: the shortcut, but the launcher does not answer its overlay page (yet): the game keeps the pad");
        return;
    }
    g_open = true;
}

void CloseSidebar() { g_open = false; }

void Navigate(Nav nav) {
    const bool key = t_from_key;
    t_from_key = false;
    if (g_open.load() && nav != Nav::None) Push({Input::NavIn, static_cast<int>(nav), key});
}

void PointerInput(Pointer kind, float x, float y, int value) {
    if (!g_open.load()) return;
    Input in{Input::PointerIn, value, false};
    in.pointer = kind;
    in.x = x, in.y = y;
    std::lock_guard<std::mutex> lock(g_ilock);
    // a run of moves is the last of them (a fast mouse sends hundreds a second)
    if (kind == Pointer::Move && !g_inputs.empty() && g_inputs.back().kind == Input::PointerIn && g_inputs.back().pointer == Pointer::Move) {
        g_inputs.back() = in;
        return;
    }
    if (g_inputs.size() < 64) g_inputs.push_back(in);
}

bool FriendsTyping() { return g_open.load() && g_typing.load(); }

void FriendsChar(char16_t c) {
    if (g_open.load() && g_typing.load() && (c < 0xD800 || c > 0xDFFF)) Push({Input::CharIn, static_cast<int>(c), true});
}

bool FriendsKeyDown(unsigned vk) {
    if (!g_open.load()) return false;
    if (g_typing.load()) {
        Push({Input::KeyIn, static_cast<int>(vk), true});
        return true; // the field has the keyboard
    }
    if (vk == 'F') { Push({Input::NavIn, static_cast<int>(Nav::Y), true}); return true; } // the launcher's keys for Y and X
    if (vk == 'X') { Push({Input::NavIn, static_cast<int>(Nav::X), true}); return true; }
    t_from_key = true; // input.cpp turns the arrows, Enter and Esc into Navigate next
    return false;
}

namespace v4 {

bool WantGameCopy() { return g_open.load() || g_ui.was_open; }

void SetGameTexture(uint64_t texture, unsigned width, unsigned height) {
    g_game_texture = texture;
    g_game_w = width;
    g_game_h = height;
}

void StartOverlay() {
    HANDLE view = CreateThread(nullptr, 0, ViewThread, nullptr, 0, nullptr);
    if (view) CloseHandle(view);
    HANDLE actions = CreateThread(nullptr, 0, ActionThread, nullptr, 0, nullptr);
    if (actions) CloseHandle(actions);
}

void DrawOverlay(float width, float height, float dt) {
    Ui &u = g_ui;
    const bool open = g_open.load();
    const uint64_t now = GetTickCount64();
    auto view = View();
    if (open && !view) { // the launcher went away: the pad goes back to the game
        HoldPadUntilReleased();
        g_open = false;
        Log("4.0 overlay: closed: the launcher stopped answering");
        return;
    }
    if (open != u.was_open) {
        u.was_open = open;
        u.changed_at = now;
        if (open) OnOpened();
        else OnClosed();
        if (!(open && g_column_pending.load())) SendShow(); // a column the game asked for says its own pane
        Log("4.0 overlay: %s", open ? "opened" : "closed");
    }
    // a column the game asked for (fi_overlay_v4_open): over the page, or alone over the game when that opened the overlay
    if (g_column_pending.exchange(false) && open) {
        ColumnRequest request;
        {
            std::lock_guard<std::mutex> lock(g_column_lock);
            request = g_column_request;
        }
        OpenColumn(request.column, request.card, request.opened);
    }
    const float t = static_cast<float>(now - u.changed_at);
    const float alpha = open ? std::min(1.0f, t / 160.0f) : 1 - std::min(1.0f, t / 140.0f);
    if (!view || alpha <= 0) {
        if (!open) {
            std::lock_guard<std::mutex> lock(g_ilock);
            g_inputs.clear();
        }
        return;
    }
    const OverlayView &v = *view;
    // a refused add (the launcher's answer): the note line says why
    {
        std::lock_guard<std::mutex> lock(g_jlock);
        if (g_refusal_seq != u.refusal_seen) {
            u.refusal_seen = g_refusal_seq;
            u.local_note = g_refusal;
        }
    }
    // the stage: 1080 units high (a screen narrower than 1600 units scales by its width)
    const float s = std::min(height / 1080.0f, width / 1600.0f);
    g_p.dl = ImGui::GetBackgroundDrawList();
    g_p.s = s;
    g_p.W = width / s;
    g_p.H = height / s;
    g_p.alpha = EaseOut(alpha);
    g_p.pal = v.palette;
    if (open) ProcessInputs();
    if (u.edit_id.empty()) g_typing = open && u.modal.open && u.modal.pad; // the number pad takes the keyboard's digits while it is up
    u.ring_angle = static_cast<float>(now % 5000) / 5000.0f * 6.2831853f;
    if (!u.edit_id.empty() && !FindStop(u.edit_id)) EndEdit(true, false); // its field is gone
    // under the mouse (while it shows): Brush.Hover on that stop or hint this frame
    u.hover.clear();
    u.hover_hint = 0;
    if (open && u.mouse_known && u.hands != Hands::Gamepad && !(u.pressed && u.dragged)) {
        if (const Stop *hit = StopAt(u.mx, u.my)) u.hover = hit->id;
        else if (!u.modal.open) u.hover_hint = HintAt(u.mx, u.my);
    }
    u.hints.clear();
    u.regions.clear();
    u.stops.clear();
    // a column: the page fades out as it slides in (and back as it slides out); alone over the game there is no page
    const float column_k = ColumnProgress(now);
    const bool column = u.column != Column::None;
    const float page_alpha = g_p.alpha;
    if (!column || !u.column_alone) {
        if (column) g_p.alpha = page_alpha * (1 - column_k);
        // the page: the background, the header, the entries, the pane, the hint bar
        RectFill(0, 0, g_p.W, g_p.H, v.palette.background);
        DrawHeader(v);
        // the entry shown may have gone (a lobby that ended): back to Game
        if (std::none_of(v.entries.begin(), v.entries.end(), [&](const OverlayEntry &e) { return e.key == u.entry; })) {
            u.entry = "game";
            u.focus = "list:game";
            SendShow();
        }
        DrawList(v);
        const OverlayEntry *entry = nullptr;
        for (const OverlayEntry &e : v.entries)
            if (e.key == u.entry) entry = &e;
        if (u.entry == "game") {
            DrawGame(v);
        } else if (entry && !entry->soon && u.entry == "lobby") {
            DrawPaneTitle(v.lobby.title, v.lobby.subtitle, v.palette.text_muted, v);
            DrawLobby(v, dt);
        } else if (entry && !entry->soon && u.entry == "friends") {
            DrawPaneTitle(v.friends.title, v.friends.subtitle, v.palette.text_muted, v);
            DrawFriends(v, dt);
        } else if (entry) {
            DrawPaneTitle(entry->title, "", v.palette.text_muted, v);
            DrawSoon(v);
        }
        // the focus a pending action gave: the first stop of the pane once drawn (after made / joined / left / removed)
        if (u.focus == "lobby.pending") {
            if (const Stop *first = FirstPaneStop()) SetFocus(first->id, kPane);
            else FocusList();
        }
        DrawHints(v);
    }
    if (column) {
        g_p.alpha = page_alpha;
        if (ColumnUp()) { // the page under it takes nothing: the column's stops, hints and viewer only
            u.stops.clear();
            u.hints.clear();
            u.regions.clear();
        }
        DrawColumn(v, column_k, dt);
    }
    if (u.modal.open) {
        // the modal's stops only
        u.stops.erase(std::remove_if(u.stops.begin(), u.stops.end(), [](const Stop &st) { return st.area != kModal; }), u.stops.end());
        DrawModal();
    }
    // a focus that is no longer a stop (its line went): the nearest stop of the same place takes it
    if (!FindStop(u.focus) && u.focus.find("pending") == std::string::npos) {
        if (u.modal.open) u.focus = "modal.bottom";
        else if (ColumnUp()) FocusColumnFirst();
        else if (column) {} // alone and sliding away: nothing to focus
        else if (const Stop *first = FirstPaneStop(); first && u.focus.rfind("list:", 0) != 0) SetFocus(first->id, kPane);
        else FocusList();
    }
    // the cursor, as the launcher's: hidden while the pad is in use, shown for the keyboard and the mouse
    if (open && u.mouse_known && u.hands != Hands::Gamepad) DrawCursor(u.mx, u.my);
}

} // namespace v4

} // namespace fi

// The page's state, as JSON (the tests' and the hook's log): {"available","open","typing","viewSeq","viewPolls","viewStatus","entry",
// "focus","column" ("invite", "card" or ""),"closing","card","search","columnTop" (pixels; -1 without a column),"modal","editing",
// "input","hover","cursor","scroll":{},"stops":[{"id","x","y"}],"results":[{"action","status","message"}]}. Any thread.
extern "C" __declspec(dllexport) uint32_t fi_overlay_v4_state(char *out, uint32_t cap) {
    using namespace fi;
    if (!out || cap < 2) return 0;
    std::string text = "{\"available\":";
    text += g_available.load() ? "true" : "false";
    text += ",\"open\":";
    text += g_open.load() ? "true" : "false";
    text += ",\"typing\":";
    text += g_typing.load() ? "true" : "false";
    {
        std::lock_guard<std::mutex> lock(g_vlock);
        text += ",\"viewSeq\":" + std::to_string(g_view ? g_view->seq : 0) + ",\"viewPolls\":" + std::to_string(g_vpolls) +
                ",\"viewStatus\":" + std::to_string(g_vstatus);
    }
    // the render thread's (read without a lock: for the tests, which read between frames)
    text += ",\"entry\":\"" + v4::JsonText(g_ui.entry) + "\",\"focus\":\"" + v4::JsonText(g_ui.focus) + "\",\"column\":\"" +
            (g_ui.column == Column::Invite ? "invite" : g_ui.column == Column::Card ? "card" : "") + "\",\"closing\":" +
            (g_ui.column_closing ? "true" : "false") + ",\"card\":\"" + v4::JsonText(g_ui.card) + "\",\"search\":\"" +
            v4::JsonText(g_ui.edit_id == "col.search" ? g_ui.edit_text : g_ui.search) + "\",\"columnTop\":" +
            std::to_string(g_ui.column == Column::None ? -1 : static_cast<int>(std::lround(g_ui.column_top * g_p.s))) + ",\"modal\":\"" +
            v4::JsonText(g_ui.modal.open ? g_ui.modal.title : "") + "\",\"padDigits\":\"" +
            std::to_string(g_ui.modal.open && g_ui.modal.pad ? static_cast<int>(g_ui.modal.pin.size()) : -1) + "\",\"editing\":\"" + v4::JsonText(g_ui.edit_id) + "\"";
    // the mouse: what is in the player's hands, what is under the cursor (and whether it is drawn), the viewers' offsets, and where
    // each stop and hint of the last frame is (its visible centre, in back-buffer pixels)
    text += std::string(",\"input\":\"") + (g_ui.hands == Hands::Mouse ? "mouse" : g_ui.hands == Hands::Keyboard ? "keyboard" : "gamepad") +
            "\",\"hover\":\"" + v4::JsonText(g_ui.hover_hint ? std::string("hint:") + g_ui.hover_hint : g_ui.hover) + "\",\"cursor\":" +
            (g_open.load() && g_ui.mouse_known && g_ui.hands != Hands::Gamepad ? "true" : "false") + ",\"scroll\":{";
    {
        bool first = true;
        for (const auto &[key, sc] : g_ui.scroll) {
            text += (first ? "\"" : ",\"") + v4::JsonText(key) + "\":" + std::to_string(static_cast<int>(std::lround(sc.offset)));
            first = false;
        }
    }
    text += "},\"stops\":[";
    {
        char buf[64];
        bool first = true;
        auto add = [&](const std::string &id, float x0, float y0, float x1, float y1) {
            if (y1 <= y0) return; // scrolled out of sight
            snprintf(buf, sizeof(buf), "\",\"x\":%d,\"y\":%d}", static_cast<int>((x0 + x1) / 2 * g_p.s), static_cast<int>((y0 + y1) / 2 * g_p.s));
            text += (first ? "{\"id\":\"" : ",{\"id\":\"") + v4::JsonText(id) + buf;
            first = false;
        };
        for (const Stop &s : g_ui.stops) add(s.id, s.x0, std::max(s.y0, s.vy0), s.x1, std::min(s.y1, s.vy1));
        for (const HintBox &h : g_ui.hints) add(std::string("hint:") + h.button, h.x0, h.y0, h.x1, h.y1);
    }
    text += "]";
    {
        std::lock_guard<std::mutex> lock(g_jlock);
        text += ",\"results\":[";
        for (size_t i = 0; i < g_results.size(); ++i) {
            if (i) text += ",";
            text += "{\"action\":\"" + v4::JsonText(g_results[i].action) + "\",\"status\":" + std::to_string(g_results[i].status) +
                    ",\"message\":\"" + v4::JsonText(g_results[i].message) + "\"}";
        }
        text += "]";
    }
    text += "}";
    const size_t n = text.size() < cap - 1 ? text.size() : cap - 1;
    memcpy(out, text.data(), n);
    out[n] = 0;
    return static_cast<uint32_t>(n);
}

// The game's own Invite friends and PLAYER DETAILS (the 4.0 hook: launch.c, gamer_card.c; include/fi_overlay_v4.h): the Invite column,
// or the gamercard column of the player named by `gamertag` or by `xuid` (decimal; one the launcher's view gives a lobby player or,
// failing that, a friend: CR-S176).
// 1: it opens (alone over the game when the overlay was closed, over the page when it was open); 0: it cannot now (the launcher does
// not answer its overlay page, the game's frame is not drawn yet, a XUID the view does not know, your own card): the hook then does
// what it did before. Returns at once, any thread; the render thread opens it at its next frame.
extern "C" __declspec(dllexport) int32_t fi_overlay_v4_open(uint32_t kind, const char *xuid, const char *gamertag) {
    using namespace fi;
    if (InPassthrough() || !GameDrawn() || !g_available.load()) return 0;
    const auto view = View();
    if (!view) return 0;
    ColumnRequest request;
    if (kind == FI_OVERLAY_V4_INVITE) {
        request.column = Column::Invite;
    } else if (kind == FI_OVERLAY_V4_GAMERCARD) {
        // the hook's own view (Infinity Launcher's start) has no Friends pane and nothing for a gamercard: the game shows its own
        if (!HasEntry("friends")) return 0;
        std::string name;
        size_t n = 0;
        if (gamertag) {
            while (n <= 32 && gamertag[n]) {
                const unsigned char c = static_cast<unsigned char>(gamertag[n]);
                if (c <= 0x20 || c >= 0x7f) return 0; // a gamertag is printable ASCII
                ++n;
            }
            if (n > 32) return 0;
            name.assign(gamertag, n);
        }
        const bool by_xuid = name.empty() && xuid && *xuid;
        const LobbyPlayer *found = nullptr;
        for (const LobbyPlayer &pl : view->lobby.players)
            if ((!name.empty() && SameName(pl.name, name)) || (by_xuid && !pl.xuid.empty() && pl.xuid == xuid)) found = &pl;
        if (found && found->you) return 0; // your own card: nothing to do to yourself here
        if (found) name = found->name;
        if (name.empty() && by_xuid) // not in the lobby: a friend, by their XUID for the game being played (CR-S176)
            for (const FriendSection &s : view->friends.sections)
                for (const FriendRow &r : s.rows)
                    if (name.empty() && r.kind == "friend" && !r.xuid.empty() && r.xuid == xuid) name = r.name;
        if (name.empty()) {
            Log("4.0 overlay: the game's PLAYER DETAILS names a player the launcher's view does not know: the game shows its own card");
            return 0;
        }
        request.column = Column::Card;
        request.card = name;
    } else {
        return 0;
    }
    request.opened = !g_open.load();
    {
        std::lock_guard<std::mutex> lock(g_column_lock);
        g_column_request = request;
    }
    g_column_pending = true;
    g_open = true;
    Log("4.0 overlay: the game's %s: the %s column opens%s", kind == FI_OVERLAY_V4_INVITE ? "Invite friends" : "PLAYER DETAILS",
        kind == FI_OVERLAY_V4_INVITE ? "Invite" : "gamercard", request.opened ? " over the game" : " over the page");
    return 1;
}

// The game's own PLAYER ACTIONS popup (the FH2 hook's player_actions.c; include/fi_overlay.h, player_actions_v4.h): the friend item to
// offer a player named by XUID, from the launcher's view; FI_PLAYER_UNKNOWN while no launcher answers it. Any thread, at once.
extern "C" __declspec(dllexport) uint32_t fi_overlay_player_state(uint64_t xuid) {
    using namespace fi;
    if (InPassthrough() || !g_available.load()) return FI_PLAYER_UNKNOWN;
    const auto view = View();
    if (!view) return FI_PLAYER_UNKNOWN;
    // a view that offers no player action at all (the hook's own: no Friends pane, no Report) adds no item to the game's popup,
    // so the game never waits on an action nobody answers
    if (!HasEntry("friends") && !view->report.present) return FI_PLAYER_OWN;
    return v4::SeePlayer(*view, xuid).state;
}

// One of its items: the launcher's own overlay action for it (the gamercard column's), sent by the action thread. Its id, or 0 when it
// cannot go (no launcher, a player the view does not know, a reason the launcher does not offer). Any thread, at once.
extern "C" __declspec(dllexport) uint32_t fi_overlay_player_action(uint64_t xuid, uint32_t kind, uint32_t reason) {
    using namespace fi;
    if (InPassthrough() || !g_available.load()) return 0;
    const auto view = View();
    v4::PlayerAction act;
    if (!view || !v4::PlayerActionFor(*view, xuid, kind, reason, act)) return 0;
    uint32_t id;
    {
        std::lock_guard<std::mutex> lock(g_jlock);
        id = g_player_actions.Begin(kind, GetTickCount64());
    }
    if (!id) return 0;
    Act(act.action, act.reason.empty() ? Args({Str("name", act.name)}) : Args({Str("name", act.name), Str("reason", act.reason)}), id);
    Log("4.0 overlay: the game's PLAYER ACTIONS: %s", act.action.c_str());
    return id;
}

// Its answer: 1 answered (FI_PLAYER_RESULT_NONE when the launcher took it: its notice toast says how it went), 0 still waiting, -1
// unknown. *state is FI_PLAYER_UNKNOWN: the launcher's view brings the new state a moment later, and the hook rebuilds the popup when
// fi_overlay_player_state changes. Any thread, at once.
extern "C" __declspec(dllexport) int32_t fi_overlay_player_result(uint32_t id, uint32_t *result, uint32_t *state) {
    using namespace fi;
    uint32_t r = FI_PLAYER_RESULT_NONE;
    int32_t got;
    {
        std::lock_guard<std::mutex> lock(g_jlock);
        got = g_player_actions.Take(id, GetTickCount64(), &r);
    }
    if (got != 1) return got;
    if (result) *result = r;
    if (state) *state = FI_PLAYER_UNKNOWN;
    return 1;
}

// The development host only (FI_OVERLAY_DEV, the tests): a navigation as input.cpp gives it (1 Up … 11 TabRight; 100 the shortcut).
extern "C" __declspec(dllexport) void fi_overlay_v4_dev_nav(int32_t nav, int32_t keyboard) {
    using namespace fi;
    if (!DevHost()) return;
    if (nav == 100) {
        ToggleSidebar();
        return;
    }
    if (g_open.load() && nav > 0 && nav <= static_cast<int32_t>(Nav::TabRight)) Push({Input::NavIn, nav, keyboard != 0});
}
