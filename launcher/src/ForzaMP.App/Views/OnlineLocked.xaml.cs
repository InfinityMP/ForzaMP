// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows;
using System.Windows.Controls;

namespace ForzaMP.App.Views;

/// <summary>
/// What a place that needs a server shows while there is none: a lock, <see cref="Title"/>,
/// <see cref="Text"/> and the "Configure online" button (the DataContext's <c>ConfigureOnlineCommand</c>).
/// </summary>
public partial class OnlineLocked : UserControl
{
    public static readonly DependencyProperty TitleProperty =
        DependencyProperty.Register(nameof(Title), typeof(string), typeof(OnlineLocked), new PropertyMetadata(""));

    public static readonly DependencyProperty TextProperty =
        DependencyProperty.Register(nameof(Text), typeof(string), typeof(OnlineLocked), new PropertyMetadata(""));


    public static readonly DependencyProperty ButtonTextProperty =
        DependencyProperty.Register(nameof(ButtonText), typeof(string), typeof(OnlineLocked), new PropertyMetadata(""));

    private ViewModels.ShellViewModel? _shell;

    public OnlineLocked()
    {
        InitializeComponent();
        Loaded += (_, _) => Follow(Application.Current?.MainWindow?.DataContext as ViewModels.ShellViewModel);
        Unloaded += (_, _) => Follow(null);
    }

    /// <summary>"Configure Online".</summary>
    public string ButtonText => (string)GetValue(ButtonTextProperty);

    private void Follow(ViewModels.ShellViewModel? shell)
    {
        if (_shell is not null)
        {
            _shell.StateChanged -= OnShellChanged;
        }
        _shell = shell;
        if (shell is not null)
        {
            shell.StateChanged += OnShellChanged;
        }
        Show();
    }

    private void OnShellChanged(object? sender, EventArgs e) => Show();


    private void Show()
    {
        SetValue(ButtonTextProperty, _shell?.OnlineLockLabel ?? "");
    }

    /// <summary>What lives on a server ("Friends live on a ForzaMP server").</summary>
    public string Title
    {
        get => (string)GetValue(TitleProperty);
        set => SetValue(TitleProperty, value);
    }

    /// <summary>One or two lines under it.</summary>
    public string Text
    {
        get => (string)GetValue(TextProperty);
        set => SetValue(TextProperty, value);
    }
}
