#define NOMINMAX
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audioclientactivationparams.h>
#include <endpointvolume.h>
#include <ksmedia.h>
#include <roapi.h>
#include <wrl.h>
#include <wrl/wrappers/corewrappers.h>
#include <algorithm>
#include <memory>
#include <string>

using namespace Microsoft::WRL;
using namespace Microsoft::WRL::Wrappers;
#define TRY(expr)                                                                                  \
    do {                                                                                           \
        HRESULT result_ = (expr);                                                                  \
        if (FAILED(result_))                                                                       \
            return result_;                                                                        \
    } while (0)

struct Apartment {
    HRESULT init = RoInitialize(RO_INIT_MULTITHREADED);
    ~Apartment() {
        if (SUCCEEDED(init))
            RoUninitialize();
    }
};

struct Activation final : RuntimeClass<RuntimeClassFlags<ClassicCom>,
                                       IActivateAudioInterfaceCompletionHandler, FtmBase> {
    HANDLE done = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    HRESULT status = E_PENDING;
    ComPtr<IAudioClient> client;
    AUDIOCLIENT_ACTIVATION_PARAMS params{};
    PROPVARIANT blob{};
    ~Activation() {
        if (done)
            CloseHandle(done);
    }
    STDMETHODIMP ActivateCompleted(IActivateAudioInterfaceAsyncOperation *op) override {
        ComPtr<IUnknown> obj;
        HRESULT hr = op->GetActivateResult(&status, &obj);
        if (FAILED(hr))
            status = hr;
        else if (SUCCEEDED(status))
            status = obj.As(&client);
        SetEvent(done);
        return S_OK;
    }
    HRESULT open(DWORD pid) {
        if (!done)
            return E_FAIL;
        params.ActivationType = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
        params.ProcessLoopbackParams.TargetProcessId = pid;
        params.ProcessLoopbackParams.ProcessLoopbackMode =
            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE;
        blob.vt = VT_BLOB;
        blob.blob.cbSize = sizeof(params);
        blob.blob.pBlobData = reinterpret_cast<BYTE *>(&params);
        ComPtr<IActivateAudioInterfaceAsyncOperation> op;
        TRY(ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                                        __uuidof(IAudioClient), &blob, this, &op));
        return WaitForSingleObject(done, 3000) == WAIT_OBJECT_0 ? status : E_ABORT;
    }
};
static HRESULT endpoint(const wchar_t *id, EDataFlow flow, IMMDevice **output) {
    ComPtr<IMMDeviceEnumerator> devices;
    TRY(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                         IID_PPV_ARGS(&devices)));
    if (!id || !*id)
        return devices->GetDefaultAudioEndpoint(flow, eConsole, output);
    ComPtr<IMMDevice> device;
    TRY(devices->GetDevice(id, &device));
    DWORD state;
    TRY(device->GetState(&state));
    ComPtr<IMMEndpoint> ep;
    TRY(device.As(&ep));
    EDataFlow actual;
    TRY(ep->GetDataFlow(&actual));
    if (actual != flow || state != DEVICE_STATE_ACTIVE)
        return E_INVALIDARG;
    // Never lease the owner's default endpoint as a private cable.
    for (auto role : {eConsole, eMultimedia, eCommunications}) {
        ComPtr<IMMDevice> current;
        if (SUCCEEDED(devices->GetDefaultAudioEndpoint(flow, role, &current))) {
            LPWSTR name = nullptr;
            TRY(current->GetId(&name));
            bool shared = _wcsicmp(id, name) == 0;
            CoTaskMemFree(name);
            if (shared)
                return E_ACCESSDENIED;
        }
    }
    return device.CopyTo(output);
}
using PcmCallback = void (*)(void *, float *, UINT32, bool);
struct Stream {
    Apartment apartment;
    ComPtr<IAudioClient> client;
    ComPtr<IAudioCaptureClient> input;
    ComPtr<IAudioRenderClient> output;
    UINT32 capacity = 0;
    UINT32 period = 480;
    PcmCallback callback;
    void *ctx;
    HANDLE process = nullptr;
    ~Stream() {
        if (client)
            client->Stop();
        if (process)
            CloseHandle(process);
    }
    HRESULT start(UINT32 kind, DWORD pid, const wchar_t *id, UINT32 ch) {
        TRY(apartment.init);
        ComPtr<IMMDevice> dev;
        if (kind == 3) {
            process = OpenProcess(SYNCHRONIZE, FALSE, pid);
            if (!process)
                return E_ACCESSDENIED;
            auto activation = Make<Activation>();
            if (!activation)
                return E_OUTOFMEMORY;
            TRY(activation->open(pid));
            client = activation->client;
        } else {
            TRY(endpoint(id, kind == 1 ? eCapture : eRender, &dev));
        }
        WAVEFORMATEXTENSIBLE format{};
        format.Format = {WAVE_FORMAT_EXTENSIBLE,
                         WORD(ch),
                         48000,
                         48000 * ch * 4,
                         WORD(4 * ch),
                         32,
                         sizeof(WAVEFORMATEXTENSIBLE) - sizeof(WAVEFORMATEX)};
        format.Samples.wValidBitsPerSample = 32;
        format.dwChannelMask = ch == 1 ? 4 : ch == 2 ? 3 : ch == 6 ? 0x3f : 0x63f;
        format.SubFormat = KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
        DWORD flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if (kind >= 2 && kind <= 4)
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        // Request the smallest supported shared period for the exact PCM
        // format. Loopback and conversion use the standard IAudioClient path.
        bool initialized = false;
        if (kind == 0 || kind == 1 || kind == 5) {
            ComPtr<IAudioClient3> fast;
            UINT32 normal, fundamental, minimum, maximum;
            if (SUCCEEDED(dev->Activate(__uuidof(IAudioClient3), CLSCTX_ALL, nullptr, &fast)) &&
                SUCCEEDED(fast->GetSharedModeEnginePeriod(&format.Format, &normal, &fundamental,
                                                          &minimum, &maximum)) &&
                minimum > 0 && minimum <= 480 &&
                SUCCEEDED(fast->InitializeSharedAudioStream(0, minimum, &format.Format, nullptr))) {
                period = minimum;
                client = fast;
                initialized = true;
            }
        }
        if (!initialized) {
            if (dev)
                TRY(dev->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, &client));
            TRY(client->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &format.Format, nullptr));
        }
        TRY(client->GetBufferSize(&capacity));
        if (kind == 0 || kind == 5) {
            TRY(client->GetService(IID_PPV_ARGS(&output)));
        } else {
            TRY(client->GetService(IID_PPV_ARGS(&input)));
        }
        return client->Start();
    }
    HRESULT pump() {
        if (process && WaitForSingleObject(process, 0) != WAIT_TIMEOUT)
            return E_ABORT;
        if (input) {
            for (int i = 0; i < 8; i++) {
                BYTE *data;
                UINT32 n;
                DWORD flags;
                HRESULT hr = input->GetBuffer(&data, &n, &flags, nullptr, nullptr);
                if (hr == AUDCLNT_S_BUFFER_EMPTY)
                    break;
                TRY(hr);
                callback(ctx,
                         flags & AUDCLNT_BUFFERFLAGS_SILENT ? nullptr
                                                            : reinterpret_cast<float *>(data),
                         n, true);
                TRY(input->ReleaseBuffer(n));
            }
        } else {
            UINT32 used;
            TRY(client->GetCurrentPadding(&used));
            if (used >= capacity || used >= period)
                return S_OK;
            UINT32 n = std::min(capacity, period) - used;
            BYTE *data;
            TRY(output->GetBuffer(n, &data));
            callback(ctx, reinterpret_cast<float *>(data), n, false);
            TRY(output->ReleaseBuffer(n, 0));
        }
        return S_OK;
    }
};
extern "C" HRESULT wd_open(UINT32 kind, DWORD pid, const wchar_t *id, UINT32 ch, PcmCallback cb,
                           void *ctx, Stream **out) {
    auto s = std::make_unique<Stream>();
    s->callback = cb;
    s->ctx = ctx;
    TRY(s->start(kind, pid, id, ch));
    *out = s.release();
    return S_OK;
}
extern "C" UINT32 wd_period(Stream *stream) { return stream->period; }
extern "C" HRESULT wd_poll(Stream *stream) { return stream->pump(); }
extern "C" void wd_close(Stream *stream) { delete stream; }
extern "C" DWORD wd_pid(UINT64 window) {
    DWORD pid = 0;
    GetWindowThreadProcessId(reinterpret_cast<HWND>(window), &pid);
    return pid;
}
extern "C" HRESULT wd_endpoint(const wchar_t *id, bool mic) {
    Apartment a;
    ComPtr<IMMDevice> dev;
    return endpoint(id, mic ? eCapture : eRender, &dev);
}
// Save the original device ID. Restoration can run on a different worker
// and the console default may have changed since the first listener joined.
struct Muted {
    LPWSTR id = nullptr;
    BOOL was = FALSE;
    ~Muted() { CoTaskMemFree(id); }
};
extern "C" HRESULT wd_mute(Muted **result) {
    Apartment a;
    auto m = std::make_unique<Muted>();
    ComPtr<IMMDevice> dev;
    ComPtr<IAudioEndpointVolume> v;
    TRY(endpoint(nullptr, eRender, &dev));
    TRY(dev->GetId(&m->id));
    TRY(dev->Activate(__uuidof(IAudioEndpointVolume), CLSCTX_ALL, nullptr, &v));
    TRY(v->GetMute(&m->was));
    TRY(v->SetMute(TRUE, nullptr));
    *result = m.release();
    return S_OK;
}
extern "C" HRESULT wd_restore(Muted *muted) {
    Apartment a;
    std::unique_ptr<Muted> m(muted);
    ComPtr<IMMDeviceEnumerator> devices;
    ComPtr<IMMDevice> dev;
    ComPtr<IAudioEndpointVolume> v;
    TRY(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                         IID_PPV_ARGS(&devices)));
    TRY(devices->GetDevice(m->id, &dev));
    TRY(dev->Activate(__uuidof(IAudioEndpointVolume), CLSCTX_ALL, nullptr, &v));
    return v->SetMute(m->was, nullptr);
}

