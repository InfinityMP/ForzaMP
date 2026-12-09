// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Runtime.InteropServices;
using System.Windows;
using ForzaMP.Core.Platform;

namespace ForzaMP.App.Overlay;

/// <summary>
/// The running game, live, in the overlay's picture (launcher/docs/OVERLAY.md §2.1): a DWM thumbnail of the game's
/// window, composited by the desktop window manager over the launcher's window. The game is neither paused nor frozen
/// by this: the player sees it go on while they change options. (The ForzaMP hook is to pause it, keep its input
/// and turn exclusive full screen into borderless for the overlay; the thumbnail then simply shows that.)
/// <para>
/// A DWM thumbnail is drawn above every WPF pixel of the window, in device pixels, with square corners: the window
/// keeps its destination over the WPF picture element (<see cref="Show"/>, every frame of the animation) and hides
/// the still picture under it. Nothing of WPF can be drawn over it.
/// </para>
/// None (the still picture instead) under Wine/Proton (no DWM), for a minimised or vanished window, when the
/// registration or the source size fails, and for a source of size 0 (an exclusive full-screen swapchain may also give
/// that, or simply black: untested with Azimuth). UI thread only.
/// </summary>
internal sealed class LiveGameView : IDisposable
{
    private const uint RectDestination = 0x1;
    private const uint RectSource = 0x2;
    private const uint OpacityFlag = 0x4;
    private const uint VisibleFlag = 0x8;
    private const uint SourceClientAreaOnly = 0x10;

    private IntPtr _thumb;
    private Int32Rect _placed;
    private bool _visible;

    /// <summary>
    /// The DWM's units of the source per pixel of this process's view of it: 1, except for a window the system
    /// scales for DPI (a DPI-unaware game on a 125 % screen is 0.8): its client rectangle, read here, is scaled.
    /// </summary>
    private double _scale = 1;

    private LiveGameView(IntPtr source, IntPtr thumb) => (Source, _thumb) = (source, thumb);

    /// <summary>The game's window the thumbnail shows.</summary>
    public IntPtr Source { get; }

    /// <summary>The thumbnail is registered and drawn now.</summary>
    public bool IsShown => _thumb != IntPtr.Zero && _visible;

    /// <summary>The source window is gone, or the thumbnail could not be updated: it will not come back.</summary>
    public bool IsDead => _thumb == IntPtr.Zero;

    /// <summary>A live view of <paramref name="source"/> in <paramref name="destination"/> (a top-level window of this process), hidden until <see cref="Show"/>; null where there can be none.</summary>
    public static LiveGameView? Start(IntPtr destination, IntPtr source)
    {
        if (WineHost.Detected || destination == IntPtr.Zero || source == IntPtr.Zero || !IsWindow(source) || IsIconic(source))
        {
            return null;
        }
        try
        {
            if (DwmRegisterThumbnail(destination, source, out var thumb) < 0 || thumb == IntPtr.Zero)
            {
                App.Log("overlay: live view: the game's window could not be registered as a DWM thumbnail; the still picture instead");
                return null;
            }
            var view = new LiveGameView(source, thumb);
            // the size of the whole window, as the DWM has it (before the thumbnail is told "client area only")
            if (DwmQueryThumbnailSourceSize(thumb, out var size) < 0 || size.X <= 0 || size.Y <= 0)
            {
                App.Log("overlay: live view: the game's window has no size for DWM (exclusive full screen?); the still picture instead");
                view.Dispose();
                return null;
            }
            // a window the system scales (not per-monitor DPI aware) has its source rectangle in its own units
            var windowDpi = GetDpiForWindow(source);
            var monitorDpi = GetDpiForMonitor(MonitorFromWindow(source, 2 /* MONITOR_DEFAULTTONEAREST */), 0 /* MDT_EFFECTIVE_DPI */, out var mx, out _) >= 0 ? mx : 0;
            if (windowDpi > 0 && monitorDpi > 0)
            {
                view._scale = (double)windowDpi / monitorDpi;
            }
            App.Log($"overlay: live view: the game's window is {size.X} x {size.Y} for DWM (DPI {windowDpi} on a {monitorDpi} DPI screen)");
            return view;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return null; // no DWM at all
        }
    }


