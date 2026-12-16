// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Identity;

/// <summary>
/// The launcher's presence at one place (the Identity Provider, or a game server): at most one token, and at most one
/// sign-in under way, shared by every loop that needs it. A token nobody holds would show the player online until it
/// lapses, so one that is let go is always ended, also when its sign-in answers only afterwards.
/// </summary>
/// <param name="signIn">Signs in; its failure goes to everyone who waits, and the next caller tries again.</param>
/// <param name="end">Ends a token there. Best effort: never throws.</param>
internal sealed class SharedSignIn<TWho>(Func<TWho, Task<string>> signIn, Func<TWho, string, Task> end)
    where TWho : notnull
{
    private readonly Lock _gate = new();
    private (TWho Who, Task<string> Token)? _held;
    private bool _closed;

    /// <summary>The token of <paramref name="who"/>. A caller that gives up stops waiting; the sign-in goes on for the others.</summary>
    public Task<string> GetAsync(TWho who, CancellationToken cancel)
    {
        Task<string> token;
        (TWho Who, Task<string> Token)? left = null;
        lock (_gate)
        {
            if (_closed)
            {
                throw ApiException.Refused(Strings.SignedOut);
            }
            if (_held is { } held && held.Who.Equals(who) && !held.Token.IsFaulted && !held.Token.IsCanceled)
            {
                token = held.Token;
            }
            else
            {
                left = _held;
                token = Task.Run(() => signIn(who), CancellationToken.None);
                _held = (who, token);
            }
        }
        _ = EndAsync(left);
        return token.WaitAsync(cancel);
    }

    /// <summary><paramref name="token"/> is gone there (it restarted, or forgot it): the next caller signs in again.</summary>
    public void Forget(string token)
    {
        lock (_gate)
        {
            if (_held is { Token.IsCompletedSuccessfully: true } held && held.Token.Result == token)
            {
                _held = null;
            }
        }
    }

    /// <summary>Forgets whatever token is held, without ending it.</summary>
    public void Forget()
    {
        lock (_gate)
        {
            if (_held is { Token.IsCompleted: true })
            {
                _held = null;
            }
        }
    }

    /// <summary>Signs out. <paramref name="close"/>: for good, nothing signs in after it.</summary>
    public Task LeaveAsync(bool close = false)
    {
        (TWho Who, Task<string> Token)? left;
        lock (_gate)
        {
            (left, _held) = (_held, null);
            _closed |= close;
        }
        return EndAsync(left);
    }

    private async Task EndAsync((TWho Who, Task<string> Token)? left)
    {
        if (left is not { } was)
        {
            return;
        }
        string token;
        try
        {
            token = await was.Token.ConfigureAwait(false);
        }
        catch (Exception e) when (e is ApiException or OperationCanceledException or LauncherException)
        {
            return; // it never signed in
        }
        await end(was.Who, token).ConfigureAwait(false);
    }
}
