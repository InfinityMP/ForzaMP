// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Globalization;
using System.Windows.Threading;
using ForzaMP.Core;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// One invite toast (INVITES.md §2): the inviter's disc, "{name} invites you to play", the activity, the time left (amber at
/// 15 s or less) and a bar that drains with it; the top one says "Hold (Y) to accept" with the ring, the others "Next in line".
/// </summary>
public sealed class InviteToastViewModel : ObservableObject
{
    private int _secondsLeft;
    private double _fraction = 1;
    private bool _isTop;
    private double _hold;
    private bool _leaving;
    private bool _padGlyph = true;

    internal InviteToastViewModel(Invite invite, string title, string activity, TimeSpan now)
    {
        Id = invite.Id;
        From = invite.From;
        Title = title;
        ActivityText = activity;
        Refresh(invite, now);
    }

    public string Id { get; }

    public string From { get; }

    /// <summary>"{name} invites you to play".</summary>
    public string Title { get; }

    /// <summary>Free Roam / Road Trip / Race / Private lobby.</summary>
    public string ActivityText { get; }

    /// <summary>The server's answer this toast counts down from (a newer one with the same id refreshes it).</summary>
    internal DateTimeOffset GeneratedAt { get; private set; }

    /// <summary>The answer window it was given (the bar's full length).</summary>
    internal TimeSpan Total { get; private set; }

    /// <summary>When it lapses, on the window's own clock.</summary>
    internal TimeSpan Deadline { get; private set; }

    /// <summary>When it lapses, on the toast bridge's clock (the game's overlay counts down from it).</summary>
    internal long DeadlineMs { get; set; }

    /// <summary>When it went (answered, withdrawn, past its time): it slides out from then; null while live.</summary>
    internal TimeSpan? LeftAt { get; private set; }

    internal bool Live => LeftAt is null;

    /// <summary>
    /// Seam (FM5, OD-223): off the game's screens that take an invite the toast is a notice, "Go into Multiplayer to accept it",
    /// with no ring and Y left to the game; the hook will report the screen. Always the accept form until then.
    /// </summary>
    public bool IsNotice { get; private set; }

    public int SecondsLeft
    {
        get => _secondsLeft;
        private set
        {
            if (Set(ref _secondsLeft, value))
            {
                Raise(nameof(Urgent));
            }
        }
    }

    /// <summary>15 s or less: the countdown turns amber.</summary>
    public bool Urgent => _secondsLeft <= 15;

    /// <summary>"{n} s" (the view formats it with <see cref="SecondsLeft"/>).</summary>
    public string CountdownText { get; private set; } = "";

    /// <summary>1 → 0 as the answer window runs out: the bar at the bottom.</summary>
    public double Fraction
    {
        get => _fraction;
        private set => Set(ref _fraction, value);
    }

    /// <summary>The oldest live toast: the one a hold accepts.</summary>
    public bool IsTop
    {
        get => _isTop;
        internal set
        {
            if (Set(ref _isTop, value))
            {
                Raise(nameof(ShowHold));
                Raise(nameof(ShowNext));
            }
        }
    }

    /// <summary>The ring around the glyph, 0..1 (only on the top toast).</summary>
    public double HoldProgress
    {
        get => _hold;
        internal set => Set(ref _hold, value);
    }

    /// <summary>The controller's Y in the ring; false: the F6 key cap (no pad was seen).</summary>
    public bool PadGlyph
    {
        get => _padGlyph;
        internal set
        {
            if (Set(ref _padGlyph, value))
            {
                Raise(nameof(KeyGlyph));
            }
        }
    }

    public bool KeyGlyph => !_padGlyph;

    /// <summary>The view slides it out.</summary>
    public bool Leaving
    {
        get => _leaving;
        private set
        {
            if (Set(ref _leaving, value))
            {
                Raise(nameof(ShowHold));
                Raise(nameof(ShowNext));
            }
        }
    }

    public bool ShowHold => _isTop && !_leaving && !IsNotice;

    public bool ShowNext => !_isTop && !_leaving;

    internal void Refresh(Invite invite, TimeSpan now)
    {
        GeneratedAt = invite.GeneratedAt;
        Total = TimeSpan.FromSeconds(invite.SecondsLeft);
        Deadline = now + Total;
    }

