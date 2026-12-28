import 'dart:io';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';
import '../auth/auth.dart';

class PermissionMatrix extends StatefulWidget {
  const PermissionMatrix(this.access, this.source, {super.key});
  final Access access;
  final Source source;
  @override
  State<PermissionMatrix> createState() => _MatrixState();
}

class _MatrixState extends State<PermissionMatrix> {
  @override
  Widget build(BuildContext context) {
    final a = widget.access, s = widget.source;
    final flags = a.forTarget(s);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Только наблюдение'),
          value: !inputFlags.any((key) => flags[key] == true),
          onChanged: (v) => setState(() {
            for (final k in inputFlags) {
              a.toggle(
                k,
                !v &&
                    (s.desktopInput
                        ? k == 'keyboard' || k == 'mouse'
                        : a.tablet(s)
                        ? k == 'stylus'
                        : k == 'gamepad'),
              );
            }
          }),
        ),
        if (!s.desktopInput)
          Text(
            a.tablet(s)
                ? Platform.isWindows
                      ? 'Включите перо для монитора. Клавиатура доступна только для боковой панели рисования.'
                      : 'На этом мониторе доступны перо и геймпад. Клавиши панели рисования недоступны.'
                : 'Доступны просмотр и геймпад. Для клавиатуры и мыши выберите изолированный стол или окно Windows.',
          ),
        for (final group in rights.entries) ...[
          const Divider(),
          title(group.key),
          for (final item in group.value.entries)
            SwitchListTile(
              key: ValueKey(item.key),
              dense: true,
              contentPadding: EdgeInsets.zero,
              title: Text(item.value),
              value: flags[item.key] == true,
              onChanged: !a.supports(s, item.key)
                  ? null
                  : (v) => setState(() => a.toggle(item.key, v)),
            ),
        ],
        const Divider(),
        const ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(Icons.lock_outline),
          title: Text('Буфер основного стола защищён'),
          subtitle: Text('У каждой сессии отдельный буфер обмена.'),
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Input Guard'),
          subtitle: const Text(
            'Блокирует Win+R, Alt+Tab, Ctrl+Shift+Esc и Win+X. UAC заблокирован всегда.',
          ),
          value: flags['bypass_input_guard'] != true,
          onChanged: a.restricted
              ? null
              : (v) => setState(() => a.toggle('bypass_input_guard', !v)),
        ),
        const Text(
          'Управление и обмен доступны после передачи управления. Гироскоп требует мышь или геймпад. Для микрофона нужно разрешение на обоих устройствах.',
        ),
      ],
    );
  }
}

