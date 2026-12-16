#include <windows.h>
#include <d3d11.h>
#include <wincodec.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <dwmapi.h>
#include <dxgi1_2.h>
#include <memory>
#include <cstdlib>

// All calls run on a dedicated MTA thread. Reuse the hardware device and staging
// texture. Keep the stream open only during a burst. Reject pre-request frames.
namespace {
using namespace winrt;
using namespace winrt::Windows::Graphics::Capture;
using namespace winrt::Windows::Graphics::DirectX;
using namespace winrt::Windows::Graphics::DirectX::Direct3D11;
using Output = void (*)(void*, const BYTE*, UINT);

struct Target {
    DWORD pid;
    HWND window = nullptr, view = nullptr;
    unsigned windows = 0, views = 0;
};

BOOL CALLBACK find_view(HWND h, LPARAM arg);

BOOL CALLBACK find_window(HWND h, LPARAM arg) {
    auto& t = *reinterpret_cast<Target*>(arg);
    DWORD pid = 0;
    GetWindowThreadProcessId(h, &pid);
    wchar_t name[128] = {};
    if (pid == t.pid && IsWindowVisible(h) && GetClassNameW(h, name, 128)
        && !wcscmp(name, L"Chrome_WidgetWin_1") && GetWindowTextLengthW(h)) {
        // Owned browser UI (e.g. the translation bubble) has no page view.
        // Count real popup pages even if they have an owner.
        if (GetWindow(h, GW_OWNER)) {
            Target popup{pid};
            EnumChildWindows(h, find_view, reinterpret_cast<LPARAM>(&popup));
            if (!popup.views) return TRUE;
        }
        t.window = h;
        ++t.windows;
    }
    return TRUE;
}

BOOL CALLBACK find_view(HWND h, LPARAM arg) {
    auto& t = *reinterpret_cast<Target*>(arg);
    wchar_t name[128] = {};
    DWORD pid = 0;
    GetWindowThreadProcessId(h, &pid);
    if (pid == t.pid && IsWindowVisible(h) && GetClassNameW(h, name, 128)
        && !wcscmp(name, L"Chrome_RenderWidgetHostHWND")) {
        t.view = h;
        ++t.views;
    }
    return TRUE;
}

// Match physical coordinates against both the WGC surface and the CDP viewport.
// Never guess the height of the toolbar or return the whole browser window.
bool bounds(Target& t, int width, int height, RECT& crop) {
    EnumWindows(find_window, reinterpret_cast<LPARAM>(&t));
    if (t.windows != 1 || IsIconic(t.window)) return false;
    EnumChildWindows(t.window, find_view, reinterpret_cast<LPARAM>(&t));
    if (t.views != 1 || !GetWindowRect(t.view, &crop)) return false;
    RECT frame{};
    if (FAILED(DwmGetWindowAttribute(t.window, DWMWA_EXTENDED_FRAME_BOUNDS, &frame, sizeof(frame)))) return false;
    if (frame.right-frame.left != width || frame.bottom-frame.top != height) {
        if (!GetWindowRect(t.window, &frame) || frame.right-frame.left != width || frame.bottom-frame.top != height)
            return false;
    }
    OffsetRect(&crop, -frame.left, -frame.top);
    return crop.left >= 0 && crop.top >= 0 && crop.right <= width && crop.bottom <= height;
}

struct Stream {
    HWND window;
    int width, height;
    Direct3D11CaptureFramePool pool{nullptr};
    GraphicsCaptureSession session{nullptr};
    std::shared_ptr<handle> ready;
    event_token token{};

    Stream(const IDirect3DDevice& dev, HWND hwnd) : window(hwnd) {
        auto factory = get_activation_factory<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
        GraphicsCaptureItem item{nullptr};
        check_hresult(factory->CreateForWindow(hwnd, guid_of<GraphicsCaptureItem>(), put_abi(item)));
        auto size = item.Size();
        width = size.Width;
        height = size.Height;
        pool = Direct3D11CaptureFramePool::CreateFreeThreaded(dev, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size);
        session = pool.CreateCaptureSession(item);
        session.IsCursorCaptureEnabled(false);
        ready = std::make_shared<handle>(CreateEventW(nullptr, FALSE, FALSE, nullptr));
        token = pool.FrameArrived([signal = ready](auto const&, auto const&) { SetEvent(signal->get()); });
        session.StartCapture();
    }

