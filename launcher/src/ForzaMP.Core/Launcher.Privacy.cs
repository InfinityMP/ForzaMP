// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>
/// The consent (18+, the privacy policy), kept by the Identity Provider for the whole network: given in one game, it holds
/// in all of them. Its policy is Markdown, shown inside the launcher; the version of the text shown is what the player
/// accepts. Until then nothing of the player's reaches a server, and the Identity Provider gives no token for one.
/// </summary>
public sealed partial class Launcher
{
    /// <summary>The version of the policy last shown (under <see cref="_gate"/>): what an acceptance names.</summary>
    private string? _shownPolicy;

    /// <summary>The consent is missing there (the policy changed, or it was withdrawn in another game): the page asks for it again.</summary>
    private void ConsentRefused(ApiException e)
    {
        if (e.Code != "PRIVACY_REQUIRED" || !Profile.Consent)
        {
            return;
        }
        lock (_gate)
        {
            _shownPolicy = null;
        }
        KeepConsent(false, null);
        Note("the consent to the privacy policy is asked for again");
    }

    public async Task<PrivacyPolicy> GetPrivacyPolicyAsync()
    {
        try
        {
            if (await Api(_identity.Base).PrivacyTextAsync(_life.Token).ConfigureAwait(false) is not var (markdown, version))
            {
                return PrivacyPolicy.None(Strings.PrivacyUnreachable);
            }
            lock (_gate)
            {
                _shownPolicy = version;
            }
            return new PrivacyPolicy(markdown, version, true, _identity.Base + "/privacy", null);
        }
        catch (Exception e) when (e is ApiException or OperationCanceledException)
        {
            Note($"privacy policy: {e.Message}");
            return PrivacyPolicy.None(Strings.PrivacyUnreachable);
        }
    }

    public async Task SetConsentAsync(bool accepted)
    {
        Player who;
        string? version;
        lock (_gate)
        {
            if (_account is not { } account)
            {
                return;
            }
            who = new Player("", account.Name, account.Secret);
            version = _shownPolicy;
        }
        Mutate(() => (_accountBusy, _accountNote) = (true, null));
        (string, bool)? note = null;
        try
        {
            if (accepted && version is null)
            {
                version = (await GetPrivacyPolicyAsync().ConfigureAwait(false)).Version ?? throw ApiException.Transient(Strings.PrivacyUnreachable);
            }
            var token = await _network.GetAsync(who, _life.Token).ConfigureAwait(false);
            try
            {
                await _identity.ConsentAsync(token, accepted, version, _life.Token).ConfigureAwait(false);
            }
            catch (ApiException e) when (e.Kind == ApiError.SignedOut)
            {
                _network.Forget(token);
                token = await _network.GetAsync(who, _life.Token).ConfigureAwait(false);
                await _identity.ConsentAsync(token, accepted, version, _life.Token).ConfigureAwait(false);
            }
            await Task.Run(() => KeepConsent(accepted, version)).ConfigureAwait(false);
            Note(accepted ? "privacy policy accepted" : "consent withdrawn");
            if (!accepted)
            {
                await _presence.LeaveAsync().ConfigureAwait(false);
                Mutate(ClearFriendsAndReport);
            }
        }
        catch (ApiException e)
        {
            Note($"consent: {e.Message}");
            if (e.Code == "PRIVACY_VERSION")
            {
                lock (_gate)
                {
                    _shownPolicy = null; // read again: the next acceptance names the version that is current now
                }
            }
            note = (e.Kind == ApiError.Transient ? Strings.ConsentNotStored : e.Message, true);
        }
        catch (OperationCanceledException)
        {
            note = (Strings.ConsentNotStored, true);
        }
        Mutate(() => (_accountBusy, _accountNote) = (false, note));
        _friendsWake.Set();
        _networkWake.Set();
    }
}
