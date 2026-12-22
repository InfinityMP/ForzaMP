// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0: what the toasts (toasts_v4.cpp) and the overlay page (overlay_v4.cpp) share:
// the hook's local API (in-process), Nunito at the launcher's sizes, its line icons, its colours and a few text helpers.
#pragma once

#include <windows.h>

#include <cstdint>
#include <string>
#include <utility>
#include <vector>

#include "imgui.h"

namespace fi::v4 {

// ---------------------------------------------------------------- the local API (the hook's, in-process)
// Once, before any request: the hook's own answer (FiOverlayHostV4.lapi_send), which takes every request. No socket, no token.
using LapiSend = uint32_t (*)(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                              size_t *size);
void KitStart(HMODULE self, LapiSend send);
HMODULE KitModule();
// One request: its HTTP status (0 when it did not get one) and the body (at most 256 KiB). Any thread. receive_ms is unused: the
// hook keeps its own long polls (they end within 25 s).
unsigned Request(const wchar_t *method, const std::wstring &path, const std::string &body, std::string &answer, DWORD receive_ms);
// A path segment, percent-encoded.
std::wstring Escape(const std::string &text);
// A JSON string's content (quotes, backslashes and control characters escaped).
std::string JsonText(const std::string &text);

// ---------------------------------------------------------------- the look
constexpr float kLine = 1.364f; // Nunito's line spacing (hhea 1011 + 353 per 1000): WPF's line height of a font size

ImU32 Col(uint32_t argb, float alpha = 1.0f);
float EaseOut(float t);
float EaseIn(float t);
// A font size in WPF units (the em) as ImGui's size (the line height) in pixels.
inline float Px(float em, float s) { return em * kLine * s; }

enum class Weight : uint8_t { Regular, SemiBold, Bold, ExtraBold };

// The toasts' own fonts (baked at their sizes, as before).
struct ToastFonts {
    ImFont *regular = nullptr;   // 24
    ImFont *semibold = nullptr;  // 25
    ImFont *bold = nullptr;      // 28
    ImFont *extrabold = nullptr; // 30
};
const ToastFonts &Toasts();
// The baked font to draw `em` of that weight with at the scale the fonts were baked for (the nearest bake at least as large).
ImFont *FontFor(Weight weight, float em);

ImVec2 Measure(ImFont *font, float em, float s, const char *text, const char *end = nullptr);
// The lines of `text` wrapped at `width` pixels (WPF's TextWrapping=Wrap: at word breaks).
std::vector<std::pair<const char *, const char *>> Wrap(ImFont *font, float size, const std::string &text, float width);
// WPF's TextTrimming=CharacterEllipsis: as much as fits, then "…".
std::string Trim(ImFont *font, float size, const std::string &text, float width);

// The launcher's icon `name` (Themes/Icons.xaml, 24 x 24) in a box of `size` pixels at `origin`, stroked `thickness` grid units
// with round caps and joins (c:Icon).
void DrawIcon(ImDrawList *dl, const std::string &name, ImVec2 origin, float size, ImU32 color, float thickness = 2.0f);
// A solid icon (IconFill.*): its first figure filled, the others (its holes) filled with `hole`.
void FillIcon(ImDrawList *dl, const std::string &name, ImVec2 origin, float size, ImU32 color, ImU32 hole);

} // namespace fi::v4