    ~Stream() {
        try { pool.FrameArrived(token); session.Close(); pool.Close(); } catch (...) {}
    }

    Direct3D11CaptureFrame next(INT64 since, DWORD budget) {
        const auto deadline = GetTickCount64() + budget;
        for (;;) {
            const auto now = GetTickCount64();
            if (now >= deadline) return nullptr;
            if (auto frame = pool.TryGetNextFrame()) {
                if (frame.SystemRelativeTime().count() >= since) return frame;
                frame.Close();
            } else if (WaitForSingleObject(ready->get(), DWORD(deadline-now)) != WAIT_OBJECT_0) {
                return nullptr;
            }
        }
    }
};

struct Encoder {
    std::unique_ptr<Stream> stream;
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;
    com_ptr<ID3D11Texture2D> staging;
    com_ptr<IWICImagingFactory> wic;
    IDirect3DDevice dev{nullptr};
    UINT width = 0, height = 0;

    Encoder() {
        if (!GraphicsCaptureSession::IsSupported()) throw hresult_error(E_NOTIMPL);
        // No WARP or software rasterizer. Test actual D3D hardware capability
        // rather than guessing from laptop/VM type or a display name.
        com_ptr<IDXGIFactory1> factory;
        check_hresult(CreateDXGIFactory1(__uuidof(IDXGIFactory1), factory.put_void()));
        for (UINT i = 0; ; ++i) {
            com_ptr<IDXGIAdapter1> gpu;
            if (FAILED(factory->EnumAdapters1(i, gpu.put()))) break;
            DXGI_ADAPTER_DESC1 desc{};
            if (FAILED(gpu->GetDesc1(&desc)) ||
                (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE | DXGI_ADAPTER_FLAG_REMOTE))) continue;
            // Basic Render/Display, Hyper-V, VMware, VirtualBox and virtio.
            switch (desc.VendorId) {
                case 0x1414: case 0x15ad: case 0x80ee: case 0x1af4: case 0x1b36: continue;
            }
            if (SUCCEEDED(D3D11CreateDevice(gpu.get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION,
                device.put(), nullptr, context.put()))) break;
        }
        if (!device) throw hresult_error(DXGI_ERROR_UNSUPPORTED);
        com_ptr<::IInspectable> raw;
        check_hresult(CreateDirect3D11DeviceFromDXGIDevice(device.as<IDXGIDevice>().get(), raw.put()));
        dev = raw.as<IDirect3DDevice>();
        wic = create_instance<IWICImagingFactory>(CLSID_WICImagingFactory);
    }

    void jpeg(BYTE* pixels, UINT pitch, Output emit, void* dest) {
        com_ptr<IStream> stream;
        check_hresult(CreateStreamOnHGlobal(nullptr, TRUE, stream.put()));
        com_ptr<IWICBitmapEncoder> enc;
        check_hresult(wic->CreateEncoder(GUID_ContainerFormatJpeg, nullptr, enc.put()));
        check_hresult(enc->Initialize(stream.get(), WICBitmapEncoderNoCache));
        com_ptr<IWICBitmapFrameEncode> frame;
        com_ptr<IPropertyBag2> props;
        check_hresult(enc->CreateNewFrame(frame.put(), props.put()));
        PROPBAG2 opt{};
        opt.pstrName = const_cast<wchar_t*>(L"ImageQuality");
        VARIANT v{};
        v.vt = VT_R4;
        v.fltVal = 0.60f;
        check_hresult(props->Write(1, &opt, &v));
        check_hresult(frame->Initialize(props.get()));
        check_hresult(frame->SetSize(width, height));
        WICPixelFormatGUID fmt = GUID_WICPixelFormat24bppBGR;
        check_hresult(frame->SetPixelFormat(&fmt));
        com_ptr<IWICBitmap> bitmap;
        check_hresult(wic->CreateBitmapFromMemory(width, height, GUID_WICPixelFormat32bppBGRA,
            pitch, pitch * height, pixels, bitmap.put()));
        com_ptr<IWICBitmapSource> bgr;
        check_hresult(WICConvertBitmapSource(fmt, bitmap.get(), bgr.put()));
        check_hresult(frame->WriteSource(bgr.get(), nullptr));
        check_hresult(frame->Commit());
        check_hresult(enc->Commit());
        STATSTG stat{};
        check_hresult(stream->Stat(&stat, STATFLAG_NONAME));
        HGLOBAL mem{};
        check_hresult(GetHGlobalFromStream(stream.get(), &mem));
        if (stat.cbSize.HighPart || !stat.cbSize.LowPart || stat.cbSize.LowPart > GlobalSize(mem)) return;
        if (auto ptr = static_cast<BYTE*>(GlobalLock(mem))) {
            emit(dest, ptr, stat.cbSize.LowPart);
            GlobalUnlock(mem);
        }
    }