Future<void> permissions(
  BuildContext context,
  Desktop app,
  String tier, {
  String? peer,
}) async {
  if (!app.hosting) {
    app.notify('Сначала запустите хост');
    return;
  }
  final guest = tier == 'GuestById';
  final targets = app.sources.where((s) => !guest || s.guest).toList();
  if (targets.isEmpty) {
    app.notify('Создайте стол или выберите окно');
    return;
  }
  final policyKey = peer ?? tier;
  final Json? saved = app.saved
      .where((p) => p['device_id'] == peer)
      .firstOrNull?['access'];
  final access = Access(
    tier,
    app.policies[policyKey] ??
        (saved?['permissions'] as Json?)?.cast<String, bool>() ??
        app.policies[tier] ??
        observer,
  );
  Source? selected = saved == null
      ? null
      : targets
            .where(
              (s) =>
                  s.kind == 'Physical' &&
                  s.name == 'Экран • ${saved['monitor']}',
            )
            .firstOrNull;
  bool persistent = selected != null;
  String address = saved?['address'] ?? '0.0.0.0:7777';
  bool automatic = peer != null && app.autoAccept.contains(peer);
  await showDialog(
    context: context,
    builder: (c) => StatefulBuilder(
      builder: (c, change) => AlertDialog(
        title: Text(
          guest
              ? 'Доступ по PIN'
              : peer == null
              ? groups[tier]!
              : app.name(peer),
        ),
        content: SizedBox(
          width: 510,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                picker<Source>(
                  'Область доступа',
                  {for (final s in targets) s: s.name},
                  selected,
                  (s) => change(() {
                    selected = s;
                    if (s.kind != 'Physical') persistent = false;
                  }),
                ),
                if (selected != null) ...[
                  gap,
                  PermissionMatrix(access, selected!),
                  gap,
                  if (tier == 'OwnDevice' && peer != null) ...[
                    SwitchListTile(
                      contentPadding: EdgeInsets.zero,
                      title: const Text('Всегда разрешать без PIN'),
                      subtitle: Text(
                        selected!.kind == 'Physical'
                            ? 'Только это устройство по проверенному ключу. Хост откроет приём сейчас и при каждом запуске приложения.'
                            : 'Для постоянного доступа выберите экран. Окна и временные столы доступны до остановки хоста.',
                      ),
                      value: persistent,
                      onChanged: selected!.kind != 'Physical'
                          ? null
                          : (v) => change(() => persistent = v),
                    ),
                    if (persistent) ...[
                      field(
                        'Локальный IP:порт • TCP',
                        address,
                        (v) => address = v.trim(),
                      ),
                      const Text(
                        '0.0.0.0 — все сетевые интерфейсы. На клиенте укажите IP этого ПК. Для каждого устройства нужен отдельный порт от 1024 до 65535.',
                      ),
                      gap,
                    ],
                  ],
                  if (!guest && !persistent)
                    SwitchListTile(
                      contentPadding: EdgeInsets.zero,
                      title: const Text('Автоприём'),
                      subtitle: const Text(
                        'После ручного открытия повторять приём для этого ID до остановки хоста. Кроме QUIC.',
                      ),
                      value: automatic,
                      onChanged: (v) => change(() => automatic = v),
                    ),
                  const Text(
                    'Применение новой области отзовёт действующие подключения для этого допуска.',
                  ),
                ],
              ],
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c),
            child: const Text('Отмена'),
          ),
          FilledButton(
            onPressed: selected == null ? null : () => Navigator.pop(c, true),
            child: const Text('Применить'),
          ),
        ],
      ),
    ),
  ).then((ok) async {
    if (ok != true) return;
    final flags = access.forTarget(selected!);
    final scope = selected!.scope(flags);
    if (guest) {
      await api.setPinScope(scope: scope);
      app.pinTarget = selected!.name;
    } else if (persistent && peer != null) {
      await api.saveAccess(deviceId: peer, scope: scope, address: address);
      app.autoAccept.remove(peer);
      app.reopen.removeWhere((_, v) => v.peer == peer);
      app.policies[peer] = flags;
      await app.reloadContacts();
      await app.startSaved(peer);
    } else {
      final devices = peer != null
          ? [peer]
          : app.contacts
                .where((p) => p['tier'] == tier && p['access'] == null)
                .map((p) => p['device_id'] as String);
      for (final id in devices) {
        await api.authorizePeer(deviceId: id, scope: scope);
        app.policies[id] = flags;
        if (automatic) {
          app.autoAccept.add(id);
        } else {
          app.autoAccept.remove(id);
          app.reopen.removeWhere((_, v) => v.peer == id);
        }
      }
    }
    if (saved != null && !persistent) await app.reloadContacts();
    app.policies[policyKey] = flags;
    app.update();
    app.notify('Права применены • ${selected!.name}');
  });
}

class Contacts extends StatefulWidget {
  const Contacts(this.app, {super.key});
  final Desktop app;
  @override
  State<Contacts> createState() => _ContactsState();
}

class _ContactsState extends State<Contacts> {
  String group = 'OwnDevice';
  Desktop get app => widget.app;
  Future<void> add() async {
    final raw = await ask(context, 'Device ID или карточка wd://device');
    if (raw == null || !mounted) return;
    final card = readDevice(raw);
    final id = card.id;
    if (id == app.id) throw 'Введите ID другого устройства';
    final key = card.key ?? await ask(context, 'Публичный ключ');
    if (key == null || !mounted) return;
    if (!await verify(context, app, id.toLowerCase(), key) || !mounted) return;
    final name = await ask(context, 'Имя контакта');
    if (name == null) return;
    await api.rememberPeer(deviceId: id, account: name, tier: group);
    await app.reloadContacts();
  }

