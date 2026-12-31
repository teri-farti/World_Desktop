import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/state/pairing.dart';
import '../../core/theme/theme.dart';
import 'auth.dart' show verify;
import 'qr_scanner.dart';

class ScanContact extends StatelessWidget {
  const ScanContact(this.app, this.group, {super.key});
  final Desktop app;
  final String group;

  Future<void> scan(BuildContext context) async {
    final raw = await scanQr(
      context,
      group == 'OwnDevice' ? ScanMode.both : ScanMode.contact,
    );
    if (!context.mounted || raw == null) return;
    if (raw.startsWith('wd://pair')) {
      await showDialog<void>(
        context: context,
        barrierDismissible: false,
        builder: (_) => SetupGuide(app, scanned: raw),
      );
      return;
    }
    final card = readDevice(raw);
    if (card.id == app.id) throw 'Сканируйте карточку другого устройства.';
    if (!await verify(context, app, card.id, card.key!) || !context.mounted)
      return;
    if (app.contacts.any((p) => p['device_id'] == card.id)) {
      app.notify('Устройство уже в контактах.');
      return;
    }
    final name = await ask(context, 'Имя контакта');
    if (name == null || name.trim().isEmpty) return;
    await api.rememberPeer(
      deviceId: card.id,
      account: name.trim(),
      tier: group,
    );
    await app.reloadContacts();
    app.notify('Контакт добавлен');
  }

  @override
  Widget build(BuildContext context) => FilledButton.icon(
    onPressed: app.connected && !app.busy
        ? () => app.run(() => scan(context))
        : null,
    icon: const Icon(Icons.qr_code_scanner),
    label: const Text('Сканировать QR'),
  );
}

class SetupEntry extends StatelessWidget {
  const SetupEntry(this.app, {this.shortcuts = false, super.key});
  final Desktop app;
  final bool shortcuts;

  @override
  Widget build(BuildContext context) {
    final owners = app.contacts.where((p) => p['tier'] == 'OwnDevice');
    return Panel([
      Row(
        children: [
          if (!Platform.isAndroid &&
              shortcuts &&
              MediaQuery.sizeOf(context).width < 520)
            IconButton(
              tooltip: 'Телефон как монитор',
              icon: const Icon(Icons.add_to_queue),
              onPressed: app.connected ? () => app.go(3) : null,
            )
          else
            Icon(
              Icons.devices_rounded,
              size: 30,
              color: colors(context).primary,
            ),
          space,
          Expanded(
            child: title(
              owners.isEmpty ? 'Подключим ваши устройства' : 'Мои устройства',
            ),
          ),
        ],
      ),
      if (shortcuts)
        for (final peer in owners.take(4)) _shortcut(context, peer),
      if (owners.isEmpty) ...[
        gap,
        Text(
          Platform.isAndroid
              ? 'Откройте мастер на ПК. Отсканируйте QR и сверьте отпечатки.'
              : 'Добавьте телефон или второй компьютер. Мастер подберёт адрес и покажет, что нажать на каждом устройстве.',
        ),
      ],
      gap,
      chips([
        if (Platform.isAndroid) ScanContact(app, 'OwnDevice'),
        if (!Platform.isAndroid &&
            shortcuts &&
            MediaQuery.sizeOf(context).width >= 520)
          OutlinedButton.icon(
            icon: const Icon(Icons.add_to_queue),
            label: const Text('Телефон как монитор'),
            onPressed: app.connected ? () => app.go(3) : null,
          ),
        FilledButton.icon(
          icon: const Icon(Icons.add_link),
          label: Text(
            owners.isEmpty ? 'Начать настройку' : 'Добавить устройство',
          ),
          onPressed: app.connected
              ? () => showDialog<void>(
                  context: context,
                  barrierDismissible: false,
                  builder: (_) => SetupGuide(app),
                )
              : null,
        ),
        TextButton.icon(
          icon: const Icon(Icons.power_settings_new),
          label: const Text('Как включить ПК'),
          onPressed: () => showDialog<void>(
            context: context,
            builder: (_) => const WakeHelp(),
          ),
        ),
      ]),
    ]);
  }

