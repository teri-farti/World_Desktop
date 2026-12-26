package world.desktop;

import android.content.Context;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.view.MotionEvent;

/** Bind to one renderer. The caller supplies the visible content rectangle. */
public final class TabletInput implements AutoCloseable, SensorEventListener {
    static { System.loadLibrary("wd_ffi"); }
    private final String session;
    private final SensorManager sensors;
    private final float[] accel = new float[3];
    private long timestamp;
    private boolean controller;
    private float sensitivity, smoothing;
    private final float[] samples = new float[96];
    private int calibration;

    private native boolean motion(String id, float[] sample, boolean controller,
                                  float sensitivity, float smoothing);
    private native boolean pen(String id, float x, float y, float pressure,
                               float tiltX, float tiltY, int flags);
    public TabletInput(Context context, String sessionId) {
        session = sessionId;
        sensors = context.getSystemService(SensorManager.class);
    }
    public void start(boolean useController, float gain, float filter) {
        close();
        controller = useController;
        sensitivity = gain;
        smoothing = filter;
        calibration = 0;
        timestamp = 0;
        if (!sensors.registerListener(this, sensors.getDefaultSensor(Sensor.TYPE_ACCELEROMETER),10000)
            || !sensors.registerListener(this, sensors.getDefaultSensor(Sensor.TYPE_GYROSCOPE),5000)) {
            close();
            throw new IllegalStateException("Accelerometer and gyroscope required");
        }
    }
    public void calibrate() { calibration = 0; }
    @Override public void onSensorChanged(SensorEvent event) {
        if (event.sensor.getType() == Sensor.TYPE_ACCELEROMETER) {
            System.arraycopy(event.values,0,accel,0,3);
            return;
        }
        float dt = (event.timestamp - timestamp) * 1.0e-9f;
        timestamp = event.timestamp;
        if (calibration < samples.length) {
            System.arraycopy(event.values,0,samples,calibration,3);
            calibration += 3;
            if (calibration == samples.length) motion(session,samples,controller,sensitivity,smoothing);
            return;
        }
        if (dt < 0.0001f || dt > 0.25f) return;
        motion(session,new float[]{event.values[0],event.values[1],event.values[2],
            accel[0],accel[1],accel[2],dt},controller,sensitivity,smoothing);
    }
    @Override public void onAccuracyChanged(Sensor sensor,int accuracy) {}
    @Override public void close() { sensors.unregisterListener(this); }
    public boolean stylus(MotionEvent e, float left, float top, float width, float height) {
        if (width <= 0 || height <= 0) return false;
        int i = e.getActionIndex();
        int tool = e.getToolType(i);
        if (tool != MotionEvent.TOOL_TYPE_STYLUS && tool != MotionEvent.TOOL_TYPE_ERASER)
            return false;
        float x = Math.max(0,Math.min(1,(e.getX(i)-left)/width));
        float y = Math.max(0,Math.min(1,(e.getY(i)-top)/height));
        int action = e.getActionMasked();
        boolean hover = action == MotionEvent.ACTION_HOVER_MOVE ||
            action == MotionEvent.ACTION_HOVER_ENTER || action == MotionEvent.ACTION_HOVER_EXIT ||
            action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP ||
            action == MotionEvent.ACTION_CANCEL;
        double angle = e.getOrientation(i);
        double slope = Math.tan(e.getAxisValue(MotionEvent.AXIS_TILT,i));
        float tx = (float)Math.toDegrees(Math.atan(Math.sin(angle)*slope));
        float ty = (float)Math.toDegrees(Math.atan(-Math.cos(angle)*slope));
        int flags = (hover ? 1 : 0) | (tool == MotionEvent.TOOL_TYPE_ERASER ? 2 : 0)
            | ((e.getButtonState() & MotionEvent.BUTTON_STYLUS_PRIMARY) != 0 ? 4 : 0);
        return pen(session,x,y,hover ? 0 : Math.min(1,e.getPressure(i)),tx,ty,flags);
    }
}
