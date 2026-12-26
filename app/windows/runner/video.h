#pragma once
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <wmcodecdsp.h>
#include <flutter_texture_registrar.h>
#include <mutex>
#include <memory>
#include <map>
#include "../../native/texture.h"

namespace video {
using Microsoft::WRL::ComPtr;
extern FlutterDesktopTextureRegistrarRef registry;
inline ComPtr<IDXGIAdapter> adapter;

// The decoder, processor and shared surfaces all belong to one D3D11 device.
// No staging textures or Map() on the GPU path.
class Decoder {
  ComPtr<IMFTransform> transform;
  ComPtr<IMFDXGIDeviceManager> manager;
  LONGLONG pts = 0, duration = 0;
  bool outputType() {
    for (DWORD i = 0; i < 128; ++i) {
      ComPtr<IMFMediaType> type;
      GUID fmt{};
      if (FAILED(transform->GetOutputAvailableType(0, i, &type))) break;
      if (SUCCEEDED(type->GetGUID(MF_MT_SUBTYPE, &fmt)) &&
          fmt == MFVideoFormat_NV12)
        return SUCCEEDED(transform->SetOutputType(0, type.Get(), 0));
    }
    return false;
  }

 public:
  bool init(ID3D11Device* device, UINT width, UINT height, UINT fps) {
    duration = 10000000 / fps;
    UINT token = 0;
    ComPtr<IMFMediaType> type;
    ComPtr<IMFAttributes> attrs;
    if (FAILED(MFCreateDXGIDeviceManager(&token, &manager)) ||
        FAILED(manager->ResetDevice(device, token)) ||
        FAILED(CoCreateInstance(CLSID_CMSH264DecoderMFT, nullptr,
                                CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&transform))) ||
        FAILED(transform->GetAttributes(&attrs)) ||
        FAILED(attrs->SetUINT32(MF_LOW_LATENCY, TRUE)) ||
        FAILED(transform->ProcessMessage(
            MFT_MESSAGE_SET_D3D_MANAGER,
            reinterpret_cast<ULONG_PTR>(manager.Get()))) ||
        FAILED(MFCreateMediaType(&type)) ||
        FAILED(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video)) ||
        FAILED(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_H264)) ||
        FAILED(
            MFSetAttributeSize(type.Get(), MF_MT_FRAME_SIZE, width, height)) ||
        FAILED(MFSetAttributeRatio(type.Get(), MF_MT_FRAME_RATE, fps, 1)) ||
        FAILED(type->SetUINT32(MF_MT_INTERLACE_MODE,
                               MFVideoInterlace_Progressive)) ||
        FAILED(transform->SetInputType(0, type.Get(), 0)) || !outputType())
      return false;
    return SUCCEEDED(transform->ProcessMessage(
               MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)) &&
           SUCCEEDED(transform->ProcessMessage(
               MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0));
  }
  HRESULT decode(const uint8_t* data, DWORD len, IMFSample** out) {
    ComPtr<IMFMediaBuffer> buf;
    ComPtr<IMFSample> sample;
    BYTE* bytes = nullptr;
    if (FAILED(MFCreateMemoryBuffer(len, &buf)) ||
        FAILED(buf->Lock(&bytes, nullptr, nullptr)))
      return E_FAIL;
    memcpy(bytes, data, len);
    buf->Unlock();
    if (FAILED(buf->SetCurrentLength(len)) || FAILED(MFCreateSample(&sample)) ||
        FAILED(sample->AddBuffer(buf.Get())) ||
        FAILED(sample->SetSampleTime(pts)) ||
        FAILED(sample->SetSampleDuration(duration)) ||
        FAILED(transform->ProcessInput(0, sample.Get(), 0)))
      return E_FAIL;
    pts += duration;
    for (int attempt = 0; attempt < 2; attempt++) {
      MFT_OUTPUT_DATA_BUFFER result{};
      DWORD status = 0;
      HRESULT hr = transform->ProcessOutput(0, 1, &result, &status);
      if (result.pEvents) result.pEvents->Release();
      if (SUCCEEDED(hr) && result.pSample) {
        *out = result.pSample;
        return S_OK;
      }
      if (result.pSample) result.pSample->Release();
      if (hr != MF_E_TRANSFORM_STREAM_CHANGE || !outputType()) return hr;
    }
    return E_FAIL;
  }
};

