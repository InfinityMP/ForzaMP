// A stand-in for the game for the 4.0 overlay page (the ForzaMP launcher's overlay page drawn by forzamp-overlay.dll in the game's
// own frames; overlay/): it loads the DLL as the 4.0 hook does (fi_overlay_start with a FiOverlayHostV4: the
// launcher's local API port and token from a session file, FI_OVERLAY_DEV | FI_OVERLAY_V4), creates a D3D12 swapchain on a hidden
// window through the hooked factory and presents frames, so the DLL's own Present hook (dx12.cpp) draws into them, and plays a
// script: a pad held (through the game's own hooked read: fi_overlay_v4_dev_pad, so the LB + RB chord, the idle-pad gate and the
// pad's navigation are input.cpp's), keys and characters posted to the game's window (its subclassed proc), checks of the gate,
// waits on the page's state, captures of the back buffer. Never shipped; never a game. Private test (AGENTS.md rule 1).
//
//   overlayhost_v4.exe <forzamp-overlay.dll> --session <forzamp.toml> --script "<step>;<step>;..." [--size 1920x1080]
//                      [--background RRGGBB] [--max <s>] [--out <final.png>] [--state <final.json>]
//                      [--format r8g8b8a8|b8g8r8a8|r10g10b10a2] [--picture <png> [--hud 1]]
//   steps: wait:<ms>  pad:<A+B+LB+RB+UP+DOWN+LEFT+RIGHT+X+Y+MENU+VIEW|none>:<ms>  gate:<buttons>:idle|pass  key:<DOWN|UP|LEFT|RIGHT|
//          RETURN|ESCAPE|BACK|F|X|TAB>  type:<text>  nav:<Up|Down|Left|Right|Accept|Back|X|Y>  toggle  until:<text in the state>:<ms>
//          shot:<png>  state:<json>  log:<text>
//          open:invite | open:card:<gamertag> | open:xuid:<decimal> [=<0|1>]   the hook's fi_overlay_v4_open (the game's Invite friends,
//          PLAYER DETAILS): the column opens (1) or not (0); with =N the answer is checked
//          the mouse, posted to the game's window as Windows sends it (the page's mouse, or the game's when it is closed):
//          mouse:<move|down|up|click|wheel[/<delta>]|xback>:<x>,<y>|@<stop id>   (x, y: back-buffer pixels; @: the stop's
//          visible centre as the page's state gives it)   gamemouse:none|some (the game's window procedure got mouse messages
//          since the last check)   as the game, through the user32 functions the overlay hooks: clip:inset|none (ClipCursor:
//          the virtual screen less a pixel each side)   clipis:inset|window|none (the real clip: GetClipCursor)
//          cursor:save|restore (the real place, kept and put back)   cursor:game:<dx>,<dy> (SetCursorPos at the saved place + d)
//          cursoris:<real|game>:<dx>,<dy> (the real place, or GetCursorPos as the game reads it, against the saved + d)
//          setcursor:<none|arrow> (WM_SETCURSOR sent to the window: the shape it leaves, GetCursor)   cursorshape:<none|arrow>
//          (the shape now, nothing sent)
//          the keyboard: realkey:<down|up>:<vk hex> (SendInput: the system's key state)   keyis:<vk hex>:<down|up> (GetAsyncKeyState
//          and GetKeyState as the game reads them through the overlay's hooks: every key up while the page is open)
//   overlayhost_v4.exe --selftest        the view parser (overlay_model.h), no DLL, no network
//   overlayhost_v4.exe --compare a.png b.png x y w h side.png diff.png [RRGGBB]
//   overlayhost_v4.exe --probe a.png x,y [x,y ...]   each pixel's RGB
//
// Exit codes: 0 done, 3 setup failed, 4 selftest failed, 5 a gate check failed, 6 an until timed out.
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <wincodec.h>

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cmath>
#include <cstring>
#include <string>
#include <vector>

#include "fi_overlay_v4.h"
#include "overlay_model.h"
#include "player_actions_v4.h"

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
// --format: the back buffer's (FH2 on Azimuth 1.0.4: R10G10B10A2_UNORM); --hud: the picture as FH2 writes it (the 3D scene with
// alpha 0, only a HUD box with real alpha), so a live picture drawn with the copy's alpha would show the HUD alone.
DXGI_FORMAT g_format = DXGI_FORMAT_R8G8B8A8_UNORM;
bool g_hud = false;

// One texel of the back buffer from 8-bit RGBA, and back (R8G8B8A8, B8G8R8A8, R10G10B10A2).
UINT32 PackTexel(unsigned r, unsigned g, unsigned b, unsigned a) {
    if (g_format == DXGI_FORMAT_R10G10B10A2_UNORM)
        return ((r * 1023 + 127) / 255) | ((g * 1023 + 127) / 255) << 10 | ((b * 1023 + 127) / 255) << 20 | ((a * 3 + 127) / 255) << 30;
    if (g_format == DXGI_FORMAT_B8G8R8A8_UNORM) return b | g << 8 | r << 16 | a << 24;
    return r | g << 8 | b << 16 | a << 24;
}
void UnpackTexel(UINT32 t, unsigned char *bgra) {
    if (g_format == DXGI_FORMAT_R10G10B10A2_UNORM) {
        for (int k = 0; k < 3; ++k) bgra[2 - k] = static_cast<unsigned char>((((t >> (10 * k)) & 1023) * 255 + 511) / 1023);
    } else if (g_format == DXGI_FORMAT_B8G8R8A8_UNORM) {
        bgra[0] = t & 255, bgra[1] = (t >> 8) & 255, bgra[2] = (t >> 16) & 255;
    } else {
        bgra[2] = t & 255, bgra[1] = (t >> 8) & 255, bgra[0] = (t >> 16) & 255;
    }
    bgra[3] = 255;
}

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

// The game's picture (--picture): an upload buffer the frame copies into the back buffer, instead of the plain background.
ID3D12Resource *g_picture = nullptr;
D3D12_PLACED_SUBRESOURCE_FOOTPRINT g_picture_layout{};

