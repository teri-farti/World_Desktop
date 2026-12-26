package world.desktop;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.view.Surface;
import java.nio.ByteBuffer;
import java.io.IOException;

public final class SurfaceDecoder implements AutoCloseable {
    static { System.loadLibrary("wd_ffi"); }
    private final MediaCodec decoder;
    private native boolean bind(String session, long texture);
    private String session;
    public synchronized void attach(String id, long texture) {
        if (session != null || texture < 0 || !bind(id,texture))
            throw new IllegalStateException("Could not register Surface");
        session = id;
    }
    private final MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
    private final Runnable requestIdr;
    public SurfaceDecoder(String mime,int w,int h,Surface surface,Runnable onResume) throws IOException {
        requestIdr = onResume;
        MediaFormat format = MediaFormat.createVideoFormat(mime,w,h);
        format.setInteger(MediaFormat.KEY_LOW_LATENCY,1);
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE,16*1024*1024);
        decoder = MediaCodec.createDecoderByType(mime);
        try {
            decoder.configure(format,surface,null,0);
            decoder.start();
        } catch (RuntimeException e) { decoder.release(); throw e; }
    }
    public synchronized boolean push(byte[] unit,long ptsUs,boolean keyframe) {
        drain();
        int slot = decoder.dequeueInputBuffer(2000);
        if (slot < 0) return false;
        ByteBuffer b = decoder.getInputBuffer(slot);
        if (b == null || b.capacity()<unit.length) {
            decoder.queueInputBuffer(slot,0,0,ptsUs,0);
            requestIdr.run();
            return false;
        }
        b.clear();
        b.put(unit);
        decoder.queueInputBuffer(slot,0,unit.length,ptsUs,keyframe ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
        drain();
        return true;
    }
    public synchronized void drain() {
        int latest = -1;
        for (;;) {
            int index = decoder.dequeueOutputBuffer(info,0);
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) continue;
            if (index < 0) break;
            if (latest >= 0) decoder.releaseOutputBuffer(latest,false);
            latest = index;
        }
        if (latest >= 0) decoder.releaseOutputBuffer(latest,true);
    }
    public synchronized void resume(Surface surface) {
        decoder.setOutputSurface(surface);
        decoder.flush();
        requestIdr.run();
    }
    @Override public synchronized void close() {
        if (session != null) bind(session,-1);
        try { decoder.stop(); } finally { decoder.release(); }
    }
}
