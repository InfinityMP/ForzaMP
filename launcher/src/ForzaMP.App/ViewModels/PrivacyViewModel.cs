// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Input;
using ForzaMP.Core;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// The privacy policy, read inside the launcher (never a browser): the Infinity network's
/// (Markdown) rendered by Views/Settings/MarkdownView. The launcher has no text of its own: a note says why
/// there is none to show, and nothing stands in for it. And, under the text, its acceptance ("I'm 18 or older and I accept the
/// privacy policy"): given or withdrawn here, at once, stored with the account. The one privacy
/// component (view: Views/Settings/PrivacyPolicyPanel.xaml), the content of the welcome flow's consent
/// page; Settings › Online's Privacy Policy row opens that same page alone (SetupViewModel.PrivacyPolicy).
/// Not a page by itself (it is a PageViewModel for the shell, the strings and the launcher it needs). A link of
/// the text is a row; it opens (in the browser) only when chosen.
/// </summary>
public sealed class PrivacyViewModel : PageViewModel
{
    private PrivacyPolicy? _policy;

    public PrivacyViewModel(ShellViewModel shell)
        : base(shell)
    {
        LinkCommand = new RelayCommand(url => Links.Open(Shell, url as string));
        RelayCommand.Async(LoadAsync).Execute(null);
    }

    public bool Loading => _policy is null;

    public string Markdown => _policy?.Markdown ?? "";

    /// <summary>Whose policy it is (nothing when there is none).</summary>
    public string Source => _policy is { FromServer: true }
        ? S["privacy.from_network"]
        : "";

    /// <summary>Why there is no policy to show (it could not be reached).</summary>
    public string Note => _policy?.Note ?? "";

    /// <summary>The first characters of the version a consent would name.</summary>
    public string Version => _policy?.Version is { Length: >= 12 } version ? S.Format("privacy.version", ("version", version[..12])) : "";

    public ICommand LinkCommand { get; }

    // ── the acceptance, under the text ──

    /// <summary>A line over the text (the consent step: "You are signed in on …. One last thing").</summary>
    public string Lead { get; init; } = "";

    /// <summary>There is an account to keep a consent with.</summary>
    public bool ShowAccept => Launcher.Profile.SignedIn;

    /// <summary>No account yet: what to do first.</summary>
    public string NoProfileText => S["setup.done.online_no_profile_detail"];

    public bool CanChange => !Launcher.Session.Busy && !Launcher.Profile.Working;

    /// <summary>The account's consent. Set: given or withdrawn at once (the switch shows what was kept).</summary>
    public bool Accepted
    {
        get => Launcher.Profile.Consent;
        set
        {
            if (value != Launcher.Profile.Consent)
            {
                RelayCommand.Async(async () =>
                {
                    await Launcher.SetConsentAsync(value).ConfigureAwait(true);
                    RaiseAccept();
                }).Execute(null);
            }
        }
    }

    /// <summary>Under the switch: why it was not stored; else what off does, or that it waits.</summary>
    public string AcceptCaption => !Accepted && Launcher.Profile is { MessageIsError: true, Message: { Length: > 0 } why } ? why
        : S[Accepted ? "settings.privacy.adult_caption" : "settings.privacy.review_caption"];

    /// <summary>For Settings › Online's row: accepted.</summary>
    public static bool IsAccepted(ILauncher launcher) =>
        (launcher ?? throw new ArgumentNullException(nameof(launcher))) .Profile is { SignedIn: true, Consent: true };

    private void RaiseAccept()
    {
        Raise(nameof(Accepted));
        Raise(nameof(AcceptCaption));
        Raise(nameof(ShowAccept));
        Raise(nameof(CanChange));
    }


    private async Task LoadAsync()
    {
        _policy = await Launcher.GetPrivacyPolicyAsync().ConfigureAwait(true);
        RaiseAll();
    }

    /// <summary>The text does not follow the launcher's state; the switch under it does.</summary>
    public override void OnStateChanged() => RaiseAccept();

}