// The game's frame: the back buffer cleared to the background, or the picture (the overlay draws over it in Present).
void Frame() {
    const UINT i = g_chain->GetCurrentBackBufferIndex();
    g_alloc->Reset();
    g_list->Reset(g_alloc, nullptr);
    if (g_picture) {
        Barrier(g_targets[i], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_DEST);
        D3D12_TEXTURE_COPY_LOCATION dst{}, src{};
        dst.pResource = g_targets[i];
        dst.Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        src.pResource = g_picture;
        src.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
        src.PlacedFootprint = g_picture_layout;
        g_list->CopyTextureRegion(&dst, 0, 0, 0, &src, nullptr);
        Barrier(g_targets[i], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PRESENT);
    } else {
        Barrier(g_targets[i], D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
        D3D12_CPU_DESCRIPTOR_HANDLE rtv = g_rtv_heap->GetCPUDescriptorHandleForHeapStart();
        rtv.ptr += static_cast<SIZE_T>(i) * g_device->GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
        g_list->ClearRenderTargetView(rtv, g_background, 0, nullptr);
        Barrier(g_targets[i], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    }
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
                UINT32 texel;
                std::memcpy(&texel, data + layout.Offset + static_cast<size_t>(y) * layout.Footprint.RowPitch + static_cast<size_t>(x) * 4, 4);
                UnpackTexel(texel, pixels.data() + (static_cast<size_t>(y) * width + x) * 4); // the back buffer's format to BGRA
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
    sd.Format = g_format;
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


// A synthetic picture of a game (a sky, a sun, a road), `width` x `height`, BGRA: the frame the launcher's harness and the host show.
std::vector<unsigned char> MakePicture(UINT width, UINT height) {
    std::vector<unsigned char> px(static_cast<size_t>(width) * height * 4);
    for (UINT y = 0; y < height; ++y)
        for (UINT x = 0; x < width; ++x) {
            const float fy = static_cast<float>(y) / height, fx = static_cast<float>(x) / width;
            float r, g, b;
            if (fy < 0.55f) { // the sky: violet to orange
                const float k = fy / 0.55f;
                r = 60 + 190 * k, g = 40 + 90 * k, b = 140 - 60 * k;
            } else { // the road
                const float k = (fy - 0.55f) / 0.45f;
                r = 50 - 20 * k, g = 45 - 20 * k, b = 70 - 30 * k;
                if (std::fabs(fx - 0.5f) < 0.004f + 0.02f * k && static_cast<int>(k * 20) % 2 == 0) r = g = b = 230;
            }
            const float dx = fx - 0.62f, dy = (fy - 0.42f) * height / width;
            if (dx * dx + dy * dy < 0.0035f) r = 255, g = 220, b = 120; // the sun
            unsigned char *p = px.data() + (static_cast<size_t>(y) * width + x) * 4;
            p[0] = static_cast<unsigned char>(b);
            p[1] = static_cast<unsigned char>(g);
            p[2] = static_cast<unsigned char>(r);
            p[3] = 255;
        }
    return px;
}

// --picture: the PNG (the back buffer's size) as the game's frame.
bool UsePicture(const wchar_t *path, UINT width, UINT height) {
    UINT w = 0, h = 0;
    std::vector<unsigned char> bgra;
    if (!LoadPng(path, w, h, bgra) || w != width || h != height) return false;
    const auto texture = g_targets[0]->GetDesc();
    UINT64 bytes = 0;
    g_device->GetCopyableFootprints(&texture, 0, 1, 0, &g_picture_layout, nullptr, nullptr, &bytes);
    D3D12_HEAP_PROPERTIES heap{};
    heap.Type = D3D12_HEAP_TYPE_UPLOAD;
    D3D12_RESOURCE_DESC buffer{};
    buffer.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
    buffer.Width = bytes;
    buffer.Height = 1;
    buffer.DepthOrArraySize = 1;
    buffer.MipLevels = 1;
    buffer.SampleDesc.Count = 1;
    buffer.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    if (FAILED(g_device->CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ, nullptr, IID_PPV_ARGS(&g_picture))))
        return false;
    void *mapped = nullptr;
    if (FAILED(g_picture->Map(0, nullptr, &mapped))) return false;
    for (UINT y = 0; y < h; ++y)
        for (UINT x = 0; x < w; ++x) {
            const unsigned char *s = bgra.data() + (static_cast<size_t>(y) * w + x) * 4;
            unsigned r = s[2], g = s[1], b = s[0], a = 255;
            if (g_hud) { // the HUD (a light box low at the right) opaque, the scene around it alpha 0
                const bool box = x >= w * 70 / 100 && x < w * 92 / 100 && y >= h * 80 / 100 && y < h * 92 / 100;
                if (box) r = 235, g = 235, b = 240;
                else a = 0;
            }
            const UINT32 texel = PackTexel(r, g, b, a);
            std::memcpy(static_cast<unsigned char *>(mapped) + g_picture_layout.Offset + static_cast<size_t>(y) * g_picture_layout.Footprint.RowPitch + x * 4,
                        &texel, 4);
        }
    g_picture->Unmap(0, nullptr);
    return true;
}

int Fail(const char *what) {
    std::printf("selftest FAILED: %s\n", what);
    return 4;
}

int SelfTest() {
    using namespace fi::v4;
    OverlayView v;
    const char *json =
        R"({"seq":9,"shortcut":"lb_rb_hold","clock":"13:19","status":{"network":"wifi","wifiBars":2,"battery":{"percent":40,"charging":true,"pluggedIn":false}},"palette":{"background":"#FF2A2A2D","accent":"#FF5CB8FF","bogus":"x"},)"
        R"("text":{"title":"ForzaMP","soon":"Em breve","back":"Voltar","typeHint":"Digite"},)"
        R"("entries":[{"key":"game","title":"Jogo","icon":"gamepad","separator":false,"locked":false,"soon":false},)"
        R"({"key":"connection","title":"Rede","icon":"globe","locked":true,"soon":true},{"title":"no key"},{"key":"settings","separator":true,"soon":true}],)"
        R"("busy":["createLobby","kick:Luna"],)"
        R"("game":{"name":"Demo","status":"Playing on h \u00b7 1/2","backToGame":"Back to Game","quit":{"label":"Quit Game","title":"Quit?","body":"b","yes":"Quit","no":"Cancel"}},)"
        R"("lobby":{"title":"Alex's lobby","subtitle":"Private lobby \u00b7 3 of 8 players","seated":true,"inLobby":true,"kind":"private","leader":true,"you":"Voc\u00ea",)"
        R"("invite":{"label":"Invite Friends","enabled":true,"why":""},"players":[{"name":"Alex","initials":"A","disc":"#FF12A86B","you":true},)"
        R"({"name":"Luna","initials":"L","disc":"#FF4E8F2D","relation":"Friend","relationTone":"good","canKick":true,"kickTitle":"Remove Luna?"},{"initials":"X"}],)"
        R"("settings":{"header":"Lobby settings","nameLabel":"Lobby name","name":"Alex's lobby","rename":"Rename","invitedOnly":{"label":"Invited","caption":"c","on":true}},)"
        R"("leave":{"label":"Leave Lobby","title":"Leave?","body":"b","yes":"Leave","no":"Cancel"},"player":{"kick":"Remove from Lobby"}},)"
        R"("friends":{"title":"Friends","subtitle":"5 of 8 online","locked":null,"signedIn":true,"loading":false,"empty":"","note":"n","noteTone":"muted",)"
        R"("sections":[{"key":"invites","title":"INVITES \u00b7 2","rows":[{"kind":"invite","id":"i1","name":"Luna","note":"invites you to play","accept":"Accept"},)"
        R"({"kind":"invite","id":"i2","name":"Sofia","note":"is inviting you to play Forza Motorsport 5","accept":""}]},{"key":"joins","title":"WANT \u00b7 1","rows":[{"kind":"join","id":"j1","name":"Pixel","initials":"P","accept":"Allow","decline":"Decline"}]},)"
        R"({"key":"friends","title":"FRIENDS","rows":[{"kind":"friend","id":"Kai","name":"Kai","presence":"playing","state":"Playing","join":{"label":"Join","action":"join"},)"
        R"("pill":{"text":"Invite","state":"available"},"showPill":true,"canInvite":true},{"kind":"friend","name":"Mo","join":null,"pill":{"text":"Offline","state":"offline"}}]}]}})";
    if (!ParseView(json, std::strlen(json), v)) return Fail("a launcher answer did not parse");
    if (v.seq != 9 || v.shortcut != "lb_rb_hold" || v.clock != "13:19") return Fail("seq, shortcut, clock");
    if (!v.status.present || v.status.network != "wifi" || v.status.wifi_bars != 2 || !v.status.has_battery || v.status.battery != 40 || !v.status.charging || v.status.plugged_in)
        return Fail("the header's status");
    if (v.palette.background != 0xFF2A2A2Du || v.palette.accent != 0xFF5CB8FFu || v.palette.surface != OverlayPalette{}.surface) return Fail("the palette");
    if (v.text.soon != "Em breve" || v.text.back != "Voltar" || v.text.ok != "OK") return Fail("the texts (and their defaults)");
    if (v.entries.size() != 3 || v.entries[1].key != "connection" || !v.entries[1].locked || !v.entries[1].soon || !v.entries[2].separator) return Fail("the entries");
    if (!v.Busy("kick:Luna") || v.Busy("kick")) return Fail("busy");
    if (v.game.status != "Playing on h \xC2\xB7 1/2" || !v.game.quit.present || v.game.quit.yes != "Quit") return Fail("the game pane");
    const LobbyPane &l = v.lobby;
    if (!l.leader || l.kind != "private" || l.you != "Voc\xC3\xAA" || !l.has_invite || l.players.size() != 2) return Fail("the lobby");
    if (l.players[0].disc != 0xFF12A86Bu || !l.players[0].you || !l.players[1].can_kick) return Fail("the players");
    if (!l.has_settings || !l.invited_only || !l.leave.present || l.kick != "Remove from Lobby") return Fail("the lobby's parts");
    const FriendsPane &f = v.friends;
    if (f.locked || !f.signed_in || f.sections.size() != 3 || f.sections[1].rows[0].kind != "join" || f.sections[1].rows[0].id != "j1") return Fail("the friends");
    if (f.sections[0].key != "invites" || f.sections[0].rows.size() != 2 || f.sections[0].rows[0].kind != "invite" || f.sections[0].rows[0].accept != "Accept"
        || !f.sections[0].rows[1].accept.empty() || f.sections[0].rows[1].id != "i2")
        return Fail("the pinned invites (Accept only for the game played)");
    const FriendRow &kai = f.sections[2].rows[0];
    if (!kai.has_join || kai.join_action != "join" || kai.pill_state != "available" || !kai.show_pill || !kai.can_invite) return Fail("a friend's row");
    if (f.sections[2].rows[1].has_join || f.sections[2].rows[1].can_invite || f.sections[2].rows[1].initials != "?") return Fail("a friend's row with nothing to join");
    {
        // no status (an older launcher, or not read yet): the clock only; a desktop has no battery; out-of-range values are clamped
        OverlayView s;
        const char *none = R"({"seq":1,"entries":[{"key":"game"}]})";
        const char *desk = R"({"seq":1,"status":{"network":"ethernet?","wifiBars":7,"battery":null},"entries":[{"key":"game"}]})";
        const char *wired = R"({"seq":1,"status":{"network":"wired","battery":{"percent":180,"pluggedIn":true}},"entries":[{"key":"game"}]})";
        if (!ParseView(none, std::strlen(none), s) || s.status.present) return Fail("no status");
        if (!ParseView(desk, std::strlen(desk), s) || !s.status.present || s.status.network != "wifi" || s.status.wifi_bars != 3 || s.status.has_battery)
            return Fail("a desktop's status");
        if (!ParseView(wired, std::strlen(wired), s) || s.status.network != "wired" || s.status.battery != 100 || !s.status.plugged_in || s.status.charging)
            return Fail("a wired status on the charger");
    }
    {
        // the columns' fields: the Invite column's search texts, the gamercard's friend texts, Report and its reasons, a player's XUID
        OverlayView c;
        const char *cols = R"({"seq":2,"text":{"select":"Selecionar"},"entries":[{"key":"game"}],"lobby":{"players":[{"name":"Luna","xuid":"2535000000000042"}]},)"
                           R"("friends":{"invite":{"search":"Buscar","noMatch":"Nenhum"},"card":{"add":"Adicionar","acceptRequest":"Aceitar","sent":"Enviado"},)"
                           R"("sections":[{"key":"friends","rows":[{"kind":"friend","id":"Kai","name":"Kai","xuid":"2535000000000043"},{"kind":"friend","id":"Mo","name":"Mo","xuid":null}]}]},)"
                           R"("report":{"label":"Denunciar","enabled":true,"why":"","send":"Enviar","reasons":[{"code":"hate","label":"Odio"},{"label":"no code"},{"code":"other"}]}})";
        if (!ParseView(cols, std::strlen(cols), c) || c.text.select != "Selecionar" || c.lobby.players[0].xuid != "2535000000000042")
            return Fail("the columns' texts and a player's XUID");
        if (c.friends.sections.size() != 1 || c.friends.sections[0].rows.size() != 2 || c.friends.sections[0].rows[0].xuid != "2535000000000043"
            || !c.friends.sections[0].rows[1].xuid.empty())
            return Fail("a friend's XUID (CR-S176; null: none)");
        if (c.friends.invite_search != "Buscar" || c.friends.invite_no_match != "Nenhum" || c.friends.card_add != "Adicionar" || c.friends.card_sent != "Enviado")
            return Fail("the Invite column's and the gamercard's texts");
        if (!c.report.present || !c.report.enabled || c.report.reasons.size() != 2 || c.report.reasons[1].second != "other" || c.report.send != "Enviar")
            return Fail("Report and its reasons (a reason without a code is dropped; one without a label shows its code)");
        OverlayView d;
        const char *none = R"({"seq":2,"entries":[{"key":"game"}],"report":{"enabled":true,"reasons":[]}})";
        if (!ParseView(none, std::strlen(none), d) || d.report.enabled || d.text.select != "Select" || d.friends.invite_search != "Search")
            return Fail("Report without reasons is greyed; the defaults");
    }
    {
        // the game's PLAYER ACTIONS (player_actions_v4.h): a player by XUID in the view, the friend item for their state, the launcher's
        // action for the hook's, and its answer as the hook's result (synthetic gamertags and XUIDs)
        static_assert(kPlayerUnknown == FI_PLAYER_UNKNOWN && kPlayerNone == FI_PLAYER_NONE && kPlayerFriend == FI_PLAYER_FRIEND &&
                      kPlayerIncoming == FI_PLAYER_INCOMING && kPlayerOutgoing == FI_PLAYER_OUTGOING && kPlayerOwn == FI_PLAYER_OWN);
        static_assert(kActAdd == FI_PLAYER_ACT_ADD && kActRemove == FI_PLAYER_ACT_REMOVE && kActAccept == FI_PLAYER_ACT_ACCEPT &&
                      kActCancel == FI_PLAYER_ACT_CANCEL && kActReport == FI_PLAYER_ACT_REPORT);
        static_assert(kResultNone == FI_PLAYER_RESULT_NONE && kResultReportFailed == FI_PLAYER_RESULT_REPORT_FAILED &&
                      kResultTryLater == FI_PLAYER_RESULT_TRY_LATER && kResultNotFound == FI_PLAYER_RESULT_NOT_FOUND &&
                      kResultFailed == FI_PLAYER_RESULT_FAILED);
        OverlayView p;
        const char *pv = R"({"seq":3,"entries":[{"key":"game"}],"lobby":{"players":[{"name":"Tester1","you":true,"xuid":"1000000000000001"},)"
                         R"({"name":"Tester2","canFriend":true,"xuid":"1000000000000002"},{"name":"Tester3","relation":"Friend","relationTone":"good","xuid":"1000000000000003"},)"
                         R"({"name":"Tester4","relation":"Request sent","xuid":"1000000000000004"},{"name":"Tester5","canFriend":true,"xuid":"1000000000000005"},)"
                         R"({"name":"Tester6","xuid":"1000000000000006"},{"name":"Tester9"}]},)"
                         R"("friends":{"signedIn":true,"sections":[{"key":"requests","rows":[{"kind":"request","name":"tester5"}]},)"
                         R"({"key":"friends","rows":[{"kind":"friend","name":"Tester3","xuid":"1000000000000003"},{"kind":"friend","name":"Tester7","xuid":"1000000000000007"}]}]},)"
                         R"("report":{"enabled":true,"reasons":[{"code":"cheating","label":"Cheating"},{"code":"other","label":"Other"}]}})";
        if (!ParseView(pv, std::strlen(pv), p)) return Fail("a PLAYER ACTIONS view did not parse");
        if (SeePlayer(p, 1000000000000001ull).state != kPlayerOwn || SeePlayer(p, 1000000000000002ull).state != kPlayerNone ||
            SeePlayer(p, 1000000000000003ull).state != kPlayerFriend || SeePlayer(p, 1000000000000004ull).state != kPlayerOutgoing ||
            SeePlayer(p, 1000000000000005ull).state != kPlayerIncoming || SeePlayer(p, 1000000000000006ull).state != kPlayerNone ||
            SeePlayer(p, 1000000000000007ull).state != kPlayerFriend || SeePlayer(p, 1000000000000008ull).state != kPlayerUnknown ||
            SeePlayer(p, 0).state != kPlayerUnknown)
            return Fail("PLAYER ACTIONS: the friend item per player (you, can befriend, friend, sent, incoming, signed in, a friend by XUID, unknown)");
        if (SeePlayer(p, 1000000000000007ull).name != "Tester7" || !SeePlayer(p, 1000000000000008ull).name.empty())
            return Fail("PLAYER ACTIONS: a friend's name by XUID; none for a XUID the view does not know");
        PlayerAction a;
        if (!PlayerActionFor(p, 1000000000000002ull, kActAdd, 0, a) || a.action != "befriend" || a.name != "Tester2" || !a.reason.empty())
            return Fail("PLAYER ACTIONS: ADD FRIEND on a lobby player is the lobby's befriend");
        if (!PlayerActionFor(p, 1000000000000006ull, kActAdd, 0, a) || a.action != "addFriend" || a.name != "Tester6")
            return Fail("PLAYER ACTIONS: ADD FRIEND otherwise is addFriend by name");
        if (!PlayerActionFor(p, 1000000000000005ull, kActAccept, 0, a) || a.action != "acceptFriend" ||
            !PlayerActionFor(p, 1000000000000007ull, kActRemove, 0, a) || a.action != "removeFriend" || a.name != "Tester7" ||
            !PlayerActionFor(p, 1000000000000004ull, kActCancel, 0, a) || a.action != "cancelRequest")
            return Fail("PLAYER ACTIONS: accept, remove, cancel");
        if (!PlayerActionFor(p, 1000000000000006ull, kActReport, 1, a) || a.action != "report" || a.reason != "cheating" ||
            !PlayerActionFor(p, 1000000000000006ull, kActReport, 3, a) || a.reason != "other")
            return Fail("PLAYER ACTIONS: REPORT with the server's reason codes");
        if (PlayerActionFor(p, 1000000000000006ull, kActReport, 2, a) || PlayerActionFor(p, 1000000000000006ull, kActReport, 0, a) ||
            PlayerActionFor(p, 1000000000000006ull, kActAdd, 1, a) || PlayerActionFor(p, 1000000000000001ull, kActReport, 1, a) ||
            PlayerActionFor(p, 1000000000000008ull, kActAdd, 0, a) || PlayerActionFor(p, 1000000000000006ull, 6, 0, a))
            return Fail("PLAYER ACTIONS: refused (a reason not offered, no reason, a reason on a friend action, yourself, unknown, bad kind)");
        OverlayView off;
        const char *nv = R"({"seq":3,"entries":[{"key":"game"}],"lobby":{"players":[{"name":"Tester6","xuid":"1000000000000006"}]}})";
        if (!ParseView(nv, std::strlen(nv), off) || SeePlayer(off, 1000000000000006ull).state != kPlayerUnknown ||
            PlayerActionFor(off, 1000000000000006ull, kActReport, 1, a))
            return Fail("PLAYER ACTIONS: signed out, no Report: report only, and it cannot go");
        if (PlayerResultFor(kActAdd, 200) != kResultNone || PlayerResultFor(kActReport, 202) != kResultNone ||
            PlayerResultFor(kActAdd, 409) != kResultTryLater || PlayerResultFor(kActRemove, 404) != kResultNotFound ||
            PlayerResultFor(kActCancel, 0) != kResultFailed || PlayerResultFor(kActAccept, 500) != kResultFailed ||
            PlayerResultFor(kActReport, 409) != kResultReportFailed)
            return Fail("PLAYER ACTIONS: the launcher's answer as the hook's result");
        PlayerActionTable t;
        uint32_t r = 99;
        const uint32_t id = t.Begin(kActAdd, 1000), id2 = t.Begin(kActReport, 1000);
        if (!id || !id2 || id == id2 || t.Take(id, 1001, &r) != 0 || t.Take(12345, 1001, &r) != -1) return Fail("PLAYER ACTIONS: ids, waiting, unknown");
        t.Done(id, 200);
        if (t.Take(id, 1002, &r) != 1 || r != kResultNone || t.Take(id, 1003, &r) != -1) return Fail("PLAYER ACTIONS: an answer read once");
        if (t.Take(id2, 1000 + PlayerActionTable::kLifetimeMs + 1, &r) != -1) return Fail("PLAYER ACTIONS: an unanswered action is forgotten");
        PlayerActionTable full;
        for (size_t i = 0; i < PlayerActionTable::kMax; ++i) full.Begin(kActAdd, 5);
        if (full.Begin(kActAdd, 5) != 0 || full.Begin(kActAdd, 5 + PlayerActionTable::kLifetimeMs + 1) == 0)
            return Fail("PLAYER ACTIONS: at most kMax waiting, room again once they expire");
    }
    OverlayView b;
    for (const char *bad :{"", "[]", "{\"seq\":1}", "{\"seq\":1,\"entries\":[]}", "{\"seq\":\"1\",\"entries\":[{\"key\":\"game\"}]}", "{\"seq\":1,\"entries\":{}}"})
        if (ParseView(bad, std::strlen(bad), b)) return Fail(bad);
    // the hook's own view (Infinity Launcher's start): Game and Lobby only, no quit, no report; the Invite column's friends
    const char *hook =
        R"({"seq":4,"text":{"title":"ForzaMP"},"entries":[{"key":"game","title":"Game","icon":"gamepad"},{"key":"lobby","title":"Lobby","icon":"friends"}],)"
        R"("busy":["invite:Kai"],"game":{"name":"A Game","status":"Playing on example.net","backToGame":"Back to Game"},)"
        R"("lobby":{"seated":true,"inLobby":true,"kind":"private","leader":true,"you":"You","title":"Private lobby","subtitle":"Free Roam · 2 of 8 players","note":"",)"
        R"("invite":{"label":"Invite Friends","enabled":true,"why":""},"pin":{"label":"Lobby PIN","text":"048 291","caption":"c"},)"
        R"("players":[{"name":"Kai","initials":"K","disc":"#FF2F6BFF","you":false,"xuid":null}],"leave":{"label":"Leave Lobby","title":"t","body":"b","yes":"Leave","no":"Cancel"}},)"
        R"("friends":{"signedIn":true,"loading":false,"invite":{"title":"Invite Players"},"sections":[{"key":"friends","title":"","rows":[)"
        R"({"kind":"friend","id":"Kai","name":"Kai","initials":"K","disc":"#FF2F6BFF","presence":"online","state":"Online","pill":{"text":"Inviting","state":"sending"},"showPill":true,"canInvite":false,"xuid":null}]}]}})";
    OverlayView h;
    if (!ParseView(hook, std::strlen(hook), h) || h.entries.size() != 2 || h.game.quit.present || h.report.present || !h.Busy("invite:Kai") ||
        !h.lobby.has_pin || h.lobby.pin_text != "048 291" || h.lobby.join_pin.present || !h.lobby.leave.present || !h.lobby.invite_enabled ||
        h.friends.sections.size() != 1 || h.friends.sections[0].rows.size() != 1 || h.friends.sections[0].rows[0].pill_state != "sending" ||
        h.friends.sections[0].rows[0].can_invite)
        return Fail("the hook's own view");
    std::printf("selftest ok\n");
    return 0;
}

// ---------------------------------------------------------------- the script
UINT32 ButtonsOf(const std::string &names) {
    struct Name { const char *name; UINT32 bit; };
    static const Name table[] = {{"MENU", 0x1}, {"VIEW", 0x2}, {"A", 0x4}, {"B", 0x8}, {"X", 0x10}, {"Y", 0x20}, {"UP", 0x40}, {"DOWN", 0x80},
                                 {"LEFT", 0x100}, {"RIGHT", 0x200}, {"LB", 0x400}, {"RB", 0x800}};
    UINT32 bits = 0;
    size_t at = 0;
    while (at <= names.size()) {
        const size_t plus = names.find('+', at);
        const std::string one = names.substr(at, plus == std::string::npos ? std::string::npos : plus - at);
        for (const Name &n : table)
            if (one == n.name) bits |= n.bit;
        if (plus == std::string::npos) break;
        at = plus + 1;
    }
    return bits;
}

UINT VirtualKey(const std::string &name) {
    if (name == "DOWN") return VK_DOWN;
    if (name == "UP") return VK_UP;
    if (name == "LEFT") return VK_LEFT;
    if (name == "RIGHT") return VK_RIGHT;
    if (name == "RETURN") return VK_RETURN;
    if (name == "ESCAPE") return VK_ESCAPE;
    if (name == "BACK") return VK_BACK;
    if (name == "TAB") return VK_TAB;
    if (name.size() == 1) return static_cast<UINT>(name[0]);
    return 0;
}

int NavOf(const std::string &name) {
    static const char *names[] = {"None", "Up", "Down", "Left", "Right", "Accept", "Back", "X", "Y", "Menu", "TabLeft", "TabRight"};
    for (int i = 0; i < 12; ++i)
        if (name == names[i]) return i;
    return 0;
}

std::vector<std::string> Split(const std::string &s, char sep) {
    std::vector<std::string> out;
    size_t at = 0;
    for (;;) {
        const size_t next = s.find(sep, at);
        out.push_back(s.substr(at, next == std::string::npos ? std::string::npos : next - at));
        if (next == std::string::npos) break;
        at = next + 1;
    }
    return out;
}

std::string Narrow(const wchar_t *w) {
    std::string out;
    const int n = WideCharToMultiByte(CP_UTF8, 0, w, -1, nullptr, 0, nullptr, nullptr);
    if (n > 1) {
        out.resize(static_cast<size_t>(n - 1));
        WideCharToMultiByte(CP_UTF8, 0, w, -1, out.data(), n, nullptr, nullptr);
    }
    return out;
}

// The game's own window procedure (under the overlay's subclass): it counts the mouse messages it gets.
LONG g_game_mouse = 0;
POINT g_saved_cursor{}; // cursor:save, the real place

// Where the cursor really is: GetCursorInfo (GetPhysicalCursorPos is GetCursorPos itself in user32, and that the overlay hooks).
POINT RealCursor() {
    CURSORINFO info{sizeof(info)};
    GetCursorInfo(&info);
    return info.ptScreenPos;
}
LRESULT CALLBACK GameProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if ((msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST) || msg == WM_INPUT) ++g_game_mouse;
    return DefWindowProcW(hwnd, msg, wp, lp);
}

// The virtual screen less a pixel each side (a clip that is not "none", and that keeps the developer's cursor almost free).
RECT Inset() {
    const int x = GetSystemMetrics(SM_XVIRTUALSCREEN), y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    return RECT{x + 1, y + 1, x + GetSystemMetrics(SM_CXVIRTUALSCREEN) - 1, y + GetSystemMetrics(SM_CYVIRTUALSCREEN) - 1};
}

std::wstring Wide(const std::string &s) {
    std::wstring out;
    const int n = MultiByteToWideChar(CP_UTF8, 0, s.c_str(), -1, nullptr, 0);
    if (n > 1) {
        out.resize(static_cast<size_t>(n - 1));
        MultiByteToWideChar(CP_UTF8, 0, s.c_str(), -1, out.data(), n);
    }
    return out;
}

} // namespace

