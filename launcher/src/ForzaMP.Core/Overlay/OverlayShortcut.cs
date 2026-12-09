// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Core.Overlay;

/// <summary>
/// The controller shortcut that brings ForzaMP over the game (Settings › Game; launcher/docs/OVERLAY.md §1.1). One entry is
/// one combination. Saved as <c>[ui] overlay_shortcut</c> in client.toml and sent to the mod in the overlay's state
/// (<c>"shortcut"</c>, docs/contracts/LAUNCHER_API.md), which takes it at its next poll: no game restart. The mod's
/// matcher is <c>overlay_gate</c> (native/probe/src/overlay.c), the launcher's own <see cref="OverlayShortcutMatcher"/>.
/// </summary>
public enum OverlayShortcut
{
    /// <summary>LB and RB held together for a second: the default (first, so an empty or unknown value is this one).</summary>
    BumpersHold,

    /// <summary>What the overlay did before: Guide, Select + Start, and Select held for a second as well. Read from older settings.</summary>
    GuideOrSelectStart,

    /// <summary>The Guide (Xbox / PS / Home) button only.</summary>
    Guide,

    /// <summary>Select + Start together.</summary>
    SelectStart,

    /// <summary>Select held for a second (a short Select still reaches the game, on its release).</summary>
    SelectHold,

    /// <summary>Start held for a second (a short Start still pauses, on its release).</summary>
    StartHold,

    /// <summary>Both sticks pressed (L3 + R3); one alone stays the game's.</summary>
    SticksPressed,

    /// <summary>LB and RB held, then Start.</summary>
    BumpersStart,

    /// <summary>Select + LB.</summary>
    SelectLb,

    /// <summary>Select + RB.</summary>
    SelectRb,
}

public static class OverlayShortcuts
{
    /// <summary>A hold is this long (the mod's OVERLAY_HOLD_MS).</summary>
    public static readonly TimeSpan HoldTime = TimeSpan.FromSeconds(1);

    /// <summary>The choice of new settings (and of an empty or unknown saved value).</summary>
    public const OverlayShortcut Default = OverlayShortcut.BumpersHold;

    /// <summary>
    /// What a hook takes when the overlay state carries no <c>"shortcut"</c> (its own default, older than
    /// <see cref="Default"/>): every other choice is sent by name.
    /// </summary>
    public const OverlayShortcut HookDefault = OverlayShortcut.GuideOrSelectStart;

    /// <summary>Every choice, in the picker's order (the default first).</summary>
    public static IReadOnlyList<OverlayShortcut> All { get; } = Enum.GetValues<OverlayShortcut>();

    /// <summary>The name in client.toml and on the wire (the mod's <c>overlay_combo_name</c>).</summary>
    public static string WireName(this OverlayShortcut shortcut) => shortcut switch
    {
        OverlayShortcut.GuideOrSelectStart => "guide_or_select_start",
        OverlayShortcut.Guide => "guide",
        OverlayShortcut.SelectStart => "select_start",
        OverlayShortcut.SelectHold => "select_hold",
        OverlayShortcut.StartHold => "start_hold",
        OverlayShortcut.SticksPressed => "l3_r3",
        OverlayShortcut.BumpersStart => "lb_rb_start",
        OverlayShortcut.SelectLb => "select_lb",
        OverlayShortcut.SelectRb => "select_rb",
        _ => "lb_rb_hold",
    };

    /// <summary>From <see cref="WireName"/>; anything else (an empty or newer value) is <see cref="Default"/>.</summary>
    public static OverlayShortcut Parse(string? name)
    {
        foreach (var shortcut in All)
        {
            if (string.Equals(shortcut.WireName(), name?.Trim(), StringComparison.OrdinalIgnoreCase))
            {
                return shortcut;
            }
        }
        return Default;
    }

    /// <summary>The Guide button is (part of) it: Steam and the Xbox Game Bar may take it first.</summary>
    public static bool UsesGuide(this OverlayShortcut shortcut) => shortcut is OverlayShortcut.GuideOrSelectStart or OverlayShortcut.Guide;
}

