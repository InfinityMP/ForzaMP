// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Diagnostics;
using ForzaMP.Core.Identity;
using ForzaMP.Core.Net;
using ForzaMP.Core.Targets;

namespace ForzaMP.Core;

/// <summary>
/// The player's Infinity account: one gamertag for every game of the network, signed in with Discord and kept in the
/// account store those games share (<see cref="AccountStore"/>), so a sign-in or a sign-out in one of them is one here
/// too. The Identity Provider keeps the gamertag, the friends and the consent. A game server never sees what signs the
/// player in: it gets a short-lived token made for its address alone.
/// <para>
/// Nothing is asked of anyone while no server is chosen, except what the player starts: signing in or out, linking,
/// deleting, the privacy policy.
/// </para>
/// </summary>
public sealed partial class Launcher
{
    /// <summary>This game's id at the Identity Provider, which names it for friends.</summary>
    private const string NetworkGame = "forzamp";

    private static readonly TimeSpan AccountCheck = TimeSpan.FromSeconds(2);

    private readonly AccountStore _store;
    private readonly IdentityApi _identity;
    private readonly SharedSignIn<Player> _network;

    // ---- under _gate ----------------------------------------------------------------------
    private InfinityAccount? _account;
    private bool _accountBusy;
    private (string Text, bool IsError)? _accountNote;

    /// <summary>The Identity Provider no longer takes the account as it is; why. Another account, or the same one linked, clears it.</summary>
    private (string Code, string Text)? _accountRefused;
    private SignInView _signIn = SignInView.None;
    private (DiscordSignIn Run, CancellationTokenSource Cancel)? _signInRun;
    private readonly Dictionary<Player, (IdentityToken Token, long At)> _identityTokens = [];

    private volatile SignInView _signInView = SignInView.None;

    public SignInView SignIn => _signInView;

    /// <summary>Who plays where. Two are the same only with the same sign-in, so another account never uses this one's tokens.</summary>
    /// <param name="Server">The server's address; "" at the Identity Provider.</param>
    private readonly record struct Player(string Server, string Name, string Secret)
    {
        public override string ToString() => $"{Name} at {Server}";
    }

    /// <summary>The player on the chosen server; null without a server or an account that can sign in.</summary>
    private Player? Ident()
    {
        lock (_gate)
        {
            return IsOnline(_config.Settings) && _account is { } a && _accountRefused is null
                ? new(Audience(_config.Settings.Server), a.Name, a.Secret)
                : null;
        }
    }

    /// <summary>As <see cref="Ident"/>, once the player accepted the privacy policy: nothing of theirs goes out before.</summary>
    private Player? Consenting() => Ident() is { } who && Profile.Consent ? who : null;

    /// <summary>A server's address as a token names it: scheme, host and port in lower case, without a default port or a path.</summary>
    internal static string Audience(string server) =>
        Uri.TryCreate(ClientConfig.ServerBase(server), UriKind.Absolute, out var uri) ? uri.GetLeftPart(UriPartial.Authority).ToLowerInvariant() : server;

    private ProfileView ProfileNow()
    {
        var note = _accountRefused is { } why ? (why.Text, true) : _accountNote;
        return new ProfileView(_account?.Name ?? "", _account is not null && _accountRefused is null, _account?.Consent ?? false, _accountBusy, note?.Item1, note?.Item2 ?? false)
        {
            NeedsDiscord = _account is { Discord: false } && _accountRefused is null or { Code: "DISCORD_REQUIRED" },
        };
    }

    // ---- the store ------------------------------------------------------------------------

    /// <summary>Another game signed in or out, or took the consent: this launcher follows.</summary>
    private void ReadAccount()
    {
        var stored = _store.Get(_identity.Base);
        if (stored.Readable)
        {
            SetAccount(stored.Account);
        }
        else
        {
            Note("the Infinity account of this computer cannot be read right now");
        }
    }

