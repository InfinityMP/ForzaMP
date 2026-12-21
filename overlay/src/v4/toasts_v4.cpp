// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0 toasts: the ForzaMP launcher's toasts drawn in the game's
// own frame (the launcher's docs/contracts/LAUNCHER_API.md "In-game toasts", docs/DESIGN.md §10), on Windows and under Proton.
//
// - The launcher decides: which toasts, their order, their times, whether Y is the hold's. This file asks it
//   (GET /local/v1/toasts, a long poll on seq) once the game's first frame was drawn, and only draws what it answered.
// - The look is the launcher's ToastHost (Controls/ToastHost.xaml): the same card, sizes in its stage units (1080 high) scaled
//   to the back buffer, its colours (sent in the answer: the player's theme), Nunito (embedded, OFL), its line icons (the paths
//   of Themes/Icons.xaml, stroked), its timing (slide in 240 ms, fade out 220 ms; invites slide out in 300 ms). No sound.
// - The invite toasts' hold (INVITES.md §2) is measured here, on the game's own reading of the pad (input.cpp's WGI hook, after
//   Steam Input) or F6 in the game's window: the ring fills in 1.2 s and drains in 0.4 s; full, POST
//   /local/v1/toasts/{id}/action accept. While an accept toast is up the launcher's suppress list keeps Y and F6 from the game
//   (input.cpp holds them back until released). The launcher's own reading of the pads also fills its ring (holdProgress): the
//   ring shows the larger.
// - Everything the 3.x UI (ui.cpp, the sidebar, the pipe) provides for dx12.cpp and input.cpp is answered here, inert:
//   the overlay page is overlay_v4.cpp's (the sidebar's entries: SidebarOpen, ToggleSidebar, Navigate, the typing).
#include "../overlay.h"
#include "../style.h"
#include "toast_model.h"
#include "toasts_v4.h"
#include "kit_v4.h"

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

#include "fi_overlay_v4.h"
#include "imgui.h"

