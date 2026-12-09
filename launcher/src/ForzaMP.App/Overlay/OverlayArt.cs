// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using ForzaMP.Core.Overlay;

namespace ForzaMP.App.Overlay;

/// <summary>
/// Pictures the overlay draws itself: the card that stands in for the game's picture when the
/// game sent none (plugin API 3, or no screen copy under Wine), so the shrink still reads; and the
/// demo's game picture (the launcher's own hero art) for the demo and the screenshot harness. 1280 x 720, as the mod's picture.
/// </summary>
internal static class OverlayArt
{
    private const int Width = 1280;
    private const int Height = 720;

    /// <summary>The launcher's font chain (Nunito, then the CJK fonts in the language's order): the caption is in the player's language.</summary>
    private static Typeface Face => Fonts.Face(FontWeights.ExtraBold);

    /// <summary>A dark card with the Play icon and the game's name: what shrinks into the Play tile when there is no picture.</summary>
    public static BitmapSource Placeholder(string title, string caption)
    {
        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            var all = new Rect(0, 0, Width, Height);
            dc.DrawRectangle(new LinearGradientBrush(Color.FromRgb(0x1D, 0x22, 0x3A), Color.FromRgb(0x0C, 0x0E, 0x18), new Point(0, 0), new Point(1, 1)), null, all);
            dc.PushClip(new RectangleGeometry(all));
            dc.DrawEllipse(new SolidColorBrush(Color.FromArgb(0x30, 0x2F, 0x6B, 0xFF)), null, new Point(1040, 90), 420, 420);
            dc.DrawEllipse(new SolidColorBrush(Color.FromArgb(0x24, 0x7A, 0x4D, 0xFF)), null, new Point(150, 720), 360, 360);
            dc.Pop();

            // the Play tile icon of Themes/Icons.xaml (a 24 x 24 line icon), large and centred
            if (Application.Current?.TryFindResource("Icon.Gamepad") is Geometry icon)
            {
                const double Scale = 13;
                dc.PushTransform(new TranslateTransform(Width / 2.0 - 12 * Scale, 300 - 12.5 * Scale));
                dc.PushTransform(new ScaleTransform(Scale, Scale));
                dc.DrawGeometry(null, new Pen(Brushes.White, 1.5) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round }, icon);
                dc.Pop();
                dc.Pop();
            }
            var name = Text(title.ToUpperInvariant(), 34, Brushes.White);
            dc.DrawText(name, new Point(64, 52));
            var note = Text(caption, 30, new SolidColorBrush(Color.FromArgb(0xB0, 0xFF, 0xFF, 0xFF)));
            dc.DrawText(note, new Point(64, 100));
        }
        return Render(visual);
    }

    /// <summary>
    /// The demo's game: the launcher's own welcome hero (Assets/Art/welcome-hero.jpg), cropped to fill 16:9 around its
    /// middle. No drawn HUD: it only has to read as "the game's picture".
    /// </summary>
    public static BitmapSource DemoGame()
    {
        var hero = new BitmapImage();
        hero.BeginInit();
        hero.CacheOption = BitmapCacheOption.OnLoad;
        hero.UriSource = new Uri("pack://application:,,,/Assets/Art/welcome-hero.jpg");
        hero.EndInit();
        hero.Freeze();
        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            var all = new Rect(0, 0, Width, Height);
            var scale = Math.Max(Width / (double)hero.PixelWidth, Height / (double)hero.PixelHeight);
            var (w, h) = (hero.PixelWidth * scale, hero.PixelHeight * scale);
            dc.PushClip(new RectangleGeometry(all));
            dc.DrawImage(hero, new Rect((Width - w) / 2, (Height - h) / 2, w, h));
            dc.Pop();
        }
        return Render(visual);
    }
    /// <summary>A PNG (or any picture WPF reads) as the frame; null when it cannot be read.</summary>
    public static BitmapSource? Load(string path)
    {
        try
        {
            var image = new BitmapImage();
            image.BeginInit();
            image.CacheOption = BitmapCacheOption.OnLoad;
            image.UriSource = new Uri(Path.GetFullPath(path));
            image.EndInit();
            image.Freeze();
            return image;
        }
        catch (Exception e) when (e is IOException or NotSupportedException or UnauthorizedAccessException or UriFormatException or ArgumentException)
        {
            return null;
        }
    }

    /// <summary>A picture as the mod would send it (the demo's request).</summary>
    public static OverlayFrame ToFrame(BitmapSource picture)
    {
        var bgr = new FormatConvertedBitmap(picture, PixelFormats.Bgr32, null, 0);
        var pixels = new byte[bgr.PixelWidth * bgr.PixelHeight * 4];
        bgr.CopyPixels(pixels, bgr.PixelWidth * 4, 0);
        for (var i = 3; i < pixels.Length; i += 4)
        {
            pixels[i] = 255;
        }
        return new OverlayFrame(bgr.PixelWidth, bgr.PixelHeight, pixels);
    }

    private static FormattedText Text(string text, double size, Brush brush) =>
        new(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, Face, size, brush, 1.0);

    private static RenderTargetBitmap Render(DrawingVisual visual)
    {
        var bitmap = new RenderTargetBitmap(Width, Height, 96, 96, PixelFormats.Pbgra32);
        bitmap.Render(visual);
        bitmap.Freeze();
        return bitmap;
    }
}
