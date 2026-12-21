// A stand-in for the game for the 4.0 overlay (the ForzaMP launcher's toasts in the game's frame; overlay/):
// it loads forzamp-overlay.dll as the 4.0 hook does (fi_overlay_start with a FiOverlayHostV4: the launcher's local API port and
// token from a session file, FI_OVERLAY_DEV | FI_OVERLAY_V4), creates a D3D12 swapchain on a hidden window through the hooked
// factory and presents frames, so the overlay's own Present hook (dx12.cpp) draws into them; then reads the back buffer back
// into a PNG. Never shipped; never a game. Private test (AGENTS.md rule 1).
//
//   toasthost_v4.exe <forzamp-overlay.dll> --session <forzamp.toml> --out <png> [--state <json>] [--size 1920x1080]
//                    [--wait-toast <s>] [--settle <ms>] [--hold <ms>] [--frames-after <n>] [--background RRGGBB] [--max <s>]
//   toasthost_v4.exe --selftest        the 4.0 toast model's parser and hold (toast_model.h), no DLL, no network
//
// Exit codes: 0 done (a toast was drawn when --wait-toast was given), 2 no toast in time, 3 setup failed, 4 selftest failed.
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <wincodec.h>

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#include "fi_overlay_v4.h"
#include "toast_model.h"

#pragma comment(lib, "d3d12.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "windowscodecs.lib")
#pragma comment(lib, "ole32.lib")

namespace {

constexpr UINT kBuffers = 2;
ID3D12Device *g_device;
ID3D12CommandQueue *g_queue;
IDXGISwapChain3 *g_chain;
ID3D12DescriptorHeap *g_rtv_heap;
ID3D12Resource *g_targets[kBuffers];
ID3D12CommandAllocator *g_alloc;
ID3D12GraphicsCommandList *g_list;
ID3D12Fence *g_fence;
UINT64 g_fence_next = 1;
HANDLE g_event;
float g_background[4] = {0x20 / 255.0f, 0x28 / 255.0f, 0x30 / 255.0f, 1.0f};

void LogLine(const char *line) {
    std::printf("overlay: %s\n", line);
    std::fflush(stdout);
}

void WaitIdle() {
    g_queue->Signal(g_fence, g_fence_next);
    g_fence->SetEventOnCompletion(g_fence_next++, g_event);
    WaitForSingleObject(g_event, 5000);
}

void Barrier(ID3D12Resource *r, D3D12_RESOURCE_STATES from, D3D12_RESOURCE_STATES to) {
    D3D12_RESOURCE_BARRIER b{};
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, from, to};
    g_list->ResourceBarrier(1, &b);
}

// The game's frame: the back buffer cleared to the background (the overlay draws over it in Present).
void Frame() {
    const UINT i = g_chain->GetCurrentBackBufferIndex();
    g_alloc->Reset();
    g_list->Reset(g_alloc, nullptr);
    Barrier(g_targets[i], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = g_rtv_heap->GetCPUDescriptorHandleForHeapStart();
    rtv.ptr += static_cast<SIZE_T>(i) * g_device->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    g_list->ClearRenderTargetView(rtv, g_background, 0, nullptr);
    Barrier(g_targets[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    g_list->Close();
    ID3D12CommandList *lists[] = {g_list};
    g_queue->ExecuteCommandLists(1, lists);
}

bool SavePng(const wchar_t *path, UINT width, UINT height, const std::vector<unsigned char> &bgra) {
    IWICImagingFactory *factory = nullptr;
    IWICStream *stream = nullptr;
    IWICBitmapEncoder *encoder = nullptr;
    IWICBitmapFrameEncode *frame = nullptr;
    bool ok = SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory))) &&
              SUCCEEDED(factory->CreateStream(&stream)) && SUCCEEDED(stream->InitializeFromFilename(path, GENERIC_WRITE)) &&
              SUCCEEDED(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, &encoder)) &&
              SUCCEEDED(encoder->Initialize(stream, WICBitmapEncoderNoCache)) && SUCCEEDED(encoder->CreateNewFrame(&frame, nullptr)) &&
              SUCCEEDED(frame->Initialize(nullptr)) && SUCCEEDED(frame->SetSize(width, height));
    WICPixelFormatGUID format = GUID_WICPixelFormat32bppBGRA;
    ok = ok && SUCCEEDED(frame->SetPixelFormat(&format)) &&
         SUCCEEDED(frame->WritePixels(height, width * 4, static_cast<UINT>(bgra.size()), const_cast<BYTE *>(bgra.data()))) &&
         SUCCEEDED(frame->Commit()) && SUCCEEDED(encoder->Commit());
    if (frame) frame->Release();
    if (encoder) encoder->Release();
    if (stream) stream->Release();
    if (factory) factory->Release();
    return ok;
}