namespace fi {

namespace {

// ---------------------------------------------------------------- the launcher's answer (any thread, under g_lock)
std::mutex g_lock;
v4::Answer g_answer;            // the last answer read
uint64_t g_answer_at = 0;       // GetTickCount64 when it arrived (expiresInMs counts from it)
bool g_have = false;            // an answer is held (cleared when the launcher stops answering)
uint64_t g_polls = 0;           // requests made
unsigned g_status = 0;          // the last request's HTTP status (0: no answer)
std::string g_drawn_state = "[]"; // what was drawn last ({"id","kind","title"} per card)

std::atomic<bool> g_drawing{false}; // the game's first frame was drawn: the overlay can show toasts
std::atomic<bool> g_takes_y{false}; // an accept toast is drawn and the launcher said suppress y: input.cpp holds Y and F6 back
std::atomic<bool> g_hold_input{false}; // input.cpp: Y (WGI or XInput) or F6 is down
std::atomic<bool> g_dev_hold{false};   // the dev host's test: as if Y were held
std::atomic<bool> g_takes_x{false};    // the top invite's decline hold is drawn (suppress x): input.cpp holds X and F7 back
std::atomic<bool> g_decline_input{false}; // input.cpp: X (WGI or XInput) or F7 is down
std::atomic<bool> g_dev_decline{false};   // the dev host's test: as if X were held

using v4::Col;
using v4::EaseIn;
using v4::EaseOut;
using v4::Escape;
using v4::kLine;
using v4::Measure;
using v4::Px;
using v4::Request;
using v4::Trim;
using v4::Wrap;

struct ActionJob {
    std::string id, action;
};

DWORD WINAPI ActionThread(void *parameter) {
    auto *job = static_cast<ActionJob *>(parameter);
    std::string answer;
    const unsigned status =
        Request(L"POST", L"/local/v1/toasts/" + Escape(job->id) + L"/action", "{\"action\":\"" + job->action + "\"}", answer, 5000);
    Log("4.0 toasts: %s sent to the launcher (HTTP %u%s)", job->action.c_str(), status,
        status == 200 ? "" : status == 404 ? ": the toast had gone" : status == 409 ? ": refused" : "");
    delete job;
    return 0;
}

// An action on a toast, off the render thread (it must never wait in the game's Present).
void PostAction(const std::string &id, const char *action) {
    auto *job = new ActionJob{id, action};
    HANDLE thread = CreateThread(nullptr, 0, ActionThread, job, 0, nullptr);
    if (thread) CloseHandle(thread);
    else delete job;
}

DWORD WINAPI PollThread(void *) {
    // only once the overlay draws: a game whose swapchain the overlay cannot use leaves the toasts to the launcher's window
    while (!g_drawing.load() && !InPassthrough()) Sleep(250);
    uint64_t seq = 0;
    bool waiting = false; // the next request waits for a change of seq
    unsigned failures = 0, logged = 1;
    std::string body;
    while (!InPassthrough()) {
        wchar_t path[96];
        if (waiting) swprintf_s(path, L"/local/v1/toasts?wait=10&seq=%llu", static_cast<unsigned long long>(seq));
        else wcscpy_s(path, L"/local/v1/toasts");
        const unsigned status = Request(L"GET", path, std::string(), body, 30000);
        v4::Answer answer;
        const bool ok = status == 200 && v4::ParseAnswer(body.data(), body.size(), answer);
        {
            std::lock_guard<std::mutex> lock(g_lock);
            ++g_polls;
            g_status = status;
            if (ok) {
                seq = answer.seq;
                g_answer = std::move(answer);
                g_answer_at = GetTickCount64();
                g_have = true;
            } else if (++failures >= 3 && g_have) {
                g_have = false; // the launcher stopped answering: what it showed goes (the cards fade)
                g_answer = v4::Answer{};
            }
        }
        if (ok) {
            if (logged != 200) Log("4.0 toasts: the launcher answers GET /local/v1/toasts: its toasts are drawn in the game");
            logged = 200;
            failures = 0;
            waiting = true;
            Sleep(100); // never more than ten answers a second (a hold the launcher reads moves its ring in steps)
            continue;
        }
        waiting = false;
        if (status != logged) {
            logged = status;
            Log("4.0 toasts: %s (HTTP %u)", status == 404 ? "this launcher has no in-game toasts; its own window shows them"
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

// ---------------------------------------------------------------- the look (ToastHost.xaml, in stage units: 1080 high)
constexpr float kStackWidth = 640, kStackTop = 40, kStackRight = 48, kGap = 14;
constexpr float kRadius = 18, kRule = 1.5f, kRuleTop = 2.5f;

using v4::DrawIcon;

// ---------------------------------------------------------------- the cards on screen (render thread)
struct Card {
    v4::Toast toast;
    uint64_t expires_at = 0; // GetTickCount64
    uint64_t appeared = 0;
    uint64_t left = 0;       // 0: on screen; else when it started to go
    bool accepted = false;   // the hold here accepted it: it slides out without waiting for the launcher
};
std::vector<Card> g_cards;
uint64_t g_seen_seq = ~0ull;
uint64_t g_seen_at = 0;
v4::Words g_words;
v4::Palette g_palette;
v4::Hold g_hold;
v4::Hold g_decline; // the top invite's X (F7) hold: full, it is declined
bool g_suppress_y = false;
bool g_suppress_x = false;
float g_decline_progress = 0; // the render thread's, for the card

constexpr uint64_t kEnterMs = 240, kFadeInMs = 200, kToastOutMs = 220, kToastGoneMs = 260, kInviteOutMs = 300, kInviteGoneMs = 320;

uint64_t GoneAfter(const Card &c) { return c.toast.invite ? kInviteGoneMs : kToastGoneMs; }

// The launcher's list into the cards: new ones come in at their place, those it no longer lists go out.
void Sync(uint64_t now) {
    v4::Answer answer;
    uint64_t at = 0;
    bool have = false;
    {
        std::lock_guard<std::mutex> lock(g_lock);
        have = g_have;
        if (have && (g_answer.seq != g_seen_seq || g_answer_at != g_seen_at)) {
            answer = g_answer;
            at = g_answer_at;
        } else if (have) {
            return; // nothing new
        }
    }
    if (!have) {
        for (Card &c : g_cards)
            if (!c.left) c.left = now;
        g_seen_seq = ~0ull;
        g_suppress_y = false;
        g_suppress_x = false;
        return;
    }
    g_seen_seq = answer.seq;
    g_seen_at = at;
    g_words = answer.words;
    g_palette = answer.palette;
    g_suppress_y = answer.suppress_y;
    g_suppress_x = answer.suppress_x && !answer.words.to_decline.empty();
    std::vector<Card> next;
    for (const v4::Toast &t : answer.toasts) {
        auto it = std::find_if(g_cards.begin(), g_cards.end(), [&](const Card &c) { return c.toast.id == t.id; });
        if (it != g_cards.end() && it->left) continue; // going already (accepted here, or its time is over): it does not come back
        Card c = it != g_cards.end() ? *it : Card{};
        if (it == g_cards.end()) c.appeared = now;
        c.toast = t;
        c.expires_at = at + static_cast<uint64_t>(t.expires_in_ms);
        next.push_back(std::move(c));
    }
    // the cards it no longer lists go out where they were (the others close up once they are gone, as in the ToastHost)
    for (size_t i = 0; i < g_cards.size(); ++i) {
        Card c = g_cards[i];
        const bool listed = !c.left && std::any_of(answer.toasts.begin(), answer.toasts.end(), [&](const v4::Toast &x) { return x.id == c.toast.id; });
        if (listed) continue;
        if (!c.left) c.left = now;
        next.insert(next.begin() + static_cast<ptrdiff_t>(std::min(i, next.size())), std::move(c));
    }    // invites first, then the other toasts (ToastHost's two lists), each in the launcher's order; leaving ones where they were
    std::stable_partition(next.begin(), next.end(), [](const Card &c) { return c.toast.invite; });
    g_cards = std::move(next);
}

// ---------------------------------------------------------------- drawing one card

// The card's frame: its background, its outline (WPF's Border: the outline inside the outer edge, corner radius 18).
void Frame(ImDrawList *dl, ImVec2 a, ImVec2 b, float rule, uint32_t outline, float alpha, float s) {
    const float r = kRadius * s, w = rule * s;
    dl->AddRectFilled(ImVec2(a.x + w * 0.5f, a.y + w * 0.5f), ImVec2(b.x - w * 0.5f, b.y - w * 0.5f), Col(g_palette.toast, alpha), r - w * 0.5f);
    dl->AddRect(ImVec2(a.x + w * 0.5f, a.y + w * 0.5f), ImVec2(b.x - w * 0.5f, b.y - w * 0.5f), Col(outline, alpha), r - w * 0.5f, 0, w);
}

uint32_t KindColour(const std::string &kind) {
    return kind == "success" ? g_palette.good : kind == "warning" ? g_palette.warn : kind == "error" ? g_palette.bad : g_palette.accent;
}

// A toast (ToastHost's second list): the disc with the kind's icon, the title, the body. Its height in pixels.
float ToastCard(ImDrawList *dl, const Card &c, float x, float y, float alpha, float s, bool draw) {
    const v4::Toast &t = c.toast;
    const float rule = kRule;
    const float pad_x = 24, pad_y = 20, disc = 68, gap = 20;
    const float text_w = (kStackWidth - 2 * rule - 2 * pad_x - disc - gap) * s;
    const auto title = Wrap(v4::Toasts().bold, Px(28, s), t.title, text_w);
    const auto body = t.body.empty() ? std::vector<std::pair<const char *, const char *>>{} : Wrap(v4::Toasts().regular, Px(24, s), t.body, text_w);
    const float title_line = 28 * kLine, body_line = std::max(32.0f, 24 * kLine); // the body's LineHeight 32 (a line is never shorter than the font's)
    const float text_h = title.size() * title_line + (body.empty() ? 0 : 2 + body.size() * body_line);
    const float content = std::max(disc, text_h);
    const float h = (2 * rule + 2 * pad_y + content) * s;
    if (!draw) return h;
    const ImVec2 a(x, y), b(x + kStackWidth * s, y + h);
    Frame(dl, a, b, rule, t.kind == "error" ? g_palette.bad : g_palette.rule, alpha, s);
    const float left = x + (rule + pad_x) * s, top = y + (rule + pad_y) * s;
    const uint32_t tint = KindColour(t.kind);
    const bool update = t.kind == "update";
    const ImVec2 centre(left + disc * s / 2, top + disc * s / 2);
    dl->AddCircleFilled(centre, disc * s / 2, Col(tint, alpha * (update ? 1.0f : 0.13f)), 64);
    DrawIcon(dl, t.icon, ImVec2(centre.x - 19 * s, centre.y - 19 * s), 38 * s, Col(update ? g_palette.on_accent : tint, alpha));
    float ty = top + (content - text_h) / 2 * s;
    const float tx = left + (disc + gap) * s;
    for (const auto &line : title) {
        dl->AddText(v4::Toasts().bold, Px(28, s), ImVec2(tx, ty), Col(g_palette.text, alpha), line.first, line.second);
        ty += title_line * s;
    }
    if (!body.empty()) {
        ty += 2 * s;
        for (const auto &line : body) {
            dl->AddText(v4::Toasts().regular, Px(24, s), ImVec2(tx, ty + (body_line - 24 * kLine) / 2 * s), Col(g_palette.text_muted, alpha), line.first, line.second);
            ty += body_line * s;
        }
    }
    return h;
}

// The disc of an invite toast (c:Avatar 76: the launcher's colour and initials, the surface's ring).
void Disc(ImDrawList *dl, ImVec2 c, float r, const v4::Invite &inv, float alpha, float s) {
    dl->AddCircleFilled(c, r, Col(inv.disc, alpha), 64);
    dl->AddCircle(c, r - 1.5f * s, Col(g_palette.surface, alpha), 64, 3 * s);
    // the initials fill the middle 40 x 40 (a Viewbox), ExtraBold 30
    const float box = (2 * r - 36 * s);
    const ImVec2 size = v4::Toasts().extrabold->CalcTextSizeA(Px(30, s), FLT_MAX, 0, inv.initials.c_str());
    if (size.x <= 0 || size.y <= 0) return;
    const float k = std::min(box / size.x, box / size.y);
    dl->AddText(v4::Toasts().extrabold, Px(30, s) * k, ImVec2(c.x - size.x * k / 2, c.y - size.y * k / 2), Col(0xFFFFFFFF, alpha), inv.initials.c_str());
}

// The ring around the hold's glyph (c:HoldRing, thickness 5): the track, and the progress clockwise from the top.
void Ring(ImDrawList *dl, ImVec2 c, float side, float progress, float alpha, float s) {
    const float w = 5 * s, r = side / 2 - w / 2;
    dl->AddCircle(c, r, Col(g_palette.track, alpha), 64, w);
    if (progress <= 0) return;
    const float pi = 3.14159265f;
    if (progress >= 0.999f) {
        dl->AddCircle(c, r, Col(g_palette.accent, alpha), 64, w);
        return;
    }
    const float a0 = -pi / 2, a1 = a0 + progress * 2 * pi;
    dl->PathArcTo(c, r, a0, a1, std::max(8, static_cast<int>(64 * progress)));
    dl->PathStroke(Col(g_palette.accent, alpha), ImDrawFlags_None, w);
    dl->AddCircleFilled(ImVec2(c.x + r * std::cos(a0), c.y + r * std::sin(a0)), w / 2, Col(g_palette.accent, alpha), 12);
    dl->AddCircleFilled(ImVec2(c.x + r * std::cos(a1), c.y + r * std::sin(a1)), w / 2, Col(g_palette.accent, alpha), 12);
}

// An invite toast (ToastHost's first list). Its height in pixels.
float InviteCard(ImDrawList *dl, const Card &c, float x, float y, float alpha, float s, uint64_t now, float hold, bool draw) {
    const v4::Toast &t = c.toast;
    const v4::Invite &inv = t.inv;
    const bool top = inv.top && !c.left;
    const float rule = top ? kRuleTop : kRule;
    const float title_line = 28 * kLine, caption_line = 36; // Text.Caption's LineHeight 36
    const bool hold_row = top && !inv.notice, next_row = !inv.top && !c.left;
    const bool decline_row = hold_row && g_suppress_x;
    const float col1 = title_line + 2 + caption_line + (hold_row ? 12 + 60 : next_row ? 12 + caption_line : 0) +
                       (decline_row ? 6 + caption_line : 0);
    const float content = std::max(76.0f + 2, col1);
    const float h = (2 * rule + 20 + 22 + content) * s;
    if (!draw) return h;
    const ImVec2 a(x, y), b(x + kStackWidth * s, y + h);
    Frame(dl, a, b, rule, top ? g_palette.accent : g_palette.rule, alpha, s);
    const float left = x + (rule + 24) * s, top_y = y + (rule + 20) * s, right = b.x - (rule + 24) * s;
    Disc(dl, ImVec2(left + 38 * s, top_y + (2 + 38) * s), 38 * s, inv, alpha, s);
    // the time left (amber at 15 s or less) and the bar that drains with it
    const int64_t left_ms = static_cast<int64_t>(c.expires_at) - static_cast<int64_t>(now);
    const int seconds = left_ms <= 0 ? 0 : static_cast<int>((left_ms + 999) / 1000);
    const bool urgent = seconds <= 15;
    const std::string countdown = v4::FormatSeconds(g_words.seconds, seconds);
    const ImVec2 cw = Measure(v4::Toasts().bold, 25, s, countdown.c_str());
    dl->AddText(v4::Toasts().bold, Px(25, s), ImVec2(right - cw.x, top_y + 2 * s), Col(urgent ? g_palette.warn : g_palette.text_muted, alpha), countdown.c_str());
    const float tx = left + (76 + 20) * s, tw = right - 12 * s - cw.x - tx;
    const std::string title = Trim(v4::Toasts().bold, Px(28, s), t.title, tw);
    dl->AddText(v4::Toasts().bold, Px(28, s), ImVec2(tx, top_y), Col(g_palette.text, alpha), title.c_str());
    float ty = top_y + (title_line + 2) * s;
    const float caption_pad = 0; // WPF puts a caption at the top of its 36-unit line (measured against the launcher's shot)
    const std::string activity = Trim(v4::Toasts().regular, Px(24, s), inv.activity, tw);
    dl->AddText(v4::Toasts().regular, Px(24, s), ImVec2(tx, ty + caption_pad), Col(g_palette.text_muted, alpha), activity.c_str());
    ty += caption_line * s;
    if (hold_row) {
        ty += 12 * s;
        const float row = 60 * s, text_pad = (row - Px(25, s)) / 2;
        float hx = tx;
        dl->AddText(v4::Toasts().semibold, Px(25, s), ImVec2(hx, ty + text_pad), Col(g_palette.text, alpha), g_words.hold.c_str());
        hx += Measure(v4::Toasts().semibold, 25, s, g_words.hold.c_str()).x + 12 * s;
        const bool pad = PadPresent() || inv.pad_glyph;
        float ring = 60 * s;
        if (!pad) { // the F6 key cap (the ring around it: the cap's width + the ring's room on each side)
            const ImVec2 kw = Measure(v4::Toasts().extrabold, 22, s, kHoldKeyName);
            ring = std::max(42 * s, kw.x + 2 * 10 * s + 2 * 2.5f * s) + 2 * 9 * s;
        }
        const ImVec2 centre(hx + ring / 2, ty + row / 2);
        Ring(dl, centre, ring, hold, alpha, s);
        if (pad) { // c:HintGlyph Y: a disc in the glyph colour, the letter in the ink colour
            dl->AddCircleFilled(centre, 21 * s, Col(g_palette.glyph, alpha), 48);
            const ImVec2 yw = Measure(v4::Toasts().extrabold, 26, s, "Y");
            dl->AddText(v4::Toasts().extrabold, Px(26, s), ImVec2(centre.x - yw.x / 2, centre.y - yw.y / 2), Col(g_palette.on_glyph, alpha), "Y");
        } else {
            const ImVec2 kw = Measure(v4::Toasts().extrabold, 22, s, kHoldKeyName);
            const float cap_w = ring - 2 * 9 * s, cap_h = 42 * s, bw = 2.5f * s;
            const ImVec2 ka(centre.x - cap_w / 2 + bw / 2, centre.y - cap_h / 2 + bw / 2), kb(centre.x + cap_w / 2 - bw / 2, centre.y + cap_h / 2 - bw / 2);
            dl->AddRect(ka, kb, Col(g_palette.glyph, alpha), 9 * s - bw / 2, 0, bw);
            dl->AddText(v4::Toasts().extrabold, Px(22, s), ImVec2(centre.x - kw.x / 2, centre.y - kw.y / 2), Col(g_palette.glyph, alpha), kHoldKeyName);
        }
        hx += ring + 12 * s;
        dl->AddText(v4::Toasts().semibold, Px(25, s), ImVec2(hx, ty + text_pad), Col(g_palette.text, alpha), g_words.to_accept.c_str());
        if (decline_row) { // "Hold X to decline" (F7 without a pad), with its own small ring
            ty += row + 6 * s;
            const float small = 30 * s, w = 3.5f * s, r = small / 2 - w / 2;
            const ImVec2 dc(tx + small / 2, ty + caption_line * s / 2);
            dl->AddCircle(dc, r, Col(g_palette.track, alpha), 32, w);
            if (g_decline_progress > 0) {
                const float a0 = -3.14159265f / 2, a1 = a0 + g_decline_progress * 2 * 3.14159265f;
                dl->PathArcTo(dc, r, a0, a1, 32);
                dl->PathStroke(Col(g_palette.bad, alpha), ImDrawFlags_None, w);
            }
            const std::string line = g_words.hold + (pad ? " X " : " F7 ") + g_words.to_decline;
            dl->AddText(v4::Toasts().regular, Px(24, s), ImVec2(tx + small + 10 * s, ty + (caption_line * s - Px(24, s)) / 2),
                        Col(g_palette.text_muted, alpha), line.c_str());
        }
    } else if (next_row) {
        ty += 12 * s;
        dl->AddText(v4::Toasts().regular, Px(24, s), ImVec2(tx, ty + caption_pad), Col(g_palette.text_muted, alpha), g_words.next.c_str());
    }
    // the bar: 5 high, 20 in from the sides, 8 up from the bottom; the track at 60 %
    const float bx0 = x + (rule + 20) * s, bx1 = b.x - (rule + 20) * s, by1 = b.y - (rule + 8) * s, by0 = by1 - 5 * s;
    dl->AddRectFilled(ImVec2(bx0, by0), ImVec2(bx1, by1), Col(g_palette.track, alpha * 0.6f), 2.5f * s);
    float fraction = t.stay_ms > 0 ? static_cast<float>(left_ms) / static_cast<float>(t.stay_ms) : 0;
    fraction = fraction < 0 ? 0 : fraction > 1 ? 1 : fraction;
    if (fraction > 0) {
        const float fx = bx0 + (bx1 - bx0) * fraction;
        dl->AddRectFilled(ImVec2(bx0, by0), ImVec2(fx, by1), Col(urgent ? g_palette.warn : g_palette.accent, alpha), std::min(2.5f * s, (fx - bx0) / 2));
    }
    return h;
}

uint64_t g_last_frame = 0;

void DrawToasts(float width, float height, float dt) {
    if (!v4::Toasts().bold) return;
    const uint64_t now = GetTickCount64();
    Sync(now);
    // what goes by itself: a toast whose time is over fades, an invite whose answer window ran out slides out
    for (Card &c : g_cards)
        if (!c.left && now >= c.expires_at) c.left = now;
    g_cards.erase(std::remove_if(g_cards.begin(), g_cards.end(), [&](const Card &c) { return c.left && now - c.left >= GoneAfter(c); }), g_cards.end());

    // the hold: the top accept toast (the launcher says it takes Y), the game's Y or F6
    std::string top;
    float remote = 0;
    for (const Card &c : g_cards) {
        if (c.toast.invite && !c.left) {
            if (c.toast.inv.takes_y && !c.toast.inv.notice) {
                top = c.toast.id;
                remote = c.toast.inv.hold;
            }
            break;
        }
    }
    g_takes_y = !top.empty() && g_suppress_y;
    const bool held = g_hold_input.load() || g_dev_hold.load();
    if (g_hold.Update(top, held, dt)) {
        for (Card &c : g_cards)
            if (c.toast.id == top && !c.left) { c.left = now; c.accepted = true; }
        Log("4.0 toasts: an invite accepted by a hold in the game");
        PostAction(top, "accept");
        top.clear();
    }
    // the decline hold (the hook's own toasts): X or F7 held on the top invite
    g_takes_x = !top.empty() && g_suppress_x;
    const bool declining = g_decline_input.load() || g_dev_decline.load();
    if (g_decline.Update(g_suppress_x ? top : std::string(), declining, dt)) {
        for (Card &c : g_cards)
            if (c.toast.id == top && !c.left) c.left = now;
        Log("4.0 toasts: an invite declined by a hold in the game");
        PostAction(top, "decline");
        top.clear();
    }
    g_decline_progress = g_decline.progress;
    const float ring = std::max(g_hold.progress, remote);

    ImDrawList *dl = ImGui::GetForegroundDrawList();
    const float s = height / 1080.0f;
    const float x0 = width - (kStackRight + kStackWidth) * s;
    float y = kStackTop * s;
    std::string state = "[";
    for (const Card &c : g_cards) {
        float alpha = 1, shift = 0;
        const float in = static_cast<float>(now - c.appeared);
        if (c.appeared && !c.left) {
            shift = 120 * (1 - EaseOut(in / kEnterMs));
            alpha = std::min(1.0f, in / kFadeInMs);
        }
        if (c.left) {
            const float out = static_cast<float>(now - c.left);
            if (c.toast.invite) {
                shift = 680 * EaseIn(out / kInviteOutMs);
                alpha = 1 - std::min(1.0f, out / kInviteOutMs);
            } else {
                alpha = 1 - std::min(1.0f, out / kToastOutMs);
            }
        }
        const float x = x0 + shift * s;
        const float h = c.toast.invite ? InviteCard(dl, c, x, y, alpha, s, now, c.toast.id == g_hold.id ? ring : 0, alpha > 0)
                                       : ToastCard(dl, c, x, y, alpha, s, alpha > 0);
        y += h + kGap * s;
        if (!c.left) {
            if (state.size() > 1) state += ",";
            state += "{\"id\":\"" + c.toast.id + "\",\"kind\":\"" + c.toast.kind + "\",\"title\":\"";
            for (char ch : c.toast.title) if (ch != '"' && ch != '\\') state += ch;
            state += "\"}";
        }
    }
    state += "]";
    std::lock_guard<std::mutex> lock(g_lock);
    g_drawn_state = std::move(state);
}

} // namespace

// ---------------------------------------------------------------- what dx12.cpp and input.cpp call (overlay.h)

void DrawUi(float width, float height, float dt) {
    if (!g_drawing.exchange(true)) Log("4.0 toasts: the game's first frame is drawn: asking the launcher for its toasts");
    v4::DrawOverlay(width, height, dt); // the overlay page (when open), under the toasts: they keep showing over it
    DrawToasts(width, height, dt);
}
void SendEvent(uint8_t kind, const std::string &detail) {
    if (kind == 1) Log("4.0 toasts: drawing on the game's swapchain (%s)", detail.c_str());
}

// The invite toasts' hold: input.cpp reads Y (and F6) and keeps them from the game while the launcher says an accept toast takes them.
bool InviteToastsOnScreen() { return g_takes_y.load() && !InPassthrough(); }
void SetInviteHold(bool held) { g_hold_input = held; }
// OD-253's join requests are not in 4.0's toasts: the X (F7) hold here is the top invite's decline (the hook's own toasts)
bool LobbyRequestsOnScreen() { return g_takes_x.load() && !InPassthrough(); }
void SetLobbyHolds(bool, bool decline) { g_decline_input = decline; }

void PushToast(ToastKind, const std::string &, const std::string &, uint16_t, bool) {} // the launcher's toasts only

namespace ui {
const char *T(const char *en, const char *) { return en; }
} // namespace ui

namespace v4 {

bool GameDrawn() { return g_drawing.load(); }

void StartToasts() {
    HANDLE thread = CreateThread(nullptr, 0, PollThread, nullptr, 0, nullptr);
    if (thread) CloseHandle(thread);
}
} // namespace v4

} // namespace fi

extern "C" __declspec(dllexport) uint32_t fi_overlay_toasts_state(char *out, uint32_t cap) {
    if (!out || cap < 2) return 0;
    std::string text;
    {
        std::lock_guard<std::mutex> lock(fi::g_lock);
        text = "{\"seq\":" + std::to_string(fi::g_have ? fi::g_answer.seq : 0) + ",\"polls\":" + std::to_string(fi::g_polls) +
               ",\"status\":" + std::to_string(fi::g_status) + ",\"drawing\":" + (fi::g_drawing.load() ? "true" : "false") +
               ",\"takesY\":" + (fi::g_takes_y.load() ? "true" : "false") +
               ",\"takesX\":" + (fi::g_takes_x.load() ? "true" : "false") + ",\"shown\":" + fi::g_drawn_state + "}";
    }
    const size_t n = text.size() < cap - 1 ? text.size() : cap - 1;
    memcpy(out, text.data(), n);
    out[n] = 0;
    return static_cast<uint32_t>(n);
}

// The development host only (FI_OVERLAY_DEV, the tests): as if Y were held (1) or let go (0).
extern "C" __declspec(dllexport) void fi_overlay_toasts_dev_hold(int32_t held) {
    if (fi::DevHost()) fi::g_dev_hold = held != 0;
}

// The development host only: as if X were held (1) or let go (0): the top invite's decline hold.
extern "C" __declspec(dllexport) void fi_overlay_toasts_dev_decline(int32_t held) {
    if (fi::DevHost()) fi::g_dev_decline = held != 0;
}
