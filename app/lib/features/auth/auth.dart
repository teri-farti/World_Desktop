import 'dart:io';
import 'dart:math' as math;

import 'package:crypto/crypto.dart';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';
import '../contacts/contacts.dart';
import '../doctor/doctor_screen.dart';
import 'setup_guide.dart';

Future<bool> verify(
  BuildContext context,
  Desktop app,
  String id,
  String key,
) async {
  if (key.length != 64 || id.length != 64)
    throw const FormatException('Ожидается 64 знака для ID и ключа');
  final fp = sha256.convert(unhex(key)).toString();
  final previous = await api.pinnedKey(deviceId: id);
  if (previous == fp) return true;
  if (!context.mounted) return false;
  final ok = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    useSafeArea: false,
    builder: (c) => KeyReview(id, fp, previous),
  );
  if (ok != true) return false;
  await api.confirmKey(deviceId: id, previous: previous, publicKey: key);
  await app.reloadContacts();
  app.policies.remove(id);
  app.autoAccept.remove(id);
  app.reopen.removeWhere((_, v) => v.peer == id);
  app.endpoints.remove(id);
  app.mac.remove(id);
  app.savePreferences();
  app.notify('Ключ устройства сохранён.');
  return true;
}

class KeyReview extends StatefulWidget {
  const KeyReview(this.id, this.fingerprint, this.old, {super.key});
  final String id, fingerprint;
  final String? old;
  @override
  State<KeyReview> createState() => _ReviewState();
}