  Widget _shortcut(BuildContext context, Json peer) {
    final id = peer['device_id'] as String;
    final endpoint = app.endpoints[id];
    final ready = app.listeners.values.any((l) => l['saved'] == id);
    final access = peer['access'];
    final name = peer['account'] as String;
    return ListTile(
      contentPadding: EdgeInsets.zero,
      title: Text(name),
      subtitle: Text(
        endpoint ??
            (access == null
                ? 'Указать адрес ПК'
                : '${ready ? "Приём открыт" : "Приём не запущен"} • ${access["address"]}'),
      ),
      leading: Icon(
        endpoint != null
            ? Icons.desktop_windows_outlined
            : Icons.devices_outlined,
      ),
      trailing: Icon(
        endpoint != null ? Icons.play_arrow_rounded : Icons.chevron_right,
      ),
      onTap: app.busy
          ? null
          : () => app.run(() async {
              if (endpoint == null && access != null) {
                app.go(1);
                return;
              }
              await app.openPeer(id);
            }),
    );
  }
}

class WakeHelp extends StatefulWidget {
  const WakeHelp({super.key});
  @override
  State<WakeHelp> createState() => _WakeHelpState();
}

class _WakeHelpState extends State<WakeHelp> {
  late final macs = ethernetAddresses();
  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Включение компьютера'),
    scrollable: true,
    content: SizedBox(
      width: 470,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          title('Подготовьте основной ПК'),
          const Text(
            'Подключите его кабелем к роутеру. Включите Wake-on-LAN в BIOS и Wake on Magic Packet в свойствах сетевой карты. Сначала проверьте выход из сна.',
          ),
          if (Platform.isWindows)
            FutureBuilder<List<String>>(
              future: macs,
              builder: (_, snapshot) {
                if (snapshot.connectionState != ConnectionState.done)
                  return const LinearProgressIndicator();
                if (snapshot.data?.isNotEmpty != true)
                  return const Text(
                    'Узнайте физический адрес Ethernet в параметрах сети Windows.',
                  );
                return Column(
                  children: [
                    for (final mac in snapshot.data!)
                      ListTile(
                        contentPadding: EdgeInsets.zero,
                        title: SelectableText(mac),
                        subtitle: const Text('MAC активного адаптера этого ПК'),
                        trailing: copy(mac),
                      ),
                  ],
                );
              },
            ),
          gap,
          title('Когда телефон дома'),
          const Text(
            'Подключите телефон к домашнему Wi-Fi. В «Контакты → Мои устройства» нажмите Wake-on-LAN у ПК. Введите его MAC один раз.',
          ),
          gap,
          title('Когда вы в дороге'),
          const Text(
            '1. Оставьте второй ПК включённым в той же сети. Настройте на нём постоянный доступ с телефона через Tailscale.',
          ),
          gap,
          const Text(
            '2. На втором ПК откройте «Контакты → Мои устройства → телефон → Права». Введите MAC основного ПК в поле пробуждения. Нажмите «Применить».',
          ),
          gap,
          const Text(
            '3. С телефона подключитесь ко второму ПК. На панели сеанса нажмите «Разбудить другой ПК». Дождитесь запуска и откройте основной ПК.',
          ),
          gap,
          const Text(
            'Запуск после полного выключения зависит от оборудования. После перезагрузки World Desktop требует входа в Windows. Защищённый экран недоступен.',
          ),
        ],
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Понятно'),
      ),
    ],
  );
}

enum _Stage { role, network, export, grant, done, paste, connect }

class SetupGuide extends StatefulWidget {
  const SetupGuide(this.app, {this.scanned, super.key});
  final String? scanned;
  final Desktop app;
  @override
  State<SetupGuide> createState() => _SetupGuideState();
}