    internal void Leave(TimeSpan now)
    {
        LeftAt ??= now;
        Leaving = true;
        HoldProgress = 0;
    }

    internal void Count(TimeSpan now, string format)
    {
        var left = Deadline - now;
        var seconds = left <= TimeSpan.Zero ? 0 : (int)Math.Ceiling(left.TotalSeconds);
        if (seconds != _secondsLeft || CountdownText.Length == 0)
        {
            SecondsLeft = seconds;
            CountdownText = format.Replace("{n}", seconds.ToString(CultureInfo.CurrentCulture), StringComparison.Ordinal);
            Raise(nameof(CountdownText));
        }
        Fraction = Total <= TimeSpan.Zero ? 0 : Math.Clamp(left.TotalSeconds / Total.TotalSeconds, 0, 1);
    }
}

/// <summary>
/// The invite toasts (INVITES.md §2; InfinityHorizon's InviteQueue and HoldRing, lobby_policy.h): above the other toasts at the
/// top right, in the launcher's window when it is up and over the game otherwise (Overlay/InGameToasts). At most
/// <see cref="MaxShown"/> on screen, the oldest on top, and <see cref="MaxWaiting"/> live in all; an id is shown once (a newer
/// answer for it refreshes its time); one the server stops listing, or whose time ran out, slides out and nothing is sent (there
/// is no decline: the invite lapses). Hidden, but still counting, while the overlay is open.
/// <para>
/// Hold Y (the launcher's own reading of the pads, <see cref="Pad"/>, which works over the game), or F6 while the launcher's
/// window has the focus (<see cref="KeyHeld"/>), on the top toast: the ring fills in 1.2 s and drains in 0.4 s when let go
/// early; full, it accepts (<see cref="ILauncher.AcceptInviteAsync"/>, whose notice says how it went). A Y already held when
/// the toast came, or the one that just accepted, must be let go first.
/// </para>
/// UI thread only.
/// </summary>
public sealed class InviteToastsViewModel : ObservableObject, IDisposable
{
    public const int MaxShown = 3;
    public const int MaxWaiting = 8;
    public const double HoldSeconds = 1.2;
    public const double DrainSeconds = 0.4;
    private const double MaxStep = 0.1;
    private static readonly TimeSpan Slide = TimeSpan.FromMilliseconds(320);

    private readonly ShellViewModel _shell;
    private readonly List<InviteToastViewModel> _entries = [];
    private readonly HashSet<string> _known = new(StringComparer.Ordinal);
    private readonly Stopwatch _clock = Stopwatch.StartNew();
    private readonly DispatcherTimer _timer;
    private TimeSpan _last;
    private double _progress;
    private bool _armed;
    private bool _visible = true;
    private bool _padSeen;
    private bool _hadShown;

    public InviteToastsViewModel(ShellViewModel shell)
    {
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        _timer = new DispatcherTimer(DispatcherPriority.Input) { Interval = TimeSpan.FromMilliseconds(16) };
        _timer.Tick += (_, _) => Tick();
    }

    /// <summary>The toasts on screen, oldest first (the leaving ones until they slid out).</summary>
    public ObservableCollection<InviteToastViewModel> Shown { get; } = [];

    /// <summary>
    /// The pads as the launcher reads them itself (set by the window: XInput, focused or not): any connected, and Y down on
    /// any. Null: no reading (the harness).
    /// </summary>
    public Func<(bool Connected, bool Y)>? Pad { get; set; }

    /// <summary>F6 is down in the launcher's window (no global hotkey: only while it has the focus).</summary>
    public bool KeyHeld { get; set; }

    /// <summary>The harness's still of the ring (<c>--invite-hold 0.6</c>): that much, and no accept.</summary>
    public double? FrozenHold { get; set; }

    /// <summary>The toasts show: not while the overlay is open (Y is the overlay's there), nor while held back for a race.</summary>
    public bool Visible
    {
        get => _visible;
        private set => Set(ref _visible, value);
    }

    /// <summary>Toasts are on screen (the window over the game shows itself for them).</summary>
    public bool HasShown => _visible && Shown.Count > 0;