int wmain(int argc, wchar_t **argv) {
    if (argc >= 2 && wcscmp(argv[1], L"--selftest") == 0) return SelfTest();
    if (argc >= 2 && wcscmp(argv[1], L"--compare") == 0) return Compare(argc, argv);
    if (argc >= 3 && wcscmp(argv[1], L"--make-picture") == 0) { // --make-picture out.png [WxH]
        CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        UINT w = 1920, h = 1080;
        if (argc >= 4) swscanf_s(argv[3], L"%ux%u", &w, &h);
        return SavePng(argv[2], w, h, MakePicture(w, h)) ? 0 : 3;
    }
    if (argc >= 3 && wcscmp(argv[1], L"--probe") == 0) { // --probe a.png x,y [x,y ...]: each pixel's "probe x,y r g b"
        CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        UINT w = 0, h = 0;
        std::vector<unsigned char> px;
        if (!LoadPng(argv[2], w, h, px)) return 3;
        for (int i = 3; i < argc; ++i) {
            UINT x = 0, y = 0;
            if (swscanf_s(argv[i], L"%u,%u", &x, &y) != 2 || x >= w || y >= h) return 3;
            const unsigned char *p = px.data() + (static_cast<size_t>(y) * w + x) * 4;
            std::printf("probe %u,%u %u %u %u\n", x, y, p[2], p[1], p[0]);
        }
        return 0;
    }
    if (argc < 2) {
        std::printf("usage: overlayhost_v4.exe <forzamp-overlay.dll> --session <forzamp.toml> --script <steps> [...]\n");
        return 3;
    }
    const wchar_t *dll = argv[1], *session = nullptr, *out = nullptr, *state_path = nullptr, *picture = nullptr;
    std::string script;
    UINT width = 1920, height = 1080;
    double max_seconds = 120;
    for (int i = 2; i + 1 < argc; i += 2) {
        const std::wstring k = argv[i];
        const wchar_t *v = argv[i + 1];
        if (k == L"--session") session = v;
        else if (k == L"--out") out = v;
        else if (k == L"--state") state_path = v;
        else if (k == L"--script") script = Narrow(v);
        else if (k == L"--picture") picture = v;
        else if (k == L"--size") swscanf_s(v, L"%ux%u", &width, &height);
        else if (k == L"--max") max_seconds = _wtof(v);
        else if (k == L"--format") {
            if (std::wstring(v) == L"r10g10b10a2") g_format = DXGI_FORMAT_R10G10B10A2_UNORM;
            else if (std::wstring(v) == L"b8g8r8a8") g_format = DXGI_FORMAT_B8G8R8A8_UNORM;
            else if (std::wstring(v) != L"r8g8b8a8") { std::printf("host: --format r8g8b8a8|b8g8r8a8|r10g10b10a2\n"); return 3; }
        } else if (k == L"--hud") g_hud = std::wstring(v) == L"1";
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
    // the cursor steps compare real (physical) places with what the game reads: one coordinate space for both
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    HMODULE overlay = LoadLibraryW(dll);
    auto start = overlay ? reinterpret_cast<int32_t (*)(const FiOverlayHost *)>(GetProcAddress(overlay, "fi_overlay_start")) : nullptr;
    auto page_state = overlay ? reinterpret_cast<uint32_t (*)(char *, uint32_t)>(GetProcAddress(overlay, "fi_overlay_v4_state")) : nullptr;
    auto dev_nav = overlay ? reinterpret_cast<void (*)(int32_t, int32_t)>(GetProcAddress(overlay, "fi_overlay_v4_dev_nav")) : nullptr;
    auto dev_pad = overlay ? reinterpret_cast<uint32_t (*)(uint32_t)>(GetProcAddress(overlay, "fi_overlay_v4_dev_pad")) : nullptr;
    // the hook's entry for the game's own Invite friends and PLAYER DETAILS (optional: an older overlay has none)
    auto v4_open = overlay ? reinterpret_cast<int32_t (*)(uint32_t, const char *, const char *)>(GetProcAddress(overlay, "fi_overlay_v4_open")) : nullptr;
    if (!start || !page_state || !dev_nav || !dev_pad) {
        std::printf("host: not the 4.0 overlay with its page (%lu)\n", GetLastError());
        return 3;
    }
    FiOverlayHostV4 host{};
    host.base = {FI_OVERLAY_ABI, sizeof(FiOverlayHostV4), L"", nullptr, LogLine, FI_OVERLAY_DEV | FI_OVERLAY_V4, nullptr};
    host.lapi_port = port;
    host.lapi_token = token.c_str();
    const int32_t started = start(&host.base);
    SecureZeroMemory(token.data(), token.size());
    std::printf("host: fi_overlay_start %d\n", started);
    if (started != 0) return 3;
    Sleep(1500); // the render hooks go in on the overlay's own thread

    WNDCLASSEXW wc{sizeof(wc), CS_CLASSDC, GameProc, 0, 0, GetModuleHandleW(nullptr), nullptr, LoadCursorW(nullptr, IDC_ARROW), nullptr, nullptr, L"FiOverlayHost", nullptr};
    RegisterClassExW(&wc);
    HWND window = CreateWindowExW(0, wc.lpszClassName, L"overlayhost_v4", WS_OVERLAPPEDWINDOW, 0, 0, 640, 360, nullptr, nullptr, wc.hInstance, nullptr);
    if (!window || !CreateDevice(window, width, height)) {
        std::printf("host: no D3D12 swapchain\n");
        return 3;
    }
    if (picture && !UsePicture(picture, width, height)) {
        std::printf("host: the picture could not be used (a PNG of the back buffer's size)\n");
        return 3;
    }
    const auto begin = std::chrono::steady_clock::now();
    auto seconds = [&begin] { return std::chrono::duration<double>(std::chrono::steady_clock::now() - begin).count(); };
    UINT drawn = 0;
    bool pad_on = false;  // a pad is there (once a pad: step came): read every frame, as the game would
    UINT32 held = 0;
    char text[16384];
    int code = 0;
    auto frame = [&] {
        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
        if (pad_on) dev_pad(held);
        Frame();
        drawn = g_chain->GetCurrentBackBufferIndex();
        g_chain->Present(1, 0); // the overlay's hook draws into this frame first
        WaitIdle();
        Sleep(15);
    };
    auto frames_for = [&](double ms) {
        const double until = seconds() + ms / 1000.0;
        do frame();
        while (seconds() < until && seconds() < max_seconds);
    };
    auto read_state = [&] {
        page_state(text, sizeof(text));
        return std::string(text);
    };
    frames_for(500);
    for (const std::string &step : Split(script, ';')) {
        if (step.empty()) continue;
        if (seconds() > max_seconds) { std::printf("host: out of time\n"); code = 6; break; }
        const auto parts = Split(step, ':');
        const std::string &op = parts[0];
        std::printf("host: %s\n", step.c_str());
        std::fflush(stdout);
        if (op == "wait" && parts.size() >= 2) frames_for(std::atof(parts[1].c_str()));
        else if (op == "pad" && parts.size() >= 3) {
            pad_on = true;
            held = parts[1] == "none" ? 0 : ButtonsOf(parts[1]);
            frames_for(std::atof(parts[2].c_str()));
        } else if (op == "gate" && parts.size() >= 3) {
            pad_on = true;
            const UINT32 in = ButtonsOf(parts[1]);
            held = in;
            frame();
            frame(); // the render thread saw the state the game's read gates on
            const UINT32 outb = dev_pad(in);
            const bool ok = parts[2] == "idle" ? outb == 0 : outb == in;
            std::printf("gate: in=0x%X out=0x%X expected %s: %s\n", in, outb, parts[2].c_str(), ok ? "ok" : "FAILED");
            if (!ok) code = 5;
        } else if (op == "key" && parts.size() >= 2) {
            const UINT vk = VirtualKey(parts[1]);
            PostMessageW(window, WM_KEYDOWN, vk, 1);
            PostMessageW(window, WM_KEYUP, vk, 0xC0000001);
            frames_for(120);
        } else if (op == "type" && parts.size() >= 2) {
            for (wchar_t c : Wide(step.substr(5))) {
                PostMessageW(window, WM_CHAR, c, 1);
                frame();
            }
            frames_for(60);
        } else if (op == "nav" && parts.size() >= 2) {
            dev_nav(NavOf(parts[1]), 0);
            frames_for(120);
        } else if (op == "open" && parts.size() >= 2) {
            // as the hook: open:invite | open:card:<gamertag> | open:xuid:<decimal>; open:...=<0|1> checks the answer
            std::string arg = parts.size() >= 3 ? parts[2] : "", want;
            if (const size_t eq = step.rfind('='); eq != std::string::npos) { want = step.substr(eq + 1); if (arg.find('=') != std::string::npos) arg = arg.substr(0, arg.find('=')); }
            std::string kind = parts[1].substr(0, parts[1].find('='));
            int32_t got = -1;
            if (v4_open) {
                if (kind == "invite") got = v4_open(FI_OVERLAY_V4_INVITE, nullptr, nullptr);
                else if (kind == "card") got = v4_open(FI_OVERLAY_V4_GAMERCARD, nullptr, arg.c_str());
                else if (kind == "xuid") got = v4_open(FI_OVERLAY_V4_GAMERCARD, arg.c_str(), nullptr);
            }
            const bool ok = want.empty() || std::to_string(got) == want;
            std::printf("open: %s %s -> %d%s\n", kind.c_str(), arg.c_str(), got, want.empty() ? "" : ok ? ": ok" : ": FAILED");
            if (!ok) code = 5;
            frames_for(120);
        } else if (op == "toggle") {
            dev_nav(100, 0);
            frames_for(300);
        } else if (op == "until" && parts.size() >= 3) {
            const std::string want = step.substr(6, step.rfind(':') - 6);
            const double until = seconds() + std::atof(parts.back().c_str()) / 1000.0;
            bool seen = false;
            while (!(seen = read_state().find(want) != std::string::npos) && seconds() < until) frame();
            std::printf("until %s: %s\n", want.c_str(), seen ? "seen" : "TIMED OUT");
            if (!seen) { code = 6; std::printf("host: state %s\n", read_state().c_str()); break; }
        } else if (op == "shot" && parts.size() >= 2) {
            frames_for(60);
            std::printf("host: capture %s %s\n", step.substr(5).c_str(), Capture(drawn, Wide(step.substr(5)).c_str()) ? "written" : "FAILED");
        } else if (op == "state" && parts.size() >= 2) {
            FILE *f = nullptr;
            if (!_wfopen_s(&f, Wide(step.substr(6)).c_str(), L"wb") && f) {
                const std::string s = read_state();
                std::fputs(s.c_str(), f);
                std::fclose(f);
            }
        } else if (op == "log") {
            std::printf("host: --- %s\n", step.substr(4).c_str());
        } else if (op == "mouse" && parts.size() >= 3) {
            // where: back-buffer pixels, or a stop's centre from the page's state; then the client area's point Windows would give
            float bx = 0, by = 0;
            bool found = true;
            const std::string target = step.substr(step.find(':', 6) + 1); // a stop's id may hold ':'
            const std::string what = parts[1].substr(0, parts[1].find('/'));
            const int delta = parts[1].find('/') != std::string::npos ? std::atoi(parts[1].c_str() + parts[1].find('/') + 1) : -120;
            if (target.size() > 1 && target[0] == '@') {
                const std::string s = read_state(), key = "{\"id\":\"" + target.substr(1) + "\",\"x\":";
                const size_t at = s.find(key);
                found = at != std::string::npos;
                if (found) {
                    const char *p = s.c_str() + at + key.size();
                    bx = std::strtof(p, nullptr);
                    const char *yk = std::strstr(p, "\"y\":");
                    by = yk ? std::strtof(yk + 4, nullptr) : 0;
                }
            } else {
                found = std::sscanf(target.c_str(), "%f,%f", &bx, &by) == 2;
            }
            if (!found) {
                std::printf("mouse: %s is not on the page: FAILED\n", target.c_str());
                code = 5;
            } else {
                RECT c{};
                GetClientRect(window, &c);
                const int cx = static_cast<int>(bx * c.right / width), cy = static_cast<int>(by * c.bottom / height);
                const LPARAM at = MAKELPARAM(cx, cy);
                std::printf("mouse: %s at %d,%d of the client area (%.0f,%.0f in the back buffer)\n", parts[1].c_str(), cx, cy, bx, by);
                if (what == "move") PostMessageW(window, WM_MOUSEMOVE, 0, at);
                else if (what == "down") PostMessageW(window, WM_LBUTTONDOWN, MK_LBUTTON, at);
                else if (what == "up") PostMessageW(window, WM_LBUTTONUP, 0, at);
                else if (what == "click") {
                    PostMessageW(window, WM_MOUSEMOVE, 0, at);
                    PostMessageW(window, WM_LBUTTONDOWN, MK_LBUTTON, at);
                    PostMessageW(window, WM_LBUTTONUP, 0, at);
                } else if (what == "wheel") {
                    POINT screen{cx, cy};
                    ClientToScreen(window, &screen);
                    PostMessageW(window, WM_MOUSEWHEEL, MAKEWPARAM(0, static_cast<SHORT>(delta)), MAKELPARAM(screen.x, screen.y));
                } else if (what == "xback") {
                    PostMessageW(window, WM_XBUTTONDOWN, MAKEWPARAM(0, XBUTTON1), at);
                    PostMessageW(window, WM_XBUTTONUP, MAKEWPARAM(0, XBUTTON1), at);
                }
                frames_for(120);
            }
        } else if (op == "gamemouse" && parts.size() >= 2) {
            frame();
            const LONG n = g_game_mouse;
            const bool ok = parts[1] == "none" ? n == 0 : n > 0;
            std::printf("gamemouse: the game's window procedure got %ld mouse messages, expected %s: %s\n", n, parts[1].c_str(), ok ? "ok" : "FAILED");
            if (!ok) code = 5;
            g_game_mouse = 0;
        } else if (op == "realkey" && parts.size() >= 3) {
            // a real key event (SendInput: the system's async state changes as a keyboard's would; F24 by default: nothing uses it)
            const WORD vk = static_cast<WORD>(std::strtoul(parts[2].c_str(), nullptr, 16));
            INPUT in{};
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = vk;
            in.ki.dwFlags = parts[1] == "up" ? KEYEVENTF_KEYUP : 0;
            const UINT sent = SendInput(1, &in, sizeof(in));
            std::printf("realkey: %s 0x%02X: %s\n", parts[1].c_str(), vk, sent == 1 ? "sent" : "refused");
            frames_for(80);
        } else if (op == "keyis" && parts.size() >= 3) {
            // as the game: GetAsyncKeyState (the function Azimuth polls) and GetKeyState, through the overlay's hooks
            frames_for(60);
            const int vk = static_cast<int>(std::strtoul(parts[1].c_str(), nullptr, 16));
            const bool down = (GetAsyncKeyState(vk) & 0x8000) != 0;
            const bool state_down = (GetKeyState(vk) & 0x8000) != 0;
            const bool want = parts[2] == "down";
            const bool ok = down == want && (want || !state_down);
            std::printf("keyis: 0x%02X async %s, state %s, expected %s: %s\n", vk, down ? "down" : "up", state_down ? "down" : "up", parts[2].c_str(), ok ? "ok" : "FAILED");
            if (!ok) code = 5;
        } else if (op == "clip" && parts.size() >= 2) {
            const RECT r = Inset();
            std::printf("clip: the game asks for %s: %s\n", parts[1].c_str(), ClipCursor(parts[1] == "inset" ? &r : nullptr) ? "done" : "refused");
            frames_for(60);
        } else if (op == "clipis" && parts.size() >= 2) {
            frames_for(60);
            RECT now{}, want{};
            GetClipCursor(&now);
            if (parts[1] == "inset") want = Inset();
            else if (parts[1] == "window") {
                GetClientRect(window, &want);
                MapWindowPoints(window, nullptr, reinterpret_cast<POINT *>(&want), 2);
            } else {
                want = RECT{GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
                            GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                            GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)};
            }
            const bool ok = EqualRect(&now, &want) != FALSE;
            std::printf("clipis: %ld,%ld,%ld,%ld expected %s (%ld,%ld,%ld,%ld): %s\n", now.left, now.top, now.right, now.bottom, parts[1].c_str(),
                        want.left, want.top, want.right, want.bottom, ok ? "ok" : "FAILED");
            if (!ok) code = 5;
        } else if (op == "cursor" && parts.size() >= 2) {
            if (parts[1] == "save") g_saved_cursor = RealCursor();
            else if (parts[1] == "restore") SetCursorPos(g_saved_cursor.x, g_saved_cursor.y); // closed by then: the real one
            else if (parts[1] == "game" && parts.size() >= 3) {
                int dx = 0, dy = 0;
                std::sscanf(parts[2].c_str(), "%d,%d", &dx, &dy);
                SetCursorPos(g_saved_cursor.x + dx, g_saved_cursor.y + dy);
            }
            frames_for(60);
        } else if (op == "cursoris" && parts.size() >= 3) {
            frames_for(60);
            int dx = 0, dy = 0;
            std::sscanf(parts[2].c_str(), "%d,%d", &dx, &dy);
            POINT now{};
            if (parts[1] == "real") now = RealCursor();
            else GetCursorPos(&now);
            const bool ok = now.x == g_saved_cursor.x + dx && now.y == g_saved_cursor.y + dy;
            std::printf("cursoris: %s %ld,%ld expected %ld,%ld: %s\n", parts[1].c_str(), now.x, now.y, g_saved_cursor.x + dx, g_saved_cursor.y + dy, ok ? "ok" : "FAILED");
            if (!ok) code = 5;
        } else if ((op == "setcursor" || op == "cursorshape") && parts.size() >= 2) {
            frame();
            if (op == "setcursor") SendMessageW(window, WM_SETCURSOR, reinterpret_cast<WPARAM>(window), MAKELPARAM(HTCLIENT, WM_MOUSEMOVE));
            const HCURSOR now = GetCursor();
            const bool ok = parts[1] == "none" ? now == nullptr : now == LoadCursorW(nullptr, IDC_ARROW);
            std::printf("setcursor: the shape is %s, expected %s: %s\n", now == nullptr ? "none" : "a cursor", parts[1].c_str(), ok ? "ok" : "FAILED");
            if (!ok) code = 5;
        } else {
            std::printf("host: unknown step %s\n", step.c_str());
        }
        std::printf("host: state %s\n", read_state().c_str());
        std::fflush(stdout);
    }
    const std::string final_state = read_state();
    std::printf("host: final %s\n", final_state.c_str());
    if (state_path) {
        FILE *f = nullptr;
        if (!_wfopen_s(&f, state_path, L"wb") && f) {
            std::fputs(final_state.c_str(), f);
            std::fclose(f);
        }
    }
    if (out) std::printf("host: capture %s\n", Capture(drawn, out) ? "written" : "FAILED");
    std::fflush(stdout);
    ExitProcess(static_cast<UINT>(code)); // the overlay's threads go with the process (it pins itself, as in a game)
}