// The back buffer `index` (as presented: FLIP_SEQUENTIAL keeps it) into a PNG.
bool Capture(UINT index, const wchar_t *path) {
    WaitIdle();
    const auto texture = g_targets[index]->GetDesc();
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layout{};
    UINT64 bytes = 0;
    g_device->GetCopyableFootprints(&texture, 0, 1, 0, &layout, nullptr, nullptr, &bytes);
    D3D12_HEAP_PROPERTIES heap{};
    heap.Type = D3D12_HEAP_TYPE_READBACK;
    D3D12_RESOURCE_DESC buffer{};
    buffer.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    buffer.Width = bytes;
    buffer.Height = 1;
    buffer.DepthOrArraySize = 1;
    buffer.MipLevels = 1;
    buffer.SampleDesc.Count = 1;
    buffer.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    ID3D12Resource *readback = nullptr;
    if (FAILED(g_device->CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, nullptr, IID_PPV_ARGS(&readback))))
        return false;
    g_alloc->Reset();
    g_list->Reset(g_alloc, nullptr);
    Barrier(g_targets[index], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION source{}, target{};
    source.pResource = g_targets[index];
    source.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    target.pResource = readback;
    target.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    target.PlacedFootprint = layout;
    g_list->CopyTextureRegion(&target, 0, 0, 0, &source, nullptr);
    Barrier(g_targets[index], D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
    g_list->Close();
    ID3D12CommandList *lists[] = {g_list};
    g_queue->ExecuteCommandLists(1, lists);
    WaitIdle();
    void *mapped = nullptr;
    bool ok = false;
    if (SUCCEEDED(readback->Map(0, nullptr, &mapped))) {
        const UINT width = static_cast<UINT>(texture.Width), height = texture.Height;
        std::vector<unsigned char> pixels(static_cast<size_t>(width) * height * 4);
        const auto *data = static_cast<const unsigned char *>(mapped);
        for (UINT y = 0; y < height; ++y)
            for (UINT x = 0; x < width; ++x) {
                const auto *src = data + layout.Offset + static_cast<size_t>(y) * layout.Footprint.RowPitch + static_cast<size_t>(x) * 4;
                auto *dst = pixels.data() + (static_cast<size_t>(y) * width + x) * 4;
                dst[0] = src[2]; // RGBA to BGRA
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
        readback->Unmap(0, nullptr);
        ok = SavePng(path, width, height, pixels);
    }
    readback->Release();
    return ok;
}

bool CreateDevice(HWND window, UINT width, UINT height) {
    IDXGIFactory4 *factory = nullptr;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory)))) return false;
    if (FAILED(D3D12CreateDevice(nullptr, D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&g_device)))) {
        IDXGIAdapter *warp = nullptr; // no hardware device (a remote session): WARP
        if (FAILED(factory->EnumWarpAdapter(IID_PPV_ARGS(&warp))) || FAILED(D3D12CreateDevice(warp, D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&g_device))))
            return false;
        warp->Release();
        std::printf("host: WARP device\n");
    }
    D3D12_COMMAND_QUEUE_DESC qd{D3D12_COMMAND_LIST_TYPE_DIRECT, 0, D3D12_COMMAND_QUEUE_FLAG_NONE, 0};
    if (FAILED(g_device->CreateCommandQueue(&qd, IID_PPV_ARGS(&g_queue)))) return false;
    DXGI_SWAP_CHAIN_DESC1 sd{};
    sd.Width = width;
    sd.Height = height;
    sd.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = kBuffers;
    sd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL; // a presented buffer keeps its pixels: the capture reads what was shown
    IDXGISwapChain1 *chain = nullptr;
    // through the factory's own (hooked) creator: the overlay learns the queue this swapchain presents on, as with the game
    if (FAILED(factory->CreateSwapChainForHwnd(g_queue, window, &sd, nullptr, nullptr, &chain))) return false;
    chain->QueryInterface(IID_PPV_ARGS(&g_chain));
    chain->Release();
    factory->Release();
    D3D12_DESCRIPTOR_HEAP_DESC hd{D3D12_DESCRIPTOR_HEAP_TYPE_RTV, kBuffers, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 0};
    if (FAILED(g_device->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&g_rtv_heap)))) return false;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = g_rtv_heap->GetCPUDescriptorHandleForHeapStart();
    for (UINT i = 0; i < kBuffers; ++i) {
        g_chain->GetBuffer(i, IID_PPV_ARGS(&g_targets[i]));
        g_device->CreateRenderTargetView(g_targets[i], nullptr, rtv);
        rtv.ptr += g_device->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
    }
    g_device->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&g_alloc));
    g_device->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, g_alloc, nullptr, IID_PPV_ARGS(&g_list));
    g_list->Close();
    g_device->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&g_fence));
    g_event = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    return true;
}

