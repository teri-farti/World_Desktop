import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/scheduler.dart';

import '../../core/ffi/engine.dart';
import '../../core/ffi/generated/api.dart' as api;
import '../../core/state/permissions.dart';

class Trail extends ChangeNotifier {
  final _clock = Stopwatch()..start();
  int get elapsed => _clock.elapsedMilliseconds;
  final points = <({ui.Offset pos, int at, int ttl, bool laser})>[];
  Timer? timer;
  void add(Json event) {
    final laser = event.containsKey('Pointer');
    final data = event[laser ? 'Pointer' : 'Mark'];
    if (data == null) return;
    if (laser) points.removeWhere((p) => p.laser);
    if (points.length >= 200) points.removeAt(0);
    points.add((
      pos: ui.Offset(data['x'].toDouble(), data['y'].toDouble()),
      at: _clock.elapsedMilliseconds,
      ttl: laser ? 400 : (data['ttl_ms'] as int).clamp(1, 10000),
      laser: laser,
    ));
    notifyListeners();
    timer ??= Timer.periodic(const Duration(milliseconds: 32), (t) {
      points.removeWhere((p) => _clock.elapsedMilliseconds - p.at >= p.ttl);
      if (points.isEmpty) {
        t.cancel();
        timer = null;
      }
      notifyListeners();
    });
  }

  @override
  void dispose() {
    timer?.cancel();
    timer = null;
    _clock.stop();
    points.clear();
    super.dispose();
  }
}

// Cover the path's flight time plus capture/encode. Only a negotiated host
// supplies a recent RTT floor. Older peers still accept at most three credits.
int frameWindow(int rttUs, int fps, {int? pathRttUs, bool congested = false}) =>
    (2 + ((pathRttUs ?? rttUs) * fps ~/ 1000000)).clamp(
      2,
      pathRttUs == null || congested ? 3 : 6,
    );

// Only an unsent run of motion with the same button state is replaceable.
// Keep coordinates on presses/releases and order relative to all other input.
class _Motion {
  _Motion(this.absolute, Json data) : data = {...data};
  final bool absolute;
  final Json data;

  bool merge(bool nextAbsolute, Json next) {
    if (absolute != nextAbsolute || data['buttons'] != next['buttons']) {
      return false;
    }
    if (absolute) {
      data['x'] = next['x'];
      data['y'] = next['y'];
    } else {
      final int dx = data['dx'] + next['dx'];
      final int dy = data['dy'] + next['dy'];
      if (dx.abs() > 32768 || dy.abs() > 32768) return false;
      data['dx'] = dx;
      data['dy'] = dy;
    }
    return true;
  }

  String encode() => jsonEncode({absolute ? 'DesktopPointer' : 'Mouse': data});
}

/// Video is independent of navigation. Only a format/control change or a
/// software frame rebuilds the viewport. HUD updates are throttled separately.
class Live extends ChangeNotifier {
  Live(
    this.id,
    this.peer,
    this.target,
    this.profile,
    this.onError, {
    this.permissions = const {},
  });
  final Json permissions;
  final String id, peer;
  final Json target;
  Json profile;
  final audioProfile = <String, dynamic>{
    'frame_us': 5000,
    'sample_rate_hz': 48000,
    'channels': 2,
    'opus_kbps': 128,
    'aec': true,
    'rnnoise': true,
    'ptt': true,
  };
  Json? audioMetrics;
  bool listen = false, microphone = false, muted = false, pressed = false;
  bool listening = false, transmitting = false;
  double volume = 1;
  Json audioSettings(bool active, bool mixer) => {
    'listen': listen && (active || mixer),
    'microphone': microphone,
    'pressed': pressed,
    'muted': muted,
    'volume': volume,
    'active': active,
    'mixer': mixer,
    'profile': audioProfile,
  };
  final void Function(Object) onError;
  final trail = Trail();
  final desktopCursor = ValueNotifier<ui.Offset?>(null);
  final hud = ValueNotifier<Json>({});
  final clock = Stopwatch()..start();
  final history = <double>[];
  int last = 0, refresh = 0;
  int? texture;
  ui.Image? image;
  bool closed = false, control = false, attached = false;
  String? slot;
  String decoder = '—';
  // Android may report a Surface presentation several frames after submission.
  // Keep the associated profile and ABR reading until the feedback arrives.
  final _submitted = <int, Json>{};
  Json? _confirmed;
  int _lastConfirmed = -1;
  bool _idr = false;
  int _window = 1;
  void requestIdr() => _idr = true;

