/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W11: src/core/fi_wire.h's constants, one "<name>=<hex of their bytes>" line each (a wide one as UTF-16LE), for
   tests/wire_test.py to hold to the bytes the wire had before they were named, and to the server's own copies.
   Also the headers the hook builds from FI_WIRE_HEADER_PREFIX, as net_forward.c and cardb.c spell them.

   wire_test.exe */
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "../src/core/fi_wire.h"

static void hex(const char *name, const void *bytes, size_t size) {
    printf("%s=", name);
    for (size_t i = 0; i < size; ++i) printf("%02x", ((const unsigned char *)bytes)[i]);
    printf("\n");
}
#define TEXT(name, value) hex(name, value, sizeof(value) - 1)
#define WIDE(name, value) hex(name, value, sizeof(value) - sizeof(wchar_t))
#define NUMBER(name, value) printf("%s=%u\n", name, (unsigned)(value))

int main(void) {
    WIDE("header_prefix", FI_WIRE_HEADER_PREFIX);
    WIDE("original_url", FI_WIRE_HEADER_PREFIX L"Original-Url: ");
    WIDE("request_id", L"\r\n" FI_WIRE_HEADER_PREFIX L"Request-Id: ");
    WIDE("car_db", FI_WIRE_HEADER_PREFIX L"CarDb: ");
    WIDE("car_db_changed", FI_WIRE_HEADER_PREFIX L"CarDb: changed");
    WIDE("user_agent", FI_WIRE_USER_AGENT);
    TEXT("not_served", "\"" FI_WIRE_NOT_SERVED "\"");
    TEXT("no_account_body", FI_WIRE_NO_ACCOUNT_BODY);
    WIDE("services_host", FI_WIRE_SERVICES_HOST);
    WIDE("call_class_header", FI_WIRE_CALL_CLASS_HEADER);
    WIDE("call_method_header", FI_WIRE_CALL_METHOD_HEADER);
    WIDE("rpc_suffix", FI_WIRE_RPC_SUFFIX);
    WIDE("trace_header_token", FI_WIRE_TRACE_HEADER_TOKEN);
    WIDE("xbl_signature", FI_WIRE_XBL_SIGNATURE);
    WIDE("xbl_token", FI_WIRE_XBL_TOKEN);
    NUMBER("qos_latency_ms", FI_WIRE_QOS_LATENCY_MS);
    NUMBER("qos_echo_port", FI_WIRE_QOS_ECHO_PORT);
    TEXT("fr_address_prefix", FI_WIRE_FR_ADDRESS_PREFIX);
    TEXT("fr_local_address", FI_WIRE_FR_LOCAL_ADDRESS);
    TEXT("fr_session_prefix", FI_WIRE_FR_SESSION_PREFIX);
    NUMBER("fr_world_port", FI_WIRE_FR_WORLD_PORT);
    TEXT("eo_status_export", FI_WIRE_EO_STATUS_EXPORT);
    TEXT("legacy_ini", FI_WIRE_LEGACY_INI);
    WIDE("legacy_ini_wide", FI_WIRE_LEGACY_INI_W);
    WIDE("legacy_log", FI_WIRE_LEGACY_STEM_W L".log");
    TEXT("legacy_version", FI_WIRE_LEGACY_VERSION);
    return 0;
}
