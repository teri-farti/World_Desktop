import 'dart:convert';
import 'dart:io';

import '../../core/ffi/engine.dart';
import '../../core/theme/theme.dart';
import '../../core/state/layout.dart';
import '../session/session.dart';

export '../../core/state/layout.dart' show parseLayout;

class Controls extends StatefulWidget {
  const Controls(
    this.app,
    this.live,
    this.edit, {
    super.key,
    this.pttOnly = false,
  });
  final bool pttOnly;
  final Desktop app;
  final Live live;
  final bool edit;
  @override
  State<Controls> createState() => _ControlsState();
}

class _ControlsState extends State<Controls> {
  final held = <Json>{};
  final axes = [0, 0, 0, 0, 0, 0];
  int buttons = 0, mouse = 0;
  Live get live => widget.live;
  List<Json> get items => widget.app.layout;
  Future<void> pad() => live.input({
    'Pad': [
      live.slot ?? 'P1',
      {
        'axes': axes,
        'buttons': buttons,
        'motion': [0, 0, 0],
      },
    ],
  });
  Future<void> key(int code, bool down) => live.input({
    'Key': {'scan': code, 'down': down},
  });
  Future<void> press(Json b, bool down) async {
    final codes = (b['code'] as String)
        .split(',')
        .map((e) => int.parse(e.trim()))
        .toList();
    final code = codes.first;
    final aim =
        Platform.isAndroid &&
        widget.app.pen['activation'] == 'aim' &&
        (b['label'] == 'LT' || b['kind'] == 'mouse' && code == 2);
    switch (b['kind']) {
      case 'ptt':
        await widget.app.talk(live, down);
      case 'key':
        await key(code, down);
      case 'macro':
        if (down) {
          for (final n in codes) {
            await key(n, true);
            await key(n, false);
          }
        }
      case 'mouse':
        mouse = down ? mouse | code : mouse & ~code;
        await live.input({
          'Mouse': {'dx': 0, 'dy': 0, 'buttons': mouse},
        });
      case 'pad':
        if (b['label'] == 'LT' || b['label'] == 'RT') {
          axes[b['label'] == 'LT' ? 4 : 5] = down ? 32767 : 0;
        } else {
          buttons = down ? buttons | code : buttons & ~code;
        }
        await pad();
      case 'stick':
      case 'dpad':
        if (!down) {
          axes[0] = axes[1] = 0;
          buttons &= ~15;
          await pad();
        }
    }
    if (aim && mounted) {
      await native.invokeMethod('gate', down);
    }
  }

  void release() {
    for (final b in held.toList()) {
      press(b, false);
    }
    held.clear();
  }

  @override
  void didUpdateWidget(Controls old) {
    super.didUpdateWidget(old);
    if (widget.edit && !old.edit) release();
  }

  @override
  void dispose() {
    release();
    super.dispose();
  }