    /// <summary>The account as it is from now on (the store is the caller's). Another one leaves everything the last one had.</summary>
    private void SetAccount(InfinityAccount? next)
    {
        var other = false;
        InfinityAccount? was = null;
        Mutate(() =>
        {
            was = _account;
            other = was?.Name != next?.Name || was?.Secret != next?.Secret;
            if (other || was?.Discord != next?.Discord)
            {
                _accountRefused = null;
            }
            _account = next;
            if (other)
            {
                _identityTokens.Clear();
                ClearFriendsAndReport();
                _accountNote = null;
            }
        });
        if (other)
        {
            Note(next is null ? $"{was?.Name}: signed out" : $"signed in as {next.Name}");
            _ = _presence.LeaveAsync();
            _ = _network.LeaveAsync();
        }
        if (was != next)
        {
            _friendsWake.Set();
            _networkWake.Set();
        }
    }

    /// <summary>What the Identity Provider holds of the consent: kept in the store too, for the other games.</summary>
    private void KeepConsent(bool accepted, string? version)
    {
        InfinityAccount? account;
        lock (_gate)
        {
            account = _account;
        }
        if (account is null)
        {
            return;
        }
        var now = account with { Consent = accepted, PrivacyVersion = accepted ? version ?? account.PrivacyVersion : "" };
        if (now == account)
        {
            return;
        }
        if (!_store.Put(_identity.Base, now))
        {
            Note("the consent could not be kept for the other Infinity games");
        }
        SetAccount(now);
    }

