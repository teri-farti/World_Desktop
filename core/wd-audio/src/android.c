#include <aaudio/AAudio.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <time.h>

typedef void (*Callback)(void *, float *, uint32_t, bool);
typedef struct Stream {
    AAudioStream *handle;
    Callback pcm;
    void *ctx;
    bool input;
    atomic_bool disconnected;
} Stream;
static aaudio_data_callback_result_t process(AAudioStream *stream, void *user, void *data,
                                             int32_t frames) {
    (void)stream;
    Stream *s = user;
    s->pcm(s->ctx, data, frames, s->input);
    return AAUDIO_CALLBACK_RESULT_CONTINUE;
}
static void error(AAudioStream *stream, void *user, aaudio_result_t code) {
    (void)stream;
    (void)code;
    atomic_store(&((Stream *)user)->disconnected, true);
}
int wd_open(uint32_t kind, uint32_t pid, const uint16_t *id, uint32_t ch, Callback pcm, void *ctx,
            Stream **out) {
    (void)pid;
    (void)id;
    if (kind > 1 || ch > 2)
        return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    AAudioStreamBuilder *b = NULL;
    int r = AAudio_createStreamBuilder(&b);
    if (r != AAUDIO_OK)
        return r;
    Stream *s = calloc(1, sizeof(Stream));
    if (!s) {
        AAudioStreamBuilder_delete(b);
        return AAUDIO_ERROR_NO_MEMORY;
    }
    s->pcm = pcm;
    s->ctx = ctx;
    s->input = kind == 1;
    atomic_init(&s->disconnected, false);
    AAudioStreamBuilder_setDirection(b,
                                     s->input ? AAUDIO_DIRECTION_INPUT : AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(b, AAUDIO_FORMAT_PCM_FLOAT);
    AAudioStreamBuilder_setChannelCount(b, ch);
    AAudioStreamBuilder_setSampleRate(b, 48000);
    AAudioStreamBuilder_setPerformanceMode(b, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
    AAudioStreamBuilder_setUsage(b, AAUDIO_USAGE_GAME);
    if (s->input)
        AAudioStreamBuilder_setInputPreset(b, AAUDIO_INPUT_PRESET_VOICE_RECOGNITION);
    AAudioStreamBuilder_setDataCallback(b, process, s);
    AAudioStreamBuilder_setErrorCallback(b, error, s);
    for (int attempt = 0; attempt < 2; attempt++) {
        AAudioStreamBuilder_setSharingMode(b, attempt ? AAUDIO_SHARING_MODE_SHARED
                                                      : AAUDIO_SHARING_MODE_EXCLUSIVE);
        r = AAudioStreamBuilder_openStream(b, &s->handle);
        if (r != AAUDIO_OK)
            continue;
        AAudioStream_setBufferSizeInFrames(s->handle,
                                           AAudioStream_getFramesPerBurst(s->handle) * 2);
        r = AAudioStream_requestStart(s->handle);
        if (r == AAUDIO_OK)
            break;
        AAudioStream_close(s->handle);
        s->handle = NULL;
    }
    AAudioStreamBuilder_delete(b);
    if (r == AAUDIO_OK)
        *out = s;
    else
        free(s);
    return r;
}
int wd_poll(Stream *s) {
    return atomic_load(&s->disconnected) ? AAUDIO_ERROR_DISCONNECTED : AAUDIO_OK;
}
// Worker-only. The HAL timestamp includes the route's presentation delay
// when available. Keep the Java route estimate during warmup or on error.
uint32_t wd_delay(Stream *s) {
    if (s->input)
        return 0;
    int64_t frame, ns;
    if (AAudioStream_getTimestamp(s->handle, CLOCK_MONOTONIC, &frame, &ns) != AAUDIO_OK)
        return 0;
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0)
        return 0;
    int64_t queued = AAudioStream_getFramesWritten(s->handle) - frame;
    int64_t us = (ns - (int64_t)now.tv_sec * 1000000000 - now.tv_nsec) / 1000 + queued * 1000 / 48;
    return us >= 1000 && us <= 500000 ? (uint32_t)us : 0;
}
void wd_close(Stream *s) {
    AAudioStream_requestStop(s->handle);
    AAudioStream_close(s->handle);
    free(s);
}
