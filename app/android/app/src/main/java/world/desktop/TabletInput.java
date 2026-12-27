package world.desktop;

import android.content.Context;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.view.MotionEvent;

/** Bind to one renderer. The caller supplies the visible content rectangle. */
public final class TabletInput implements AutoCloseable, SensorEventListener {
  static {
    System.loadLibrary("wd_ffi");
  }
  private final String session;
  private final SensorManager sensors;
  private final float[] accel = new float[3];
  private long timestamp;
  private boolean controller, rotation;
  private final float[] matrix = new float[9];
  private final float[] angles = new float[3];
  private final float[] center = new float[3];
  private boolean centered;
  private float sensitivity, smoothing;
  private final float[] samples = new float[96];
  private volatile int calibration;
  private final float[] sample = new float[7];
  private float gainX, gainY, dead, curve;
  private String button;
  private volatile boolean active;
  private boolean enabled, inContact;
  private float lastX, lastY;
  private android.os.HandlerThread thread;
  private android.os.Handler handler;

  public void configure(java.util.Map<String, Object> settings) {
    button = (String) settings.get("button");
    curve = ((Number) settings.get("curve")).floatValue();
    gainX =
        ((Number) settings.get("x")).floatValue() * ((boolean) settings.get("invertX") ? -1 : 1);
    gainY =
        ((Number) settings.get("y")).floatValue() * ((boolean) settings.get("invertY") ? -1 : 1);
    dead = ((Number) settings.get("dead")).floatValue();
    active = "always".equals(settings.get("activation"));
    enabled = !"off".equals(settings.get("gyro"));
    controller = "pad".equals(settings.get("gyro"));
    sensitivity = controller ? 1 : 900;
    smoothing = .15f;
    resume();
  }
  public void gate(boolean value) {
    active = value;
  }
  private float axis(float value, float gain) {
    return Math.abs(value) < dead ? 0 : value * gain;
  }