// The session file as the 4.0 hook reads it: launcher = "127.0.0.1:<port>" and launcher_token (never printed).
bool ReadSession(const wchar_t *path, unsigned &port, std::string &token) {
    FILE *f = nullptr;
    if (_wfopen_s(&f, path, L"rb") || !f) return false;
    char line[1024];
    while (std::fgets(line, sizeof(line), f)) {
        std::string l(line);
        auto value = [&l](const char *key) -> std::string {
            const std::string k = std::string(key) + " = \"";
            if (l.rfind(k, 0) != 0) return "";
            const size_t end = l.find('"', k.size());
            return end == std::string::npos ? "" : l.substr(k.size(), end - k.size());
        };
        if (auto v = value("launcher"); v.rfind("127.0.0.1:", 0) == 0) port = static_cast<unsigned>(std::atoi(v.c_str() + 10));
        if (auto v = value("launcher_token"); !v.empty()) token = v;
    }
    std::fclose(f);
    return port && !token.empty();
}

bool LoadPng(const wchar_t *path, UINT &width, UINT &height, std::vector<unsigned char> &bgra) {
    IWICImagingFactory *factory = nullptr;
    IWICBitmapDecoder *decoder = nullptr;
    IWICBitmapFrameDecode *frame = nullptr;
    IWICFormatConverter *convert = nullptr;
    bool ok = SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory))) &&
              SUCCEEDED(factory->CreateDecoderFromFilename(path, nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, &decoder)) &&
              SUCCEEDED(decoder->GetFrame(0, &frame)) && SUCCEEDED(factory->CreateFormatConverter(&convert)) &&
              SUCCEEDED(convert->Initialize(frame, GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom)) &&
              SUCCEEDED(convert->GetSize(&width, &height));
    if (ok) {
        bgra.resize(static_cast<size_t>(width) * height * 4);
        ok = SUCCEEDED(convert->CopyPixels(nullptr, width * 4, static_cast<UINT>(bgra.size()), bgra.data()));
    }
    if (convert) convert->Release();
    if (frame) frame->Release();
    if (decoder) decoder->Release();
    if (factory) factory->Release();
    return ok;
}

// --compare a.png b.png x y w h side.png diff.png: the rectangle of both side by side (a left, b right) and their difference
// (amplified x4); prints the mean absolute difference per channel (0..255) and the share of pixels that differ by more than 48.
int Compare(int argc, wchar_t **argv) {
    if (argc < 10) return 3;
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    UINT aw, ah, bw, bh;
    std::vector<unsigned char> a, b;
    if (!LoadPng(argv[2], aw, ah, a) || !LoadPng(argv[3], bw, bh, b)) {
        std::printf("compare: a picture could not be read\n");
        return 3;
    }
    const UINT x = _wtoi(argv[4]), y = _wtoi(argv[5]), w = _wtoi(argv[6]), h = _wtoi(argv[7]);
    if (x + w > aw || x + w > bw || y + h > ah || y + h > bh) return 3;
    const UINT gap = 16;
    std::vector<unsigned char> side(static_cast<size_t>(2 * w + gap) * h * 4, 255), diff(static_cast<size_t>(w) * h * 4, 255);
    // with a background colour (argv[10], RRGGBB): only the pixels the overlay drew (b differs from it) are measured
    const bool masked = argc >= 11;
    const unsigned bg = masked ? wcstoul(argv[10], nullptr, 16) : 0;
    double total = 0;
    size_t off = 0, measured = 0;
    for (UINT r = 0; r < h; ++r)
        for (UINT c = 0; c < w; ++c) {
            const size_t ia = (static_cast<size_t>(y + r) * aw + x + c) * 4, ib = (static_cast<size_t>(y + r) * bw + x + c) * 4;
            const size_t is = (static_cast<size_t>(r) * (2 * w + gap) + c) * 4, js = is + static_cast<size_t>(w + gap) * 4;
            int worst = 0;
            const bool drawn = !masked || std::abs(b[ib + 2] - static_cast<int>((bg >> 16) & 255)) + std::abs(b[ib + 1] - static_cast<int>((bg >> 8) & 255)) +
                                              std::abs(b[ib] - static_cast<int>(bg & 255)) > 6;
            if (drawn) ++measured;
            for (int k = 0; k < 3; ++k) {
                side[is + k] = a[ia + k];
                side[js + k] = b[ib + k];
                const int d = std::abs(static_cast<int>(a[ia + k]) - static_cast<int>(b[ib + k]));
                if (drawn) total += d;
                worst = d > worst ? d : worst;
                diff[(static_cast<size_t>(r) * w + c) * 4 + k] = static_cast<unsigned char>(d * 4 > 255 ? 255 : d * 4);
            }
            if (drawn && worst > 48) ++off;
        }
    const bool ok = SavePng(argv[8], 2 * w + gap, h, side) && SavePng(argv[9], w, h, diff);
    const double n = measured ? static_cast<double>(measured) : 1.0;
    std::printf("compare: mean %.2f, differing %.2f %% (of %zu pixels drawn)\n", total / (3.0 * n), 100.0 * off / n, measured);
    return ok ? 0 : 3;
}

