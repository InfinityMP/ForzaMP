/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W11: the bytes this hook shares with something outside it, the same for every game: the ForzaMP server's header names
   and its answers (server/crates/fi-protocol), the free roam contract's addresses and session names
   (docs/contracts/FREEROAM.md, server/services/lobby), the Forza game services' call headers, the stand-ins' answers to
   the game, and the names older hooks left on disk. Many still carry the Beta's spelling (X-Fh2-, fh2inf:, FH2Online):
   they are the wire's own, kept byte for byte (tests/wire_test.py), and only a later batch renames the wire itself.
   Shared code names them here, never as text of its own (tools/check_game_names.py exempts this file only).
   Header only. */
#ifndef FI_WIRE_H
#define FI_WIRE_H

/* ------------------------------------------------------------ the ForzaMP server */
/* The headers of the hook's own the server reads on a game request: X-Fh2-Original-Url, X-Fh2-Request-Id and X-Fh2-CarDb
   (fi-protocol headers.rs). */
#define FI_WIRE_HEADER_PREFIX L"X-Fh2-"
/* The user agent of the hook's WinHTTP sessions (net_forward.c, net_http.c). */
#define FI_WIRE_USER_AGENT L"FH2Online/1"
/* The error code of a call the server does not serve (a 404 body, net_answers.c's backoff). */
#define FI_WIRE_NOT_SERVED "GAME.NOT_SERVED"
/* The body of the game services' 503 answered here without a profile (net_answers.c). */
#define FI_WIRE_NO_ACCOUNT_BODY "no FH2Online account"

/* ------------------------------------------------------------ the Forza game services */
/* The host suffix of the game's own services (gameservices.<game>.forzamotorsport.net), lower case. */
#define FI_WIRE_SERVICES_HOST L"forzamotorsport.net"
/* The headers that name a services call (its class and method): the backoff's key. */
#define FI_WIRE_CALL_CLASS_HEADER L"X-ClassName"
#define FI_WIRE_CALL_METHOD_HEADER L"X-Method"
/* The services' RPC path end (net_capture.c's xtsw answer line), lower case. */
#define FI_WIRE_RPC_SUFFIX L"o.xtsw"
/* A request header text that marks the game's Live gate requests (net_capture.c's trace), lower case. */
#define FI_WIRE_TRACE_HEADER_TOKEN L"atghttp"

/* ------------------------------------------------------------ Xbox Live stand-ins */
/* User.GetTokenAndSignature*'s fake result (winrt_xbl_token.c): its Signature and its Token. */
#define FI_WIRE_XBL_SIGNATURE L"fh2online-signature"
#define FI_WIRE_XBL_TOKEN L"XBL3.0 x=1;fh2online-token"
/* The latency QualityOfService answers for every address (freeroam_qos.c). */
#define FI_WIRE_QOS_LATENCY_MS 20u
/* The UDP port of the QoS echo on 127.0.0.1 (qos_echo.c; the session profile's qosFqdn is 127.0.0.1). */
#define FI_WIRE_QOS_ECHO_PORT 3075u

/* ------------------------------------------------------------ free roam (FREEROAM.md) */
/* A session's secureDeviceAddress is the base64 of "<prefix><host>:<port>" (lobby doc.rs ADDRESS_PREFIX). */
#define FI_WIRE_FR_ADDRESS_PREFIX "fh2inf:"
/* What SecureDeviceAddress.GetLocal answers (freeroam.c). */
#define FI_WIRE_FR_LOCAL_ADDRESS FI_WIRE_FR_ADDRESS_PREFIX "local"
/* Every server-made session's name starts with it (lobby doc.rs TARGET_PREFIX; launch.c's private create), lower case. */
#define FI_WIRE_FR_SESSION_PREFIX "fh2inf-"
/* A world's port when its address names none (freeroam_world.c). */
#define FI_WIRE_FR_WORLD_PORT 5101u

/* ------------------------------------------------------------ ExtraOptions */
/* The status export of ExtraOptions' winmm.dll (eo_detect.c). */
#define FI_WIRE_EO_STATUS_EXPORT "Fh2TweaksStatus"

/* ------------------------------------------------------------ what older hooks left on disk */
/* The hooks up to FI_WIRE_LEGACY_VERSION kept their settings in <Azimuth>\data\bin\<stem>.ini (cfg.c brings its keys
   into ForzaMP.cfg once, and follows an older installer's server there) and their log in <stem>.log (cfg.c renames it).
   That folder is Azimuth's, shared by every title it runs, so these are the same for every game. */
#define FI_WIRE_WIDE_(text) L##text
#define FI_WIRE_WIDE(text) FI_WIRE_WIDE_(text)
#define FI_WIRE_LEGACY_STEM "FH2_ExtraOptions"
#define FI_WIRE_LEGACY_STEM_W FI_WIRE_WIDE(FI_WIRE_LEGACY_STEM)
#define FI_WIRE_LEGACY_INI FI_WIRE_LEGACY_STEM ".ini"
#define FI_WIRE_LEGACY_INI_W FI_WIRE_LEGACY_STEM_W L".ini"
#define FI_WIRE_LEGACY_VERSION "0.2.74+fh2online.58"
#endif