/// <summary>
/// The launcher's own reading of the chosen shortcut on XInput buttons (the pad watch, for a game without the mod's
/// overlay, and the way back while the overlay is up). It only sees: it cannot keep the buttons from the game, as the
/// mod's filter does. Every choice is recognised: a combination fires when all its buttons are down, a hold when they
/// stayed down for <see cref="OverlayShortcuts.HoldTime"/>. Either fires once; nothing fires again until the
/// combination was let go (no part of it complete). Pure; one call per poll.
/// </summary>
public sealed class OverlayShortcutMatcher
{
    // XINPUT_GAMEPAD_* (and 0x0400, the Guide bit of XInputGetStateEx)
    public const ushort Start = 0x0010;
    public const ushort Back = 0x0020;
    public const ushort LeftThumb = 0x0040;
    public const ushort RightThumb = 0x0080;
    public const ushort LeftShoulder = 0x0100;
    public const ushort RightShoulder = 0x0200;
    public const ushort GuideButton = 0x0400;

    /// <summary>One way of completing an entry: these buttons down together, at once or held.</summary>
    private readonly record struct Part(ushort Buttons, bool Hold);

    private Part[] _parts = PartsOf(OverlayShortcuts.Default);
    private TimeSpan?[] _since = new TimeSpan?[PartsOf(OverlayShortcuts.Default).Length];
    private bool _latched = true; // what is held at the first reading is not a press

    public OverlayShortcut Shortcut { get; private set; } = OverlayShortcuts.Default;

    /// <summary>Another combination: what is held now is not a press of it.</summary>
    public void Use(OverlayShortcut shortcut)
    {
        if (shortcut != Shortcut)
        {
            Shortcut = shortcut;
            _parts = PartsOf(shortcut);
            _since = new TimeSpan?[_parts.Length];
            Reset();
        }
    }

    /// <summary>What is held at the next reading is not a press (the watch stopped, the window came back).</summary>
    public void Reset()
    {
        _latched = true;
        Array.Clear(_since);
    }

    private static Part[] PartsOf(OverlayShortcut shortcut) => shortcut switch
    {
        OverlayShortcut.GuideOrSelectStart => [new(GuideButton, false), new(Back | Start, false), new(Back, true)],
        OverlayShortcut.Guide => [new(GuideButton, false)],
        OverlayShortcut.SelectStart => [new(Back | Start, false)],
        OverlayShortcut.SelectHold => [new(Back, true)],
        OverlayShortcut.StartHold => [new(Start, true)],
        OverlayShortcut.SticksPressed => [new(LeftThumb | RightThumb, false)],
        OverlayShortcut.BumpersStart => [new(LeftShoulder | RightShoulder | Start, false)],
        OverlayShortcut.SelectLb => [new(Back | LeftShoulder, false)],
        OverlayShortcut.SelectRb => [new(Back | RightShoulder, false)],
        _ => [new(LeftShoulder | RightShoulder, true)],
    };

    /// <summary>
    /// One reading (<paramref name="buttons"/>: the XInput bits of every pad together) at <paramref name="now"/>:
    /// true once per press (or hold) of the combination.
    /// </summary>
    public bool Step(ushort buttons, TimeSpan now)
    {
        var engaged = false;
        var fire = false;
        for (var i = 0; i < _parts.Length; i++)
        {
            var part = _parts[i];
            if ((buttons & part.Buttons) != part.Buttons)
            {
                _since[i] = null;
                continue;
            }
            engaged = true;
            if (_latched)
            {
                continue; // still down from the last time (or from before the watch): not a new press
            }
            if (!part.Hold)
            {
                fire = true;
            }
            else
            {
                _since[i] ??= now;
                fire |= now - _since[i]!.Value >= OverlayShortcuts.HoldTime;
            }
        }
        if (!engaged)
        {
            _latched = false; // let go: the next press counts
        }
        if (fire)
        {
            _latched = true;
            Array.Clear(_since);
        }
        return fire;
    }
}
