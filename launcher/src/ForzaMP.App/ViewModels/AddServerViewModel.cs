// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Input;
using ForzaMP.App.Input;
using ForzaMP.Core.Servers;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// Settings › Servers › Add a Server: a server on a VM (or another PC) by its address and the management token pasted
/// once (ADMIN_API.md §3: <c>cat /var/lib/forzamp-server/admin-token</c> on the VM). Plain http to an address that is not
/// private warns first, before the token is sent (ADMIN_API.md §1). The token is kept DPAPI-encrypted in client.toml.
/// </summary>
public sealed class AddServerViewModel : PageViewModel
{
    private string _address = "";
    private string _token = "";
    private string? _note;
    private bool _busy;

    public AddServerViewModel(ShellViewModel shell)
        : base(shell) => AddCommand = RelayCommand.Async(AddAsync, () => !_busy && _address.Trim().Length > 0 && _token.Trim().Length > 0);

    public string Title => S["srvadmin.add.title"];

    public override IReadOnlyList<Hint> Hints => [new Hint(PadButton.B, S["hint.back"]), new Hint(PadButton.A, S["hint.ok"])];

    public override PageViewModel? Recreate() => new AddServerViewModel(Shell) { Address = _address, Token = _token };

    public string Address
    {
        get => _address;
        set
        {
            if (Set(ref _address, value ?? ""))
            {
                Raise(nameof(HttpWarning));
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public string Token
    {
        get => _token;
        set
        {
            if (Set(ref _token, value ?? ""))
            {
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    /// <summary>Shown while the typed address is plain http to a public address.</summary>
    public bool HttpWarning => _address.Trim().Length > 0 && Launcher.ServerAdmin.NeedsHttpWarning(_address);

    public bool Busy => _busy;

    public string Note => _note ?? "";

    public ICommand AddCommand { get; }

    private async Task AddAsync()
    {
        var accepted = false;
        if (HttpWarning)
        {
            accepted = await Shell.ConfirmAsync(S["srvadmin.http.title"], S["srvadmin.http.body"], S["srvadmin.http.yes"], S["common.cancel"]).ConfigureAwait(true);
            if (!accepted)
            {
                return;
            }
        }
        (_busy, _note) = (true, null);
        RaiseAll();
        var result = await Launcher.ServerAdmin.AddAsync(_address, _token, accepted).ConfigureAwait(true);
        _busy = false;
        if (result.Ok)
        {
            if (ReferenceEquals(Shell.Page, this))
            {
                Shell.GoBack();
                Shell.Navigate(new ServerAdminViewModel(Shell, result.Value!.Id));
            }
            return;
        }
        _note = result.Error!.Message;
        RaiseAll();
    }
}