  Future<void> configure([Json? button]) async {
    String kind = button?['kind'] ?? 'pad',
        label = button?['label'] ?? 'A',
        code = button?['code'] ?? '4096';
    bool toggle = button?['toggle'] ?? false;
    final accepted = await showDialog<bool>(
      context: context,
      builder: (c) => StatefulBuilder(
        builder: (c, change) => AlertDialog(
          title: title('Элемент управления'),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                picker('Тип', types, kind, (v) => change(() => kind = v)),
                gap,
                field(
                  'Подпись • LT или RT для курков',
                  label,
                  (v) => label = v,
                ),
                gap,
                if (kind != 'ptt')
                  field(
                    kind == 'macro'
                        ? 'Скан-коды через запятую'
                        : kind == 'key'
                        ? 'Скан-код'
                        : 'Маска кнопки',
                    code,
                    (v) => code = v,
                  ),
                if (kind != 'ptt')
                  SwitchListTile(
                    title: const Text('Переключатель'),
                    value: toggle,
                    onChanged: (v) => change(() => toggle = v),
                  ),
              ],
            ),
          ),
          actions: [
            if (button != null)
              TextButton(
                onPressed: () => Navigator.pop(c, false),
                child: const Text('Удалить'),
              ),
            FilledButton(
              onPressed: () => Navigator.pop(c, true),
              child: const Text('Сохранить'),
            ),
          ],
        ),
      ),
    );
    if (accepted == null || !mounted) return;
    if (accepted) {
      final b = {
        'kind': kind,
        'code': kind == 'ptt' ? '0' : code,
        'label': label,
        'toggle': kind != 'ptt' && toggle,
        'x': button?['x'] ?? .5,
        'y': button?['y'] ?? .5,
      };
      parseLayout(jsonEncode([b]));
      if (button == null && items.length >= 50)
        throw const FormatException('До 50 элементов');
      if (button == null) {
        items.add(b);
      } else {
        button.addAll(b);
      }
    } else {
      items.remove(button);
    }
    widget.app.savePreferences();
    setState(() {});
  }

  void move(Json b, Offset at, Offset delta, double size) {
    final x = ((at.dx / size - .5) * 2).clamp(-1.0, 1.0),
        y = ((at.dy / size - .5) * 2).clamp(-1.0, 1.0);
    switch (b['kind']) {
      case 'touch':
        live.input({
          'Mouse': {
            'dx': delta.dx.round(),
            'dy': delta.dy.round(),
            'buttons': mouse,
          },
        });
      case 'stick':
        axes[0] = (x * 32767).round();
        axes[1] = (-y * 32767).round();
        pad();
      case 'dpad':
        buttons =
            (buttons & ~15) |
            (x < -.4
                ? 4
                : x > .4
                ? 8
                : 0) |
            (y < -.4
                ? 1
                : y > .4
                ? 2
                : 0);
        pad();
    }
  }

  Widget control(Json b, Size bounds) {
    final size = ['pad', 'key', 'mouse', 'macro', 'ptt'].contains(b['kind'])
        ? 60.0
        : 106.0;
    final w = (bounds.width - size).clamp(1.0, double.infinity),
        h = (bounds.height - size).clamp(1.0, double.infinity);
    void up() {
      if (!b['toggle'] && held.remove(b)) {
        press(b, false);
        setState(() {});
      }
    }

    final child = Container(
      width: size,
      height: size,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: held.contains(b) ? const Color(0x9953bdab) : Colors.black45,
        borderRadius: BorderRadius.circular(b['kind'] == 'touch' ? 14 : size),
        border: Border.all(
          color: widget.edit ? mint : Colors.white60,
          width: 2,
        ),
      ),
      child: Text(
        b['label'],
        style: const TextStyle(
          color: Colors.white,
          fontWeight: FontWeight.bold,
        ),
      ),
    );
    return Positioned(
      left: (b['x'] as num).toDouble() * w,
      top: (b['y'] as num).toDouble() * h,
      child: widget.edit
          ? GestureDetector(
              onTap: () => widget.app.run(() => configure(b)),
              onPanEnd: (_) => widget.app.savePreferences(),
              onPanUpdate: (d) => setState(() {
                b['x'] = (b['x'] + d.delta.dx / w).clamp(0.0, 1.0);
                b['y'] = (b['y'] + d.delta.dy / h).clamp(0.0, 1.0);
              }),
              child: child,
            )
          : Listener(
              onPointerDown: (e) {
                final down = !(b['toggle'] && held.contains(b));
                setState(() {
                  if (down) {
                    held.add(b);
                  } else {
                    held.remove(b);
                  }
                });
                press(b, down);
                move(b, e.localPosition, Offset.zero, size);
              },
              onPointerMove: (e) => move(b, e.localPosition, e.delta, size),
              onPointerUp: (_) => up(),
              onPointerCancel: (_) => up(),
              child: child,
            ),
    );
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (_, box) => Stack(
      children: [
        for (final b in items)
          if (!widget.pttOnly || b['kind'] == 'ptt') control(b, box.biggest),
        if (widget.edit)
          Align(
            alignment: Alignment.bottomCenter,
            child: Material(
              color: Colors.black87,
              child: chips([
                IconButton(
                  tooltip: 'Добавить',
                  onPressed: () => widget.app.run(() => configure()),
                  icon: const Icon(Icons.add, color: mint),
                ),
                TextButton(
                  onPressed: () => widget.app.run(() async {
                    final raw = await ask(
                      context,
                      'Профиль JSON',
                      initial: jsonEncode(items),
                      lines: 6,
                    );
                    if (raw != null && mounted) {
                      widget.app.layout = parseLayout(raw);
                      widget.app.savePreferences();
                      setState(() {});
                    }
                  }),
                  child: const Text('JSON'),
                ),
                if (utf8.encode(jsonEncode(items)).length <= 2200)
                  qrButton('Раскладка', jsonEncode(items)),
                copy(jsonEncode(items)),
              ]),
            ),
          ),
      ],
    ),
  );
}

class PenKeys extends StatelessWidget {
  const PenKeys(this.live, {super.key});
  final Live live;
  Future<void> send(int n, bool down) => live.input({
    'Key': {'scan': n, 'down': down},
  });
  @override
  Widget build(BuildContext context) => Material(
    color: Colors.black54,
    borderRadius: BorderRadius.circular(10),
    child: SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final e in const {
            '↶': [29, 44],
            'Shift': [42],
            'Space': [57],
            '−': [26],
            '+': [27],
          }.entries)
            Listener(
              onPointerDown: (_) async {
                await Future.wait([for (final n in e.value) send(n, true)]);
              },
              onPointerUp: (_) async {
                await Future.wait([
                  for (final n in e.value.reversed) send(n, false),
                ]);
              },
              onPointerCancel: (_) async {
                await Future.wait([
                  for (final n in e.value.reversed) send(n, false),
                ]);
              },
              child: Container(
                alignment: Alignment.center,
                height: 42,
                width: 50,
                child: Text(e.key, style: const TextStyle(color: Colors.white)),
              ),
            ),
        ],
      ),
    ),
  );
}