// WinRT policy ABI is versioned independently from Core Audio. Refuse an
// unknown interface instead of redirecting the global default endpoint.
struct Policy : IInspectable {
    virtual void unused00() = 0;
    virtual void unused01() = 0;
    virtual void unused02() = 0;
    virtual void unused03() = 0;
    virtual void unused04() = 0;
    virtual void unused05() = 0;
    virtual void unused06() = 0;
    virtual void unused07() = 0;
    virtual void unused08() = 0;
    virtual void unused09() = 0;
    virtual void unused10() = 0;
    virtual void unused11() = 0;
    virtual void unused12() = 0;
    virtual void unused13() = 0;
    virtual void unused14() = 0;
    virtual void unused15() = 0;
    virtual void unused16() = 0;
    virtual void unused17() = 0;
    virtual void unused18() = 0;
    virtual HRESULT STDMETHODCALLTYPE SetPersistedDefaultAudioEndpoint(DWORD, EDataFlow, ERole,
                                                                       HSTRING) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetPersistedDefaultAudioEndpoint(DWORD, EDataFlow, ERole,
                                                                       HSTRING *) = 0;
};
static HRESULT factory(Policy **p) {
    auto name = HStringReference(L"Windows.Media.Internal.AudioPolicyConfig");
    for (auto id :
         {L"{ab3d4648-e242-459f-b02f-541c70306324}", L"{2a59116d-6c4f-45e0-a74f-707e3fef9258}"}) {
        IID iid;
        TRY(IIDFromString(id, &iid));
        if (SUCCEEDED(RoGetActivationFactory(name.Get(), iid, reinterpret_cast<void **>(p))))
            return S_OK;
    }
    return E_NOINTERFACE;
}
struct Route {
    DWORD pid;
    HANDLE process = nullptr;
    HString previous[6];
    int applied = 0;
    ~Route() {
        Apartment a;
        ComPtr<Policy> policy;
        if (process && WaitForSingleObject(process, 0) == WAIT_TIMEOUT &&
            SUCCEEDED(factory(&policy))) {
            while (applied) {
                int i = --applied;
                policy->SetPersistedDefaultAudioEndpoint(pid, EDataFlow(i / 3), ERole(i % 3),
                                                         previous[i].Get());
            }
        }
        if (process)
            CloseHandle(process);
    }
};
extern "C" HRESULT wd_bind(DWORD pid, const wchar_t *render, const wchar_t *mic, Route **result) {
    Apartment a;
    ComPtr<Policy> policy;
    TRY(factory(&policy));
    auto route = std::make_unique<Route>();
    route->pid = pid;
    route->process = OpenProcess(SYNCHRONIZE, FALSE, pid);
    if (!route->process)
        return E_ACCESSDENIED;
    for (int i = 0; i < 6; i++) {
        const auto flow = EDataFlow(i / 3);
        const auto role = ERole(i % 3);
        const auto id = flow == eRender ? render : mic;
        if (!*id)
            continue;
        std::wstring path = LR"(\\?\SWD#MMDEVAPI#)";
        path += id;
        path += flow == eRender ? L"#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
                                : L"#{2eef81be-33fa-4800-9670-1cd474972c3f}";
        HRESULT hr = policy->GetPersistedDefaultAudioEndpoint(pid, flow, role,
                                                              route->previous[i].GetAddressOf());
        if (FAILED(hr) && hr != HRESULT_FROM_WIN32(ERROR_NOT_FOUND))
            return hr;
        TRY(policy->SetPersistedDefaultAudioEndpoint(pid, flow, role,
                                                     HStringReference(path.c_str()).Get()));
        route->applied = i + 1;
    }
    *result = route.release();
    return S_OK;
}
extern "C" void wd_unbind(Route *route) { delete route; }
