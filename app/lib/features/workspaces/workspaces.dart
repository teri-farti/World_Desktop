import 'dart:convert';
import 'dart:io';

import '../../core/theme/theme.dart';
import '../session/host_indicator.dart';
import '../../core/ffi/engine.dart';
import '../../core/ffi/generated/api.dart' as api;

Future<void> transfer(BuildContext context, Desktop app, int from) async {
  final peers = app.incoming
      .where(
        (c) =>
            !c.paused &&
            c.permissions['transfer_window'] == true &&
            c.target.containsKey('VirtualDisplay'),
      )
      .toList();
  if (peers.isEmpty)
    throw 'Нет сеансов с правом переноса на виртуальный монитор';
  Connection? selected;
  if (peers.length == 1) {
    selected = peers.first;
  } else if (Platform.isWindows) {
    final index = await native.invokeMethod<int>('pick', [
      for (final p in peers) '${app.name(p.peer)} • ${app.label(p.target)}',
    ]);
    if (index != null && index >= 0) selected = peers[index];
  } else {
    selected = await showDialog<Connection>(
      context: context,
      builder: (c) => SimpleDialog(
        title: const Text('Отправить активное окно'),
        children: [
          for (final p in peers)
            SimpleDialogOption(
              onPressed: () => Navigator.pop(c, p),
              child: Text('${app.name(p.peer)} • ${app.label(p.target)}'),
            ),
        ],
      ),
    );
  }
  if (selected == null ||
      !app.incoming.any((c) => !c.paused && c.id == selected!.id))
    return;
  final origin = from == 0 ? (app.outputs.firstOrNull?[0]) : from;
  if (origin == null) throw 'Выберите исходный монитор';
  await api.moveWindow(
    from: BigInt.from(origin),
    to: BigInt.from(selected.target['VirtualDisplay']),
  );
}

class Workspaces extends StatefulWidget {
  const Workspaces(this.app, {super.key});
  final Desktop app;
  @override
  State<Workspaces> createState() => _WorkspacesState();
}

class _WorkspacesState extends State<Workspaces> {
  Desktop get app => widget.app;
  int uid = 0;
  bool pending = false;
  Future<void> create(String kind) async {
    if (pending) return;
    setState(() => pending = true);
    try {
      if (Platform.isLinux && kind != 'monitor' && uid < 1)
        throw 'Укажите UID отдельного пользователя';
      final BigInt display;
      try {
        display = await api.createDisplay(video: jsonEncode(app.video));
      } catch (e) {
        throw 'Виртуальный экран недоступен. Проверьте wd-doctor или выберите отдельное окно. $e';
      }
      String? seat;
      try {
        if (kind != 'monitor')
          seat = await api.createSeat(displayId: display, uid: uid);
      } catch (e) {
        await api.destroyDisplay(id: display);
        rethrow;
      }
      final label = kind == 'monitor'
          ? 'Монитор'
          : kind == 'game'
          ? 'Игровой стол'
          : 'Песочница';
      app.seats.add(Seat(display, seat, '$label #$display'));
      app.update();
    } finally {
      if (mounted) setState(() => pending = false);
    }
  }

  @override
  Widget build(BuildContext c) => FlowPage([
    if (Platform.isAndroid)
      const Panel([
        Text(
          'Управление рабочими столами доступно на хосте Windows или Linux.',
        ),
      ])
    else ...[
      Columns(
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Panel(heading: 'Создать рабочее место', icon: Icons.add_to_queue, [
              if (Platform.isLinux) ...[
                field(
                  'UID изолированного пользователя',
                  '',
                  (s) => uid = int.tryParse(s) ?? 0,
                ),
                gap,
              ],
              for (final e in const {
                'game': 'Игровой стол',
                'guest': 'Гостевой стол в песочнице',
                'monitor': 'Кастомный виртуальный монитор',
              }.entries)
                Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: OutlinedButton.icon(
                    onPressed: pending
                        ? null
                        : () => app.run(() => create(e.key)),
                    icon: Icon(
                      e.key == 'game'
                          ? Icons.sports_esports_outlined
                          : e.key == 'guest'
                          ? Icons.shield_outlined
                          : Icons.desktop_windows_outlined,
                    ),
                    label: Text(e.value),
                  ),
                ),
              if (pending) const LinearProgressIndicator(),
              const Text(
                'Игровой и гостевой столы используют изолированный запуск. Для общих геймпадов выберите окно игры на основном столе.',
              ),
              gap,
              TextButton(
                onPressed: () => app.go(8),
                child: Text(
                  "${app.video['width']} × ${app.video['height']}  •  ${app.video['fps']} Гц   /   Настроить",
                ),
              ),
              field(
                'Восстановление после разрыва • 0–300 с',
                app.video['grace'].toString(),
                (v) {
                  app.video['grace'] = (int.tryParse(v) ?? 15).clamp(0, 300);
                  app.savePreferences();
                },
              ),
            ]),
            gap,
            TextButton.icon(
              icon: const Icon(Icons.health_and_safety_outlined),
              onPressed: () => app.go(6),
              label: const Text('Диагностика драйверов • wd-doctor'),
            ),
          ],
        ),
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            CouchSlots.forHost(app),
            for (final seat in app.seats) ...[
              gap,
              Panel(heading: seat.name, icon: Icons.monitor, [
                if (seat.id != null)
                  FilledButton.icon(
                    onPressed: () => app.run(() async {
                      final path = await ask(
                        context,
                        'Абсолютный путь к приложению',
                      );
                      if (path != null)
                        await api.launchApp(seatId: seat.id!, path: path);
                    }),
                    icon: const Icon(Icons.play_arrow),
                    label: const Text('Запустить приложение'),
                  ),
                TextButton(
                  onPressed: () => app.run(() async {
                    if (app.incoming.any(
                      (c) => jsonEncode(c.target) == seat.source.key,
                    ))
                      throw 'Сначала отключите участников';
                    await api.destroyDisplay(id: seat.display);
                    app.seats.remove(seat);
                    app.update();
                  }),
                  child: const Text('Закрыть стол'),
                ),
              ]),
            ],
          ],
        ),
      ),
      Panel(heading: 'Перенос окна', icon: Icons.open_in_new, [
        const Text(
          'Откройте окно на исходном мониторе и нажмите сочетание для отправки в сеанс на виртуальном мониторе.',
        ),
        gap,
        picker(
          'Глобальная клавиша',
          {for (final k in 'WSTMG'.split('')) k: 'Ctrl + Alt + $k'},
          app.hotkey,
          (key) => app.run(() => app.setHotkey(key)),
        ),
        gap,
        OutlinedButton.icon(
          onPressed: () => app.run(api.restoreWindow),
          icon: const Icon(Icons.undo),
          label: const Text('Вернуть окно'),
        ),
      ]),
    ],
  ]);
}
