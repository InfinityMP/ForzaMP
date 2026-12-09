/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/winrt/winrt_writer.c and winrt_reader.c (W10), built for Windows by
   tests/winrt_stream_test.py and run there or under wine. No Azimuth: the hook's own DataWriter and DataReader on
   their own. Checked: both start big endian, as WinRT's do; every integer width, the GUID's three number fields
   (its last eight bytes as they are), floats and booleans in both byte orders; what the writer writes the reader
   reads back in either order; a read past the end is E_BOUNDS and takes nothing; a closed writer or reader refuses
   with RO_E_CLOSED. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#include "../src/forzamp/net/net_buffer.c"
#include "../src/forzamp/winrt/winrt_writer.c"
#include "../src/forzamp/winrt/winrt_reader.c"

void log_append(const char *message) { (void)message; }
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
int memory_read(const void *address, void *output, size_t size) {
    memcpy(output, address, size);
    return 1;
}
size_t text_length(const char *text) { return strlen(text); }
/* net.c's: no Azimuth here */
const AzimuthOffsets *net_offsets;
unsigned char *net_azimuth_base;
const unsigned char net_iid_unknown[16] = {0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                                           0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46};
const unsigned char net_iid_agile[16] = {0x94, 0x2b, 0xea, 0x94, 0xcc, 0xe9, 0xe0, 0x49,
                                         0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90};
const unsigned char net_iid_inspectable[16] = {0xe0, 0xe2, 0x86, 0xaf, 0x2d, 0xb1, 0x6a, 0x4c,
                                               0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90};