  private native boolean motion(
      String id, float[] sample, boolean controller, float sensitivity, float smoothing);
  private native boolean pen(
      String id, float x, float y, float pressure, float tiltX, float tiltY, int flags);
  public TabletInput(Context context, String sessionId) {
    session = sessionId;
    sensors = context.getSystemService(SensorManager.class);
  }
  public void resume() {
    if (!enabled || thread != null)
      return;
    thread = new android.os.HandlerThread("wd-gyro");
    thread.start();
    handler = new android.os.Handler(thread.getLooper());
    calibration = 0;
    timestamp = 0;
    centered = false;
    Sensor orientation = sensors.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
    rotation = controller && orientation != null
        && sensors.registerListener(this, orientation, 5000, handler);
    if (!sensors.registerListener(
            this, sensors.getDefaultSensor(Sensor.TYPE_ACCELEROMETER), 10000, handler)
        || (!rotation
            && !sensors.registerListener(
                this, sensors.getDefaultSensor(Sensor.TYPE_GYROSCOPE), 5000, handler))) {
      close();
      throw new IllegalStateException("Accelerometer and gyroscope required");
    }
  }
  public void calibrate() {
    if (handler != null)
      handler.post(() -> {
        calibration = 0;
        centered = false;
      });
  }
  @Override
  public void onSensorChanged(SensorEvent event) {
    if (event.sensor.getType() == Sensor.TYPE_ACCELEROMETER) {
      System.arraycopy(event.values, 0, accel, 0, 3);
      return;
    }
    float dt = (event.timestamp - timestamp) * 1.0e-9f;
    timestamp = event.timestamp;
    if (rotation) {
      SensorManager.getRotationMatrixFromVector(matrix, event.values);
      SensorManager.getOrientation(matrix, angles);
      if (!centered) {
        System.arraycopy(angles, 0, center, 0, 3);
        centered = true;
      }
      // Relative wheel angle in radians. Wrap at +/- pi.
      for (int i = 0; i < 3; i++) {
        double d = angles[i] - center[i];
        sample[i] = axis((float) Math.atan2(Math.sin(d), Math.cos(d)), i == 1 ? gainY : gainX);
      }
    } else {
      sample[0] = axis(event.values[0], gainX);
      sample[1] = axis(event.values[1], gainY);
      sample[2] = axis(event.values[2], gainX);
    }
    if (calibration < samples.length) {
      System.arraycopy(sample, 0, samples, calibration, 3);
      calibration += 3;
      if (calibration == samples.length)
        motion(session, samples, controller, sensitivity, smoothing);
      return;
    }
    if (dt < 0.0001f || dt > 0.25f)
      return;
    if (!active)
      return;
    System.arraycopy(accel, 0, sample, 3, 3);
    sample[6] = dt;
    motion(session, sample, controller, sensitivity, smoothing);
  }
  @Override
  public void onAccuracyChanged(Sensor sensor, int accuracy) {}
  public void pause() {
    if (inContact) {
      pen(session, lastX, lastY, 0, 0, 0, 1);
      inContact = false;
    }
    sensors.unregisterListener(this);
    if (thread != null)
      thread.quit();
    thread = null;
    handler = null;
  }
  @Override
  public void close() {
    enabled = false;
    active = false;
    pause();
  }
  public boolean stylus(MotionEvent e, float left, float top, float width, float height) {
    if (width <= 0 || height <= 0)
      return false;
    int i = e.getActionIndex();
    int tool = e.getToolType(i);
    if (tool != MotionEvent.TOOL_TYPE_STYLUS && tool != MotionEvent.TOOL_TYPE_ERASER)
      return false;
    for (int h = 0; h < e.getHistorySize(); h++) {
      float x0 = Math.max(0, Math.min(1, (e.getHistoricalX(i, h) - left) / width));
      float y0 = Math.max(0, Math.min(1, (e.getHistoricalY(i, h) - top) / height));
      send(e, i, tool, h, x0, y0);
    }
    float x = Math.max(0, Math.min(1, (e.getX(i) - left) / width));
    float y = Math.max(0, Math.min(1, (e.getY(i) - top) / height));
    return send(e, i, tool, -1, x, y);
  }
  private boolean send(MotionEvent e, int i, int tool, int h, float x, float y) {
    int action = e.getActionMasked();
    boolean hover = action == MotionEvent.ACTION_HOVER_MOVE
        || action == MotionEvent.ACTION_HOVER_ENTER || action == MotionEvent.ACTION_HOVER_EXIT
        || action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_POINTER_UP
        || action == MotionEvent.ACTION_CANCEL;
    double angle = h < 0 ? e.getOrientation(i) : e.getHistoricalOrientation(i, h);
    double slope = Math.tan(h < 0 ? e.getAxisValue(MotionEvent.AXIS_TILT, i)
                                  : e.getHistoricalAxisValue(MotionEvent.AXIS_TILT, i, h));
    float tx = (float) Math.toDegrees(Math.atan(Math.sin(angle) * slope));
    float ty = (float) Math.toDegrees(Math.atan(-Math.cos(angle) * slope));
    boolean first = (e.getButtonState() & MotionEvent.BUTTON_STYLUS_PRIMARY) != 0;
    boolean second = (e.getButtonState() & MotionEvent.BUTTON_STYLUS_SECONDARY) != 0;
    boolean swap = "eraser".equals(button);
    int flags = (hover ? 1 : 0)
        | (tool == MotionEvent.TOOL_TYPE_ERASER || (swap ? first : second) ? 2 : 0)
        | ((swap ? second : first) ? 4 : 0);
    float p = h < 0 ? e.getPressure(i) : e.getHistoricalPressure(i, h);
    boolean sent = pen(session, x, y,
        hover ? 0 : (float) Math.pow(Math.max(0, Math.min(1, p)), curve), tx, ty, flags);
    if (sent) {
      inContact = !hover;
      lastX = x;
      lastY = y;
    }
    return sent;
  }
}