    /// <summary>
    /// Y is the hold now (an accept toast is on screen), so the window's own Y does not open the friends panel. Seam for the
    /// hook (INVITES.md §2, §7): while this is true and the overlay is closed, the hook is to clear Y in the game's pad
    /// reading until Y is let go, and swallow F6; until then the game sees Y too.
    /// </summary>
    public bool TakesY => Holdable;

    /// <summary>The live toasts (shown and queued).</summary>
    public int Waiting => _entries.Count(e => e.Live);

    private InviteToastViewModel? Top => _entries.FirstOrDefault(e => e.Live);

    private bool Holdable => _visible && Top is { IsNotice: false };

    /// <summary>
    /// Seam (INVITES.md §2 "Held while racing"): while the player races nothing shows, and each invite keeps its real deadline
    /// (it shows after the race with the time left). The hook (or the seat) will say; nobody holds them yet.
    /// </summary>
    private static bool HeldForRace => false;

    /// <summary>The launcher's views changed: new invites come, withdrawn ones go, the overlay may have opened.</summary>
    public void OnStateChanged()
    {
        var now = _clock.Elapsed;
        var listed = _shell.Launcher.Invites.Incoming.Where(i => i.Prompts).ToList();
        foreach (var invite in listed)
        {
            if (_entries.FirstOrDefault(e => e.Live && e.Id == invite.Id) is { } known)
            {
                if (known.GeneratedAt != invite.GeneratedAt)
                {
                    known.Refresh(invite, now); // the server's newer answer: its time left
                    known.DeadlineMs = Bridge.NowMs + (long)known.Total.TotalMilliseconds;
                }
                continue;
            }
            if (!_known.Add(invite.Id))
            {
                continue; // a known id is never shown twice
            }
            if (Waiting >= MaxWaiting)
            {
                App.Log($"invite: a prompt was dropped ({MaxWaiting} already waiting)");
                continue;
            }
            var title = _shell.S.Format("invites.toast.title", ("name", invite.From));
            var entry = new InviteToastViewModel(invite, title, ActivityText(invite.Activity), now);
            entry.DeadlineMs = Bridge.NowMs + (long)entry.Total.TotalMilliseconds;
            _entries.Add(entry);
            App.Log($"invite: a prompt arrived ({invite.SecondsLeft} s to answer)");
        }
        foreach (var entry in _entries.Where(e => e.Live && listed.All(i => i.Id != e.Id)).ToList())
        {
            entry.Leave(now); // withdrawn by the server
            App.Log("invite: a prompt was withdrawn");
        }
        Tick();
    }

    private string ActivityText(InviteActivity activity) => _shell.S[activity switch
    {
        InviteActivity.FreeRoam => "invites.activity.freeroam",
        InviteActivity.CarMeet => "invites.activity.carmeet",
        InviteActivity.RoadTrip => "invites.activity.roadtrip",
        InviteActivity.Race => "invites.activity.race",
        _ => "invites.activity.private",
    }];

    /// <summary>One frame: time runs out, the queue moves up, the ring follows the hold.</summary>
    private void Tick()
    {
        var now = _clock.Elapsed;
        var dt = Math.Clamp((now - _last).TotalSeconds, 0, MaxStep); // a long frame counts as at most 0.1 s: a hitch never completes a hold
        _last = now;
        foreach (var entry in _entries.Where(e => e.Live && now >= e.Deadline))
        {
            entry.Leave(now); // its time ran out: nothing is sent
            App.Log("invite: a prompt's time ran out without an answer");
        }
        _entries.RemoveAll(e => e.LeftAt is { } at && now >= at + Slide);
        Visible = !_shell.IsOverlay && !HeldForRace;

        var (connected, y) = Pad?.Invoke() ?? (false, false);
        _padSeen |= connected || _shell.GamepadConnected;
        var top = Top;
        if (!Holdable || top is null)
        {
            (_progress, _armed) = (0, false); // a new toast needs a new press
        }
        else if (FrozenHold is { } frozen)
        {
            _progress = frozen;
        }
        else if (!(KeyHeld || y))
        {
            _armed = true;
            _progress = Math.Max(0, _progress - dt / DrainSeconds);
        }
        else if (_armed)
        {
            _progress += dt / HoldSeconds;
            if (_progress >= 1)
            {
                (_progress, _armed) = (0, false); // the next toast needs a new press
                Accept(top, now);
                top = Top;
            }
        }

        var format = _shell.S["invites.toast.seconds"];
        var shown = new List<InviteToastViewModel>();
        var live = 0;
        foreach (var entry in _entries)
        {
            if (entry.Live && live++ >= MaxShown)
            {
                continue; // queued: counting, not on screen
            }
            shown.Add(entry);
        }
        foreach (var entry in _entries)
        {
            entry.Count(now, format);
            entry.IsTop = ReferenceEquals(entry, top);
            entry.HoldProgress = entry.IsTop ? _progress : 0;
            entry.PadGlyph = _padSeen;
        }
        Sync(shown);
        if (HasShown != _hadShown)
        {
            _hadShown = !_hadShown;
            Raise(nameof(HasShown));
        }
        if (_entries.Count == 0)
        {
            _timer.Stop();
        }
        else if (!_timer.IsEnabled)
        {
            _last = _clock.Elapsed;
            _timer.Start();
        }
    }