const unsigned char net_iid_activation_factory[16] = {0x35, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                                                      0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46};
HRESULT net_activate_raw(const wchar_t *name, const void *iid, void **out, unsigned *provider_out) {
    (void)name; (void)iid;
    *out = 0;
    if (provider_out) *provider_out = 0;
    return REGDB_E_CLASSNOTREG;
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-82s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static NetWriter *writer_new(void) {
    NetWriter *writer = 0;
    return SUCCEEDED(net_wfactory_activate(0, &writer)) ? writer : 0;
}
/* The writer's bytes are exactly `want`; then it is emptied. */
static int wrote(NetWriter *writer, const unsigned char *want, size_t size) {
    int ok = writer->data.size == size && !memcmp(writer->data.data, want, size);
    if (!ok) {
        printf("    got");
        for (size_t i = 0; i < writer->data.size; ++i) printf(" %02x", writer->data.data[i]);
        printf("\n");
    }
    buffer_free(&writer->data);
    return ok;
}
static NetReader *reader_new(const unsigned char *data, size_t size, int byte_order) {
    NetReader *reader = net_alloc(sizeof(*reader));
    reader->lpVtbl = &net_reader_vtable;
    reader->closable.lpVtbl = &net_rclosable_vtable;
    reader->references = 1;
    reader->byte_order = byte_order;
    buffer_append(&reader->data, data, size);
    return reader;
}

static const GUID guid = {0x00112233u, 0x4455u, 0x6677u, {0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff}};

static void test_writer(void) {
    NetWriter *w = writer_new();
    int order = -1;
    w->lpVtbl->get_ByteOrder(w, &order);
    check(w && order == 1, "a new DataWriter is big endian");
    w->lpVtbl->WriteUInt16(w, 0x1234);
    w->lpVtbl->WriteUInt32(w, 0x12345678u);
    w->lpVtbl->WriteUInt64(w, 0x0102030405060708ull);
    w->lpVtbl->WriteInt16(w, -2);
    w->lpVtbl->WriteInt32(w, -2);
    static const unsigned char big[] = {0x12, 0x34, 0x12, 0x34, 0x56, 0x78, 1, 2, 3, 4, 5, 6, 7, 8,
                                        0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe};
    check(wrote(w, big, sizeof(big)), "big endian: 16, 32 and 64-bit integers, negatives");
    w->lpVtbl->WriteGuid(w, guid);
    static const unsigned char guid_big[] = {0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
                                             0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff};
    check(wrote(w, guid_big, 16), "big endian GUID: Data1-3 big, Data4 as it is");
    w->lpVtbl->WriteSingle(w, 1.0f);
    w->lpVtbl->WriteDouble(w, -2.0);
    w->lpVtbl->WriteBoolean(w, 5);
    w->lpVtbl->WriteByte(w, 0xab);
    static const unsigned char floats_big[] = {0x3f, 0x80, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0, 1, 0xab};
    check(wrote(w, floats_big, sizeof(floats_big)), "big endian float and double; a boolean is 0 or 1; a byte");

    w->lpVtbl->put_ByteOrder(w, 0);
    w->lpVtbl->WriteUInt16(w, 0x1234);
    w->lpVtbl->WriteUInt32(w, 0x12345678u);
    w->lpVtbl->WriteUInt64(w, 0x0102030405060708ull);
    w->lpVtbl->WriteInt64(w, -2);
    static const unsigned char little[] = {0x34, 0x12, 0x78, 0x56, 0x34, 0x12, 8, 7, 6, 5, 4, 3, 2, 1,
                                           0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff};
    check(wrote(w, little, sizeof(little)), "little endian: 16, 32 and 64-bit integers, negatives");
    w->lpVtbl->WriteGuid(w, guid);
    static const unsigned char guid_little[] = {0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66,
                                                0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff};
    check(wrote(w, guid_little, 16), "little endian GUID: Data1-3 little, Data4 as it is");
    w->lpVtbl->WriteSingle(w, 1.0f);
    w->lpVtbl->WriteDateTime(w, 0x0102030405060708ll);
    static const unsigned char rest_little[] = {0, 0, 0x80, 0x3f, 8, 7, 6, 5, 4, 3, 2, 1};
    check(wrote(w, rest_little, sizeof(rest_little)), "little endian float and DateTime");
    UINT32 unstored = 99;
    w->lpVtbl->WriteBytes(w, 3, (BYTE *)"abc");
    w->lpVtbl->get_UnstoredBufferLength(w, &unstored);
    check(unstored == 3, "UnstoredBufferLength counts the bytes written");
    w->closable.lpVtbl->Close(&w->closable);
    check(w->lpVtbl->WriteByte(w, 1) == NET_RO_E_CLOSED && w->lpVtbl->WriteUInt32(w, 1) == NET_RO_E_CLOSED,
          "a closed writer refuses with RO_E_CLOSED");
    w->lpVtbl->Release(w);
}

static void test_reader(void) {
    static const unsigned char big[] = {0x12, 0x34, 0x12, 0x34, 0x56, 0x78, 1, 2, 3, 4, 5, 6, 7, 8, 0xff, 0xfe};
    NetReader *r = reader_new(big, sizeof(big), 1);
    UINT16 u16 = 0;
    UINT32 u32 = 0, left = 0;
    UINT64 u64 = 0;
    INT16 i16 = 0;
    r->lpVtbl->ReadUInt16(r, &u16);
    r->lpVtbl->ReadUInt32(r, &u32);
    r->lpVtbl->ReadUInt64(r, &u64);
    r->lpVtbl->ReadInt16(r, &i16);
    check(u16 == 0x1234 && u32 == 0x12345678u && u64 == 0x0102030405060708ull && i16 == -2,
          "big endian reads: 16, 32 and 64-bit integers, a negative");
    BYTE byte = 7;
    r->lpVtbl->get_UnconsumedBufferLength(r, &left);
    check(left == 0 && r->lpVtbl->ReadByte(r, &byte) == NET_E_BOUNDS && byte == 0, "past the end: E_BOUNDS");
    r->lpVtbl->Release(r);

    static const unsigned char short_one[] = {1, 2, 3};
    r = reader_new(short_one, sizeof(short_one), 1);
    check(r->lpVtbl->ReadUInt32(r, &u32) == NET_E_BOUNDS && r->lpVtbl->get_UnconsumedBufferLength(r, &left) == S_OK &&
              left == 3,
          "a read longer than what is left takes nothing");
    r->lpVtbl->put_ByteOrder(r, 0);
    r->lpVtbl->ReadUInt16(r, &u16);
    check(u16 == 0x0201, "little endian after put_ByteOrder(0)");
    r->closable.lpVtbl->Close(&r->closable);
    check(r->lpVtbl->ReadByte(r, &byte) == NET_RO_E_CLOSED, "a closed reader refuses with RO_E_CLOSED");
    r->lpVtbl->Release(r);
}

/* What one writer writes in `order`, the reader reads back in the same order. */
static int round_trip(int order) {
    NetWriter *w = writer_new();
    w->lpVtbl->put_ByteOrder(w, order);
    w->lpVtbl->WriteInt16(w, -12345);
    w->lpVtbl->WriteUInt32(w, 0xdeadbeefu);
    w->lpVtbl->WriteInt64(w, -1234567890123ll);
    w->lpVtbl->WriteGuid(w, guid);
    w->lpVtbl->WriteSingle(w, 3.5f);
    w->lpVtbl->WriteDouble(w, -0.125);
    w->lpVtbl->WriteBoolean(w, 1);
    NetReader *r = reader_new(w->data.data, w->data.size, order);
    INT16 i16 = 0;
    UINT32 u32 = 0;
    INT64 i64 = 0;
    GUID g = {0};
    float f = 0;
    double d = 0;
    BYTE b = 0;
    r->lpVtbl->ReadInt16(r, &i16);
    r->lpVtbl->ReadUInt32(r, &u32);
    r->lpVtbl->ReadInt64(r, &i64);
    r->lpVtbl->ReadGuid(r, &g);
    r->lpVtbl->ReadSingle(r, &f);
    r->lpVtbl->ReadDouble(r, &d);
    r->lpVtbl->ReadBoolean(r, &b);
    UINT32 left = 1;
    r->lpVtbl->get_UnconsumedBufferLength(r, &left);
    int ok = i16 == -12345 && u32 == 0xdeadbeefu && i64 == -1234567890123ll && !memcmp(&g, &guid, sizeof(g)) &&
             f == 3.5f && d == -0.125 && b == 1 && left == 0;
    r->lpVtbl->Release(r);
    w->lpVtbl->Release(w);
    return ok;
}

int main(void) {
    test_writer();
    test_reader();
    check(round_trip(1), "written and read back, big endian");
    check(round_trip(0), "written and read back, little endian");
    printf(failures ? "winrt_stream_test: %d FAILED\n" : "winrt_stream_test: ok\n", failures);
    return failures != 0;
}
