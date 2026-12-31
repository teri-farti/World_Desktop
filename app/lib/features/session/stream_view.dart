import 'dart:async';
import 'dart:io';
import 'dart:ui' show PointerDeviceKind;

import 'package:flutter/services.dart';
import 'package:flutter/gestures.dart' show PointerScrollEvent;

import '../../core/ffi/engine.dart';
import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';
import '../controls/controls.dart';
import 'host_indicator.dart';
import 'exchange.dart';
import 'hud.dart';
import 'audio.dart';
import 'session.dart';

class Sessions extends StatefulWidget {
  const Sessions(this.app, {super.key});
  final Desktop app;
  @override
  State<Sessions> createState() => _SessionsState();
}

class _SessionsState extends State<Sessions> {
  bool split = false, host = false;
  late final StreamSubscription<List<String>> drops;
  @override
  void initState() {
    super.initState();
    final app = widget.app;
    drops = app.drops.stream.listen((paths) {
      if (!mounted || host || ModalRoute.of(context)?.isCurrent != true) return;
      final streams = app.streams.values.toList();
      if (streams.isEmpty) return;
      final i = app.active.clamp(0, streams.length - 1);
      app.run(
        () => confirmDrop(context, app, [
          streams[i],
          if (split && streams.length > 1) streams[(i + 1) % streams.length],
        ], paths),
      );
    });
  }

  @override
  void dispose() {
    drops.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final app = widget.app, all = app.streams.values.toList();
    if (all.isEmpty) return HostIndicator(app);
    final selected = app.active.clamp(0, all.length - 1);
    Widget viewport(int i) =>
        StreamViewport(app, all[i], key: ValueKey(all[i].id));
    return Column(
      children: [
        if (!app.theater || host)
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                for (int i = 0; i < all.length; i++)
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: ChoiceChip(
                      label: Text(app.name(all[i].peer)),
                      selected: !host && selected == i,
                      onSelected: (_) {
                        setState(() {
                          app.active = i;
                          host = false;
                        });
                      },
                    ),
                  ),
                if (app.incoming.isNotEmpty) ...[
                  Image.asset('assets/planet.png', width: 26, height: 26),
                  space,
                  ChoiceChip(
                    label: const Text('Хост'),
                    selected: host,
                    onSelected: (v) => setState(() => host = v),
                  ),
                  TextButton.icon(
                    style: TextButton.styleFrom(
                      foregroundColor: colors(context).error,
                    ),
                    icon: const Icon(Icons.stop_circle_outlined),
                    onPressed: () => app.run(app.stop),
                    label: const Text('Остановить все сеансы'),
                  ),
                ],
                if (all.length > 1 && !Platform.isAndroid)
                  IconButton(
                    tooltip: 'Split View',
                    onPressed: () => setState(() => split = !split),
                    icon: const Icon(Icons.vertical_split),
                  ),
                if (Platform.isAndroid)
                  IconButton(
                    tooltip: 'Картинка в картинке',
                    onPressed: () => app.run(() async {
                      await native.invokeMethod('pip');
                    }),
                    icon: const Icon(Icons.picture_in_picture_alt),
                  ),
                if (!Platform.isAndroid)
                  IconButton(
                    tooltip: 'Открепить видео',
                    onPressed: () => app.run(() async {
                      await native.invokeMethod('popout', all[selected].id);
                    }),
                    icon: const Icon(Icons.open_in_new),
                  ),
              ],
            ),
          ),
        if (!app.theater || host) const SizedBox(height: 8),
        Expanded(
          child: host
              ? HostIndicator(app)
              : split && all.length > 1
              ? Row(
                  children: [
                    Expanded(child: viewport(selected)),
                    const SizedBox(width: 8),
                    Expanded(child: viewport((selected + 1) % all.length)),
                  ],
                )
              : GestureDetector(
                  onHorizontalDragEnd:
                      Platform.isAndroid && all.length > 1 && !app.theater
                      ? (d) => setState(
                          () => app.active =
                              (selected + (d.primaryVelocity! < 0 ? 1 : -1)) %
                              all.length,
                        )
                      : null,
                  child: viewport(selected),
                ),
        ),
      ],
    );
  }
}

