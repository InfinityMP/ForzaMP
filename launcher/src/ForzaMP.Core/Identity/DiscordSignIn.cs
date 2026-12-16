// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Identity;

public enum SignInPhase
{
    /// <summary>None runs. <see cref="SignInView.Error"/> says how the last one failed.</summary>
    Idle,
    Starting,

    /// <summary>The browser is open (or the code is typed on a phone): the player signs in at Discord.</summary>
    Waiting,

    /// <summary>The browser asks whether the code is the one shown here.</summary>
    Confirming,

    /// <summary>A new player: the gamertag is theirs to pick.</summary>
    Choosing,
    Finishing,
}

/// <summary>What the sign-in pages show. Holds nothing secret.</summary>
/// <param name="Code">The code to compare with the browser's ("K7Q2-M9XD").</param>
/// <param name="Suggested">A free gamertag made from the Discord name.</param>
public sealed record SignInView(SignInPhase Phase, string Code = "", Uri? Url = null, string Suggested = "", string DiscordName = "", string? Error = null)
{
    public static SignInView None { get; } = new(SignInPhase.Idle);

    public bool Running => Phase != SignInPhase.Idle;
}

/// <summary>
/// One "Sign in with Discord", from the code to the account: the Identity Provider gives a code and a page, the player
/// signs in there, and this asks how far they are until it is done. A new player picks a gamertag on the way
/// (<see cref="Choose"/>). Run it once; cancel to drop it (the Identity Provider lets it lapse).
/// </summary>
/// <param name="open">Opens the page in the browser.</param>
/// <param name="show">The view changed (any thread).</param>
internal sealed class DiscordSignIn(IdentityApi api, TimeProvider clock, Action<Uri> open, Action<SignInView> show)
{
    private readonly Lock _gate = new();
    private TaskCompletionSource<string>? _choice;

    /// <summary>The player's gamertag, while <see cref="SignInPhase.Choosing"/>. False when none is asked for or it cannot be one.</summary>
    public bool Choose(string name)
    {
        lock (_gate)
        {
            return InfinityAccount.ValidName(name) && _choice?.TrySetResult(name) == true;
        }
    }

    /// <summary>Signs in, or with <paramref name="link"/> ties that gamertag to a Discord account. Throws <see cref="ApiException"/> when it fails.</summary>
    public async Task<InfinityAccount> RunAsync(string device, InfinityAccount? link, CancellationToken cancel)
    {
        show(new SignInView(SignInPhase.Starting));
        var start = link is null
            ? await api.BeginAsync(device, cancel).ConfigureAwait(false)
            : await api.BeginLinkAsync(device, link, cancel).ConfigureAwait(false);
        var view = new SignInView(SignInPhase.Waiting, start.Code, start.Url);
        show(view);
        open(start.Url);
        var began = clock.GetTimestamp();
        while (true)
        {
            await Task.Delay(start.Interval, clock, cancel).ConfigureAwait(false);
            if (clock.GetElapsedTime(began) > start.Lifetime)
            {
                throw Expired();
            }
            SignInStep step;
            try
            {
                step = await api.PollAsync(start.PollToken, cancel).ConfigureAwait(false);
            }
            catch (ApiException e) when (e.Kind is ApiError.Transient or ApiError.Limited)
            {
                continue; // asked again at the next turn: the code lapses by itself
            }
            switch (step)
            {
                case SignInStep.Confirming when view.Phase != SignInPhase.Confirming:
                    show(view = view with { Phase = SignInPhase.Confirming });
                    break;
                case SignInStep.Waiting when view.Phase != SignInPhase.Waiting:
                    show(view = view with { Phase = SignInPhase.Waiting });
                    break;
                case SignInStep.Choose choose:
                    return Account(await FinishAsync(start, choose, cancel).ConfigureAwait(false), null);
                case SignInStep.Done done:
                    return Account(done, link);
                case SignInStep.Failed failed:
                    throw failed.Why;
            }
        }
    }

    /// <summary>Asks for a gamertag until one is taken: a refused one is asked for again, with why.</summary>
    private async Task<SignInStep.Done> FinishAsync(SignInStart start, SignInStep.Choose choose, CancellationToken cancel)
    {
        string? error = null;
        while (true)
        {
            var choice = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
            lock (_gate)
            {
                _choice = choice;
            }
            show(new SignInView(SignInPhase.Choosing, Suggested: choose.Suggested, DiscordName: choose.DiscordName, Error: error));
            var name = await choice.Task.WaitAsync(cancel).ConfigureAwait(false);
            show(new SignInView(SignInPhase.Finishing, Suggested: name, DiscordName: choose.DiscordName));
            try
            {
                return await api.FinishAsync(start.PollToken, name, cancel).ConfigureAwait(false);
            }
            catch (ApiException e) when (e.Code is not ("SIGN_IN_NOT_FOUND" or "SIGN_IN_STATE"))
            {
                error = e.Message;
                choose = choose with { Suggested = name };
            }
        }
    }

    private static InfinityAccount Account(SignInStep.Done done, InfinityAccount? link)
    {
        // A link gives nothing new: the gamertag keeps what signs it in.
        var secret = done.Secret ?? link?.Secret ?? throw ApiException.Transient(Strings.BadAnswer);
        return new InfinityAccount(done.Name, secret, link?.Consent ?? false, link?.PrivacyVersion ?? "", Discord: true);
    }

    private static ApiException Expired() => new(ApiError.Refused, Strings.SignInExpired) { Code = "EXPIRED" };
}