class _SetupGuideState extends State<SetupGuide> {
  Desktop get app => widget.app;
  _Stage stage = _Stage.role;
  Map<String, String> networks = {};
  List<String> macs = [];
  String? wakeMac;
  String? ip, error;
  int port = 7777;
  bool busy = false,
      control = false,
      share = false,
      sound = false,
      startup = false;
  String name = 'Мой телефон';
  final input = TextEditingController();
  PairReceiver? receiver;
  PairCode? code;
  String? peerId, peerKey;
  Source? monitor;
  List<Source> monitors = [];
  bool get windows => Platform.isWindows;

  @override
  void initState() {
    super.initState();
    if (widget.scanned != null) {
      name = 'Домашний ПК';
      input.text = widget.scanned!;
      stage = _Stage.paste;
      if (Uri.tryParse(input.text)?.queryParameters.containsKey('station') ==
          true) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) unawaited(run(join));
        });
      }
    }
  }

  @override
  void dispose() {
    receiver?.close();
    input.dispose();
    super.dispose();
  }

  Future<void> run(Future<void> Function() task) async {
    if (busy) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      await task();
    } catch (e) {
      if (!mounted) return;
      setState(
        () => error = switch (e) {
          SocketException() when stage == _Stage.network =>
            'Порт $port занят или адрес недоступен. Проверьте сеть и обновите список.',
          SocketException() ||
          TimeoutException() => 'Проверьте сеть и повторите попытку.',
          FormatException() => e.message,
          _ => e.toString(),
        },
      );
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  void move(_Stage next) {
    if (!mounted) return;
    setState(() {
      error = null;
      stage = next;
    });
  }

  Future<void> network() async {
    receiver?.close();
    receiver = null;
    wakeMac = null;
    macs = [];
    move(_Stage.network);
    final found = await localNetworks();
    if (!mounted) return;
    networks = found;
    ip =
        found.keys.where((v) => tailIp(InternetAddress(v))).firstOrNull ??
        found.keys.firstOrNull;
    port = app.availablePort;
    startup = app.launchOnLogin;
    control = false;
    share = false;
    sound = false;
    name = app.saved.isEmpty ? 'Мой телефон' : 'Второй ПК';
  }

  Future<void> create() async {
    if (ip == null) return;
    await app.refresh();
    if (!mounted) return;
    monitors = app.targets.where((s) => s.kind == 'Physical').toList();
    if (monitors.isEmpty)
      throw 'Экран не найден. Подключите монитор и повторите.';
    monitor = monitors.first;
    final identity = app.identity!;
    Future<PairReceiver> listen() =>
        PairReceiver.open(ip!, port, app.id, identity['public_key'], wakeMac);
    PairReceiver r;
    try {
      r = await listen();
    } on SocketException {
      if (!mounted || port != 7777 || app.availablePortAfter(7777) != 7778)
        rethrow;
      port = 7778;
      r = await listen();
    }
    if (!mounted) {
      r.close();
      return;
    }
    receiver = r;
    code = r.code;
    move(_Stage.export);
    unawaited(waitForDevice(r));
  }

  Future<void> waitForDevice(PairReceiver r) async {
    final remote = await r.result;
    if (!mounted || receiver != r || stage != _Stage.export) return;
    if (remote == null) {
      move(_Stage.network);
      setState(() => error = 'Время истекло. Создайте новый код.');
      return;
    }
    peerId = remote.id;
    peerKey = remote.key;
    name =
        app.contacts
            .where((p) => p['device_id'] == peerId)
            .firstOrNull?['account'] ??
        name;
    move(_Stage.grant);
  }

  Future<bool> pin(String id, String key) async {
    if (id == app.id) throw 'Используйте код другого устройства.';
    final accepted = await verify(context, app, id, key);
    if (!mounted || !accepted) return false;
    return true;
  }

  Future<void> remember(String id) async {
    // Reclassifying an existing owner would discard the reverse grant.
    if (app.contacts.any(
      (c) => c['device_id'] == id && c['tier'] == 'OwnDevice',
    ))
      return;
    await api.rememberPeer(
      deviceId: id,
      account: name.trim(),
      tier: 'OwnDevice',
    );
    await app.reloadContacts();
  }

  Future<void> grant() async {
    if (name.trim().isEmpty) throw 'Укажите имя устройства.';
    final id = peerId!;
    if (!await pin(id, peerKey!)) return;
    if (!app.hosting) await app.host();
    if (!mounted) return;
    await remember(id);
    if (!mounted) return;
    if (startup && !app.launchOnLogin) await app.changeStartup(true);
    if (!mounted) return;
    final flags = <String, bool>{
      ...observer,
      'mouse': control,
      'keyboard': control,
      'audio': sound,
      'files': control && share,
      'drag_drop': control && share,
      'clipboard_text': control && share,
      'clipboard_images': control && share,
    };
    await app.saveOwner(
      id: id,
      source: monitor!,
      flags: flags,
      address: code!.endpoint,
      automatic: control,
    );
    move(_Stage.done);
  }

  Future<void> join() async {
    if (name.trim().isEmpty) throw 'Укажите имя компьютера.';
    final target = PairCode.parse(input.text);
    if (!await pin(target.id, target.key)) return;
    await target.sendCard(app.id, app.identity!['public_key']);
    if (target.station != null) {
      code = target;
      move(_Stage.connect);
      return;
    }
    await remember(target.id);
    app.endpoints[target.id] = target.endpoint;
    if (target.mac != null) app.mac[target.id] = target.mac!;
    await app.flushPreferences();
    code = target;
    move(_Stage.connect);
  }

  Widget action(String text, IconData icon, Future<void> Function() fn) =>
      FilledButton.icon(
        onPressed: busy ? null : () => run(fn),
        icon: Icon(icon),
        label: Text(text),
      );
  Widget fingerprint() {
    final fp = app.identity!['fingerprint'] as String;
    return SelectableText(
      RegExp('.{4}').allMatches(fp).map((m) => m[0]).join(' '),
      style: const TextStyle(fontFamily: 'monospace', fontSize: 14),
    );
  }

  List<Widget> body() {
    switch (stage) {
      case _Stage.role:
        return [
          if (!Platform.isAndroid) ...[
            title('За этим ПК хотите работать удалённо?'),
            const Text(
              'Начните здесь. Подготовьте телефон или второй компьютер.',
            ),
            gap,
            action(
              'Принимать подключения',
              Icons.desktop_windows_outlined,
              network,
            ),
            gap,
            const Divider(),
            gap,
          ],
          title('Хотите управлять другим ПК?'),
          const Text(
            'На том ПК откройте мастер и выберите «Принимать подключения». Здесь понадобится один код.',
          ),
          gap,
          action('Подключиться к ПК', Icons.devices, () async {
            name = 'Домашний ПК';
            move(_Stage.paste);
          }),
        ];
      case _Stage.network:
        return [
          title('Выберите сеть этого ПК'),
          const Text(
            'Из любой точки — войдите в один аккаунт Tailscale на обоих устройствах. Дома можно выбрать Ethernet или Wi-Fi.',
          ),
          gap,
          if (networks.isNotEmpty)
            picker<String>(
              'Сеть',
              {
                for (final e in networks.entries)
                  e.key: '${e.value} • ${e.key}',
              },
              ip,
              (v) => setState(() => ip = v),
            )
          else if (!busy)
            const Text(
              'Нет подключения. Включите сеть или войдите в Tailscale.',
            ),
          TextButton.icon(
            onPressed: busy ? null : () => run(network),
            icon: const Icon(Icons.refresh),
            label: const Text('Обновить сети'),
          ),
          if (ip != null && !tailIp(InternetAddress(ip!)))
            const Text(
              'Этот адрес подходит для домашней сети. Для доступа из поездки выберите Tailscale.',
            ),
          if (port > 7778)
            const Text(
              'Оба порта заняты. Для нового устройства откройте «Мои устройства» и отзовите неиспользуемый доступ или настройте другой порт вручную.',
            )
          else if (ip != null) ...[
            gap,
            Text(
              'Порт $port выбран автоматически. На каждый телефон и ПК нужен свой код.',
            ),
            if (windows)
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('Добавить MAC для включения дома'),
                subtitle: const Text(
                  'Сохранит адрес сетевой карты на втором устройстве. Для пробуждения нужен Wake-on-LAN.',
                ),
                value: wakeMac != null,
                onChanged: busy
                    ? null
                    : (enabled) => run(() async {
                        if (!enabled) {
                          wakeMac = null;
                          return;
                        }
                        macs = await ethernetAddresses();
                        if (macs.isEmpty) throw 'Активная сетевая карта не найдена. MAC можно указать позже в контактах.';
                        wakeMac = macs.first;
                      }),
              ),
            if (wakeMac != null)
              picker<String>(
                'MAC проводной карты',
                {for (final mac in macs) mac: mac},
                wakeMac,
                (v) => setState(() => wakeMac = v),
              ),
            gap,
            action('Создать код ПК', Icons.qr_code, create),
          ],
        ];
      case _Stage.export:
        return [
          title('Передайте код на другое устройство'),
          const Text(
            'На телефоне нажмите «Сканировать QR». На втором ПК выберите «Подключиться к ПК» и вставьте код.',
          ),
          gap,
          action('Скопировать код ПК', Icons.copy, () async {
            await Clipboard.setData(ClipboardData(text: code!.link));
            if (mounted) app.notify('Код скопирован');
          }),
          gap,
          Center(
            child: SizedBox.square(
              dimension: 210,
              child: Qr(code!.link, size: 210),
            ),
          ),
          gap,
          const Text('Сверьте этот отпечаток на другом устройстве'),
          fingerprint(),
          gap,
          const Text('Жду ответ до 5 минут. Оставьте это окно открытым.'),
        ];
      case _Stage.grant:
        return [
          title('Разрешите доступ своему устройству'),
          const Text(
            'При подтверждении сверьте отпечаток с тем, что показан на другом устройстве.',
          ),
          gap,
          field('Имя устройства', name, (v) => name = v),
          gap,
          picker<Source>(
            'Экран',
            {for (final s in monitors) s: s.name},
            monitor,
            (s) => setState(() => monitor = s),
          ),
          if (windows)
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Управлять без подтверждения'),
              subtitle: const Text(
                'Мышь и клавиатура действуют на рабочем столе Windows. Включайте только для своих устройств.',
              ),
              value: control,
              onChanged: busy ? null : (v) => setState(() => control = v),
            ),
          if (control)
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('Файлы и буфер сеанса'),
              value: share,
              onChanged: busy ? null : (v) => setState(() => share = v),
            ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Передавать звук ПК'),
            value: sound,
            onChanged: busy ? null : (v) => setState(() => sound = v),
          ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Запускать при входе в систему'),
            subtitle: windows
                ? const Text(
                    'Запуск в трее. Крестик оставит программу в фоне. Для выхода откройте меню значка в трее.',
                  )
                : null,
            value: startup,
            onChanged: busy || app.launchOnLogin
                ? null
                : (v) => setState(() => startup = v),
          ),
          const Text(
            'Доступ сохранится без PIN. Изменить или отозвать его можно в «Контакты → Мои устройства».',
          ),
          gap,
          action(
            control ? 'Разрешить управление' : 'Разрешить просмотр',
            Icons.verified_user_outlined,
            grant,
          ),
        ];
      case _Stage.done:
        final ready = app.listeners.values.any((l) => l['saved'] == peerId);
        return [
          title(ready ? 'Приём открыт' : 'Доступ сохранён'),
          Text(
            ready
                ? 'На другом устройстве нажмите «Подключиться». Теперь компьютер доступен из «Моих устройств».'
                : 'Проверьте сеть и нажмите «Повторить запуск приёма» в контактах.',
          ),
          gap,
          SelectableText(code!.endpoint),
          gap,
          const Text(
            'Чтобы добавить ещё одно устройство, создайте для него новый код. Не закрывайте World Desktop на этом ПК.',
          ),
          gap,
          if (app.availablePort <= 7778)
            action('Добавить ещё устройство', Icons.add_link, network),
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Готово'),
          ),
        ];
      case _Stage.paste:
        if (widget.scanned != null &&
            Uri.tryParse(input.text)?.queryParameters.containsKey('station') ==
                true) {
          return [
            title('Подключение рабочего места'),
            const Text('Сверьте отпечаток ключа с экраном ПК.'),
            gap,
            action('Сверить и отправить запрос', Icons.link, join),
          ];
        }
        return [
          title(input.text.isEmpty ? 'Код с компьютера' : 'Проверьте код ПК'),
          const Text(
            'Адрес, порт и ключ заполнятся автоматически. Затем сравните отпечаток с экраном ПК.',
          ),
          gap,
          field('Название ПК', name, (v) => name = v),
          if (Platform.isAndroid)
            action('Сканировать QR', Icons.qr_code_scanner, () async {
              final raw = await scanQr(context, ScanMode.pairing);
              if (mounted && raw != null) input.text = raw;
            }),
          gap,
          TextField(
            controller: input,
            maxLines: 2,
            autocorrect: false,
            enableSuggestions: false,
            decoration: const InputDecoration(labelText: 'Код ПК'),
          ),
          TextButton.icon(
            onPressed: busy
                ? null
                : () => run(() async {
                    final data = await Clipboard.getData(Clipboard.kTextPlain);
                    if (mounted) input.text = data?.text?.trim() ?? '';
                  }),
            icon: const Icon(Icons.content_paste),
            label: const Text('Вставить из буфера'),
          ),
          action('Сверить и отправить запрос', Icons.link, join),
        ];
      case _Stage.connect:
        return [
          title(
            code!.station == null
                ? 'Подтвердите запрос на ПК'
                : 'Место ${code!.station}  •  ${code!.usb ? "USB" : "Сеть"}',
          ),
          Text(
            code!.station == null
                ? 'На ПК выберите экран, включите управление и сверьте отпечаток этого устройства.'
                : 'Сверьте отпечаток телефона на ПК. После входа нажмите «Передать управление» в карточке места на ПК.',
          ),
          gap,
          fingerprint(),
          gap,
          const Text(
            'Когда на ПК появится «Приём открыт», нажмите кнопку ниже.',
          ),
          gap,
          action('Подключиться', Icons.play_arrow_rounded, () async {
            app.selectPeer(code!.id);
            app.address = code!.endpoint;
            if (code!.usb) app.transport = 'usb';
            await app.connect(rememberAddress: code!.station == null);
            if (mounted) Navigator.pop(context);
          }),
        ];
    }
  }

  @override
  Widget build(BuildContext context) {
    final step = switch (stage) {
      _Stage.role => 0,
      _Stage.network || _Stage.paste => 1,
      _Stage.export => 2,
      _Stage.grant || _Stage.connect => 3,
      _Stage.done => 4,
    };
    return AlertDialog(
      scrollable: true,
      insetPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 20),
      title: Row(
        children: [
          Expanded(
            child: Text(
              stage == _Stage.role ? 'С чего начать' : 'Настройка устройств',
            ),
          ),
          IconButton(
            tooltip: 'Закрыть мастер',
            onPressed: busy ? null : () => Navigator.pop(context),
            icon: const Icon(Icons.close),
          ),
        ],
      ),
      content: SizedBox(
        width: 475,
        child: Column(
          key: ValueKey(stage),
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (step > 0) ...[LinearProgressIndicator(value: step / 4), gap],
            ...body(),
            if (busy) ...[gap, const LinearProgressIndicator()],
            if (error != null) ...[
              gap,
              Text(error!, style: TextStyle(color: colors(context).error)),
            ],
          ],
        ),
      ),
      actions: [
        if (stage != _Stage.role && stage != _Stage.done)
          TextButton(
            onPressed: busy
                ? null
                : () {
                    receiver?.close();
                    receiver = null;
                    input.clear();
                    move(_Stage.role);
                  },
            child: const Text('Начать заново'),
          ),
      ],
    );
  }
}