final scanKeys = {
  PhysicalKeyboardKey.escape: 1,
  PhysicalKeyboardKey.backspace: 14,
  PhysicalKeyboardKey.tab: 15,
  PhysicalKeyboardKey.enter: 28,
  PhysicalKeyboardKey.controlLeft: 29,
  PhysicalKeyboardKey.controlRight: 285,
  PhysicalKeyboardKey.shiftLeft: 42,
  PhysicalKeyboardKey.shiftRight: 54,
  PhysicalKeyboardKey.altLeft: 56,
  PhysicalKeyboardKey.altRight: 312,
  PhysicalKeyboardKey.space: 57,
  PhysicalKeyboardKey.arrowLeft: 331,
  PhysicalKeyboardKey.arrowUp: 328,
  PhysicalKeyboardKey.arrowRight: 333,
  PhysicalKeyboardKey.arrowDown: 336,
  PhysicalKeyboardKey.bracketLeft: 26,
  PhysicalKeyboardKey.bracketRight: 27,
  PhysicalKeyboardKey.slash: 53,
  PhysicalKeyboardKey.period: 52,
  PhysicalKeyboardKey.comma: 51,
  PhysicalKeyboardKey.minus: 12,
  PhysicalKeyboardKey.equal: 13,
  PhysicalKeyboardKey.semicolon: 39,
  PhysicalKeyboardKey.quote: 40,
  PhysicalKeyboardKey.backslash: 43,
  PhysicalKeyboardKey.metaLeft: 347,
  PhysicalKeyboardKey.metaRight: 348,
  PhysicalKeyboardKey.delete: 339,
  PhysicalKeyboardKey.home: 327,
  PhysicalKeyboardKey.end: 335,
};
int? scanCode(PhysicalKeyboardKey key) {
  if (scanKeys.containsKey(key)) return scanKeys[key];
  if ((key.usbHidUsage >> 16) != 7) return null;
  const rows = {
    '1234567890': 2,
    'QWERTYUIOP': 16,
    'ASDFGHJKL': 30,
    'ZXCVBNM': 44,
  };
  final k = key.usbHidUsage & 255;
  final ch = k >= 4 && k <= 29
      ? String.fromCharCode(k + 61)
      : k >= 30 && k <= 39
      ? '${(k - 29) % 10}'
      : '';
  if (ch.isEmpty) return null;
  for (final e in rows.entries) {
    if (e.key.contains(ch)) return e.value + e.key.indexOf(ch);
  }
  return null;
}

/// Shared content rectangle for painting, annotations and native pen coordinates.
Rect videoRect(Size source, Size size, String fit, double dpr) {
  if (source.isEmpty || size.isEmpty || dpr <= 0) return Rect.zero;
  final actual = switch (fit) {
    '1:1' => source / dpr,
    'Fill' =>
      source *
          (size.width / source.width > size.height / source.height
              ? size.width / source.width
              : size.height / source.height),
    'Stretch' => size,
    _ => applyBoxFit(BoxFit.contain, source, size).destination,
  };
  return Alignment.center.inscribe(actual, Offset.zero & size);
}

class StreamViewport extends StatefulWidget {
  const StreamViewport(this.app, this.live, {super.key});
  final Desktop app;
  final Live live;
  @override
  State<StreamViewport> createState() => _StreamState();
}

class _StreamState extends State<StreamViewport> {
  final view = GlobalKey();
  final transform = TransformationController();
  final keys = <int>{};
  Live get live => widget.live;
  Desktop get app => widget.app;
  String tool = 'Zoom';
  String get fit => app.fit;
  int hud = 0;
  bool edit = false, gate = false;
  bool expanded = false;
  final fingers = <int, Offset>{};
  PointerDownEvent? pending;
  bool pinching = false;
  bool get showBar => !app.theater || expanded || edit;
  int lastMark = 0;
  Rect area = Rect.zero;
  bool get input => live.control && tool == 'Ввод' && !edit;
  bool get desktop =>
      live.target.containsKey('Physical') ||
      live.target.containsKey('VirtualDisplay');
  bool get absolutePointer => desktop || live.target.containsKey('Game');
  int? contact;
  bool rightClick = false;
  bool initialMode = true;
  @override
  void initState() {
    super.initState();
    live.addListener(sync);
    sync();
  }