    /// <summary>
    /// The live game over <paramref name="pixels"/> (device pixels of the destination's client area), cropped to fill it
    /// as the still picture's UniformToFill does. False when it cannot be shown now (the window is minimised: it is
    /// hidden meanwhile; or it is gone: <see cref="IsDead"/>): the caller shows the still picture.
    /// </summary>
    public bool Show(Int32Rect pixels)
    {
        if (_thumb == IntPtr.Zero)
        {
            return false;
        }
        if (!IsWindow(Source))
        {
            Dispose();
            return false;
        }
        if (pixels.Width < 1 || pixels.Height < 1 || IsIconic(Source) || !GetClientRect(Source, out var client) || client.Right < 1 || client.Bottom < 1)
        {
            Hide();
            return false;
        }
        if (_visible && pixels == _placed)
        {
            return true;
        }
        // the middle of the game's picture at the destination's shape (16:9 into 16:9 is the whole picture)
        double sw = client.Right * _scale, sh = client.Bottom * _scale, aspect = (double)pixels.Width / pixels.Height;
        double cw = Math.Min(sw, sh * aspect), ch = Math.Min(sh, sw / aspect);
        var left = (int)Math.Round((sw - cw) / 2);
        var top = (int)Math.Round((sh - ch) / 2);
        var props = new ThumbnailProperties
        {
            Flags = RectDestination | RectSource | OpacityFlag | VisibleFlag | SourceClientAreaOnly,
            Destination = new Rect32 { Left = pixels.X, Top = pixels.Y, Right = pixels.X + pixels.Width, Bottom = pixels.Y + pixels.Height },
            Source = new Rect32 { Left = left, Top = top, Right = left + (int)Math.Round(cw), Bottom = top + (int)Math.Round(ch) },
            Opacity = 255,
            Visible = 1,
            ClientAreaOnly = 1,
        };
        if (DwmUpdateThumbnailProperties(_thumb, ref props) < 0)
        {
            App.Log("overlay: live view: the DWM thumbnail could not be updated; the still picture instead");
            Dispose();
            return false;
        }
        (_placed, _visible) = (pixels, true);
        return true;
    }

    /// <summary>Not drawn (registered still): something of WPF must be seen where it is.</summary>
    public void Hide()
    {
        if (_thumb == IntPtr.Zero || !_visible)
        {
            return;
        }
        var props = new ThumbnailProperties { Flags = VisibleFlag, Visible = 0 };
        _ = DwmUpdateThumbnailProperties(_thumb, ref props);
        _visible = false;
    }

    /// <summary>Unregistered: the DWM draws nothing of it any more.</summary>
    public void Dispose()
    {
        if (_thumb == IntPtr.Zero)
        {
            return;
        }
        _ = DwmUnregisterThumbnail(_thumb);
        (_thumb, _visible) = (IntPtr.Zero, false);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Rect32
    {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Size32
    {
        public int X;
        public int Y;
    }

    /// <summary>DWM_THUMBNAIL_PROPERTIES.</summary>
    [StructLayout(LayoutKind.Sequential)]
    private struct ThumbnailProperties
    {
        public uint Flags;
        public Rect32 Destination;
        public Rect32 Source;
        public byte Opacity;
        public int Visible;        // BOOL
        public int ClientAreaOnly; // BOOL
    }

#pragma warning disable SYSLIB1054 // plain DllImport, as GameWindow: blittable, no unsafe code in this project
    [DllImport("dwmapi.dll")]
    private static extern int DwmRegisterThumbnail(IntPtr destination, IntPtr source, out IntPtr thumbnail);

    [DllImport("dwmapi.dll")]
    private static extern int DwmUnregisterThumbnail(IntPtr thumbnail);

    [DllImport("dwmapi.dll")]
    private static extern int DwmUpdateThumbnailProperties(IntPtr thumbnail, ref ThumbnailProperties properties);

    [DllImport("dwmapi.dll")]
    private static extern int DwmQueryThumbnailSourceSize(IntPtr thumbnail, out Size32 size);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsIconic(IntPtr hwnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetClientRect(IntPtr hwnd, out Rect32 rect);

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr hwnd);

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);

    [DllImport("shcore.dll")]
    private static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint dpiX, out uint dpiY);
#pragma warning restore SYSLIB1054
}
