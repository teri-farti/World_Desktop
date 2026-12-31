package world.desktop;

import android.hardware.input.InputManager;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import io.flutter.plugin.common.MethodChannel;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;

/** One local controller for the slot granted to the active stream. */
final class GamepadInput implements InputManager.InputDeviceListener {
  private final MethodChannel channel;
  private final InputManager manager;
  private String id, slot;
  private int device = -1, buttons, hat;
  private boolean left, right;
  private final int[] axes = new int[6];

  GamepadInput(MethodChannel channel, InputManager manager) {
    this.channel = channel;
    this.manager = manager;
    manager.registerInputDeviceListener(this, null);
  }

  void bind(String stream, String assigned) {
    if (Objects.equals(id, stream) && Objects.equals(slot, assigned)) return;
    release();
    id = stream;
    slot = assigned;
  }

  void close() {
    bind(null, null);
    manager.unregisterInputDeviceListener(this);
  }

  void release() {
    if (device == -1) return;
    buttons = hat = 0;
    left = right = false;
    Arrays.fill(axes, 0);
    send();
    device = -1;
  }

  @Override public void onInputDeviceAdded(int id) {}
  @Override public void onInputDeviceChanged(int id) {}
  @Override public void onInputDeviceRemoved(int id) {
    if (device == id) release();
  }

  private boolean accepts(int sourceId) {
    return id != null && slot != null && sourceId >= 0 && (device == -1 || device == sourceId);
  }

  boolean key(KeyEvent event) {
    if (!accepts(event.getDeviceId()) ||
        (!event.isFromSource(InputDevice.SOURCE_GAMEPAD) &&
         !event.isFromSource(InputDevice.SOURCE_JOYSTICK) &&
         !(event.isFromSource(InputDevice.SOURCE_DPAD) && event.getDeviceId() == device)))
      return false;
    if (event.getAction() != KeyEvent.ACTION_DOWN && event.getAction() != KeyEvent.ACTION_UP)
      return false;
    int mask = switch (event.getKeyCode()) {
      case KeyEvent.KEYCODE_DPAD_UP -> 1;
      case KeyEvent.KEYCODE_DPAD_DOWN -> 2;
      case KeyEvent.KEYCODE_DPAD_LEFT -> 4;
      case KeyEvent.KEYCODE_DPAD_RIGHT -> 8;
      case KeyEvent.KEYCODE_BUTTON_START -> 16;
      case KeyEvent.KEYCODE_BUTTON_SELECT -> 32;
      case KeyEvent.KEYCODE_BUTTON_THUMBL -> 64;
      case KeyEvent.KEYCODE_BUTTON_THUMBR -> 128;
      case KeyEvent.KEYCODE_BUTTON_L1 -> 256;
      case KeyEvent.KEYCODE_BUTTON_R1 -> 512;
      case KeyEvent.KEYCODE_BUTTON_A -> 4096;
      case KeyEvent.KEYCODE_BUTTON_B -> 8192;
      case KeyEvent.KEYCODE_BUTTON_X -> 16384;
      case KeyEvent.KEYCODE_BUTTON_Y -> 32768;
      case KeyEvent.KEYCODE_BUTTON_L2, KeyEvent.KEYCODE_BUTTON_R2 -> 0;
      default -> -1;
    };
    if (mask < 0) return false;
    if (event.getRepeatCount() != 0 && event.getAction() == KeyEvent.ACTION_DOWN) return true;
    device = event.getDeviceId();
    boolean down = event.getAction() == KeyEvent.ACTION_DOWN;
    if (mask != 0) buttons = down ? buttons | mask : buttons & ~mask;
    else if (event.getKeyCode() == KeyEvent.KEYCODE_BUTTON_L2) left = down;
    else right = down;
    send();
    return true;
  }

  private static int axis(float value) {
    return Math.abs(value) < 0.06f ? 0 : Math.round(Math.max(-1f, Math.min(1f, value)) * 32767);
  }

  boolean move(MotionEvent e) {
    if (!accepts(e.getDeviceId()) || !e.isFromSource(InputDevice.SOURCE_JOYSTICK)
        || e.getActionMasked() != MotionEvent.ACTION_MOVE) return false;
    device = e.getDeviceId();
    float x = e.getAxisValue(MotionEvent.AXIS_HAT_X);
    float y = e.getAxisValue(MotionEvent.AXIS_HAT_Y);
    hat = (y < -0.5f ? 1 : y > 0.5f ? 2 : 0) | (x < -0.5f ? 4 : x > 0.5f ? 8 : 0);
    axes[0] = axis(e.getAxisValue(MotionEvent.AXIS_X));
    axes[1] = axis(-e.getAxisValue(MotionEvent.AXIS_Y));
    axes[2] = axis(e.getAxisValue(MotionEvent.AXIS_Z));
    axes[3] = axis(-e.getAxisValue(MotionEvent.AXIS_RZ));
    axes[4] = axis(Math.max(e.getAxisValue(MotionEvent.AXIS_LTRIGGER), e.getAxisValue(MotionEvent.AXIS_BRAKE)));
    axes[5] = axis(Math.max(e.getAxisValue(MotionEvent.AXIS_RTRIGGER), e.getAxisValue(MotionEvent.AXIS_GAS)));
    send();
    return true;
  }

  private void send() {
    Map<String, Object> state = new HashMap<>();
    state.put("id", id);
    state.put("slot", slot);
    state.put("buttons", buttons | hat);
    state.put("axes", Arrays.asList(axes[0], axes[1], axes[2], axes[3],
        left ? 32767 : axes[4], right ? 32767 : axes[5]));
    channel.invokeMethod("gamepad", state);
  }
}
