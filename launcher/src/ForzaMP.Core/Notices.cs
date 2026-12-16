// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Core;

/// <summary>
/// The invite and lobby notices (INVITES.md §6 and §3): one toast per outcome, shown even in a lobby (<see cref="Toast.Always"/>),
/// Warning unless it is good news. The texts are the catalogs' <c>core.notice.*</c> (InfinityHorizon's, both languages). The
/// server's refusals are its bare codes (SEAT_API.md §16.5), each mapped here to the notice of the action it answered.
/// </summary>
public static class Notices
{
    /// <summary>The outcome of an invite (sending, or accepting one) by its key: <c>invite_sent</c>, <c>invite_full</c>, …</summary>
    public static Toast Invite(string key, string? name = null) => Make("core.notice.invites", key, name, key is "invite_sent" or "invite_joining" ? ToastKind.Info : ToastKind.Warning);

    /// <summary>The outcome of a join, an ask to join, or the leader's answer to a request, by its key.</summary>
    public static Toast Lobby(string key, string? name = null) =>
        Make("core.notice.lobby", key, name, key is "joined_freeroam" or "joined_carmeet" or "joined_roadtrip"
            or "ask_sent" or "join_accepted" or "join_declined" or "move_started" or "move_invite" or "left_solo" ? ToastKind.Friend : ToastKind.Warning);

    /// <summary>The result of a friends action (add, accept, decline, remove): the friend look when it worked, a warning when not.</summary>
    public static Toast Friends(string text, bool failed) =>
        new(Strings.T("core.notice.friends"), text, failed ? ToastKind.Warning : ToastKind.Friend) { Always = true };

    /// <summary>"Seat saved in {name}'s lobby…": the line for the lobby's activity (Free Roam when the server named another).</summary>
    public static Toast Joined(string? activity, string name) => Lobby(activity switch
    {
        "carmeet" => "joined_carmeet",
        "roadtrip" => "joined_roadtrip",
        _ => "joined_freeroam",
    }, name);

    /// <summary>
    /// An invite the player cannot take from here (another game than the one played, or no game session of its game; owner,
    /// 2026-11-24): only "{name} is inviting you to play {game}", the lobby's activity under it; no hold, no accept.
    /// </summary>
    /// <param name="server">The address of the server it is into, when that is not the one in use; else "".</param>
    public static Toast InviteElsewhere(string name, string game, InviteActivity activity, string server = "") =>
        new(InviteElsewhereText(name, game), InviteDetail(activity, server), ToastKind.Friend) { Always = true };

    /// <summary>"Private lobby", or "Private lobby · on play.example.net" for a server other than the one in use.</summary>
    public static string InviteDetail(InviteActivity activity, string server) =>
        ActivityText(activity) + (Uri.TryCreate(server, UriKind.Absolute, out var at) ? " · " + Strings.F("invites.on_server", ("server", at.Authority)) : "");

    /// <summary>"{name} is inviting you to play {game}" (the pinned rows say it too).</summary>
    public static string InviteElsewhereText(string name, string game) => Strings.F("invites.elsewhere", ("name", name), ("game", game));

    /// <summary>"Free Roam", "Car Meet", "Road Trip", "Race", "Private lobby": an invite's second line.</summary>
    public static string ActivityText(InviteActivity activity) => Strings.T(activity switch
    {
        InviteActivity.FreeRoam => "invites.activity.freeroam",
        InviteActivity.CarMeet => "invites.activity.carmeet",
        InviteActivity.RoadTrip => "invites.activity.roadtrip",
        InviteActivity.Race => "invites.activity.race",
        _ => "invites.activity.private",
    });

    /// <summary>
    /// A refusal of the invite routes as its notice. <paramref name="accepting"/>: the code answered an accept (the join, §16.3),
    /// else a send (§16.2).
    /// </summary>
    public static Toast InviteRefusal(string? code, bool accepting) => code switch
    {
        "SESSION_REQUIRED" => Lobby("load_game"),
        _ => Invite(code switch
        {
            "NO_LOBBY" => "invite_private_only",
            "NOT_LEADER" => "private_not_leader",
            "NOT_FRIEND" => "invite_not_friend",
            "LOBBY_FULL" => accepting ? "invite_lobby_full" : "invite_full",
            "PENDING_LIMIT" => "invite_pending_limit",
            "LOBBY_NOT_FOUND" => accepting ? "invite_closed" : "closed",
            "INVITE_NOT_FOUND" or "INVITE_EXPIRED" => "invite_expired",
            "FRIENDS_ONLY" => "private_friends",
            "RATE_LIMITED" => "slow_down",
            "BARRED" => accepting ? "invite_join_failed" : "invite_barred", // removed from this lobby: barred for its life
            _ => accepting ? "invite_join_failed" : "invite_failed", // IN_LOBBY, BARRED, GAME_MISMATCH, anything else
        }),
    };

    /// <summary>A refusal of a join (an open lobby, §15.2) or an ask to join (a private one, §15.3) as its notice, about <paramref name="name"/>'s lobby.</summary>
    public static Toast AskRefusal(string? code, string name) => Lobby(code switch
    {
        "SESSION_REQUIRED" => "load_game",
        "OWN_LOBBY" => "ask_own",
        "IN_LOBBY" => "ask_seated",
        "INVITE_ONLY" => "ask_invite_only",
        "FRIENDS_ONLY" => "ask_friends_only",
        "LOBBY_FULL" or "REQUEST_LIMIT" => "ask_full",
        "REQUEST_OPEN" => "ask_sent", // asked already: the same "Asked {name} to let you join"
        "LOBBY_NOT_FOUND" => "ask_not_in_world",
        "RATE_LIMITED" => "try_later",
        _ => "ask_failed", // BARRED, GAME_MISMATCH, anything else
    }, name);

    /// <summary>A refusal of a join by PIN as its notice.</summary>
    public static Toast PinRefusal(string? code) => Lobby(code switch
    {
        "PIN_UNKNOWN" => "pin_unknown",
        "LOBBY_FULL" => "pin_full",
        "BARRED" => "pin_barred",
        "GAME_MISMATCH" => "pin_game",
        "PRIVATE_NOT_SERVED" => "pin_not_served",
        "SESSION_REQUIRED" => "load_game",
        "RATE_LIMITED" => "try_later",
        _ => "pin_failed",
    });

    /// <summary>A refusal of the leader's answer (§16.4) as its notice; <c>Drops</c>: the request's row goes.</summary>
    public static (Toast Notice, bool Drops) AnswerRefusal(string? code, string name) => code switch
    {
        "NOT_LEADER" => (Lobby("join_not_leader", name), true),
        "NOT_ALLOWED" => (Lobby("join_not_allowed", name), true),
        "REQUEST_GONE" => (Lobby("join_gone", name), true),
        "LOBBY_FULL" => (Lobby("join_full", name), false),
        "REQUEST_ELSEWHERE" => (Lobby("join_elsewhere", name), false),
        "SESSION_REQUIRED" => (Lobby("load_game"), false),
        _ => (Lobby("join_failed", name), false),
    };

    private static Toast Make(string title, string key, string? name, ToastKind kind) =>
        new(Strings.T(title), Strings.F("core.notice." + key, ("name", name)), kind) { Always = true };
}
