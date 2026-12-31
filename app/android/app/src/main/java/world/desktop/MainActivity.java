package world.desktop;

import android.app.PictureInPictureParams;
import android.content.Intent;
import android.content.IntentFilter;
import android.graphics.RectF;
import android.hardware.input.InputManager;
import android.os.BatteryManager;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.WindowManager;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import io.flutter.embedding.android.FlutterActivity;
import io.flutter.embedding.engine.FlutterEngine;
import io.flutter.plugin.common.MethodChannel;
import io.flutter.view.TextureRegistry;

public final class MainActivity extends FlutterActivity {
  private final ExecutorService worker = Executors.newSingleThreadExecutor();
  private final Map<String, Output> outputs = new HashMap<>();
  private MethodChannel channel;
  private TabletInput input;
  private GamepadInput gamepad;
  private String focused;
  private boolean writing, tracking;
  private MethodChannel.Result permission;
  private boolean askedNotifications;
  private boolean fullscreen;
  private int previousOrientation;

  private void updateBars() {
    android.view.WindowInsetsController bars = getWindow().getInsetsController();
    if (bars == null) return;
    if (fullscreen) {
      bars.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
      bars.hide(android.view.WindowInsets.Type.systemBars());
    } else {
      bars.show(android.view.WindowInsets.Type.systemBars());
    }
  }

  @Override public void onWindowFocusChanged(boolean focused) {
    super.onWindowFocusChanged(focused);
    if (!focused && gamepad != null) gamepad.release();
    if (focused && fullscreen) updateBars();
  }

  private void ask(String name, MethodChannel.Result result) {
    if (checkSelfPermission(name) == android.content.pm.PackageManager.PERMISSION_GRANTED) {
      result.success(true);
    } else if (permission != null) {
      result.success(false);
    } else {
      permission = result;
      try {
        requestPermissions(new String[]{name}, 418);
      } catch (RuntimeException e) {
        permission = null;
        throw e;
      }
    }
  }
  @Override public void onRequestPermissionsResult(int code,String[] names,int[] grants) {
    super.onRequestPermissionsResult(code,names,grants);
    if (code == 418 && permission != null) {
      boolean ok = grants.length > 0 && grants[0] == android.content.pm.PackageManager.PERMISSION_GRANTED;
      permission.success(ok);
      permission=null;
    }
  }
  private final RectF video = new RectF(), viewport = new RectF();

  private final class Output {
    final TextureRegistry.SurfaceTextureEntry entry;
    final Surface surface;
    final int fps;
    SurfaceDecoder decoder;
    Output(FlutterEngine engine, int width, int height, int fps) {
      this.fps = fps;
      entry = engine.getRenderer().createSurfaceTexture();
      try {
        entry.surfaceTexture().setDefaultBufferSize(width, height);
        surface = new Surface(entry.surfaceTexture());
      } catch (RuntimeException e) {
        entry.release();
        throw e;
      }
    }
    void release() {
      worker.execute(() -> {
        try {
          if (decoder != null)
            decoder.close();
        } finally {
          surface.release();
          runOnUiThread(entry::release);
        }
      });
    }
  }

  private void stopInput() {
    if (input != null)
      input.close();
    focused = null;
    input = null;
    writing = tracking = false;
    video.setEmpty();
    viewport.setEmpty();
  }

  private void updateRefreshRate() {
    // SurfaceTexture is consumed by Flutter, so request the rate on the
    // composing window. The display and power policy choose the actual mode.
    WindowManager.LayoutParams params = getWindow().getAttributes();
    float rate = 0;
    for (Output out : outputs.values()) rate = Math.max(rate, out.fps);
    params.preferredRefreshRate = rate;
    getWindow().setAttributes(params);
  }

  private void detach(String id) {
    if (id.equals(focused) && gamepad != null) gamepad.bind(null, null);
    if (id.equals(focused))
      stopInput();
    Output out = outputs.remove(id);
    if (out != null)
      out.release();
    updateRefreshRate();
    if (outputs.isEmpty()) {
      getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
      stopService(new Intent(this, SessionService.class));
    }
  }

