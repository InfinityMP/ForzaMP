// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;
using ForzaMP.App.Input;
using ForzaMP.App.ViewModels;

namespace ForzaMP.App.Views;

/// <summary>
/// Overlay mode's page (<see cref="OverlayViewModel"/>). Besides its layout: where the focus goes when the view model
/// asks (B in the pane, a player's actions), whether the focus is in the pane (the hints follow), and the parts the
/// overlay's animation moves (MainWindow.Overlay.cs): the picture's place (<see cref="PictureBounds"/>) and the list,
/// the pane and the header coming in.
/// </summary>
public partial class OverlayPage : UserControl
{
    /// <summary>The slots of <see cref="SetOverlayMotion"/>.</summary>
    public const int HeaderSlot = 0;
    public const int ListSlot = 1;
    public const int PaneSlot = 2;

    private OverlayViewModel? _vm;

    public OverlayPage()
    {
        InitializeComponent();
        DataContextChanged += (_, e) =>
        {
            if (_vm is not null)
            {
                _vm.FocusRequested -= OnFocusRequested;
            }
            _vm = e.NewValue as OverlayViewModel;
            if (_vm is not null)
            {
                _vm.FocusRequested += OnFocusRequested;
            }
        };
        AddHandler(GotFocusEvent, new RoutedEventHandler(OnAnyFocus), true);
    }

    private void OnAnyFocus(object sender, RoutedEventArgs e)
    {
        if (_vm is not null && e.OriginalSource is DependencyObject focused)
        {
            _vm.InPane = Inside(focused, Pane);
        }
    }

    private static bool Inside(DependencyObject element, DependencyObject container)
    {
        for (var at = element; at is not null; at = at is Visual ? VisualTreeHelper.GetParent(at) ?? LogicalTreeHelper.GetParent(at) : LogicalTreeHelper.GetParent(at))
        {
            if (ReferenceEquals(at, container))
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>After the pane has its new layout (a player's actions open or close): the focus where it was asked.</summary>
    private void OnFocusRequested(object? sender, OverlayFocusTarget target) =>
        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () =>
        {
            UpdateLayout();
            switch (target)
            {
                case OverlayFocusTarget.List:
                    FocusList();
                    break;
                case OverlayFocusTarget.Pane:
                    FocusNav.FocusDefault(PlayerPane.IsVisible ? PlayerPane : Pane);
                    break;
                case OverlayFocusTarget.Card:
                    var card = FocusNav.Stops(LobbyGrid).FirstOrDefault(s => s is FrameworkElement { DataContext: LobbyCard c } && ReferenceEquals(c, _vm?.LastCard));
                    if (card is null || !FocusNav.Focus(card))
                    {
                        FocusNav.FocusDefault(LobbyGrid);
                    }
                    break;
                case OverlayFocusTarget.LobbyTop:
                    // not FocusDefault: the grid's group would give back the stop it last had, which may have just gone
                    if (FocusNav.Stops(LobbyGrid).FirstOrDefault() is not { } top || !FocusNav.Focus(top))
                    {
                        FocusList();
                    }
                    LobbyGrid.ScrollToTop();
                    break;
            }
        });

    private bool FocusList() =>
        List.ItemContainerGenerator.ContainerFromItem(List.SelectedItem) is UIElement selected && FocusNav.Focus(selected);

    /// <summary>The page's first focus: Back to Game on the Game entry, else the entry on the list.</summary>
    public bool FocusStart()
    {
        UpdateLayout();
        return FocusNav.FocusDefault(this);
    }

    /// <summary>The game's picture as wide as the pane allows, up to 960 (16:9 at 540 high; a narrower pane crops its sides).</summary>
    private void OnGamePaneSize(object sender, SizeChangedEventArgs e) => Slot.Width = Math.Max(0, Math.Min(960, GamePane.ActualWidth));

    // ── the overlay animation (MainWindow.Overlay.cs drives it) ──

    /// <summary>The element the game's picture belongs to now: the Game pane's picture, else the small one at the top right.</summary>
    private FrameworkElement PictureHost => _vm?.IsGame != false ? Slot : Thumb;

    /// <summary>The corner radius of <see cref="PictureBounds"/>'s rectangle, in stage units.</summary>
    public double PictureRadius => PictureHost is Border { CornerRadius.TopLeft: var r } ? r : 20;

    /// <summary>Where the game's picture is drawn on this page, in <paramref name="relativeTo"/>'s units; null while it is not on the screen.</summary>
    public Rect? PictureBounds(Visual relativeTo)
    {
        var host = PictureHost;
        if (!host.IsVisible || host.ActualWidth <= 0 || host.ActualHeight <= 0 || !host.IsDescendantOf(relativeTo))
        {
            return null;
        }
        return host.TransformToAncestor(relativeTo).TransformBounds(new Rect(host.RenderSize));
    }

    /// <summary>
    /// One frame of the overlay animation: <paramref name="picture"/> is the page's own picture (the game's is drawn over
    /// it meanwhile); <paramref name="part"/> answers for <see cref="HeaderSlot"/>, <see cref="ListSlot"/> (it comes in
    /// from the left) and <see cref="PaneSlot"/> (the rest of the pane, from below). Only opacity and render transforms.
    /// </summary>
    public void SetOverlayMotion(double picture, Func<int, double> part)
    {
        ArgumentNullException.ThrowIfNull(part);
        PictureHost.Opacity = picture;
        Place(Header, part(HeaderSlot), 0, -30);
        var list = part(ListSlot);
        Place(List, list, -120, 0);
        Place(Rule, list, 0, 0);
        var pane = part(PaneSlot);
        Place(GameTitle, pane, 0, 30);
        Place(GameStatus, pane, 0, 30);
        Place(GameButtons, pane, 0, 40);
        Place(PaneHeading, pane, 0, 30);
        Place(Panes, pane, 0, 40);
    }

    /// <summary>
    /// The live game is drawn over the picture's place (a DWM thumbnail, over every pixel of WPF): the still picture
    /// under it is hidden, and shown again as the fallback when the live one goes.
    /// </summary>
    public void ShowLive(bool live)
    {
        foreach (var still in new[] { SlotPicture, ThumbPicture })
        {
            if (live)
            {
                still.Opacity = 0;
            }
            else
            {
                still.ClearValue(OpacityProperty);
            }
        }
    }

    /// <summary>The page as it always is: every part in its place.</summary>
    public void ClearOverlayMotion()
    {
        Slot.ClearValue(OpacityProperty);
        Thumb.ClearValue(OpacityProperty);
        foreach (var element in new FrameworkElement?[] { Header, List, Rule, GameTitle, GameStatus, GameButtons, PaneHeading, Panes })
        {
            if (element is null)
            {
                continue;
            }
            element.ClearValue(OpacityProperty);
            if (element.RenderTransform is TranslateTransform { IsFrozen: false } shift)
            {
                shift.X = 0;
                shift.Y = 0;
            }
        }
    }

    private static void Place(FrameworkElement? element, double presence, double dx, double dy)
    {
        if (element is null)
        {
            return;
        }
        if (element.RenderTransform is not TranslateTransform { IsFrozen: false } shift)
        {
            element.RenderTransform = shift = new TranslateTransform();
        }
        element.Opacity = presence;
        shift.X = (1 - presence) * dx;
        shift.Y = (1 - presence) * dy;
    }
}