  Future<void> start() async {
    try {
      decoder =
          await native.invokeMethod<String>('attach', {'id': id, ...profile}) ??
          'CPU';
      attached = true;
    } catch (e) {
      if (Platform.isAndroid) rethrow;
      decoder = 'CPU';
    }
    if (closed) {
      await detach();
      return;
    }
    // Both legacy and current hosts accept two requests. Start the next
    // Android capture without paying a round trip after the initial IDR.
    if (Platform.isAndroid) _window = 2;
    await api.requestFrame(sessionId: id, idr: true);
    if (Platform.isAndroid && !closed) {
      await api.requestFrame(sessionId: id, idr: false);
    }
  }

  Future<void> detach() async {
    if (!attached) return;
    attached = false;
    try {
      await native.invokeMethod('detach', id);
    } catch (e) {
      onError(e);
    }
  }

  void sample(Json event) {
    if (closed) return;
    final telemetry = event['telemetry'];
    final int? presented = event['presented'];
    if (presented != null) {
      final submitted = _submitted.remove(presented);
      if (submitted != null && presented > _lastConfirmed) {
        _lastConfirmed = presented;
        _confirmed = {...submitted, ...event};
      }
      return;
    }
    if (_submitted.length >= 64) _submitted.remove(_submitted.keys.first);
    _submitted[telemetry['frame']] = event;
    final now = clock.elapsedMicroseconds;
    if (last != 0) {
      history.add((now - last) / 1000);
      if (history.length > 90) history.removeAt(0);
    }
    last = now;
    if (now - refresh > 200000 || hud.value.isEmpty) {
      refresh = now;
      final sample = _confirmed ?? event;
      hud.value = {
        ...sample,
        if (Platform.isAndroid && sample['texture'] != null)
          'frame_window': _window,
        if (listening && audioMetrics != null) 'audio_metrics': audioMetrics,
        'confirmed': _confirmed != null,
        'history': List<double>.of(history),
        'decoder': sample['texture'] == null
            ? 'CPU'
            : sample['software'] == true
            ? 'CPU → $decoder'
            : decoder,
      };
      _confirmed = null;
    }
  }

  // A video frame contains a snapshot. Missing cursor data means Windows
  // hid it or it left this monitor. Presentation callbacks are not frames.
  void updateMarks(List marks) {
    ui.Offset? position;
    for (final mark in marks) {
      if (mark is! Json) continue;
      final m = mark['Mark'];
      if (m is Json && m['ttl_ms'] == 0) {
        final x = m['x'], y = m['y'];
        if (x is num && y is num && x >= 0 && x <= 1 && y >= 0 && y <= 1)
          position = ui.Offset(x.toDouble(), y.toDouble());
      } else {
        trail.add(mark);
      }
    }
    desktopCursor.value = position;
  }

