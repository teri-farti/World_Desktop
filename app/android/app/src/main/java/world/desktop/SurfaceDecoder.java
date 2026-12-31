package world.desktop;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.Handler;
import android.os.HandlerThread;
import android.view.Surface;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.LinkedHashMap;

public final class SurfaceDecoder implements AutoCloseable {
    static { System.loadLibrary("wd_ffi"); }
    private final MediaCodec decoder;
    private final HandlerThread outputThread = new HandlerThread("wd-video-output");
    private final Handler output;
    private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
    private final Runnable requestIdr;
    private final Runnable poll = this::drain;
    private String session;
    private boolean closed;
    private boolean needKeyframe;
    public boolean hardware() { return decoder.getCodecInfo().isHardwareAccelerated(); }
    private long drainUntil;
    private long lastPts;
    private native boolean bind(String session, long texture);
    private native void rendered(String session, long sequence, long decodeUs, long renderUs);

    private static final class Sample {
        final long sequence;
        final long queued;
        long ready;

        Sample(long frame, long now) {
            sequence = frame;
            queued = now;
        }
    }

    private final LinkedHashMap<Long, Sample> samples = new LinkedHashMap<>();

    public synchronized void attach(String id, long texture) {
        if (closed || session != null || texture < 0 || !bind(id, texture))
            throw new IllegalStateException("Could not register Surface");
        session = id;
    }

    public SurfaceDecoder(String mime, int w, int h, int fps, Surface surface, Runnable onResume)
            throws IOException {
        requestIdr = onResume;
        MediaFormat format = MediaFormat.createVideoFormat(mime, w, h);
        format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 16 * 1024 * 1024);
        decoder = MediaCodec.createDecoderByType(mime);
        try {
            outputThread.start();
            output = new Handler(outputThread.getLooper());
            decoder.configure(format, surface, null, 0);
            decoder.setOnFrameRenderedListener(this::onRendered, output);
            decoder.start();
        } catch (RuntimeException e) {
            if (outputThread.isAlive()) outputThread.quitSafely();
            decoder.release();
            throw e;
        }
    }

    private synchronized void onRendered(MediaCodec codec, long pts, long nanoTime) {
        Sample sample = samples.remove(pts);
        if (closed || session == null || sample == null || sample.ready == 0
                || nanoTime < sample.ready) return;
        rendered(session, sample.sequence, (sample.ready - sample.queued) / 1000,
                 (nanoTime - sample.ready) / 1000);
    }

    public synchronized boolean push(byte[] unit, long frame, boolean keyframe) {
        if (closed || session == null) return false;
        if (needKeyframe && !keyframe) return true;
        int slot = decoder.dequeueInputBuffer(0);
        if (slot < 0) {
            // push holds the same monitor as the output poll. Recycle any
            // ready buffers here before waiting for a slot or requesting IDR.
            drainReady();
            slot = decoder.dequeueInputBuffer(2000);
        }
        if (slot < 0) {
            // The missed unit may be a reference. Ignore dependent frames
            // already in flight and restart on the next IDR.
            needKeyframe = true;
            requestIdr.run();
            return true;
        }
        ByteBuffer b = decoder.getInputBuffer(slot);
        long pts = Math.max(lastPts + 1, System.nanoTime() / 1000);
        lastPts = pts;
        if (b == null || b.capacity() < unit.length) {
            decoder.queueInputBuffer(slot, 0, 0, pts, 0);
            requestIdr.run();
            return false;
        }
        b.clear();
        b.put(unit);
        long queued = System.nanoTime();
        decoder.queueInputBuffer(slot, 0, unit.length, pts,
                keyframe ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
        needKeyframe = false;
        if (samples.size() >= 64) samples.remove(samples.keySet().iterator().next());
        samples.put(pts, new Sample(frame, queued));
        drainUntil = queued + 250_000_000L;
        output.removeCallbacks(poll);
        output.post(poll);
        return true;
    }

    // Called with the decoder monitor held. Only drain() schedules a poll.
    private void drainReady() {
        int latest = -1;
        long pts = 0;
        for (;;) {
            int index = decoder.dequeueOutputBuffer(info, 0);
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) continue;
            if (index < 0) break;
            if (latest >= 0) {
                decoder.releaseOutputBuffer(latest, false);
                samples.remove(pts);
            }
            latest = index;
            pts = info.presentationTimeUs;
        }
        if (latest >= 0) {
            Sample sample = samples.get(pts);
            if (sample != null) sample.ready = System.nanoTime();
            decoder.releaseOutputBuffer(latest, true);
        }
    }

    public synchronized void drain() {
        if (closed) return;
        drainReady();
        if (System.nanoTime() < drainUntil) {
            for (Sample sample : samples.values()) {
                if (sample.ready == 0) {
                    output.postDelayed(poll, 1);
                    break;
                }
            }
        }
    }

    public synchronized void resume(Surface surface) {
        if (closed) return;
        output.removeCallbacks(poll);
        samples.clear();
        decoder.setOutputSurface(surface);
        decoder.flush();
        needKeyframe = true;
        requestIdr.run();
    }

    @Override public synchronized void close() {
        if (closed) return;
        closed = true;
        if (session != null) bind(session, -1);
        output.removeCallbacksAndMessages(null);
        outputThread.quitSafely();
        samples.clear();
        try { decoder.stop(); } finally { decoder.release(); }
    }
}
