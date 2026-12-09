// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Runtime.InteropServices;
using System.Windows.Threading;

namespace ForzaMP.App.Overlay;

/// <summary>
/// The Guide (Xbox) button, which XInputGetState never reports: XInputGetStateEx (xinput1_4
/// ordinal 100) does, focused or not. Two uses (launcher/docs/OVERLAY.md §2):
/// <list type="bullet">
/// <item>with the overlay up, Guide, and the player's shortcut, go back to the game (GamepadInput has no Guide);</item>
/// <item>the trigger for a game without the mod's overlay (Azimuth today, the winmm probe, an older mod):
/// the player's shortcut (<see cref="Shortcut"/>, <see cref="ShortcutPressed"/>; every choice, holds included)
/// while the game's window is the foreground one. Seen only: the game gets those buttons too.</item>
/// </list>
/// Steam and the Xbox Game Bar take the Guide button first where they are set to, and Wine's xinput1_4
/// has no ordinal 100 in every version: then the plain XInputGetState is read (every button but Guide).
/// <see cref="Available"/> says whether a pad can be read at all.
/// Polled 30 times a second on the UI thread; <see cref="Pressed"/> once per press.
/// </summary>
public sealed class GuideWatcher : IDisposable
{
    private const ushort Guide = 0x0400;
    private readonly DispatcherTimer _timer;
    private readonly Core.Overlay.OverlayShortcutMatcher _shortcut = new();
    private readonly System.Diagnostics.Stopwatch _clock = System.Diagnostics.Stopwatch.StartNew();
    private bool _held = true; // what is held at the start is not a press
    private bool _missing;
    private bool _plain; // XInputGetState instead of XInputGetStateEx (no Guide bit)

    public GuideWatcher()
    {
        _timer = new DispatcherTimer(DispatcherPriority.Input) { Interval = TimeSpan.FromMilliseconds(33) };
        _timer.Tick += (_, _) => Poll();
    }

    /// <summary>The Guide button went down (on any of the four pads).</summary>
    public event EventHandler? Pressed;

    /// <summary>The player's overlay shortcut was completed (on the four pads together).</summary>
    public event EventHandler? ShortcutPressed;

    /// <summary>The combination <see cref="ShortcutPressed"/> looks for (Settings › Game).</summary>
    public Core.Overlay.OverlayShortcut Shortcut
    {
        get => _shortcut.Shortcut;
        set => _shortcut.Use(value);
    }

    /// <summary>False once the system turned out to have no XInputGetStateEx.</summary>
    public bool Available => !_missing;

    public void Start() => _timer.Start();

    public void Stop()
    {
        _timer.Stop();
        _held = true;
        _shortcut.Reset();
    }

    public void Dispose() => _timer.Stop();

    private const ushort Y = 0x8000;
    private static bool _noPads;

    /// <summary>
    /// The invite toast's hold (INVITES.md §2): whether a pad is connected and Y is down on any of the four, read now with the
    /// plain XInputGetState, focused or not (so it works over the game). Seen only: the game gets Y too until the hook keeps it.
    /// </summary>
    public static (bool Connected, bool Y) ReadY()
    {
        if (_noPads)
        {
            return (false, false);
        }
        var (connected, y) = (false, false);
        try
        {
            for (uint pad = 0; pad < 4; pad++)
            {
                if (XInputGetState(pad, out var state) == 0)
                {
                    connected = true;
                    y |= (state.Buttons & Y) != 0;
                }
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
        {
            _noPads = true; // no XInput here: F6 in the window is the way
        }
        return (connected, y);
    }

    private void Poll()
    {
        ushort buttons = 0;
        try
        {
            for (uint pad = 0; pad < 4; pad++)
            {
                if (!_plain)
                {
                    try
                    {
                        if (XInputGetStateEx(pad, out var state) == 0)
                        {
                            buttons |= state.Buttons;
                        }
                        continue;
                    }
                    catch (EntryPointNotFoundException)
                    {
                        _plain = true; // a Wine xinput1_4 without ordinal 100: every button but Guide
                        App.Log("pad watch: no XInputGetStateEx; reading XInputGetState (no Guide button)");
                    }
                }
                if (XInputGetState(pad, out var plain) == 0)
                {
                    buttons |= plain.Buttons;
                }
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
        {
            _missing = true;
            _timer.Stop();
            return;
        }
        var down = (buttons & Guide) != 0;
        var pressed = down && !_held;
        _held = down;
        if (pressed)
        {
            Pressed?.Invoke(this, EventArgs.Empty);
        }
        if (_shortcut.Step(buttons, _clock.Elapsed))
        {
            ShortcutPressed?.Invoke(this, EventArgs.Empty);
        }
    }

    /// <summary>XINPUT_STATE plus the DWORD XInputGetStateEx also writes: 20 bytes, not 16.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct XInputStateEx
    {
        public uint Packet;
        public ushort Buttons;
        public byte LeftTrigger;
        public byte RightTrigger;
        public short ThumbLX;
        public short ThumbLY;
        public short ThumbRX;
        public short ThumbRY;
        public uint Reserved;
    }

#pragma warning disable SYSLIB1054 // plain DllImport, as GamepadInput
    [DllImport("xinput1_4.dll", EntryPoint = "#100")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern uint XInputGetStateEx(uint index, out XInputStateEx state);

    [DllImport("xinput1_4.dll", EntryPoint = "XInputGetState")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static extern uint XInputGetState(uint index, out XInputStateEx state);
#pragma warning restore SYSLIB1054
}