    void capture(DWORD pid, int w, int h, Output emit, void* dest) {
        Target owner{pid};
        EnumWindows(find_window, reinterpret_cast<LPARAM>(&owner));
        if (owner.windows != 1 || IsIconic(owner.window)) return;
        LARGE_INTEGER now, freq;
        QueryPerformanceCounter(&now);
        QueryPerformanceFrequency(&freq);
        const INT64 since = INT64(double(now.QuadPart) * 10000000.0 / freq.QuadPart);
        const bool reuse = stream && stream->window == owner.window;
        if (!reuse) stream = std::make_unique<Stream>(dev, owner.window);
        RECT rect{};
        Target t{pid};
        auto& s = *stream;
        if (!bounds(t, s.width, s.height, rect) || t.window != owner.window ||
            abs(rect.right - rect.left - w) > 1 || abs(rect.bottom - rect.top - h) > 1) {
            stream.reset();
            return;
        }
        // CSS dimensions are rounded at fractional Windows display scales.
        w = rect.right - rect.left;
        h = rect.bottom - rect.top;
        if (w <= 0 || h <= 0) return;
        auto frame = s.next(since, reuse ? 45 : 250);
        if (!frame) { stream.reset(); return; }
        auto actual = frame.ContentSize();
        com_ptr<ID3D11Texture2D> tex;
        check_hresult(frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>()
            ->GetInterface(__uuidof(ID3D11Texture2D), tex.put_void()));
        D3D11_TEXTURE2D_DESC d{};
        tex->GetDesc(&d);
        Target after{pid};
        RECT check{};
        if (actual.Width != s.width || actual.Height != s.height ||
            d.Width != UINT(s.width) || d.Height != UINT(s.height) ||
            !bounds(after, s.width, s.height, check) || after.window != t.window ||
            after.view != t.view || !EqualRect(&rect, &check)) {
            frame.Close(); stream.reset(); return;
        }
        if (!staging || width != UINT(w) || height != UINT(h)) {
            d.Width = width = w;
            d.Height = height = h;
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            staging = nullptr;
            check_hresult(device->CreateTexture2D(&d, nullptr, staging.put()));
        }
        D3D11_BOX region{UINT(rect.left), UINT(rect.top), 0, UINT(rect.right), UINT(rect.bottom), 1};
        context->CopySubresourceRegion(staging.get(), 0, 0, 0, 0, tex.get(), 0, &region);
        frame.Close();
        D3D11_MAPPED_SUBRESOURCE m{};
        check_hresult(context->Map(staging.get(), 0, D3D11_MAP_READ, 0, &m));
        struct Unmap {
            Encoder& e;
            ~Unmap() { e.context->Unmap(e.staging.get(), 0); }
        } guard{*this};
        // Some remote desktops supply a transparent or entirely black surface.
        // A genuinely black page is also safe to retry via CDP.
        auto pixels = static_cast<BYTE*>(m.pData);
        for (UINT y = 4; y + 4 < height; y += 16) {
            auto row = pixels + y * m.RowPitch;
            for (UINT x = 4; x + 4 < width; x += 16) {
                const auto px = row + 4*x;
                if (px[3] && (px[0] || px[1] || px[2])) {
                    jpeg(pixels, m.RowPitch, emit, dest);
                    return;
                }
            }
        }
    }
};
}

extern "C" int aib_wgc_capture(DWORD pid, int w, int h, Output emit, void* dest) noexcept {
    struct Apartment {
        Apartment() {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        ~Apartment() { winrt::uninit_apartment(); }
    };
    try {
        thread_local Apartment apartment;
        thread_local std::unique_ptr<Encoder> encoder;
        if (!pid) {
            if (encoder) encoder->stream.reset();
            return 1;
        }
        if (!encoder) encoder = std::make_unique<Encoder>();
        try { encoder->capture(pid, w, h, emit, dest); }
        catch (...) { encoder.reset(); }
        return 1;
    } catch (...) {
        return 0; // Permanent fallback for this worker, including no hardware adapter.
    }
}
