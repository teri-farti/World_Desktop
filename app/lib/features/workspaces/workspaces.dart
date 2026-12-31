import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../../core/theme/theme.dart';
import '../session/host_indicator.dart';
import '../auth/setup_guide.dart';
import 'station_dialog.dart';
import '../../core/state/pairing.dart';
import '../../core/state/station_bridge.dart';
import '../../core/state/station_link.dart';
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
  String kind = 'monitor';

  Future<void> pair(Seat seat) => showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (_) => StationDialog(app, seat),
  );

  Future<Source?> pickSource(String kind) async {
    await app.refresh();
    if (!mounted) return null;
    final options = app.targets
        .where(
          (s) =>
              s.kind == kind &&
              !app.seats.any(
                (seat) =>
                    seat.application?.value == s.value &&
                    (seat.application!.kind == kind ||
                        seat.application!.kind == 'Game' && kind == 'Window'),
              ),
        )
        .toList();
    if (options.isEmpty)
      throw kind == 'Window'
          ? 'Запустите игру в оконном режиме и повторите.'
          : 'Нет свободного экрана.';
    return showDialog<Source>(
      context: context,
      builder: (c) => SimpleDialog(
        title: Text(
          kind == 'Window' ? 'Какое окно передать?' : 'Какой экран показать?',
        ),
        children: [
          for (final s in options)
            SimpleDialogOption(
              onPressed: () => Navigator.pop(c, s),
              child: Text(s.name),
            ),
        ],
      ),
    );
  }

  Future<void> bridge(int number) async {
    final desktop = app;
    final raw = await ask(context, 'Вставьте код места с другого ПК', lines: 4);
    if (raw == null || !mounted) return;
    final remote = PairCode.parse(raw);
    if (remote.station == null ||
        remote.usb ||
        remote.id == desktop.id ||
        (await localNetworks()).containsKey(remote.ip)) {
      throw 'Нужен сетевой код рабочего места с другого ПК.';
    }
    final devices = await PhoneUsb.devices();
    if (devices.isEmpty)
      throw 'Подключите телефон по USB и подтвердите отладку.';
    if (!mounted) return;
    final serial = await showDialog<String>(
      context: context,
      builder: (c) => SimpleDialog(
        title: Text('Телефон для ${remote.endpoint}'),
        children: [
          for (final device in devices)
            SimpleDialogOption(
              onPressed: () => Navigator.pop(c, device),
              child: Text(device),
            ),
        ],
      ),
    );
    if (serial == null || !mounted) return;
    final link = await StationBridge.open(number, remote, serial);
    if (desktop.isClosed) {
      await link.close();
      return;
    }
    desktop.bridges[number] = link;
    link.onUpdate = desktop.update;
    link.onError = desktop.notify;
    desktop.update();
    unawaited(
      link.done.then((_) {
        if (desktop.bridges[number] == link) {
          desktop.bridges.remove(number);
          desktop.update();
        }
      }),
    );
  }

  Future<void> create(int number) async {
    if (pending) return;
    final mode = kind;
    final desktop = app;
    setState(() => pending = true);
    try {
      if (mode == 'bridge') {
        await bridge(number);
        return;
      }
      if (Platform.isLinux && mode == 'guest' && uid < 1)
        throw 'Укажите UID отдельного пользователя';
      Source? target;
      if (mode == 'game' || mode == 'window' || mode == 'pc') {
        target = await pickSource(mode == 'pc' ? 'Physical' : 'Window');
        if (target == null || !mounted) return;
      }
      BigInt display = BigInt.zero;
      String? isolated;
      if (mode != 'pc' && mode != 'window') {
        try {
          display = await api.createDisplay(video: jsonEncode(desktop.video));
        } catch (e) {
          throw 'Не удалось создать монитор. Проверьте драйвер в диагностике. Можно выбрать «Только окно» без драйвера. $e';
        }
        try {
          if (mode == 'guest') {
            isolated = await api.createSeat(displayId: display, uid: uid);
          } else if (mode == 'game') {
            await api.placeWindow(
              displayId: display,
              window: BigInt.from(target!.value as int),
            );
            target = Source('Game', target.value, target.name);
          }
        } catch (e) {
          await api.destroyDisplay(id: display);
          if (mode == 'game')
            throw 'Выберите окно игры. Если включён эксклюзивный полный экран, переключитесь в оконный режим. $e';
          rethrow;
        }
      }
      final name =
          target?.name ??
          (isolated == null
              ? 'Дополнительный монитор $number'
              : 'Песочница $number');
      final seat = Seat(
        display,
        isolated,
        name,
        number: number,
        application: target,
      );
      desktop.seats.add(seat);
      desktop.update();
      if (mounted && isolated == null) await pair(seat);
    } finally {
      if (mounted) setState(() => pending = false);
    }
  }

  Widget slot(int number) {
    final link = app.bridges[number];
    if (link != null) {
      return Panel(heading: 'Место $number  •  USB', icon: Icons.usb, [
        Text('Другой ПК  •  ${link.destination.endpoint}'),
        gap,
        if (!link.connected) ...[
          Qr(link.code.link, size: 212),
          gap,
          const Text(
            'Сканируйте код подключённым телефоном. Сверьте ключ с другим ПК.',
          ),
        ] else
          const Text(
            'Запрос доставлен. Подтвердите телефон на другом ПК и подключитесь с телефона. Оставьте World Desktop открытым.',
          ),
        TextButton(
          onPressed: () => app.run(link.close),
          child: const Text('Отключить USB'),
        ),
      ]);
    }
    final seat = app.seats.where((s) => s.number == number).firstOrNull;
    final waiting = app.stationLinks.values.any((l) => l.number == number);
    final client = app.incoming
        .where((c) => jsonEncode(c.target) == seat?.source.key)
        .firstOrNull;
    return Panel(
      heading: 'Место $number',
      icon: Icons.phone_android,
      action: badge(
        client != null
            ? 'В сети'
            : waiting
            ? 'Приём открыт'
            : seat == null
            ? 'Свободно'
            : 'Готово',
      ),
      [
        if (seat == null) ...[
          FilledButton.icon(
            onPressed: pending || !app.connected
                ? null
                : () => app.run(() => create(number)),
            icon: const Icon(Icons.add),
            label: const Text('Добавить телефон'),
          ),
        ] else ...[
          Text(seat.name, maxLines: 2, overflow: TextOverflow.ellipsis),
          if (seat.source.virtual &&
              Platform.isWindows &&
              (client == null ||
                  !client.paused &&
                      client.permissions['transfer_window'] == true)) ...[
            gap,
            OutlinedButton.icon(
              onPressed: () => app.run(() async {
                final window = await pickSource('Window');
                if (window == null || !mounted || !app.seats.contains(seat))
                  return;
                await api.sendToDisplay(
                  displayId: seat.display,
                  window: BigInt.from(window.value as int),
                );
              }),
              icon: const Icon(Icons.open_in_new),
              label: const Text('Перенести окно'),
            ),
          ],
          if (seat.source.virtual)
            Text(
              'Чтобы передать звук приложения, перенесите его окно. Для активного окна после подключения можно нажать Ctrl + Alt + ${app.hotkey}.',
            ),
          if (client != null) ...[
            gap,
            Text(
              '${app.name(client.peer)}  •  ${client.control ? "Управление" : "Просмотр"}',
            ),
            gap,
            if (client.canControl && !client.paused)
              FilledButton(
                onPressed: () => app.run(
                  () => api.grantControl(
                    sessionId: client.id,
                    enabled: !client.control,
                  ),
                ),
                child: Text(
                  client.control ? 'Забрать управление' : 'Передать управление',
                ),
              ),
            TextButton(
              onPressed: () =>
                  app.run(() => api.disconnect(sessionId: client.id)),
              child: const Text('Отключить телефон'),
            ),
          ] else if (waiting) ...[
            gap,
            const Text(
              'Нажмите «Подключиться» на телефоне в течение двух минут.',
            ),
          ] else ...[
            gap,
            if (seat.id != null)
              OutlinedButton.icon(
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
            FilledButton.icon(
              onPressed: pending ? null : () => app.run(() => pair(seat)),
              icon: const Icon(Icons.qr_code),
              label: const Text('Подключить по QR'),
            ),
            TextButton(
              onPressed: pending
                  ? null
                  : () => app.run(() async {
                      final desktop = app;
                      if (seat.display != BigInt.zero)
                        await api.destroyDisplay(id: seat.display);
                      desktop.seats.remove(seat);
                      desktop.update();
                    }),
              child: const Text('Закрыть место'),
            ),
          ],
        ],
      ],
    );
  }

  @override
  Widget build(BuildContext context) => FlowPage([
    if (Platform.isAndroid)
      Panel(heading: 'Телефон как экран', icon: Icons.devices, [
        const Text(
          '1. На ПК откройте «Рабочие места» и добавьте телефон.\n2. Подключитесь к той же сети или включите отладку по USB и подтвердите ПК.\n3. Сканируйте QR. Сверьте ключи и нажмите «Подключиться», когда ПК откроет приём.',
        ),
        gap,
        ScanContact(app, 'OwnDevice'),
        gap,
        const Text(
          'В сеансе разверните панель для экранных кнопок и звука. Клавиатуру, мышь, геймпад и наушники можно подключить к самому телефону.',
        ),
      ])
    else ...[
      Panel(heading: '1 ПК  +  2 телефона', icon: Icons.devices_rounded, [
        const Text(
          'Место 1 остаётся за этим ПК. Выберите режим, добавьте телефон и отсканируйте его QR в World Desktop. Повторите для второго телефона.',
        ),
        gap,
        picker<String>(
          'Что открыть на телефоне',
          {
            'monitor': 'Дополнительный монитор',
            if (Platform.isWindows) 'game': 'Игра на новом мониторе',
            'window': 'Только окно • без нового монитора',
            'pc': 'World Desktop • экран этого ПК',
            'bridge': 'Другой ПК через USB этого компьютера',
            'guest': 'Отдельное место в песочнице',
          },
          kind,
          (v) {
            if (!pending) setState(() => kind = v);
          },
        ),
        gap,
        Text(switch (kind) {
          'bridge' => 'На другом ПК выберите «World Desktop • экран этого ПК» → «По сети» → «Показать QR» и скопируйте код. Здесь добавьте телефон по USB и вставьте код. Видео идёт без повторного кодирования.',
          'game' => 'Запустите игру в обычном окне. Мы перенесём его на новый монитор и передадим звук процесса. Фоновый ввод работает в играх с поддержкой оконных сообщений.',
          'monitor' =>
            Platform.isWindows
                ? 'Расширение рабочего стола Windows. После подключения нажмите «Передать управление» и коснитесь окна на телефоне. Курсор общий с ПК.'
                : 'Расширение рабочего стола. Переносите окна с ПК. Для управления используйте геймпад или изолированное место.',
          'window' => 'Показывает одно окно. В Windows клавиатура и мышь телефона работают, пока оно активно.',
          'pc' => 'Для трёх удалённых ПК подключитесь с основного ПК к первому. На втором и третьем откройте этот режим и отсканируйте каждый QR своим телефоном. Управление общим экраном использует курсор ПК.',
          _ => 'Сначала создайте место и запустите в нём приложение, затем откройте QR. В Windows нужны отдельные виртуальные аудиокабели, сеть приложения ограничена.',
        }),
        if (Platform.isLinux && kind == 'guest') ...[
          gap,
          field(
            'UID изолированного пользователя',
            '',
            (s) => uid = int.tryParse(s) ?? 0,
          ),
        ],
        if (pending) ...[gap, const LinearProgressIndicator()],
      ]),
      Columns(slot(2), slot(3)),
      Panel(heading: 'Игра втроём', icon: Icons.sports_esports_outlined, [
        const Text(
          '1. Выберите режим и нажмите «Добавить телефон».\n2. Отсканируйте QR в World Desktop, сверьте ключи и подтвердите телефон на ПК.\n3. На телефоне нажмите «Подключиться», на ПК — «Передать управление». Повторите для места 3.',
        ),
        gap,
        const Text(
          'Используйте экранные кнопки или подключите к телефону мышь, клавиатуру, геймпад и наушники. Для одного лишь просмотра выключите ввод при создании QR.',
        ),
        gap,
        const Text(
          'В Windows системный звук, физический ввод и слоты геймпадов общие. Независимые сеансы со своим звуком доступны при подключении к разным ПК.',
        ),
      ]),
      CouchSlots.forHost(app),
      Panel(heading: 'Экран и перенос окон', icon: Icons.open_in_new, [
        chips([
          TextButton(
            onPressed: () => app.go(8),
            child: Text(
              "${app.video['width']} × ${app.video['height']}  •  ${app.video['fps']} Гц   /   Настроить",
            ),
          ),
          TextButton.icon(
            icon: const Icon(Icons.health_and_safety_outlined),
            onPressed: () => app.go(6),
            label: const Text('Диагностика драйверов'),
          ),
        ]),
        gap,
        picker(
          'Перенести активное окно',
          {for (final k in 'WSTMG'.split('')) k: 'Ctrl + Alt + $k'},
          app.hotkey,
          (key) => app.run(() => app.setHotkey(key)),
        ),
        gap,
        OutlinedButton.icon(
          onPressed: () => app.run(api.restoreWindow),
          icon: const Icon(Icons.undo),
          label: const Text('Вернуть последнее окно'),
        ),
        gap,
        field(
          'Восстановление обычных сеансов • 0–300 с',
          app.video['grace'].toString(),
          (v) {
            app.video['grace'] = (int.tryParse(v) ?? 15).clamp(0, 300);
            app.savePreferences();
          },
        ),
      ]),
    ],
  ]);
}
