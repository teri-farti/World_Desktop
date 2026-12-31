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
  }) : assert(edit || live != null);
  final bool pttOnly;
  final Desktop app;
  final Live? live;
  final bool edit;
  @override
  State<Controls> createState() => _ControlsState();
}

class _ControlsState extends State<Controls> {
  final held = <Json>{};
  final axes = [0, 0, 0, 0, 0, 0];
  int buttons = 0, mouse = 0;
  Live get live => widget.live!;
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
        (b['label'] == 'LT' ||
            b['kind'] == 'trigger' && code == 4 ||
            b['kind'] == 'mouse' && code == 2);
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
      case 'wheel':
        if (down) await live.input({'Wheel': code == 1 ? 120 : -120});
      case 'trigger':
        axes[code] = down ? 32767 : 0;
        await pad();
      case 'pad':
        if (b['shape'] == null && (b['label'] == 'LT' || b['label'] == 'RT')) {
          axes[b['label'] == 'LT' ? 4 : 5] = down ? 32767 : 0;
        } else {
          buttons = down ? buttons | code : buttons & ~code;
        }
        await pad();
      case 'stick':
        if (!down) {
          final i = code == 1 ? 2 : 0;
          axes[i] = axes[i + 1] = 0;
          await pad();
        }
      case 'dpad':
        if (!down) {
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
    if (widget.edit && !old.edit || widget.pttOnly && !old.pttOnly) release();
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
    if (kind == 'pad' &&
        button?['shape'] == null &&
        (label == 'LT' || label == 'RT')) {
      kind = 'trigger';
      code = label == 'LT' ? '4' : '5';
    }
    var size =
        (button?['size'] as num?)?.toDouble() ??
        (['touch', 'stick', 'dpad'].contains(kind) ? 106.0 : 60.0);
    String shape = button?['shape'] ?? (kind == 'touch' ? 'round' : 'circle');
    final accepted = await showDialog<bool>(
      context: context,
      builder: (c) => StatefulBuilder(
        builder: (c, change) {
          final keys = bindings[kind];
          void choose(int n) {
            code = '$n';
            label = bindings[kind]![n]!;
          }

          return AlertDialog(
            scrollable: true,
            title: title('Элемент управления'),
            content: SizedBox(
              width: 420,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  picker(
                    'Тип',
                    types,
                    kind,
                    (v) => change(() {
                      kind = v;
                      toggle = false;
                      code = '0';
                      label = types[v]!;
                      if (bindings.containsKey(v))
                        choose(bindings[v]!.keys.first);
                    }),
                  ),
                  gap,
                  if (keys != null) ...[
                    picker<int>(
                      'Кнопка',
                      keys,
                      int.tryParse(code),
                      (v) => change(() => choose(v)),
                    ),
                    gap,
                  ],
                  if (kind == 'macro')
                    field('Скан-коды через запятую', code, (v) => code = v),
                  field(
                    'Подпись',
                    label,
                    (v) => label = v,
                    key: ValueKey('$kind-$code'),
                  ),
                  gap,
                  picker(
                    'Форма',
                    shapes,
                    shape,
                    (v) => change(() => shape = v),
                  ),
                  Row(
                    children: [
                      Text('Размер ${size.round()}'),
                      Expanded(
                        child: Slider(
                          min: 32,
                          max: 160,
                          divisions: 32,
                          value: size,
                          onChanged: (v) => change(() => size = v),
                        ),
                      ),
                    ],
                  ),
                  if (['key', 'pad', 'trigger', 'mouse'].contains(kind))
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
          );
        },
      ),
    );
    if (accepted == null || !mounted) return;
    if (accepted) {
      final b = {
        'shape': shape,
        'size': size,
        'kind': kind,
        'code': kind == 'ptt' ? '0' : code,
        'label': label,
        'toggle': kind != 'ptt' && toggle,
        'x': button?['x'] ?? .5,
        'y': button?['y'] ?? .5,
      };
      parseLayout(jsonEncode([b]));
      if (button == null && items.length >= 160)
        throw const FormatException('До 160 элементов');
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

  void move(Json b, Offset at, Offset delta, double size, double width) {
    final x = ((at.dx / width - .5) * 2).clamp(-1.0, 1.0),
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
        final i = b['code'] == '1' ? 2 : 0;
        axes[i] = (x * 32767).round();
        axes[i + 1] = (-y * 32767).round();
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
    final size =
        ((b['size'] as num?)?.toDouble() ??
                (['touch', 'stick', 'dpad'].contains(b['kind']) ? 106.0 : 60.0))
            .clamp(0.0, bounds.shortestSide);
    final shape = b['shape'] ?? (b['kind'] == 'touch' ? 'round' : 'circle');
    final width = (shape == 'wide' ? size * 1.8 : size).clamp(
      0.0,
      bounds.width,
    );
    final w = (bounds.width - width).clamp(1.0, double.infinity),
        h = (bounds.height - size).clamp(1.0, double.infinity);
    void up() {
      if (!b['toggle'] && held.remove(b)) {
        press(b, false);
        setState(() {});
      }
    }

    final child = Container(
      width: width,
      height: size,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: held.contains(b) ? const Color(0x9953bdab) : Colors.black45,
        borderRadius: BorderRadius.circular(
          shape == 'circle'
              ? size
              : shape == 'square'
              ? 2
              : 12,
        ),
        border: Border.all(
          color: widget.edit ? mint : Colors.white60,
          width: 2,
        ),
      ),
      child: Padding(
        padding: const EdgeInsets.all(4),
        child: FittedBox(
          fit: BoxFit.scaleDown,
          child: Text(
            b['label'],
            style: const TextStyle(
              color: Colors.white,
              fontWeight: FontWeight.bold,
            ),
          ),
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
                move(b, e.localPosition, Offset.zero, size, width);
              },
              onPointerMove: (e) =>
                  move(b, e.localPosition, e.delta, size, width),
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
        Positioned.fill(
          top: widget.edit ? 50 : 0,
          child: LayoutBuilder(
            builder: (_, space) => Stack(
              children: [
                if (widget.edit && items.isEmpty)
                  const Center(
                    child: Text(
                      'Нажмите + или выберите профиль',
                      style: TextStyle(color: Colors.white),
                    ),
                  ),
                for (final b in items)
                  if (!widget.pttOnly || b['kind'] == 'ptt')
                    control(b, space.biggest),
              ],
            ),
          ),
        ),
        if (widget.edit)
          Align(
            alignment: Alignment.topCenter,
            child: Material(
              color: Colors.black87,
              child: SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: [
                    TextButton.icon(
                      icon: const Icon(Icons.layers_outlined),
                      label: Text(widget.app.activeProfile),
                      onPressed: () async {
                        await profileMenu(context, widget.app);
                        if (mounted) setState(() {});
                      },
                    ),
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
                  ],
                ),
              ),
            ),
          ),
      ],
    ),
  );
}