struct Output {
  ComPtr<ID3D11Device> device;
  ComPtr<ID3D11DeviceContext> context;
  ComPtr<ID3D11VideoDevice> vd;
  ComPtr<ID3D11VideoContext> vc;
  ComPtr<ID3D11VideoProcessorEnumerator> enumerator;
  ComPtr<ID3D11VideoProcessor> processor;
  ComPtr<ID3D11Texture2D> surfaces[3];
  FlutterDesktopGpuSurfaceDescriptor descriptors[3]{};
  bool attempted = false;
  bool ready = false;
  ComPtr<IDXGISwapChain> detached;
  HWND popup = nullptr;
  std::mutex guard;
  int index = -1;
  int64_t texture = -1;
  UINT w = 0, h = 0, fps = 0;
  std::unique_ptr<Decoder> decoder;
  bool tried = false;
  bool init(UINT width, UINT height, UINT rate) {
    if (!rate) return false;
    fps = rate;
    w = width;
    h = height;
    FlutterDesktopTextureInfo info{};
    info.type = kFlutterDesktopGpuSurfaceTexture;
    info.gpu_surface_config = {sizeof(FlutterDesktopGpuSurfaceTextureConfig),
                               kFlutterDesktopGpuSurfaceTypeDxgiSharedHandle,
                               descriptor, this};
    texture =
        FlutterDesktopTextureRegistrarRegisterExternalTexture(registry, &info);
    return texture >= 0;
  }
  // Create the device on the Rust video worker. The Flutter thread only
  // registers a texture and never waits on the hardware decoder.
  bool createDevice() {
    if (!adapter ||
        FAILED(D3D11CreateDevice(
            adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT |
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            nullptr, 0, D3D11_SDK_VERSION, &device, nullptr, &context)))
      return false;
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width = w;
    desc.Height = h;
    desc.MipLevels = desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
    desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED;
    for (int i = 0; i < 3; i++) {
      ComPtr<IDXGIResource> resource;
      auto& d = descriptors[i];
      if (FAILED(device->CreateTexture2D(&desc, nullptr, &surfaces[i])) ||
          FAILED(surfaces[i].As(&resource)) ||
          FAILED(resource->GetSharedHandle(&d.handle)))
        return false;
      d.struct_size = sizeof(d);
      d.width = d.visible_width = w;
      d.height = d.visible_height = h;
      d.format = kFlutterDesktopPixelFormatBGRA8888;
    }
    return true;
  }
  // ANGLE may read dimensions after opening the shared handle. Keep the
  // descriptor and its resource alive until asynchronous unregistration.
  static const FlutterDesktopGpuSurfaceDescriptor* descriptor(size_t, size_t,
                                                              void* user) {
    auto output = static_cast<Output*>(user);
    std::lock_guard<std::mutex> lock(output->guard);
    return output->index < 0 ? nullptr : &output->descriptors[output->index];
  }
  bool blit(IMFSample* sample, ID3D11Texture2D* dest) {
    ComPtr<IMFMediaBuffer> buffer;
    ComPtr<IMFDXGIBuffer> dx;
    ComPtr<ID3D11Texture2D> src;
    UINT slice;
    if (FAILED(sample->GetBufferByIndex(0, &buffer)) ||
        FAILED(buffer.As(&dx)) || FAILED(dx->GetResource(IID_PPV_ARGS(&src))) ||
        FAILED(dx->GetSubresourceIndex(&slice)))
      return false;
    if (!processor) {
      D3D11_VIDEO_PROCESSOR_CONTENT_DESC desc{};
      desc.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
      desc.InputWidth = desc.OutputWidth = w;
      desc.InputHeight = desc.OutputHeight = h;
      desc.InputFrameRate = desc.OutputFrameRate = {fps, 1};
      if (FAILED(device.As(&vd)) || FAILED(context.As(&vc)) ||
          FAILED(vd->CreateVideoProcessorEnumerator(&desc, &enumerator)) ||
          FAILED(vd->CreateVideoProcessor(enumerator.Get(), 0, &processor)))
        return false;
      RECT rect = {0, 0, static_cast<LONG>(w), static_cast<LONG>(h)};
      vc->VideoProcessorSetStreamSourceRect(processor.Get(), 0, TRUE, &rect);
    }
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC in{};
    in.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
    in.Texture2D.ArraySlice = slice;
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC out{};
    out.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
    ComPtr<ID3D11VideoProcessorInputView> input;
    ComPtr<ID3D11VideoProcessorOutputView> output;
    if (FAILED(vd->CreateVideoProcessorInputView(src.Get(), enumerator.Get(),
                                                 &in, &input)) ||
        FAILED(vd->CreateVideoProcessorOutputView(dest, enumerator.Get(), &out,
                                                  &output)))
      return false;
    D3D11_VIDEO_PROCESSOR_STREAM stream{};
    stream.Enable = TRUE;
    stream.pInputSurface = input.Get();
    return SUCCEEDED(
        vc->VideoProcessorBlt(processor.Get(), output.Get(), 0, 1, &stream));
  }
  bool upload(UINT kind, const uint8_t* data, size_t len) {
    if (!attempted) {
      attempted = true;
      ready = createDevice();
    }
    if (!ready) return false;
    int next = (index + 1) % 3;
    auto dest = surfaces[next].Get();
    if (kind == 1) {
      if (!tried) {
        tried = true;
        decoder = std::make_unique<Decoder>();
        if (!decoder->init(device.Get(), w, h, fps)) decoder.reset();
      }
      if (!decoder) return false;
      ComPtr<IMFSample> sample;
      HRESULT hr = decoder->decode(data, static_cast<DWORD>(len), &sample);
      if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) return false;
      if (FAILED(hr) || !sample || !blit(sample.Get(), dest)) {
        decoder.reset();
        return false;
      }
    } else if (kind == 0 && len == static_cast<size_t>(w) * h * 4) {
      context->UpdateSubresource(dest, 0, nullptr, data, w * 4, 0);
    } else
      return false;
    context->Flush();
    std::lock_guard<std::mutex> lock(guard);
    index = next;
    if (detached && IsWindow(popup)) {
      ComPtr<ID3D11Texture2D> buffer;
      if (SUCCEEDED(detached->GetBuffer(0, IID_PPV_ARGS(&buffer)))) {
        context->CopyResource(buffer.Get(), dest);
        detached->Present(0, DXGI_PRESENT_DO_NOT_WAIT);
      }
    }
    return true;
  }
  bool popout() {
    std::lock_guard<std::mutex> lock(guard);
    if (index < 0) return false;
    if (IsWindow(popup)) {
      ShowWindow(popup, SW_RESTORE);
      return true;
    }
    detached.Reset();
    ComPtr<IDXGIDevice> dx;
    ComPtr<IDXGIAdapter> output_adapter;
    ComPtr<IDXGIFactory> factory;
    if (FAILED(device.As(&dx)) || FAILED(dx->GetAdapter(&output_adapter)) ||
        FAILED(output_adapter->GetParent(IID_PPV_ARGS(&factory))))
      return false;
    popup = CreateWindowW(L"STATIC", L"World Desktop", WS_OVERLAPPEDWINDOW,
                          CW_USEDEFAULT, CW_USEDEFAULT, 960, 560, nullptr,
                          nullptr, GetModuleHandle(nullptr), nullptr);
    DXGI_SWAP_CHAIN_DESC sc{};
    sc.BufferCount = 2;
    sc.Windowed = TRUE;
    sc.OutputWindow = popup;
    sc.BufferDesc.Width = w;
    sc.BufferDesc.Height = h;
    sc.BufferDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    sc.SampleDesc.Count = 1;
    sc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    if (FAILED(factory->CreateSwapChain(device.Get(), &sc, &detached))) {
      DestroyWindow(popup);
      return false;
    }
    ShowWindow(popup, SW_SHOW);
    return true;
  }
};
}  // namespace video
