// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>Voice chat is gone from the launcher (owner, 2026-12-04): what an older launcher or server left behind is ignored.</summary>
public sealed class NoVoiceTests
{
    [Fact]
    public void An_old_settings_file_with_voice_still_loads_and_saves_without_it()
    {
        const string old = """
            server = "http://192.168.1.20:8140"
            name = "Sample1"
            launch = true

            [background]
            close_to_tray = false

            [ui]
            theme = "dark"

            [voice]
            enabled = false
            input = "{0.0.1.00000000}.{mic}"
            output = ""
            input_gain = 80
            output_gain = 90
            chat_intro_done = true
            outputs = []

            [[voice.mutes]]
            account = "42"
            name = "Sample2"

            [[voice.inputs]]
            id = "{0.0.1.00000000}.{mic}"
            name = "Sample microphone"
            """;
        var config = ClientConfig.Parse(old);
        Assert.Equal("http://192.168.1.20:8140", config.Settings.Server);
        Assert.Equal("Sample1", config.Settings.Name);
        Assert.False(config.Settings.Background.CloseToTray);
        Assert.Equal("dark", config.Settings.Ui.Theme);

        var saved = config.ToToml();
        Assert.DoesNotContain("voice", saved, StringComparison.Ordinal);
        Assert.True(ClientConfig.Parse(saved).SameAs(config));
    }

    [Fact]
    public void A_status_that_still_names_voice_reads_as_any_other()
    {
        var s = SeatApi.ParseStatus(Json.Parse(
            "{\"name\":\"S\",\"seatsTotal\":16,\"seated\":2,\"queued\":0,\"voicePort\":8140,\"udpPort\":8140,\"features\":[\"lobbies\",\"invites\",\"voice\",\"queue\"]}"));
        Assert.NotNull(s);
        Assert.Equal(2, s.Seated);
        Assert.Equal(8140, s.UdpPort);
        Assert.True(s.Has("lobbies"));
    }
}