Future<void> profileMenu(BuildContext context, Desktop app) async {
  await showDialog<void>(
    context: context,
    builder: (c) => StatefulBuilder(
      builder: (c, change) {
        Future<void> create(bool copy) async {
          final name = await ask(c, 'Имя профиля');
          if (name == null || !c.mounted) return;
          if (app.profiles.containsKey(name.trim()) ||
              app.activeProfile == name.trim())
            throw 'Имя уже занято';
          app.switchProfile(name, copy: copy);
          Navigator.pop(c);
        }

        void preset(bool pad) {
          final base = pad ? 'Геймпад' : 'WASD + мышь';
          var name = base;
          var n = 2;
          while (app.profiles.containsKey(name) || app.activeProfile == name) {
            name = '$base ${n++}';
          }
          app.switchProfile(name);
          app.layout = starterLayout(pad);
          app.savePreferences();
          app.update();
          Navigator.pop(c);
        }

        return AlertDialog(
          title: title('Профили управления'),
          scrollable: true,
          content: SizedBox(
            width: 380,
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                SwitchListTile(
                  title: const Text('Показывать кнопки'),
                  value: app.controlsEnabled,
                  onChanged: (v) {
                    change(() => app.controlsEnabled = v);
                    app.savePreferences();
                    app.update();
                  },
                ),
                chips([
                  for (final pad in [true, false])
                    OutlinedButton.icon(
                      onPressed: () => app.run(() async => preset(pad)),
                      icon: Icon(
                        pad ? Icons.sports_esports_outlined : Icons.keyboard,
                      ),
                      label: Text(pad ? '+ Геймпад' : '+ WASD и мышь'),
                    ),
                ]),
                for (final name in [app.activeProfile, ...app.profiles.keys])
                  ListTile(
                    leading: Icon(
                      name == app.activeProfile
                          ? Icons.check_circle
                          : Icons.layers_outlined,
                    ),
                    title: Text(name),
                    onTap: () {
                      app.switchProfile(name);
                      Navigator.pop(c);
                    },
                    trailing: name == app.activeProfile
                        ? null
                        : IconButton(
                            tooltip: 'Удалить профиль',
                            icon: const Icon(Icons.delete_outline),
                            onPressed: () async {
                              final remove = await showDialog<bool>(
                                context: c,
                                builder: (d) => AlertDialog(
                                  title: Text('Удалить «$name»?'),
                                  actions: [
                                    TextButton(
                                      onPressed: () => Navigator.pop(d),
                                      child: const Text('Отмена'),
                                    ),
                                    TextButton(
                                      onPressed: () => Navigator.pop(d, true),
                                      child: const Text('Удалить'),
                                    ),
                                  ],
                                ),
                              );
                              if (remove == true && c.mounted) {
                                change(() => app.profiles.remove(name));
                                app.savePreferences();
                              }
                            },
                          ),
                  ),
                const Text(
                  'Изменения сохраняются в выбранном профиле. В редакторе перетащите кнопку или коснитесь её для настройки.',
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => app.run(() => create(false)),
              child: const Text('Новый'),
            ),
            TextButton(
              onPressed: () => app.run(() => create(true)),
              child: const Text('Копировать'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(c),
              child: const Text('Готово'),
            ),
          ],
        );
      },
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
