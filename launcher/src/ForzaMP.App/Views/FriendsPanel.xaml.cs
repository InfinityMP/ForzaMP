// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using ForzaMP.App.Controls;
using ForzaMP.App.ViewModels;

namespace ForzaMP.App.Views;

public partial class FriendsPanel : UserControl
{
    /// <summary>
    /// The same content inside another page's pane (the overlay's Friends entry): no header, no panel background, no room
    /// for the panel's own hint bar. The view model is the shell's one friends panel either way.
    /// </summary>
    public static readonly DependencyProperty InPaneProperty = Dp.Register<FriendsPanel, bool>(nameof(InPane), false, (d, _) => ((FriendsPanel)d).ApplyPlace());

    public FriendsPanel() => InitializeComponent();

    public bool InPane
    {
        get => (bool)GetValue(InPaneProperty);
        set => SetValue(InPaneProperty, value);
    }

    private void ApplyPlace()
    {
        Header.Visibility = InPane ? Visibility.Collapsed : Visibility.Visible;
        Body.Margin = InPane ? new Thickness(0) : new Thickness(0, 0, 0, 112);
        if (InPane)
        {
            Frame.Background = Brushes.Transparent;
        }
        else
        {
            Frame.SetResourceReference(Border.BackgroundProperty, "Brush.Background");
        }
    }

    /// <summary>Enter in the field, or OK on the on-screen keyboard.</summary>
    private void OnSubmitted(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        (DataContext as FriendsPanelViewModel)?.Submit();
    }
}