  Future<void> frame(Json event) async {
    if (closed) return;
    sample(event);
    if (event['presented'] != null) return;
    updateMarks(event['marks'] ?? const []);
    final next = event['profile'];
    final n = BigInt.from(event['telemetry']['frame']);
    bool redraw =
        texture != event['texture'] ||
        control != event['control'] ||
        slot != event['slot'] ||
        next['width'] != profile['width'] ||
        next['height'] != profile['height'];
    if (control != event['control']) {
      _epoch++;
      _buttons = 0;
      _motion = null;
    }
    texture = event['texture'];
    control = event['control'];
    slot = event['slot'];
    profile = next;
    if (texture != null) {
      image?.dispose();
      image = null;
    } else {
      final bytes = await api.takeFrame(sessionId: id, frame: n);
      final buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
      final desc = ui.ImageDescriptor.raw(
        buffer,
        width: profile['width'],
        height: profile['height'],
        pixelFormat: ui.PixelFormat.bgra8888,
      );
      try {
        final codec = await desc.instantiateCodec();
        try {
          final result = await codec.getNextFrame();
          if (closed) {
            result.image.dispose();
            return;
          }
          image?.dispose();
          image = result.image;
        } finally {
          codec.dispose();
        }
      } finally {
        desc.dispose();
        buffer.dispose();
      }
      redraw = true;
    }
    if (closed) return;
    if (redraw) notifyListeners();
    // Let the next capture overlap the compositor wait. Only the fallback
    // image needs Dart-side backpressure. Android reports Surface callbacks.
    if (!Platform.isAndroid) {
      final feedback = _present(n);
      if (texture == null) await feedback;
    }
    if (closed) return;
    final idr = _idr;
    _idr = false;
    if (Platform.isAndroid && texture != null) {
      final targetWindow = frameWindow(
        event['telemetry']['rtt_us'] ?? 0,
        profile['fps'] ?? 60,
        pathRttUs: event['window_rtt_us'],
        congested: event['congested'] == true,
      );
      if (!idr && _window > targetWindow) {
        _window--;
        return;
      }
      if (_window < targetWindow) {
        _window++;
        await api.requestFrame(sessionId: id, idr: idr);
        if (!closed) await api.requestFrame(sessionId: id, idr: false);
        return;
      }
    }
    await api.requestFrame(sessionId: id, idr: idr);
  }

  Future<void> _present(BigInt n) async {
    if (!SchedulerBinding.instance.framesEnabled) return;
    try {
      await SchedulerBinding.instance.endOfFrame.timeout(
        const Duration(milliseconds: 80),
      );
      if (!closed &&
          _submitted.isNotEmpty &&
          _submitted.keys.last == n.toInt()) {
        await api.framePresented(sessionId: id, frame: n);
      }
    } on TimeoutException {
      // No presentation to report while the window is suspended.
    } catch (e) {
      // The native slot keeps only the newest frame. A superseded texture
      // can be discarded between endOfFrame and the call on the worker.
      if (!closed && e != 'Frame unavailable') onError(e);
    }
  }

  Future<void> _inputs = Future.value();
  int _pending = 0;
  int _epoch = 0;
  int _buttons = 0;
  _Motion? _motion;

  @protected
  Future<void> writeInput(String json) =>
      api.sendInput(sessionId: id, input: json);

  Future<void> input(Json event) {
    if (closed || !control) return Future.value();
    // FRB calls run on a worker pool. Keep key-up after key-down, even
    // if several pointers or a keyboard shortcut arrive in the same tick.
    final epoch = _epoch;
    final absolute = event.containsKey('DesktopPointer');
    final Json? mouse = event[absolute ? 'DesktopPointer' : 'Mouse'];
    _Motion? motion;
    if (mouse != null) {
      if (mouse['buttons'] == _buttons &&
          (absolute || mouse['dx'] != 0 || mouse['dy'] != 0)) {
        if (_motion?.merge(absolute, mouse) == true) return _inputs;
        if (_pending >= 12) return Future.value();
        motion = _Motion(absolute, mouse);
      }
      _buttons = mouse['buttons'];
    }
    _motion = motion;
    final json = motion == null ? jsonEncode(event) : null;
    _pending++;
    return _inputs = _inputs.then((_) async {
      try {
        if (identical(_motion, motion)) _motion = null;
        if (!closed && control && epoch == _epoch) {
          await writeInput(json ?? motion!.encode());
        }
      } catch (e) {
        if (!closed) onError(e);
      } finally {
        _pending--;
      }
    });
  }

  Future<void> overlay(Object event) async {
    if (event is Json) trail.add(event);
    try {
      await api.spectator(sessionId: id, overlay: jsonEncode(event));
    } catch (e) {
      if (!closed) onError(e);
    }
  }

  @override
  void dispose() {
    closed = true;
    image?.dispose();
    hud.dispose();
    trail.dispose();
    desktopCursor.dispose();
    unawaited(detach());
    super.dispose();
  }
}
