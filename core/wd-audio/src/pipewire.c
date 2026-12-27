#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <pthread.h>
#include <unistd.h>

typedef void (*Pcm)(void *, float *, uint32_t, bool);
struct Device {
    struct pw_thread_loop *loop;
    struct pw_stream *stream;
    void *user;
    Pcm pcm;
    bool input;
    bool running;
    uint32_t stride;
    atomic_int state;
};
static void state_changed(void *ptr, enum pw_stream_state old, enum pw_stream_state state,
                          const char *error) {
    (void)old;
    (void)error;
    atomic_store(&((struct Device *)ptr)->state, state);
}
// Data-thread callback: only mapped interleaved F32 buffers and a bounded ring.
static void process(void *ptr) {
    struct Device *d = ptr;
    struct pw_buffer *b = pw_stream_dequeue_buffer(d->stream);
    if (!b)
        return;
    if (b->buffer && b->buffer->n_datas == 1) {
        struct spa_data *data = &b->buffer->datas[0];
        struct spa_chunk *c = data->chunk;
        if (data->data && c) {
            if (d->input) {
                uint32_t offset = SPA_MIN(c->offset, data->maxsize);
                uint32_t size = SPA_MIN(c->size, data->maxsize - offset);
                if (offset % sizeof(float) == 0)
                    d->pcm(d->user, (float *)((uint8_t *)data->data + offset), size / d->stride,
                           true);
            } else {
                uint32_t frames = data->maxsize / d->stride;
                if (b->requested && b->requested < frames)
                    frames = (uint32_t)b->requested;
                d->pcm(d->user, data->data, frames, false);
                c->offset = 0;
                c->stride = d->stride;
                c->size = frames * d->stride;
                b->size = frames;
            }
        }
    }
    pw_stream_queue_buffer(d->stream, b);
}
static const struct pw_stream_events events = {
    .version = PW_VERSION_STREAM_EVENTS, .state_changed = state_changed, .process = process};
void wd_pw_close(struct Device *d) {
    if (d->running)
        pw_thread_loop_stop(d->loop);
    if (d->stream)
        pw_stream_destroy(d->stream);
    if (d->loop)
        pw_thread_loop_destroy(d->loop);
    free(d);
}
int wd_pw_state(struct Device *d) { return atomic_load(&d->state); }
static pthread_once_t once = PTHREAD_ONCE_INIT;
static void init(void) { pw_init(NULL, NULL); }
struct Device *wd_pw_open(uint32_t ch, bool input, bool sink, const char *target, Pcm handler,
                          void *user) {
    pthread_once(&once, init);
    struct Device *d = calloc(1, sizeof(*d));
    if (!d)
        return NULL;
    d->pcm = handler;
    d->user = user;
    d->input = input;
    d->stride = ch * sizeof(float);
    atomic_init(&d->state, PW_STREAM_STATE_CONNECTING);
    d->loop = pw_thread_loop_new("wd-pipewire", NULL);
    if (!d->loop)
        goto fail;
    struct pw_properties *props = pw_properties_new(
        PW_KEY_MEDIA_TYPE, "Audio", PW_KEY_MEDIA_CATEGORY, input ? "Capture" : "Playback",
        PW_KEY_MEDIA_ROLE, "Game", PW_KEY_NODE_LATENCY, "120/48000", NULL);
    if (!props)
        goto fail;
    if (target[0]) {
        pw_properties_set(props, PW_KEY_TARGET_OBJECT, target);
        pw_properties_set(props, "node.dont-fallback", "true");
        pw_properties_set(props, "node.dont-reconnect", "true");
        if (input)
            pw_properties_set(props, PW_KEY_STREAM_MONITOR, "true");
    }
    if (sink)
        pw_properties_set(props, PW_KEY_STREAM_CAPTURE_SINK, "true");
    d->stream =
        pw_stream_new_simple(pw_thread_loop_get_loop(d->loop), "World Desktop", props, &events, d);
    if (!d->stream)
        goto fail;
    uint8_t pod[1024];
    struct spa_pod_builder builder = SPA_POD_BUILDER_INIT(pod, sizeof(pod));
    struct spa_audio_info_raw raw = {.format = SPA_AUDIO_FORMAT_F32,
                                     .rate = 48000,
                                     .channels = ch,
                                     .position = {SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR,
                                                  SPA_AUDIO_CHANNEL_FC, SPA_AUDIO_CHANNEL_LFE,
                                                  SPA_AUDIO_CHANNEL_RL, SPA_AUDIO_CHANNEL_RR,
                                                  SPA_AUDIO_CHANNEL_SL, SPA_AUDIO_CHANNEL_SR}};
    if (ch == 1)
        raw.position[0] = SPA_AUDIO_CHANNEL_MONO;
    const struct spa_pod *format = spa_format_audio_raw_build(&builder, SPA_PARAM_EnumFormat, &raw);
    if (pw_stream_connect(d->stream, input ? PW_DIRECTION_INPUT : PW_DIRECTION_OUTPUT, PW_ID_ANY,
                          PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS |
                              PW_STREAM_FLAG_RT_PROCESS |
                              (target[0] ? PW_STREAM_FLAG_DONT_RECONNECT : 0),
                          &format, 1) < 0)
        goto fail;
    if (pw_thread_loop_start(d->loop) < 0)
        goto fail;
    d->running = true;
    for (unsigned i = 0; i < 100; i++) {
        int state = wd_pw_state(d);
        if (state == PW_STREAM_STATE_STREAMING)
            return d;
        if (state <= PW_STREAM_STATE_UNCONNECTED)
            break;
        usleep(3000);
    }
fail:
    wd_pw_close(d);
    return NULL;
}