int Fail(const char *what) {
    std::printf("selftest FAILED: %s\n", what);
    return 4;
}

int SelfTest() {
    using namespace fi::v4;
    Answer a;
    const char *json =
        R"({"seq":7,"toasts":[{"id":"inv-1","kind":"invite","title":"Luna invites you to play","body":"Free Roam","icon":null,"expiresInMs":41000,"stayMs":60000,)"
        R"("invite":{"from":"Luna","initials":"L","disc":"#FF4E8F2D","activity":"Free Roam","holdProgress":0.3,"takesY":true,"top":true,"notice":false,"padGlyph":false}},)"
        R"({"id":"t3","kind":"success","title":"Conectado ao \"ForzaMP\" \u00e9 \ud83d\ude00","body":"","icon":"check","expiresInMs":5000,"stayMs":6000,"invite":null,"later":[1,{"x":true}]}],)"
        R"("suppress":["y","f6"],"text":{"hold":"Segure","toAccept":"para aceitar","next":"Pr\u00f3ximo","seconds":"{n} s"},"palette":{"toast":"#FFFFFFFF","accent":"#FF1E64E6","bogus":"x"}})";
    if (!ParseAnswer(json, std::strlen(json), a)) return Fail("a launcher answer did not parse");
    if (a.seq != 7 || a.toasts.size() != 2) return Fail("seq or count");
    const Toast &i = a.toasts[0];
    if (!i.invite || i.inv.from != "Luna" || i.inv.disc != 0xFF4E8F2Du || !i.inv.takes_y || !i.inv.top || i.inv.pad_glyph || i.inv.hold < 0.29f || i.inv.hold > 0.31f)
        return Fail("the invite's fields");
    if (i.expires_in_ms != 41000 || i.stay_ms != 60000) return Fail("the invite's times");
    const Toast &t = a.toasts[1];
    if (t.invite || t.kind != "success" || t.icon != "check" || t.title != "Conectado ao \"ForzaMP\" \xC3\xA9 \xF0\x9F\x98\x80") return Fail("escapes into UTF-8");
    if (!a.suppress_y || !a.suppress_f6) return Fail("suppress");
    if (a.words.hold != "Segure" || a.words.next != "Pr\xC3\xB3ximo") return Fail("the words");
    if (a.palette.toast != 0xFFFFFFFFu || a.palette.accent != 0xFF1E64E6u || a.palette.good != Palette{}.good) return Fail("the palette");
    if (FormatSeconds("{n} s", 42) != "42 s" || FormatSeconds("{n}{n}", 3) != "33") return Fail("FormatSeconds");
    Answer b;
    for (const char *bad : {"", "[]", "{\"toasts\":[]}", "{\"seq\":1}", "{\"seq\":1,\"toasts\":{}}", "{\"seq\":1,\"toasts\":[]", "{\"seq\":\"1\",\"toasts\":[]}",
                            "{\"seq\":1,\"toasts\":[],\"x\":\"\\ud800\"}"})
        if (ParseAnswer(bad, std::strlen(bad), b)) return Fail(bad);
    const char *none = R"({"seq":0,"toasts":[{"title":"no id"}],"suppress":[]})";
    if (!ParseAnswer(none, std::strlen(none), b) || !b.toasts.empty() || b.suppress_y) return Fail("a toast without an id is not drawn");
    // the hold: a Y already down does not count; 1.2 s held accepts once; let go drains in 0.4 s; another toast needs a new press
    Hold h;
    if (h.Update("a", true, 0.016f)) return Fail("a held Y at the toast's arrival accepted");
    for (int k = 0; k < 200; ++k)
        if (h.Update("a", true, 0.05f)) return Fail("a hold that was never let go accepted");
    h.Update("a", false, 0.016f);
    int frames = 0;
    bool accepted = false;
    while (!accepted && frames < 200) { accepted = h.Update("a", true, 0.05f); ++frames; }
    if (!accepted || frames < 23 || frames > 25) return Fail("1.2 s of hold accepts");
    if (h.Update("a", true, 0.05f) || h.progress != 0) return Fail("after an accept the same press does nothing");
    h.Update("b", false, 0.016f);
    h.Update("b", true, 0.6f); // a long frame counts as 0.1 s
    if (h.progress > 0.09f) return Fail("a hitch never completes a hold");
    h.Update("b", false, 0.2f);
    if (h.progress != 0) return Fail("letting go drains");
    // the hook's own toasts (Infinity Launcher's start): the top invite's decline hold, X (F7), with its words
    if (a.suppress_x || a.suppress_f7 || !a.words.to_decline.empty()) return Fail("a launcher answer offers no decline hold");
    const char *hook = R"({"seq":3,"toasts":[],"suppress":["y","f6","x","f7"],"text":{"hold":"Hold","toAccept":"to accept","toDecline":"to decline"}})";
    Answer c;
    if (!ParseAnswer(hook, std::strlen(hook), c) || !c.suppress_y || !c.suppress_f6 || !c.suppress_x || !c.suppress_f7 ||
        c.words.to_decline != "to decline")
        return Fail("the decline hold's suppress keys and words");
    std::printf("selftest ok\n");
    return 0;
}

} // namespace