    private void Accept(InviteToastViewModel entry, TimeSpan now, string by = "a hold")
    {
        entry.Leave(now);
        App.Log($"invite: accepted by {by}");
        RelayCommand.Async(() => _shell.Launcher.AcceptInviteAsync(entry.Id)).Execute(null);
    }

    private ForzaMP.Core.Overlay.ToastBridge Bridge => _shell.Launcher.ToastBridge;

    /// <summary>
    /// The hold filled in the game (the overlay's own reading of the game's pad, or F6 in the game's window: POST
    /// /local/v1/toasts/{id}/action accept): the top toast is accepted as by the launcher's own hold. False when that id is
    /// not the top accept toast now (it went, or another came first).
    /// </summary>
    public bool AcceptFromGame(string id)
    {
        if (!Holdable || Top is not { } top || top.Id != id)
        {
            return false;
        }
        (_progress, _armed) = (0, false); // the next toast needs a new press, as after the launcher's own hold
        Accept(top, _clock.Elapsed, "the game's overlay (a hold in the game)");
        Tick();
        return true;
    }

    /// <summary>The game's overlay declined an invite (POST .../action decline): it goes, and the launcher declines it.</summary>
    public bool DeclineFromGame(string id)
    {
        if (_entries.FirstOrDefault(e => e.Live && e.Id == id) is not { } entry)
        {
            return false;
        }
        entry.Leave(_clock.Elapsed);
        App.Log("invite: declined in the game's overlay");
        RelayCommand.Async(() => _shell.Launcher.DeclineInviteAsync(id)).Execute(null);
        Tick();
        return true;
    }

    /// <summary>The game's overlay took an invite off its screen (POST .../action dismiss): it goes without an answer, as when it lapses.</summary>
    public bool DismissFromGame(string id)
    {
        if (_entries.FirstOrDefault(e => e.Live && e.Id == id) is not { } entry)
        {
            return false;
        }
        entry.Leave(_clock.Elapsed);
        App.Log("invite: dismissed in the game's overlay (no answer)");
        Tick();
        return true;
    }

    /// <summary>The live toasts on screen as the game's overlay draws them (the leaving ones are its to slide out), oldest first.</summary>
    internal IEnumerable<InviteToastViewModel> ShownLive => Shown.Where(e => e.Live);

    /// <summary>In place: a toast that stays keeps its card (and its animation).</summary>
    private void Sync(List<InviteToastViewModel> wanted)
    {
        for (var i = Shown.Count - 1; i >= 0; i--)
        {
            if (!wanted.Contains(Shown[i]))
            {
                Shown.RemoveAt(i);
            }
        }
        for (var i = 0; i < wanted.Count; i++)
        {
            if (i >= Shown.Count || !ReferenceEquals(Shown[i], wanted[i]))
            {
                var at = Shown.IndexOf(wanted[i]);
                if (at >= 0)
                {
                    Shown.Move(at, i);
                }
                else
                {
                    Shown.Insert(i, wanted[i]);
                }
            }
        }
    }

    public void Dispose() => _timer.Stop();
}
