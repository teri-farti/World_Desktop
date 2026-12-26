#pragma once
#include <epoxy/egl.h>
#include <epoxy/gl.h>
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext_drm.h>
#include <drm_fourcc.h>
}

// VA-API owns the decoded surface. A DRM PRIME map keeps both the surface
// and its dma-buf file descriptors alive through the EGL import.
struct DmaFrame {
  AVFrame* frame = av_frame_alloc();
  ~DmaFrame() { av_frame_free(&frame); }
  bool import(GLuint texture) {
    EGLDisplay display = eglGetCurrentDisplay();
    if (display == EGL_NO_DISPLAY ||
        !epoxy_has_egl_extension(display, "EGL_EXT_image_dma_buf_import") ||
        !epoxy_has_gl_extension("GL_OES_EGL_image"))
      return false;
    auto drm = reinterpret_cast<const AVDRMFrameDescriptor*>(frame->data[0]);
    if (!drm || drm->nb_layers < 1 || drm->nb_layers > 2) return false;
    bool separate = drm->nb_layers == 2;
    if (separate ? (drm->layers[0].format != DRM_FORMAT_R8 ||
                    drm->layers[1].format != DRM_FORMAT_GR88)
                 : (drm->layers[0].format != DRM_FORMAT_NV12 ||
                    drm->layers[0].nb_planes != 2))
      return false;
    const auto& y = drm->layers[0].planes[0];
    const auto& uv = drm->layers[separate ? 1 : 0].planes[separate ? 0 : 1];
    const auto& a = drm->objects[y.object_index];
    const auto& b = drm->objects[uv.object_index];
    std::vector<EGLint> attr = {EGL_WIDTH,
                                frame->width,
                                EGL_HEIGHT,
                                frame->height,
                                EGL_LINUX_DRM_FOURCC_EXT,
                                DRM_FORMAT_NV12,
                                EGL_DMA_BUF_PLANE0_FD_EXT,
                                a.fd,
                                EGL_DMA_BUF_PLANE0_OFFSET_EXT,
                                static_cast<int>(y.offset),
                                EGL_DMA_BUF_PLANE0_PITCH_EXT,
                                static_cast<int>(y.pitch),
                                EGL_DMA_BUF_PLANE1_FD_EXT,
                                b.fd,
                                EGL_DMA_BUF_PLANE1_OFFSET_EXT,
                                static_cast<int>(uv.offset),
                                EGL_DMA_BUF_PLANE1_PITCH_EXT,
                                static_cast<int>(uv.pitch)};
    if (a.format_modifier != DRM_FORMAT_MOD_INVALID &&
        b.format_modifier != DRM_FORMAT_MOD_INVALID &&
        epoxy_has_egl_extension(display,
                                "EGL_EXT_image_dma_buf_import_modifiers")) {
      attr.insert(attr.end(), {EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
                               static_cast<int>(a.format_modifier),
                               EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
                               static_cast<int>(a.format_modifier >> 32),
                               EGL_DMA_BUF_PLANE1_MODIFIER_LO_EXT,
                               static_cast<int>(b.format_modifier),
                               EGL_DMA_BUF_PLANE1_MODIFIER_HI_EXT,
                               static_cast<int>(b.format_modifier >> 32)});
    }
    attr.push_back(EGL_NONE);
    EGLImageKHR image = eglCreateImageKHR(
        display, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, nullptr, attr.data());
    if (image == EGL_NO_IMAGE_KHR) return false;
    glBindTexture(GL_TEXTURE_2D, texture);
    glEGLImageTargetTexture2DOES(GL_TEXTURE_2D, image);
    eglDestroyImageKHR(display, image);
    return glGetError() == GL_NO_ERROR;
  }
};

struct VaDecoder {
  AVCodecContext* codec = nullptr;
  AVFrame* frame = av_frame_alloc();
  AVPacket* packet = av_packet_alloc();
  ~VaDecoder() {
    av_packet_free(&packet);
    av_frame_free(&frame);
    avcodec_free_context(&codec);
  }
  static AVPixelFormat format(AVCodecContext*, const AVPixelFormat* choices) {
    for (; *choices != AV_PIX_FMT_NONE; choices++)
      if (*choices == AV_PIX_FMT_VAAPI) return *choices;
    return AV_PIX_FMT_NONE;
  }
  bool start(unsigned kind) {
    auto impl = avcodec_find_decoder(kind == 1   ? AV_CODEC_ID_H264
                                     : kind == 2 ? AV_CODEC_ID_HEVC
                                                 : AV_CODEC_ID_AV1);
    if (!impl || !frame || !packet) return false;
    codec = avcodec_alloc_context3(impl);
    if (!codec ||
        av_hwdevice_ctx_create(&codec->hw_device_ctx, AV_HWDEVICE_TYPE_VAAPI,
                               nullptr, nullptr, 0) < 0)
      return false;
    codec->get_format = format;
    codec->flags |= AV_CODEC_FLAG_LOW_DELAY;
    return avcodec_open2(codec, impl, nullptr) >= 0;
  }
  std::shared_ptr<DmaFrame> decode(const uint8_t* bytes, size_t length) {
    av_packet_unref(packet);
    if (av_new_packet(packet, static_cast<int>(length)) < 0) return {};
    memcpy(packet->data, bytes, length);
    av_frame_unref(frame);
    if (avcodec_send_packet(codec, packet) < 0 ||
        avcodec_receive_frame(codec, frame) < 0 ||
        frame->format != AV_PIX_FMT_VAAPI)
      return {};
    auto result = std::make_shared<DmaFrame>();
    if (!result->frame) return {};
    result->frame->format = AV_PIX_FMT_DRM_PRIME;
    if (av_hwframe_map(result->frame, frame,
                       AV_HWFRAME_MAP_READ | AV_HWFRAME_MAP_DIRECT) < 0)
      return {};
    return result;
  }
};