class _ReviewState extends State<KeyReview> {
  bool checked = false;
  @override
  Widget build(BuildContext context) {
    final changed = widget.old != null;
    final color = changed ? Colors.white : colors(context).onSurface;
    final fp = widget.fingerprint;
    const emojis = [
      '🌊',
      '🚲',
      '🌲',
      '🍎',
      '🌙',
      '🌻',
      '🚀',
      '🍋',
      '🐋',
      '⭐',
      '🏔️',
      '🎲',
      '🍄',
      '🚗',
      '🔑',
      '🍇',
    ];
    final body = SafeArea(
      child: Center(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(28),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 510),
            child: DefaultTextStyle(
              style: TextStyle(color: color, fontSize: 15, height: 1.55),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Icon(
                    changed ? Icons.gpp_bad : Icons.fingerprint,
                    color: color,
                    size: 52,
                  ),
                  gap,
                  title(
                    changed
                        ? 'Ключ изменился • возможна подмена MITM'
                        : 'Первое подключение',
                  ),
                  gap,
                  Text(widget.id),
                  if (changed) ...[
                    gap,
                    Text('Сохранённый отпечаток\n${widget.old}'),
                    gap,
                  ],
                  const Text('Новый отпечаток SHA-256'),
                  SelectableText(
                    RegExp('.{4}').allMatches(fp).map((m) => m[0]).join(' '),
                    style: TextStyle(color: color, fontFamily: 'monospace'),
                  ),
                  gap,
                  Text(
                    fp
                        .substring(0, 8)
                        .split('')
                        .map((h) => emojis[int.parse(h, radix: 16)])
                        .join(' '),
                    style: const TextStyle(fontSize: 24),
                  ),
                  gap,
                  const Text(
                    'Сверьте весь отпечаток с владельцем по независимому каналу. При несовпадении отмените подключение.',
                  ),
                  CheckboxListTile(
                    contentPadding: EdgeInsets.zero,
                    title: Text(
                      'Я сверил отпечаток',
                      style: TextStyle(color: color),
                    ),
                    value: checked,
                    onChanged: (v) => setState(() => checked = v!),
                  ),
                  FilledButton(
                    onPressed: checked
                        ? () => Navigator.pop(context, true)
                        : null,
                    child: Text(
                      changed
                          ? 'Заменить ключ и отозвать доступ'
                          : 'Доверять ключу',
                    ),
                  ),
                  TextButton(
                    onPressed: () => Navigator.pop(context, false),
                    child: Text('Отменить', style: TextStyle(color: color)),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    return changed
        ? Dialog.fullscreen(
            backgroundColor: const Color(0xff891629),
            child: body,
          )
        : Dialog(child: body);
  }
}

class Home extends StatefulWidget {
  const Home(this.app, {super.key});
  final Desktop app;
  @override
  State<Home> createState() => _HomeState();
}

class _HomeState extends State<Home> {
  Desktop get a => widget.app;
  String bind = '127.0.0.1:7777', expected = '', link = 'tcp';
  bool starting = false, showPin = false;
  int revision = 0;
  Future<void> start() async {
    if (starting) return;
    setState(() => starting = true);
    try {
      if (a.report == null) {
        await a.diagnose();
        if (!mounted) return;
        final ok = await showDialog<bool>(
          context: context,
          builder: (c) => AlertDialog(
            title: const Text('Проверка хоста'),
            content: SizedBox(
              width: 480,
              child: SingleChildScrollView(child: DoctorReport(a.report!)),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(c),
                child: const Text('Отмена'),
              ),
              FilledButton(
                onPressed: () => Navigator.pop(c, true),
                child: const Text('Запустить хост'),
              ),
            ],
          ),
        );
        if (ok != true) return;
      }
      await a.host();
    } finally {
      if (mounted) setState(() => starting = false);
    }
  }

  Widget identity(BuildContext c) => ClipRRect(
    borderRadius: BorderRadius.circular(20),
    child: DecoratedBox(
      decoration: const BoxDecoration(
        gradient: LinearGradient(
          colors: [Color(0xff104746), Color(0xff172c48)],
          end: Alignment.bottomRight,
        ),
      ),
      child: CustomPaint(
        painter: _Network(),
        child: Container(
          padding: const EdgeInsets.all(22),
          child: Theme(
            data: desktopTheme(true),
            child: Material(
              type: MaterialType.transparency,
              child: DefaultTextStyle(
                style: Theme.of(c).textTheme.bodyMedium!
                    .copyWith(color: Colors.white),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Image.asset('assets/planet.png', width: 30, height: 30),
                        space,
                        const Expanded(
                          child: Text(
                            'МОЁ УСТРОЙСТВО',
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w700,
                              letterSpacing: 1.7,
                            ),
                          ),
                        ),
                        if (a.id.isNotEmpty) qrButton('Device ID', a.id),
                      ],
                    ),
                    gap,
                    const Text('Device ID', style: TextStyle(color: mint)),
                    Row(
                      children: [
                        Expanded(
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: FittedBox(
                              fit: BoxFit.scaleDown,
                              child: Text(
                                a.id.isEmpty ? '—' : shortId(a.id),
                                style: const TextStyle(
                                  fontSize: 27,
                                  fontWeight: FontWeight.w700,
                                  letterSpacing: 1,
                                ),
                              ),
                            ),
                          ),
                        ),
                        if (a.id.isNotEmpty) copy(a.id),
                      ],
                    ),
                    if (a.identity != null) ...[
                      ExpansionTile(
                        tilePadding: EdgeInsets.zero,
                        title: const Text('Ключ и отпечаток'),
                        children: [
                          ListTile(
                            contentPadding: EdgeInsets.zero,
                            title: const Text('Добавить в контакты'),
                            subtitle: const Text('ID и публичный ключ'),
                            trailing: qrButton(
                              'Карточка устройства',
                              deviceCard(a.id, a.identity!['public_key']),
                            ),
                          ),
                          for (final pair in {
                            'id': 'Device ID',
                            'public_key': 'Публичный ключ',
                            'fingerprint': 'SHA-256',
                          }.entries)
                            ListTile(
                              contentPadding: EdgeInsets.zero,
                              title: Text(pair.value),
                              subtitle: SelectableText(a.identity![pair.key]),
                              trailing: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  qrButton(pair.value, a.identity![pair.key]),
                                  copy(a.identity![pair.key]),
                                ],
                              ),
                            ),
                        ],
                      ),
                      if (a.hosting) ...[
                        Row(
                          children: [
                            Flexible(
                              child: FittedBox(
                                child: title(showPin ? a.pin : '•••• ••••'),
                              ),
                            ),
                            IconButton(
                              icon: Icon(
                                showPin
                                    ? Icons.visibility_off
                                    : Icons.visibility,
                              ),
                              onPressed: () =>
                                  setState(() => showPin = !showPin),
                            ),
                            if (showPin) qrButton('PIN', a.pin),
                            copy(a.pin),
                          ],
                        ),
                        Text(a.pinTarget ?? 'PIN отключён до выбора цели'),
                      ],
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    ),
  );
  Widget dial() => Panel(
    heading: 'Быстрое подключение',
    icon: Icons.bolt_rounded,
    [
      field(
        'Device ID партнёра',
        a.remote,
        (v) => a.remote = v.trim().toLowerCase(),
        key: ValueKey('id$revision'),
      ),
      gap,
      field(
        'Адрес • IP:порт',
        a.address,
        (v) => a.address = v,
        key: ValueKey(a.method == 'paired' ? 'address-${a.remote}' : 'address'),
      ),
      if (a.method == 'paired' && a.transport == 'tcp')
        const Text(
          'Укажите IP компьютера и порт. Через Tailscale — адрес ПК 100.x.x.x:7777. После успешного входа адрес сохранится для контакта.',
        ),
      gap,
      choices(
        const {
          'tcp': 'TCP',
          'quic': 'QUIC',
          'usb': 'USB',
          'bluetooth-pan': 'Bluetooth',
        },
        a.transport,
        (v) => setState(() => a.transport = v),
      ),
      if (a.transport == 'quic') ...[
        gap,
        field('Сертификат QUIC • hex', a.certificate, (v) => a.certificate = v),
      ],
      gap,
      picker(
        'Способ входа',
        const {
          'pin': 'PIN',
          'invite': 'Приглашение',
          'paired': 'Доверенное устройство',
          'resume': 'Восстановить сеанс',
        },
        a.method,
        (v) => setState(() {
          a.method = v;
          a.credential = '';
        }),
      ),
      if (a.method != 'paired') ...[
        gap,
        field(
          a.method == 'pin'
              ? 'PIN'
              : a.method == 'invite'
              ? 'Код приглашения'
              : 'Session ID',
          a.credential,
          (v) => a.credential = v,
          obscure: a.method != 'resume',
          key: ValueKey('${a.method}$revision'),
        ),
      ],
      gap,
      FilledButton.icon(
        onPressed: a.busy || !a.connected ? null : () => a.run(a.connect),
        icon: const Icon(Icons.arrow_outward),
        label: Text(a.busy ? 'Проверка…' : 'Подключиться'),
      ),
      TextButton.icon(
        icon: const Icon(Icons.link),
        label: const Text('Вставить ссылку'),
        onPressed: () => a.run(() async {
          final link = await ask(context, 'Ссылка wd://invite');
          if (link == null) return;
          final uri = Uri.parse(link);
          if (uri.scheme != 'wd' ||
              uri.host != 'invite' ||
              uri.pathSegments.length != 1)
            throw const FormatException('Некорректная ссылка');
          a.remote = uri.queryParameters['host'] ?? '';
          a.credential = uri.pathSegments.single;
          a.method = 'invite';
          if (mounted) setState(() => revision++);
        }),
      ),
    ],
  );
  Widget host() =>
      Panel(heading: 'Приём подключений', icon: Icons.cast_connected, [
        if (!a.hosting) ...[
          const Text(
            'Сначала проверьте драйверы и выберите, чем поделиться. Вход доступен только для указанного Device ID.',
          ),
          TextButton.icon(
            icon: const Icon(Icons.health_and_safety_outlined),
            label: const Text('Проверить оборудование • wd-doctor'),
            onPressed: () => a.go(6),
          ),
          FilledButton.tonalIcon(
            onPressed: !a.connected || starting ? null : () => a.run(start),
            icon: const Icon(Icons.power_settings_new),
            label: Text(starting ? 'Диагностика…' : 'Запустить хост'),
          ),
        ] else ...[
          chips([
            OutlinedButton(
              onPressed: () =>
                  a.run(() => permissions(context, a, 'GuestById')),
              child: const Text('Доступ по PIN'),
            ),
            if (a.pinTarget != null)
              TextButton(
                onPressed: () => a.run(() async {
                  await api.setPinScope();
                  a.pinTarget = null;
                  a.update();
                }),
                child: const Text('Отозвать PIN'),
              ),
            IconButton(
              tooltip: 'Обновить окна',
              onPressed: () => a.run(a.refresh),
              icon: const Icon(Icons.refresh),
            ),
          ]),
          gap,
          field(
            'Ожидаемый Device ID',
            expected,
            (v) => expected = v.trim().toLowerCase(),
          ),
          gap,
          field('Локальный IP:порт', bind, (v) => bind = v.trim()),
          gap,
          choices(
            const {
              'tcp': 'TCP',
              'quic': 'QUIC',
              'usb': 'USB',
              'bluetooth-pan': 'Bluetooth',
            },
            link,
            (v) => setState(() => link = v),
          ),
          gap,
          FilledButton.icon(
            onPressed: () => a.run(() => a.listen(expected, bind, link)),
            icon: const Icon(Icons.wifi_tethering),
            label: const Text('Принять один раз • 120 с'),
          ),
          for (final info in a.listeners.values) ...[
            gap,
            if (info['saved'] != null)
              Text('Постоянный доступ • ${a.name(info['saved'])}'),
            Row(
              children: [
                Expanded(child: SelectableText('Адрес • ${info['address']}')),
                qrButton('Адрес', info['address']),
                copy(info['address']),
              ],
            ),
            if (info['certificate'] != null)
              Row(
                children: [
                  const Expanded(child: Text('Сертификат QUIC')),
                  qrButton('Сертификат QUIC', info['certificate']),
                  copy(info['certificate']),
                ],
              ),
          ],
          if (a.saved.isNotEmpty)
            const Text(
              'После остановки постоянный доступ возобновится при следующем запуске хоста. Отозвать его можно в контактах.',
            ),
          TextButton(
            onPressed: () => a.run(a.stop),
            child: Text(
              'Остановить все сеансы',
              style: TextStyle(color: colors(context).error),
            ),
          ),
        ],
      ]);
  @override
  Widget build(BuildContext c) => FlowPage([
    if (a.failure == null) SetupEntry(a, shortcuts: true),
    if (a.failure != null)
      Panel(heading: 'Не удалось запустить ядро', icon: Icons.error_outline, [
        SelectableText(a.failure!),
        gap,
        const Text(
          'Проверьте комплект библиотек и доступ к хранилищу ключей. На компьютере запустите wd-doctor из каталога приложения.',
        ),
      ]),
    LayoutBuilder(
      builder: (_, box) {
        final local = Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            identity(c),
            gap,
            if (box.maxWidth < 760) ...[dial(), gap],
            if (!Platform.isAndroid) ...[host(), gap],
            if (a.contacts.any((p) => p['tier'] != 'OwnDevice')) ...[
              Panel(heading: 'Устройства и контакты', icon: Icons.devices, [
                for (final contact
                    in a.contacts
                        .where((p) => p['tier'] != 'OwnDevice')
                        .take(3))
                  ListTile(
                    contentPadding: EdgeInsets.zero,
                    leading: Icon(
                      contact['tier'] == 'OwnDevice'
                          ? Icons.laptop
                          : Icons.person_outline,
                    ),
                    title: Text(contact['account']),
                    subtitle: Text(shortId(contact['device_id'])),
                    trailing: const Icon(Icons.arrow_forward),
                    onTap: () => setState(() {
                      a.selectPeer(contact['device_id']);
                      revision++;
                    }),
                  ),
              ]),
              gap,
            ],
            Panel(padding: 12, [
              Row(
                children: [
                  for (final pair in {
                    4: Icons.confirmation_number_outlined,
                    5: Icons.tablet_android,
                  }.entries)
                    Expanded(
                      child: TextButton.icon(
                        onPressed: () => a.go(pair.key),
                        icon: Icon(pair.value, size: 19),
                        label: Text(pair.key == 4 ? 'Пригласить' : 'Планшет'),
                      ),
                    ),
                ],
              ),
            ]),
          ],
        );
        return box.maxWidth < 760 ? local : Columns(local, dial());
      },
    ),
  ]);
}

class _Network extends CustomPainter {
  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width - 56, 102);
    final lines = Paint()
      ..color = mint.withValues(alpha: .14)
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1;
    canvas.save();
    canvas.translate(center.dx, center.dy);
    canvas.rotate(-.43);
    const r = 124.0;
    canvas.drawCircle(Offset.zero, r, lines);
    for (int n = -3; n <= 3; n++) {
      final y = n * 30.0;
      final x = math.sqrt(r * r - y * y);
      canvas.drawOval(
        Rect.fromCenter(center: Offset(0, y), width: 2 * x, height: x * .32),
        lines,
      );
      if (n >= 0)
        canvas.drawOval(
          Rect.fromCenter(
            center: Offset.zero,
            width: 2 * n * 30,
            height: 2 * r,
          ),
          lines,
        );
      canvas.drawCircle(
        Offset(-x, y),
        2.6,
        Paint()..color = mint.withValues(alpha: .64),
      );
    }
    canvas.restore();
  }

  @override
  bool shouldRepaint(_Network old) => false;
}
