// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0: the launcher's toasts (toasts_v4.cpp) and its overlay page (overlay_v4.cpp) in the
// game's frame.
#pragma once

#include <windows.h>

#include <cstdint>

namespace fi::v4 {

// Starts the thread that asks the launcher's local API for its toasts once the game's first frame was drawn. Once, from
// fi_overlay_start's thread, after KitStart (kit_v4.h).
void StartToasts();
// The game's first frame was drawn: the overlay can draw (any thread).
bool GameDrawn();

// Starts the thread that asks the launcher for its overlay page (GET /local/v1/overlay/view) once the game's first frame was
// drawn, and the one that sends the player's actions. Once, after KitStart.
void StartOverlay();
// Render thread, every frame inside the ImGui frame, before the toasts: the overlay page while it is open (and its fade).
void DrawOverlay(float width, float height, float dt);
// dx12.cpp, render thread: the page wants the game's own picture this frame (it copies the back buffer before the overlay draws).
bool WantGameCopy();
// dx12.cpp, render thread: that copy (its ImTextureID, its size), or 0 when there is none.
void SetGameTexture(uint64_t texture, unsigned width, unsigned height);

} // namespace fi::v4

namespace fi {
// input.cpp: the game reads an idle pad until every button is up (the page closed by a press of its own).
void HoldPadUntilReleased();
// input.cpp to overlay_v4.cpp, the game window's thread or the render thread: the pointer while the page is open. (x, y): where,
// as a fraction of the game window's client area (0..1, the back buffer's too); Wheel's value is WM_MOUSEWHEEL's delta (120 a
// notch, positive away from the player); Back is the mouse's back button (XButton1).
enum class Pointer : uint8_t { Move, LeftDown, LeftUp, Wheel, Back };
void PointerInput(Pointer kind, float x, float y, int value);
} // namespace fi