  @Override
  public void configureFlutterEngine(FlutterEngine engine) {
    super.configureFlutterEngine(engine);
    channel =
        new MethodChannel(engine.getDartExecutor().getBinaryMessenger(), "world.desktop/native");
    gamepad = new GamepadInput(channel, getSystemService(InputManager.class));
    channel.setMethodCallHandler((call, result) -> {
      try {
        switch (call.method) {
          case "vault":
            worker.execute(() -> {
              try {
                new DeviceVault(this);
                result.success(getFilesDir().getAbsolutePath());
              } catch (Exception | LinkageError e) {
                result.error("vault", e.toString(), null);
              }
            });
            return;
          case "recordPermission":
            ask(android.Manifest.permission.RECORD_AUDIO, result);
            return;
          case "bluetoothPermission":
            if (android.os.Build.VERSION.SDK_INT >= 31)
              ask(android.Manifest.permission.BLUETOOTH_CONNECT, result);
            else result.success(true);
            return;
          case "notificationPermission":
            if (android.os.Build.VERSION.SDK_INT >= 33 && !askedNotifications) {
              askedNotifications = true;
              ask(android.Manifest.permission.POST_NOTIFICATIONS, result);
            } else result.success(getSystemService(android.app.NotificationManager.class)
                .areNotificationsEnabled());
            return;
          case "audio": {
            boolean listen = call.argument("listen");
            boolean mic = call.argument("mic");
            SessionService.audio(listen,mic);
            break;
          }
          case "attach": {
            String id = call.argument("id");
            String codec = call.argument("codec");
            int w = call.argument("width"), h = call.argument("height");
            if (outputs.containsKey(id))
              throw new IllegalStateException("Duplicate session");
            Output out = new Output(engine, w, h, call.argument("fps"));
            try {
              startForegroundService(new Intent(this, SessionService.class));
            } catch (RuntimeException e) {
              out.release();
              throw e;
            }
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            outputs.put(id, out);
            updateRefreshRate();
            String mime = codec.equals("Hevc") ? "video/hevc"
                : codec.equals("Av1")          ? "video/av01"
                                               : "video/avc";
            worker.execute(() -> {
              try {
                out.decoder = new SurfaceDecoder(mime, w, h, out.fps, out.surface,
                    () -> runOnUiThread(() -> channel.invokeMethod("idr", id)));
                out.decoder.attach(id, out.entry.id());
                result.success(out.decoder.hardware() ? "MediaCodec HW" : "MediaCodec SW");
              } catch (Exception e) {
                runOnUiThread(() -> detach(id));
                result.error("codec", e.toString(), null);
              }
            });
            return;
          }
          case "detach":
            detach((String) call.arguments);
            break;
          case "input": {
            stopInput();
            String id = call.argument("id");
            if (!outputs.containsKey(id)) {
              gamepad.bind(null, null);
              break;
            }
            focused = id;
            input = new TabletInput(this, id);
            writing = Boolean.TRUE.equals(call.argument("enabled"));
            try {
              input.configure(call.arguments());
              gamepad.bind(id, call.argument("slot"));
            } catch (RuntimeException e) {
              gamepad.bind(null, null);
              stopInput();
              throw e;
            }
            break;
          }
          case "rect": {
            if (!call.argument("id").equals(focused))
              break;
            java.util.List<Number> r = call.argument("bounds");
            video.set(r.get(0).floatValue(), r.get(1).floatValue(), r.get(2).floatValue(),
                r.get(3).floatValue());
            viewport.set(r.get(4).floatValue(), r.get(5).floatValue(), r.get(6).floatValue(),
                r.get(7).floatValue());
            break;
          }
          case "gate":
            if (input != null)
              input.gate((boolean) call.arguments);
            break;
          case "center":
            if (input != null)
              input.calibrate();
            break;
          case "usb": {
            Intent status = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            result.success(status != null
                && (status.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0)
                       & BatteryManager.BATTERY_PLUGGED_USB)
                    != 0);
            return;
          }
          case "fullscreen": {
            boolean enabled = Boolean.TRUE.equals(call.arguments);
            if (enabled != fullscreen) {
              if (enabled) previousOrientation = getRequestedOrientation();
              fullscreen = enabled;
              setRequestedOrientation(enabled
                  ? android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                  : previousOrientation);
            }
            updateBars();
            break;
          }
          case "background":
            result.success(!outputs.isEmpty() && moveTaskToBack(true));
            return;
          case "pip":
            result.success(enterPictureInPictureMode(new PictureInPictureParams.Builder().build()));
            return;
          default:
            result.notImplemented();
            return;
        }
        result.success(null);
      } catch (Exception e) {
        result.error("native", e.toString(), null);
      }
    });
  }

  private boolean route(MotionEvent e) {
    if (input == null || !writing || video.isEmpty())
      return false;
    int i = e.getActionIndex();
    int tool = e.getToolType(i);
    boolean inside =
        viewport.contains(e.getX(i), e.getY(i)) && video.contains(e.getX(i), e.getY(i));
    if (!inside && !tracking)
      return false;
    if (tool != MotionEvent.TOOL_TYPE_ERASER && tool != MotionEvent.TOOL_TYPE_STYLUS)
      return false;
    int action = e.getActionMasked();
    if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_POINTER_DOWN)
      tracking = true;
    if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL
        || action == MotionEvent.ACTION_POINTER_UP)
      tracking = false;
    input.stylus(e, video.left, video.top, video.width(), video.height());
    return true;
  }
  @Override
  public boolean dispatchTouchEvent(MotionEvent e) {
    if (e.getActionMasked() == MotionEvent.ACTION_DOWN && writing)
      getWindow().getDecorView().requestUnbufferedDispatch(e);
    return route(e) || super.dispatchTouchEvent(e);
  }
  @Override
  public boolean dispatchKeyEvent(KeyEvent event) {
    return (gamepad != null && gamepad.key(event)) || super.dispatchKeyEvent(event);
  }
  @Override
  public boolean dispatchGenericMotionEvent(MotionEvent e) {
    if (gamepad != null && gamepad.move(e)) return true;
    return route(e) || super.dispatchGenericMotionEvent(e);
  }
  @Override
  public void onPictureInPictureModeChanged(
      boolean active, android.content.res.Configuration config) {
    super.onPictureInPictureModeChanged(active, config);
    if (channel != null)
      channel.invokeMethod("pipMode", active);
  }
  @Override
  protected void onPause() {
    if (gamepad != null) gamepad.release();
    if (channel != null) channel.invokeMethod("releasePtt", null);
    tracking = false;
    if (input != null)
      input.pause();
    super.onPause();
  }
  @Override
  protected void onResume() {
    super.onResume();
    if (input != null) {
      try {
        input.resume();
      } catch (IllegalStateException unavailable) {
        stopInput();
      }
    }
  }
  @Override
  public void cleanUpFlutterEngine(FlutterEngine engine) {
    if (gamepad != null) gamepad.close();
    gamepad = null;
    stopInput();
    for (String id : outputs.keySet().toArray(new String[0])) detach(id);
    if (permission != null) { permission.success(false); permission = null; }
    channel.setMethodCallHandler(null);
    worker.shutdown();
    super.cleanUpFlutterEngine(engine);
  }
}