  void sync() {
    if (live.control && initialMode) {
      initialMode = false;
      if (live.permissions['mouse'] == true ||
          live.permissions['keyboard'] == true ||
          live.permissions['gamepad'] == true) {
        tool = 'Ввод';
      }
    }
    if (!live.control) {
      initialMode = true;
      fingers.clear();
      pinching = false;
      pending = null;
      contact = null;
      keys.clear();
      if (tool == 'Ввод') tool = 'Zoom';
    }
    if (!Platform.isAndroid) return;
    app.run(() async {
      await native.invokeMethod('input', {
        'id': input ? live.id : '',
        ...app.pen,
        'slot': live.permissions['gamepad'] == true ? live.slot : null,
        'enabled': app.pen['enabled'] && live.permissions['stylus'] == true,
        if (live.permissions['gyro'] != true ||
            app.pen['gyro'] == 'pad' && live.permissions['gamepad'] != true ||
            app.pen['gyro'] == 'mouse' && live.permissions['mouse'] != true)
          'gyro': 'off',
      });
      if (mounted) bounds();
    });
  }

  void bounds() {
    if (!Platform.isAndroid || !input || area.isEmpty) return;
    final box = view.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize) return;
    final origin = box.localToGlobal(Offset.zero),
        dpr = View.of(context).devicePixelRatio;
    final video = MatrixUtils.transformRect(
      transform.value,
      area,
    ).shift(origin);
    final frame = origin & box.size;
    app.run(
      () => native.invokeMethod<void>('rect', {
        'id': live.id,
        'bounds': [
          for (final r in [video, frame]) ...[
            r.left * dpr,
            r.top * dpr,
            r.right * dpr,
            r.bottom * dpr,
          ],
        ],
      }),
    );
  }

  void release() {
    pending = null;
    contact = null;
    for (final n in keys) {
      live.input({
        'Key': {'scan': n, 'down': false},
      });
    }
    keys.clear();
    if (input && live.permissions['mouse'] == true)
      live.input({
        'Mouse': {'dx': 0, 'dy': 0, 'buttons': 0},
      });
  }

  @override
  void dispose() {
    release();
    live.removeListener(sync);
    if (Platform.isAndroid)
      app.run(() => native.invokeMethod<void>('input', {'id': ''}));
    transform.dispose();
    super.dispose();
  }

  // Hold a stationary first touch until release so pinching never starts
  // with an accidental desktop click. Dragging commits the held press.
  void gesture(PointerEvent e) {
    if (e.kind != PointerDeviceKind.touch || tool == 'Zoom' || edit) {
      if (e is PointerUpEvent || e is PointerCancelEvent) {
        fingers.remove(e.pointer);
        if (fingers.isEmpty) pinching = false;
      }
      if (tool == 'Zoom' && e.kind == PointerDeviceKind.touch) return;
      if (e is PointerCancelEvent) {
        release();
        return;
      }
      pointer(e);
      return;
    }
    if (e is PointerDownEvent) {
      fingers[e.pointer] = e.localPosition;
      if (fingers.length == 1) {
        pending = e;
      } else {
        pinching = true;
        if (contact != null) release();
        pending = null;
      }
      return;
    }
    if (!fingers.containsKey(e.pointer)) return;
    if (e is PointerUpEvent || e is PointerCancelEvent) {
      fingers.remove(e.pointer);
      if (!pinching && e is PointerUpEvent) {
        if (pending != null) pointer(pending!);
        pointer(e);
      } else if (!pinching) {
        release();
      }
      pending = null;
      if (fingers.isEmpty) {
        pinching = false;
        bounds();
      }
      return;
    }
    final old = fingers[e.pointer]!;
    fingers[e.pointer] = e.localPosition;
    if (pinching) {
      if (fingers.length != 2) return;
      final anchor = fingers.entries
          .firstWhere((v) => v.key != e.pointer)
          .value;
      final before = (old - anchor).distance;
      if (before < 1) return;
      final current = transform.value.getMaxScaleOnAxis();
      final next = (current * (e.localPosition - anchor).distance / before)
          .clamp(1.0, 10.0);
      final scene = transform.toScene((old + anchor) / 2);
      final delta = (e.localPosition + anchor) / 2 - scene * next;
      final box = view.currentContext?.findRenderObject() as RenderBox?;
      if (box == null || !box.hasSize) return;
      transform.value = Matrix4.identity()
        ..setEntry(0, 0, next)
        ..setEntry(1, 1, next)
        ..setEntry(0, 3, delta.dx.clamp(box.size.width * (1 - next), 0.0))
        ..setEntry(1, 3, delta.dy.clamp(box.size.height * (1 - next), 0.0));
      return;
    }
    if (pending != null) {
      if ((pending!.localPosition - e.localPosition).distance < 5) return;
      pointer(pending!);
      pending = null;
    }
    pointer(e);
  }

  void pointer(PointerEvent e) {
    final p = transform.toScene(e.localPosition);
    if (edit || tool == 'Zoom') return;
    if (input &&
        app.pen['enabled'] &&
        live.permissions['stylus'] == true &&
        Platform.isAndroid &&
        e.kind == PointerDeviceKind.touch &&
        app.pen['palm'])
      return;
    if (input) {
      if (live.permissions['mouse'] != true) return;
      final touch = e.kind == PointerDeviceKind.touch;
      if (absolutePointer &&
          (touch || e.kind == PointerDeviceKind.mouse && desktop)) {
        if (area.isEmpty) return;
        if (touch) {
          if (e is PointerDownEvent && contact == null && area.contains(p))
            contact = e.pointer;
          if (contact != e.pointer) return;
        } else if (!area.contains(p) && e is! PointerUpEvent) {
          return;
        }
        final up = e is PointerUpEvent;
        live.input({
          'DesktopPointer': {
            'x': (((p.dx - area.left) / area.width).clamp(0, 1) * 65535)
                .round(),
            'y': (((p.dy - area.top) / area.height).clamp(0, 1) * 65535)
                .round(),
            'buttons': up
                ? 0
                : touch
                ? (rightClick ? 2 : 1)
                : e.buttons & 7,
          },
        });
        if (up && touch) {
          contact = null;
          if (rightClick) setState(() => rightClick = false);
        }
        if (!touch && Platform.isAndroid && app.pen['activation'] == 'aim')
          native.invokeMethod('gate', e.buttons & 2 != 0);
        return;
      }
      final d = e.delta;
      live.input({
        'Mouse': {
          'dx': d.dx.round(),
          'dy': d.dy.round(),
          'buttons': e.buttons & 31,
        },
      });
      if (Platform.isAndroid && app.pen['activation'] == 'aim')
        native.invokeMethod('gate', e.buttons & 2 != 0);
      return;
    }
    if (!area.contains(p) ||
        tool == 'Ввод' ||
        (tool == 'Перо' && e.buttons == 0))
      return;
    final now = DateTime.now().millisecondsSinceEpoch;
    if (now - lastMark < 16) return;
    lastMark = now;
    final point = {
      'x': (p.dx - area.left) / area.width,
      'y': (p.dy - area.top) / area.height,
    };
    live.overlay(<String, dynamic>{
      if (tool == 'Перо')
        'Mark': {...point, 'ttl_ms': 1800}
      else
        'Pointer': point,
    });
  }

  Widget canvas(BuildContext c, BoxConstraints b) {
    final size = b.biggest;
    final source = Size(
      live.profile['width'].toDouble(),
      live.profile['height'].toDouble(),
    );
    area = videoRect(source, size, fit, View.of(c).devicePixelRatio);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) bounds();
    });
    return Focus(
      autofocus: true,
      onFocusChange: (v) {
        if (!v) release();
      },
      onKeyEvent: (_, e) {
        final n = scanCode(e.physicalKey);
        if (!input || live.permissions['keyboard'] != true || n == null)
          return KeyEventResult.ignored;
        if (e is KeyUpEvent) {
          keys.remove(n);
        } else {
          keys.add(n);
        }
        live.input({
          'Key': {'scan': n, 'down': e is! KeyUpEvent},
        });
        return KeyEventResult.handled;
      },
      child: Builder(
        builder: (c) => MouseRegion(
          cursor: SystemMouseCursors.none,
          child: Listener(
            key: view,
            onPointerDown: (e) {
              Focus.of(c).requestFocus();
              gesture(e);
            },
            onPointerHover: pointer,
            onPointerSignal: (e) {
              if (e is PointerScrollEvent &&
                  input &&
                  absolutePointer &&
                  live.permissions['mouse'] == true &&
                  e.scrollDelta.dy != 0 &&
                  area.contains(transform.toScene(e.localPosition))) {
                live.input({'Wheel': e.scrollDelta.dy < 0 ? 120 : -120});
              }
            },
            onPointerMove: gesture,
            onPointerUp: gesture,
            onPointerCancel: gesture,
            child: Stack(
              fit: StackFit.expand,
              children: [
                InteractiveViewer(
                  transformationController: transform,
                  maxScale: 10,
                  panEnabled: tool == 'Zoom',
                  scaleEnabled: tool == 'Zoom',
                  onInteractionEnd: (_) => bounds(),
                  child: Stack(
                    children: [
                      Positioned.fromRect(
                        rect: area,
                        child: Stack(
                          fit: StackFit.expand,
                          children: [
                            if (live.texture != null)
                              Texture(
                                textureId: live.texture!,
                                filterQuality: fit == '1:1'
                                    ? FilterQuality.none
                                    : FilterQuality.low,
                              )
                            else if (live.image != null)
                              RawImage(image: live.image, fit: BoxFit.fill)
                            else
                              const Center(child: CircularProgressIndicator()),
                            IgnorePointer(
                              child: CustomPaint(
                                painter: _TrailPaint(live.trail),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
                IgnorePointer(
                  child: ListenableBuilder(
                    listenable: transform,
                    builder: (_, child) => ValueListenableBuilder(
                      valueListenable: live.desktopCursor,
                      builder: (_, pos, _) {
                        if (pos == null || area.isEmpty)
                          return const SizedBox.shrink();
                        final point = MatrixUtils.transformPoint(
                          transform.value,
                          Offset(
                            area.left + area.width * pos.dx,
                            area.top + area.height * pos.dy,
                          ),
                        );
                        return Stack(
                          children: [
                            Positioned(
                              left: point.dx - 3,
                              top: point.dy - 3,
                              child: Transform.flip(
                                flipX: true,
                                child: const Icon(
                                  Icons.near_me,
                                  color: Colors.white,
                                  shadows: [
                                    Shadow(blurRadius: 4, color: Colors.black),
                                    Shadow(blurRadius: 2, color: Colors.black),
                                  ],
                                ),
                              ),
                            ),
                          ],
                        );
                      },
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext c) => ListenableBuilder(
    listenable: live,
    builder: (c, _) => Column(
      children: [
        Expanded(
          child: ClipRRect(
            borderRadius: BorderRadius.circular(app.theater ? 0 : 14),
            child: ColoredBox(
              color: Colors.black,
              child: Stack(
                fit: StackFit.expand,
                children: [
                  LayoutBuilder(builder: canvas),
                  if (!live.control &&
                      live.permissions['request_control'] == true)
                    const IgnorePointer(
                      child: SafeArea(
                        child: Align(
                          alignment: Alignment.topCenter,
                          child: Card(
                            color: Colors.black87,
                            child: Padding(
                              padding: EdgeInsets.symmetric(
                                horizontal: 14,
                                vertical: 8,
                              ),
                              child: Text(
                                'На ПК нажмите «Передать управление»',
                                style: TextStyle(color: Colors.white),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  if (input && app.controlsEnabled ||
                      edit ||
                      live.microphone && live.audioProfile['ptt'] == true)
                    Controls(
                      app,
                      live,
                      edit,
                      key: ValueKey(app.activeProfile),
                      pttOnly: (!input || !app.controlsEnabled) && !edit,
                    ),
                  if (input &&
                      app.pen['enabled'] &&
                      live.permissions['keyboard'] == true)
                    Align(
                      alignment: Alignment.centerLeft,
                      child: PenKeys(live),
                    ),
                  if (!showBar)
                    Positioned(
                      right: 8 + MediaQuery.viewPaddingOf(c).right,
                      bottom: 6,
                      child: Material(
                        color: Colors.black54,
                        shape: const CircleBorder(),
                        child: IconButton(
                          tooltip: 'Показать управление',
                          icon: const Icon(
                            Icons.keyboard_arrow_up,
                            color: Colors.white,
                            size: 21,
                          ),
                          onPressed: () => setState(() => expanded = true),
                        ),
                      ),
                    ),
                  if (hud > 0)
                    Positioned(
                      top: 8,
                      left: 8,
                      right: 8,
                      bottom: 0,
                      child: IgnorePointer(
                        child: Align(
                          alignment: Alignment.topLeft,
                          child: SingleChildScrollView(
                            child: ValueListenableBuilder(
                              valueListenable: live.hud,
                              builder: (_, data, _) =>
                                  TelemetryHud(data, expanded: hud == 2),
                            ),
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
        if (showBar)
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                if (app.theater)
                  IconButton(
                    tooltip: 'Скрыть управление',
                    onPressed: () {
                      release();
                      setState(() {
                        expanded = false;
                        edit = false;
                      });
                      sync();
                    },
                    icon: const Icon(Icons.keyboard_arrow_down),
                  ),
                IconButton(
                  tooltip: app.theater
                      ? 'Показать навигацию'
                      : 'Развернуть поток',
                  icon: Icon(
                    app.theater ? Icons.fullscreen_exit : Icons.fullscreen,
                  ),
                  onPressed: () {
                    app.theater = !app.theater;
                    expanded = false;
                    app.update();
                  },
                ),
                IconButton(
                  tooltip: 'HUD',
                  onPressed: () => setState(() => hud = (hud + 1) % 3),
                  icon: const Icon(Icons.speed),
                ),
                PopupMenuButton<String>(
                  initialValue: fit,
                  onSelected: (v) => setState(() {
                    app.fit = v;
                    app.savePreferences();
                    transform.value = Matrix4.identity();
                  }),
                  itemBuilder: (_) => [
                    for (final e in const {
                      'Fit': 'Вписать',
                      'Fill': 'Заполнить с обрезкой',
                      'Stretch': 'Растянуть на весь экран',
                      '1:1': '1:1',
                    }.entries)
                      PopupMenuItem(value: e.key, child: Text(e.value)),
                  ],
                  child: Padding(
                    padding: const EdgeInsets.all(10),
                    child: Text(
                      const {
                            'Fit': 'Вписать',
                            'Fill': 'Заполнить',
                            'Stretch': 'Растянуть',
                          }[fit] ??
                          fit,
                    ),
                  ),
                ),
                IconButton(
                  tooltip: 'Профили управления',
                  onPressed: () => profileMenu(c, app),
                  icon: const Icon(Icons.layers_outlined),
                ),
                IconButton(
                  tooltip: 'Редактор раскладки',
                  onPressed: () {
                    release();
                    setState(() {
                      edit = !edit;
                      if (edit && live.control) tool = 'Ввод';
                    });
                    sync();
                  },
                  icon: Icon(edit ? Icons.done : Icons.sports_esports_outlined),
                ),
                badge(live.control ? live.slot ?? 'Управление' : 'Наблюдатель'),
                if (live.control && live.permissions['wake'] == true)
                  TextButton.icon(
                    icon: const Icon(Icons.power_settings_new),
                    label: const Text('Разбудить другой ПК'),
                    onPressed: () =>
                        app.run(() => api.wakeViaHost(sessionId: live.id)),
                  ),
                if (input &&
                    absolutePointer &&
                    live.permissions['keyboard'] == true) ...[
                  IconButton(
                    tooltip: 'Ввести текст',
                    icon: const Icon(Icons.keyboard),
                    onPressed: () async {
                      final text = await ask(c, 'Текст для активного окна ПК');
                      if (!mounted || !input || text == null || text.isEmpty)
                        return;
                      if (text.length > 1024) {
                        app.notify('За раз можно отправить до 1024 символов');
                        return;
                      }
                      await live.input({'DesktopText': text});
                    },
                  ),
                  for (final key in {
                    'Enter': 28,
                    'Backspace': 14,
                    'Esc': 1,
                    'Tab': 15,
                  }.entries)
                    TextButton(
                      onPressed: () {
                        for (final down in [true, false]) {
                          live.input({
                            'Key': {'scan': key.value, 'down': down},
                          });
                        }
                      },
                      child: Text(key.key),
                    ),
                ],
                if (input &&
                    absolutePointer &&
                    live.permissions['mouse'] == true) ...[
                  if (Platform.isAndroid)
                    IconButton(
                      tooltip: 'Следующее касание — правый клик',
                      icon: const Icon(Icons.touch_app),
                      color: rightClick ? mint : null,
                      onPressed: () => setState(() => rightClick = !rightClick),
                    ),
                  for (final up in [true, false])
                    IconButton(
                      tooltip: up ? 'Прокрутить вверх' : 'Прокрутить вниз',
                      icon: Icon(
                        up ? Icons.arrow_upward : Icons.arrow_downward,
                      ),
                      onPressed: () => live.input({'Wheel': up ? 120 : -120}),
                    ),
                ],
                IconButton(
                  tooltip: 'Аудио и микшер',
                  icon: Icon(
                    live.listening && !live.muted
                        ? Icons.volume_up
                        : Icons.volume_off,
                  ),
                  onPressed: () => showDialog<void>(
                    context: c,
                    builder: (_) => AudioPanel(app, live),
                  ),
                ),
                if (live.microphone && live.audioProfile['ptt'] == true)
                  Listener(
                    onPointerDown: (_) => app.talk(live, true),
                    onPointerUp: (_) => app.talk(live, false),
                    onPointerCancel: (_) => app.talk(live, false),
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: badge('PTT', live.transmitting ? mint : coral),
                    ),
                  )
                else if (live.transmitting)
                  const Icon(Icons.mic, color: mint),
                if (live.control) Exchange(app, live),
                if (!live.control &&
                    live.permissions['request_control'] == true)
                  IconButton(
                    tooltip: 'Запросить управление',
                    onPressed: () => live.overlay('RequestControl'),
                    icon: const Icon(Icons.pan_tool_alt_outlined),
                  ),
                for (final e in {
                  'Zoom': Icons.zoom_in,
                  if (live.permissions['pointer'] == true)
                    'Лазер': Icons.adjust,
                  if (live.permissions['annotate'] == true)
                    'Перо': Icons.draw_outlined,
                  if (live.control) 'Ввод': Icons.mouse_outlined,
                }.entries)
                  IconButton(
                    tooltip: e.key,
                    isSelected: tool == e.key,
                    color: tool == e.key ? colors(c).primary : null,
                    onPressed: () {
                      release();
                      setState(() {
                        tool = e.key;
                        edit = false;
                      });
                      sync();
                    },
                    icon: Icon(e.value),
                  ),
                if (Platform.isAndroid) ...[
                  IconButton(
                    tooltip: 'Центрировать',
                    onPressed: () => native.invokeMethod('center'),
                    icon: const Icon(Icons.my_location),
                  ),
                  if (app.pen['activation'] == 'switch')
                    IconButton(
                      tooltip: 'Гироскоп',
                      onPressed: () {
                        setState(() => gate = !gate);
                        native.invokeMethod('gate', gate);
                      },
                      icon: Icon(
                        Icons.screen_rotation,
                        color: gate ? mint : null,
                      ),
                    ),
                ],
                qrButton('Session ID', live.id),
                if (Platform.isAndroid)
                  IconButton(
                    tooltip: 'Свернуть без отключения',
                    onPressed: () => app.run(() async {
                      if (await native.invokeMethod<bool>('background') !=
                          true) {
                        app.notify('Для сворачивания нажмите кнопку «Домой».');
                      }
                    }),
                    icon: const Icon(Icons.minimize),
                  ),
                copy(live.id),
                IconButton(
                  tooltip: 'Отключиться',
                  onPressed: () =>
                      app.run(() => api.disconnect(sessionId: live.id)),
                  icon: const Icon(Icons.cancel, color: coral),
                ),
              ],
            ),
          ),
      ],
    ),
  );
}

class _TrailPaint extends CustomPainter {
  _TrailPaint(this.trail) : super(repaint: trail);
  final Trail trail;
  @override
  void paint(Canvas canvas, Size size) {
    for (final p in trail.points) {
      final alpha = (1 - (trail.elapsed - p.at) / p.ttl).clamp(0.0, 1.0);
      canvas.drawCircle(
        Offset(size.width * p.pos.dx, size.height * p.pos.dy),
        p.laser ? 8 : 4,
        Paint()..color = (p.laser ? coral : mint).withValues(alpha: alpha),
      );
    }
  }

  @override
  bool shouldRepaint(_TrailPaint old) => old.trail != trail;
}