  Widget card(Json p) {
    final String id = p['device_id'];
    final live = app.incoming
        .where((c) => c.peer == id && !c.paused)
        .firstOrNull;
    final target =
        live?.target ??
        app.streams.values.where((l) => l.peer == id).firstOrNull?.target;
    final state = target == null
        ? app.sleeping.contains(id)
              ? 'Спит'
              : 'Офлайн'
        : target.containsKey('Game') || live?.slot != null
        ? 'В игре'
        : target.containsKey('Workspace') ||
              target.containsKey('VirtualDisplay')
        ? 'Виртуальный стол'
        : 'Онлайн';
    return Panel(
      heading: p['account'],
      icon: Icons.devices_other,
      action: badge(
        state,
        target == null ? colors(context).onSurfaceVariant : null,
      ),
      [
        Row(
          children: [
            Expanded(child: SelectableText(id)),
            qrButton('Device ID', id),
          ],
        ),
        if (p['access'] != null) ...[
          Text(
            'Без PIN • ${p['access']['monitor']} • TCP ${p['access']['address']}',
          ),
          if (app.hosting && !app.listeners.values.any((v) => v['saved'] == id))
            TextButton(
              onPressed: () => app.run(() => app.startSaved(id)),
              child: const Text('Повторить запуск приёма'),
            ),
          TextButton(
            onPressed: () => app.run(() => app.revokeSaved(id)),
            child: const Text('Отозвать постоянный доступ'),
          ),
        ],
        gap,
        chips([
          FilledButton.icon(
            onPressed: () {
              app.remote = id;
              app.method = 'paired';
              app.go(0);
            },
            icon: const Icon(Icons.arrow_forward),
            label: const Text('Подключиться'),
          ),
          if (!Platform.isAndroid)
            OutlinedButton(
              onPressed: () =>
                  app.run(() => permissions(context, app, group, peer: id)),
              child: const Text('Права'),
            ),
          if (group != 'Friend')
            OutlinedButton(
              onPressed: () => app.run(() async {
                final mac = app.mac[id] ?? await ask(context, 'MAC-адрес');
                if (mac == null) return;
                await api.wakeLan(mac: mac);
                app.mac[id] = mac;
                app.notify('WoL-пакет отправлен');
              }),
              child: const Text('Wake-on-LAN'),
            ),
          PopupMenuButton<String>(
            onSelected: (v) => app.run(() async {
              if (v == 'sleep') {
                setState(() {
                  if (!app.sleeping.add(id)) app.sleeping.remove(id);
                });
                return;
              }
              if (v == 'forget') {
                await api.forgetPeer(deviceId: id);
              } else {
                await api.rememberPeer(
                  deviceId: id,
                  account: p['account'],
                  tier: v,
                );
              }
              app.autoAccept.remove(id);
              app.reopen.removeWhere((_, v) => v.peer == id);
              app.policies.remove(id);
              await app.reloadContacts();
            }),
            itemBuilder: (_) => [
              for (final g in groups.entries)
                if (g.key != group)
                  PopupMenuItem(value: g.key, child: Text(g.value)),
              const PopupMenuItem(
                value: 'sleep',
                child: Text('Переключить отметку сна'),
              ),
              const PopupMenuItem(
                value: 'forget',
                child: Text('Удалить и отозвать доступ'),
              ),
            ],
          ),
        ]),
      ],
    );
  }

  @override
  Widget build(BuildContext c) {
    final people = app.contacts.where((p) => p['tier'] == group);
    return FlowPage([
      choices(groups, group, (v) => setState(() => group = v)),
      chips([
        FilledButton.icon(
          onPressed: () => app.run(add),
          icon: const Icon(Icons.person_add_alt),
          label: const Text('Добавить'),
        ),
        if (!Platform.isAndroid)
          OutlinedButton.icon(
            onPressed: () => app.run(() => permissions(c, app, group)),
            icon: const Icon(Icons.tune),
            label: const Text('Права группы'),
          ),
      ]),
      if (!Platform.isAndroid && group == 'OwnDevice')
        const Text(
          'Запустите хост и выберите «Права» у своего устройства. Постоянный доступ настраивается отдельно для каждого экрана и устройства. Права группы его не изменяют.',
        ),
      if (people.isEmpty)
        const Panel([
          Text(
            'В этой группе пока нет устройств. Добавьте контакт по Device ID и публичному ключу.',
          ),
        ]),
      for (final p in people) card(p),
      const Text(
        'Статус отражает локальные сеансы. Отметку сна можно поставить вручную.',
      ),
    ]);
  }
}
