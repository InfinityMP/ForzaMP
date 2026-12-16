// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Input;
using ForzaMP.Core;
using ForzaMP.Core.Identity;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// The player's Infinity account, as Settings › Profile shows it and the setup's sign-in page gets one: Discord in the
/// browser with a code to compare, then a gamertag for a new player. Nothing about it changes while playing.
/// </summary>
public sealed class AccountForm : ObservableObject
{
    private readonly ShellViewModel _shell;
    private SignInView _seen = SignInView.None;
    private string _gamertag = "";

    public AccountForm(ShellViewModel shell)
    {
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        SignInCommand = new RelayCommand(() => _shell.Navigate(SetupViewModel.Account(_shell)), () => CanChange);
        SignOutCommand = RelayCommand.Async(SignOutAsync, () => CanChange);
        DeleteCommand = RelayCommand.Async(DeleteAsync, () => CanChange);
        Refresh();
    }

    public Strings S => _shell.S;

    private ILauncher Launcher => _shell.Launcher;

    private ProfileView Profile => Launcher.Profile;

    private SignInView Flow => Launcher.SignIn;

    // ── the account ──

    public bool SignedIn => Profile.SignedIn;

    /// <summary>There is an account on this device, working or not.</summary>
    public bool HasAccount => Profile.Name.Length > 0;

    public string Name => HasAccount ? Profile.Name : S["settings.profile.none"];

    private bool Link => HasAccount && Profile.NeedsDiscord;

    /// <summary>Signing in is what is missing: no account, or one the network no longer takes as it is.</summary>
    public bool ShowSignIn => !SignedIn || Link;

    public string SignInLabel => S[Link ? "settings.profile.link" : "settings.profile.sign_in"];

    public string SignInCaption => S[Link ? "settings.profile.link_caption" : "settings.profile.sign_in_caption"];

    /// <summary>Under the name: how the last action went, else what the account is.</summary>
    public string Note => Profile.Message ?? S[SignedIn ? "settings.profile.signed_in" : "settings.profile.none_note"];

    public bool NoteIsError => Profile.MessageIsError;

    public bool CanChange => !Launcher.Session.Busy && !Profile.Working && !Flow.Running;

    public ICommand SignInCommand { get; }

    public ICommand SignOutCommand { get; }

    public ICommand DeleteCommand { get; }

    private async Task SignOutAsync()
    {
        if (await _shell.ConfirmAsync(S["settings.profile.sign_out_title"], S["settings.profile.sign_out_body"], S["settings.profile.sign_out"]).ConfigureAwait(true))
        {
            await Launcher.SignOutAsync().ConfigureAwait(true);
        }
    }

    private async Task DeleteAsync()
    {
        var body = S.Format("settings.profile.delete_body", ("name", Profile.Name));
        if (await _shell.ConfirmAsync(S["settings.profile.delete_title"], body, S["settings.profile.delete_yes"]).ConfigureAwait(true))
        {
            await Launcher.DeleteAccountAsync().ConfigureAwait(true);
        }
    }

    // ── signing in ──

    public bool Running => Flow.Running;

    /// <summary>What the sign-in page shows: "start", "code" (Discord is open in the browser), "name" (a new player's gamertag).</summary>
    public string Page => Flow.Phase switch
    {
        SignInPhase.Waiting or SignInPhase.Confirming => "code",
        SignInPhase.Choosing or SignInPhase.Finishing => "name",
        _ => "start",
    };

    public bool Choosing => Flow.Phase == SignInPhase.Choosing;

    public string Code => Flow.Code;

    public string Address => Flow.Url?.AbsoluteUri ?? "";

    public string CodeNote => S[Flow.Phase == SignInPhase.Confirming ? "setup.sign_in.confirm" : "setup.sign_in.waiting"];

    /// <summary>Why the last sign-in failed, or why the account needs one.</summary>
    public string Error => Flow.Error ?? (HasAccount && !SignedIn ? Profile.Message ?? "" : "");

    public string Welcome => S.Format("setup.gamertag.text", ("name", Flow.DiscordName));

    public string Gamertag
    {
        get => _gamertag;
        set
        {
            var clean = new string([.. (value ?? "").Where(ch => !char.IsWhiteSpace(ch)).Take(ForzaMP.Core.Gamertag.MaxLength)]);
            if (Set(ref _gamertag, clean))
            {
                RaiseAll();
                CommandManager.InvalidateRequerySuggested();
            }
            else if (clean != value)
            {
                Raise(); // the box shows what was kept
            }
        }
    }

    public bool GamertagValid => Links.ValidName(_gamertag);

    /// <summary>Why the Identity Provider refused the gamertag in the box; null once another is typed.</summary>
    private string? Refused => _gamertag == Flow.Suggested ? Flow.Error : null;

    public bool GamertagIsError => Refused is not null || (_gamertag.Length > 0 && !GamertagValid);

    public string GamertagNote => Refused ?? CoreStrings.GamertagRule;

    /// <summary>Discord in the browser: a new sign-in, or a link for an account from before it.</summary>
    public void Start()
    {
        if (Link)
        {
            Launcher.LinkDiscord();
        }
        else
        {
            Launcher.BeginSignIn();
        }
    }

    public void OpenPage() => Links.Open(_shell, Address);

    public void Choose() => Launcher.ChooseGamertag(_gamertag);

    public void Cancel() => Launcher.CancelSignIn();

    /// <summary>The launcher's state changed.</summary>
    public void Refresh()
    {
        var now = Flow;
        if (now != _seen && now.Phase == SignInPhase.Choosing)
        {
            _gamertag = now.Suggested;
        }
        _seen = now;
        RaiseAll();
    }
}