int wmain(int argc, wchar_t **argv) {
    if (argc >= 2 && wcscmp(argv[1], L"--selftest") == 0) return SelfTest();
    if (argc >= 2 && wcscmp(argv[1], L"--compare") == 0) return Compare(argc, argv);
    if (argc < 2) {
        std::printf("usage: toasthost_v4.exe <forzamp-overlay.dll> --session <forzamp.toml> --out <png> [...]\n");
        return 3;
    }
    const wchar_t *dll = argv[1], *session = nullptr, *out = nullptr, *state = nullptr;
    UINT width = 1920, height = 1080;
    double wait_toast = 0, max_seconds = 20;
    int settle_ms = 700, hold_ms = 0, frames_after = 0;
    for (int i = 2; i + 1 < argc; i += 2) {
        const std::wstring k = argv[i];
        const wchar_t *v = argv[i + 1];
        if (k == L"--session") session = v;
        else if (k == L"--out") out = v;
        else if (k == L"--state") state = v;
        else if (k == L"--size") swscanf_s(v, L"%ux%u", &width, &height);
        else if (k == L"--wait-toast") wait_toast = _wtof(v);
        else if (k == L"--settle") settle_ms = _wtoi(v);
        else if (k == L"--hold") hold_ms = _wtoi(v);
        else if (k == L"--frames-after") frames_after = _wtoi(v);
        else if (k == L"--max") max_seconds = _wtof(v);
        else if (k == L"--background") {
            const unsigned rgb = wcstoul(v, nullptr, 16);
            g_background[0] = ((rgb >> 16) & 255) / 255.0f;
            g_background[1] = ((rgb >> 8) & 255) / 255.0f;
            g_background[2] = (rgb & 255) / 255.0f;
        }
    }
    unsigned port = 0;
    std::string token;
    if (!session || !ReadSession(session, port, token)) {
        std::printf("host: no launcher in the session file\n");
        return 3;
    }
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    HMODULE overlay = LoadLibraryW(dll);
    auto start = overlay ? reinterpret_cast<int32_t (*)(const FiOverlayHost *)>(GetProcAddress(overlay, "fi_overlay_start")) : nullptr;
    auto toasts_state = overlay ? reinterpret_cast<uint32_t (*)(char *, uint32_t)>(GetProcAddress(overlay, "fi_overlay_toasts_state")) : nullptr;
    auto dev_hold = overlay ? reinterpret_cast<void (*)(int32_t)>(GetProcAddress(overlay, "fi_overlay_toasts_dev_hold")) : nullptr;
    if (!start || !toasts_state || !dev_hold) {
        std::printf("host: not the 4.0 overlay (%lu)\n", GetLastError());
        return 3;
    }
    // a 3.x-shaped host (no FI_OVERLAY_V4, a UI pipe) is refused by the 4.0 overlay
    FiOverlayHost old{FI_OVERLAY_ABI, sizeof(FiOverlayHost), L"\\\\.\\pipe\\ForzaMP-00000000000000000000000000000000-ui", nullptr, LogLine, FI_OVERLAY_DEV, nullptr};
    std::printf("host: a 3.x host is answered %d\n", start(&old));
    FiOverlayHostV4 host{};
    host.base = {FI_OVERLAY_ABI, sizeof(FiOverlayHostV4), L"", nullptr, LogLine, FI_OVERLAY_DEV | FI_OVERLAY_V4, nullptr};
    host.lapi_port = port;
    host.lapi_token = token.c_str();
    const int32_t started = start(&host.base);
    SecureZeroMemory(token.data(), token.size());
    std::printf("host: fi_overlay_start %d\n", started);
    if (started != 0) return 3;
    Sleep(1500); // the render hooks go in on the overlay's own thread (the dummy device takes ~200 ms)

    WNDCLASSEXW wc{sizeof(wc), CS_CLASSDC, DefWindowProcW, 0, 0, GetModuleHandleW(nullptr), nullptr, nullptr, nullptr, nullptr, L"FiToastHost", nullptr};
    RegisterClassExW(&wc);
    HWND window = CreateWindowExW(0, wc.lpszClassName, L"toasthost_v4", WS_OVERLAPPEDWINDOW, 0, 0, 640, 360, nullptr, nullptr, wc.hInstance, nullptr);
    if (!window || !CreateDevice(window, width, height)) {
        std::printf("host: no D3D12 swapchain\n");
        return 3;
    }
    const auto begin = std::chrono::steady_clock::now();
    auto seconds = [&begin] { return std::chrono::duration<double>(std::chrono::steady_clock::now() - begin).count(); };
    double seen_at = -1;
    bool held = false, released = false;
    int after = 0;
    UINT drawn = 0;
    char text[8192];
    for (;;) {
        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
        Frame();
        drawn = g_chain->GetCurrentBackBufferIndex();
        g_chain->Present(1, 0); // the overlay's hook draws the toasts into this frame first
        WaitIdle();
        Sleep(15);
        toasts_state(text, sizeof(text));
        const bool shown = std::strstr(text, "\"shown\":[{") != nullptr;
        if (shown && seen_at < 0) {
            seen_at = seconds();
            std::printf("host: a toast is drawn after %.2f s: %s\n", seen_at, text);
        }
        if (seen_at >= 0 && hold_ms && !held && seconds() - seen_at >= settle_ms / 1000.0) {
            dev_hold(1); // as if Y were held in the game
            held = true;
            std::printf("host: Y held\n");
        }
        if (held && !released && seconds() - seen_at >= (settle_ms + hold_ms) / 1000.0) {
            dev_hold(0);
            released = true;
            std::printf("host: Y let go\n");
        }
        const bool settled = seen_at >= 0 && seconds() - seen_at >= (settle_ms + hold_ms) / 1000.0;
        if ((settled && after++ >= frames_after) || seconds() > max_seconds || (wait_toast > 0 && seen_at < 0 && seconds() > wait_toast)) break;
    }
    toasts_state(text, sizeof(text));
    std::printf("host: state %s\n", text);
    if (state) {
        FILE *f = nullptr;
        if (!_wfopen_s(&f, state, L"wb") && f) {
            std::fputs(text, f);
            std::fclose(f);
        }
    }
    if (out) std::printf("host: capture %s\n", Capture(drawn, out) ? "written" : "FAILED");
    std::fflush(stdout);
    const int code = wait_toast > 0 && seen_at < 0 ? 2 : 0;
    ExitProcess(static_cast<UINT>(code)); // the overlay's threads go with the process (it pins itself, as in a game)
}