    /// <summary>Follows the store, and tells friends whether this player is in a game.</summary>
    private async Task AccountLoopAsync(CancellationToken life)
    {
        (string Token, string Server)? told = null;
        Player? known = null;
        long next = 0, ask = 0;
        while (!life.IsCancellationRequested)
        {
            try
            {
                if (_store.Changed())
                {
                    ReadAccount();
                }
                if (Ident() is { } me && me != known && !Profile.Consent && _clock.GetTimestamp() >= ask)
                {
                    // The consent may have been given in another game: the Identity Provider says so when it is signed in to.
                    known = me;
                    try
                    {
                        await _network.GetAsync(me with { Server = "" }, life).ConfigureAwait(false);
                    }
                    catch (ApiException e)
                    {
                        Note($"the account could not be checked: {e.Message}");
                        if (e.Kind is ApiError.Transient or ApiError.Limited)
                        {
                            known = null;
                            ask = _clock.GetTimestamp() + (30 * _clock.TimestampFrequency);
                        }
                    }
                }
                var who = SeatedApi() is not null ? Consenting() : null;
                if ((who is not null || told is not null) && _clock.GetTimestamp() >= next)
                {
                    try
                    {
                        if (who is { } playing)
                        {
                            var token = await _network.GetAsync(playing with { Server = "" }, life).ConfigureAwait(false);
                            if (told != (token, playing.Server))
                            {
                                told = (token, playing.Server);
                                await _identity.ActivityAsync(token, NetworkGame, playing.Server, joinable: false, life).ConfigureAwait(false);
                            }
                        }
                        else if (told is { } last)
                        {
                            told = null;
                            await _identity.ActivityEndAsync(last.Token, life).ConfigureAwait(false);
                        }
                    }
                    catch (ApiException e)
                    {
                        if (e.Kind == ApiError.SignedOut && told is { } gone)
                        {
                            _network.Forget(gone.Token);
                        }
                        told = null;
                        next = _clock.GetTimestamp() + (30 * _clock.TimestampFrequency);
                    }
                }
                await Task.Delay(AccountCheck, _clock, life).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (life.IsCancellationRequested)
            {
                return;
            }
        }
    }

    // ---- the Identity Provider ------------------------------------------------------------

    private async Task<string> NetworkSignInAsync(Player who)
    {
        try
        {
            var presence = await _identity.PresenceAsync(who.Name, who.Secret, _life.Token).ConfigureAwait(false);
            if (presence.PrivacyAccepted is { } accepted && Same(who))
            {
                KeepConsent(accepted, presence.PrivacyVersion);
            }
            return presence.Token;
        }
        catch (ApiException e)
        {
            AccountRefused(who, e);
            throw;
        }
    }

    private bool Same(Player who)
    {
        lock (_gate)
        {
            return _account is { } a && a.Name == who.Name && a.Secret == who.Secret;
        }
    }

    /// <summary>A refusal only the player can settle: said on the account, and nothing is asked again until they do.</summary>
    private void AccountRefused(Player who, ApiException e)
    {
        ConsentRefused(e);
        if (e.Code is "PIN_WRONG" or "PROFILE_NOT_FOUND" or "DISCORD_REQUIRED" && Same(who))
        {
            Note($"{who.Name}: {e.Code}");
            Mutate(() =>
            {
                _accountRefused = (e.Code, e.Message);
                _identityTokens.Clear();
                ClearFriendsAndReport();
            });
        }
    }

    /// <summary>A token that lets <paramref name="who"/> in on their server; the one in hand while it is young, or a new one.</summary>
    private async Task<IdentityToken> IdentityTokenAsync(Player who, bool fresh, CancellationToken cancel)
    {
        lock (_gate)
        {
            if (!fresh && _identityTokens.TryGetValue(who, out var held) && _clock.GetElapsedTime(held.At) < held.Token.RenewAfter)
            {
                return held.Token;
            }
        }
        for (var again = false; ; again = true)
        {
            var presence = await _network.GetAsync(who with { Server = "" }, cancel).ConfigureAwait(false);
            try
            {
                var at = _clock.GetTimestamp();
                var token = await _identity.TokenAsync(presence, who.Server, cancel).ConfigureAwait(false);
                lock (_gate)
                {
                    _identityTokens[who] = (token, at);
                }
                return token;
            }
            catch (ApiException e) when (e.Kind == ApiError.SignedOut && !again)
            {
                _network.Forget(presence);
            }
            catch (ApiException e)
            {
                AccountRefused(who, e);
                throw;
            }
        }
    }

    // ---- sign in with Discord, link, sign out, delete ---------------------------------------

    public void BeginSignIn() => StartSignIn(link: false);

    public void LinkDiscord() => StartSignIn(link: true);

    private void StartSignIn(bool link)
    {
        if (Session.Busy)
        {
            Mutate(() => _signIn = SignInView.None with { Error = Strings.StopBeforeAccount });
            return;
        }
        DiscordSignIn run;
        InfinityAccount? account;
        CancellationTokenSource cancel;
        lock (_gate)
        {
            account = link ? _account : null;
            if (_signInRun is not null || (link && account is null))
            {
                return;
            }
            cancel = CancellationTokenSource.CreateLinkedTokenSource(_life.Token);
            run = new DiscordSignIn(_identity, _clock, _options.OpenPage ?? OpenPage, view => Mutate(() => _signIn = view));
            _signInRun = (run, cancel);
        }
        _ = Task.Run(() => SignInAsync(run, account, cancel), CancellationToken.None);
    }

    public bool ChooseGamertag(string name)
    {
        lock (_gate)
        {
            return _signInRun?.Run.Choose(name) == true;
        }
    }

    public void CancelSignIn()
    {
        lock (_gate)
        {
            _signInRun?.Cancel.Cancel();
        }
        Mutate(() => _signIn = _signInRun is null ? SignInView.None : _signIn);
    }

    private async Task SignInAsync(DiscordSignIn run, InfinityAccount? link, CancellationTokenSource cancel)
    {
        string? error = null;
        try
        {
            var account = await run.RunAsync(DeviceLabel, link, cancel.Token).ConfigureAwait(false);
            if (!_store.Put(_identity.Base, account))
            {
                Note("the account could not be kept on this computer: it holds until the launcher closes");
            }
            SetAccount(account);
            try
            {
                // What the Identity Provider holds of the consent decides whether "Our Rules" comes next.
                await _network.GetAsync(new Player("", account.Name, account.Secret), cancel.Token).ConfigureAwait(false);
            }
            catch (ApiException e)
            {
                Note($"signed in, but: {e.Message}");
            }
        }
        catch (ApiException e)
        {
            error = e.Message;
        }
        catch (OperationCanceledException)
        {
            // the player left the page, or the launcher closes
        }
        lock (_gate)
        {
            _signInRun = null;
        }
        cancel.Dispose();
        Mutate(() => _signIn = SignInView.None with { Error = error });
    }

    /// <summary>What this device is called in the account's list of devices: the launcher and the system, never the computer's name.</summary>
    private static string DeviceLabel => Platform.WineHost.Detected ? "ForzaMP (Linux)" : "ForzaMP (Windows)";

    private void OpenPage(Uri page)
    {
        try
        {
            Process.Start(new ProcessStartInfo(page.AbsoluteUri) { UseShellExecute = true })?.Dispose();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            Note($"the browser did not open: {e.Message}"); // the page shows the address too
        }
    }

    public Task SignOutAsync() => AccountActionAsync(async account =>
    {
        // This device's key stops working for good, so it is let go at the Identity Provider too when it answers.
        string? token = null;
        if (InfinityAccount.IsDeviceKey(account.Secret))
        {
            try
            {
                token = await _network.GetAsync(new Player("", account.Name, account.Secret), _life.Token).ConfigureAwait(false);
            }
            catch (ApiException e)
            {
                Note($"signing out here only: {e.Message}");
            }
        }
        ForgetAccount(account);
        if (token is not null)
        {
            try
            {
                await _identity.DeviceRemoveAsync(token, account.Secret[2..10], _life.Token).ConfigureAwait(false);
            }
            catch (ApiException e)
            {
                Note($"signed out here; the device's key stays until it is removed elsewhere: {e.Message}");
            }
        }
        SetAccount(null);
        return Strings.SignedOutHere;
    });

    public Task DeleteAccountAsync() => AccountActionAsync(async account =>
    {
        // What the server in use keeps goes first, while there is still an account to ask with.
        if (Ident() is { } who)
        {
            try
            {
                var token = await IdentityTokenAsync(who, fresh: false, _life.Token).ConfigureAwait(false);
                await Api().DeleteProfileAsync(account.Name, token.Value, _life.Token).ConfigureAwait(false);
            }
            catch (ApiException e)
            {
                Note($"what {ClientConfig.ServerBase(Settings.Server)} keeps of {account.Name} could not be deleted: {e.Message}");
            }
        }
        await _identity.DeleteAsync(account, _life.Token).ConfigureAwait(false);
        ForgetAccount(account);
        SetAccount(null);
        return Strings.AccountDeleted(account.Name);
    });

    private async Task AccountActionAsync(Func<InfinityAccount, Task<string>> run)
    {
        InfinityAccount? account;
        lock (_gate)
        {
            account = _account;
        }
        if (account is null || Profile.Working)
        {
            return;
        }
        if (Session.Busy)
        {
            Mutate(() => _accountNote = (Strings.StopBeforeAccount, true));
            return;
        }
        Mutate(() => (_accountBusy, _accountNote) = (true, null));
        (string, bool) note;
        try
        {
            note = (await Task.Run(() => run(account)).ConfigureAwait(false), false);
        }
        catch (Exception e) when (e is ApiException or LauncherException)
        {
            note = (e.Message, true);
        }
        catch (OperationCanceledException)
        {
            note = (Strings.CantReachNow, true);
        }
        Mutate(() => (_accountBusy, _accountNote) = (false, note));
    }

    /// <summary>Out of the store (so out of every game of the network), and out of the game's session file.</summary>
    private void ForgetAccount(InfinityAccount account)
    {
        if (!_store.Remove(_identity.Base, account.Name))
        {
            throw new LauncherException(Strings.AccountNotForgotten);
        }
        var s = Settings;
        var target = _targets.Get(s.Target);
        if (GameFinder.Detect(target, s.Game) is { } install)
        {
            try
            {
                target.ForgetSession(install);
            }
            catch (LauncherException e)
            {
                Note($"clearing the game session in the game's session file: {e.Message}");
            }
        }
    }
}
