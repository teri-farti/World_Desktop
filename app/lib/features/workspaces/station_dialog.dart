import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/state/pairing.dart';
import '../../core/state/station_link.dart';
import '../../core/theme/theme.dart';
import '../auth/auth.dart' show verify;

class StationDialog extends StatefulWidget {
  const StationDialog(this.app, this.seat, {super.key});
  final Desktop app;
  final Seat seat;
  @override
  State<StationDialog> createState() => _StationDialogState();
}

class _StationDialogState extends State<StationDialog> {
  Desktop get app => widget.app;
  Seat get seat => widget.seat;
  Source get source => seat.source;
  int get number => seat.number!;
  bool usb = false, keyboard = true, pad = false, audio = true;
  bool loading = false, approving = false;
  Map<String, String> routes = {};
  String? selected, error;
  StationCode? pending;
  ({String id, String key})? peer;
  bool get supportsInput => Access('OwnDevice').desktop(source);

  @override
  void initState() {
    super.initState();
    load(false);
  }

  @override
  void dispose() {
    final current = pending;
    if (current != null) unawaited(app.run(current.close));
    super.dispose();
  }

  Future<void> load(bool wired) async {
    setState(() {
      usb = wired;
      selected = null;
      routes = {};
      loading = true;
      error = null;
    });
    try {
      final found = wired
          ? {for (final serial in await PhoneUsb.devices()) serial: serial}
          : {
              for (final entry in (await localNetworks()).entries)
                if (lanIp(InternetAddress(entry.key)))
                  entry.key: '${entry.value}  •  ${entry.key}',
            };
      if (!mounted) return;
      routes = found;
      if (found.length == 1 || !wired) selected = found.keys.firstOrNull;
      if (found.isEmpty)
        error = wired
            ? 'Нет разрешённых телефонов. Разблокируйте телефон и подтвердите отладку по USB.'
            : 'Нет локального IPv4. Подключитесь к роутеру или выберите USB.';
    } catch (e) {
      error = e.toString();
    } finally {
      if (mounted) setState(() => loading = false);
    }
  }

  Future<void> issue() async {
    setState(() {
      loading = true;
      error = null;
    });
    try {
      if (!app.hosting) await app.host();
      if (!mounted) return;
      final link = await StationCode.open(
        number: number,
        id: app.id,
        key: app.identity!['public_key'],
        ip: usb ? '127.0.0.1' : selected!,
        serial: usb ? selected : null,
      );
      if (!mounted) {
        await link.close();
        return;
      }
      setState(() {
        pending = link;
        loading = false;
      });
      final card = await link.receiver.result;
      if (!mounted) return;
      if (card == null) throw 'Срок QR истёк. Создайте новый код.';
      setState(() => peer = card);
    } catch (e) {
      final old = pending;
      pending = null;
      if (old != null) await app.run(old.close);
      if (mounted)
        setState(() {
          loading = false;
          error = e is SocketException
              ? 'Порт ${7777 + number} занят или сеть недоступна.'
              : e.toString();
        });
    }
  }

  Future<void> approve() async {
    setState(() {
      approving = true;
      error = null;
    });
    try {
      final card = peer!;
      final link = pending!;
      if (app.incoming.any((c) => c.peer == card.id)) throw 'Этот телефон уже подключён. Для второго места нужен другой телефон.';
      final contact = app.contacts
          .where((c) => c['device_id'] == card.id)
          .firstOrNull;
      if (contact != null && contact['tier'] != 'OwnDevice') throw 'Для этого режима нужен собственный телефон. Проверьте группу в контактах.';
      if (!await verify(context, app, card.id, card.key) || !mounted) return;
      if (!app.contacts.any((c) => c['device_id'] == card.id)) {
        await api.rememberPeer(
          deviceId: card.id,
          account: 'Телефон • место $number',
          tier: 'OwnDevice',
        );
        await app.reloadContacts();
      }
      if (!mounted || !app.hosting) return;
      final Json info = jsonDecode(
        await api.listenStation(
          address: link.receiver.code.endpoint,
          expectedDevice: card.id,
          video: jsonEncode(app.video),
          target: source.key,
          keyboardMouse: supportsInput && keyboard,
          gamepad: source.pad && pad,
          audio: audio,
        ),
      );
      if (!app.hosting) return;
      final key = info['listener'] as String;
      app.listeners[key] = info;
      app.stationLinks[key] = (number: number, release: link.close);
      pending = null;
      app.update();
      if (mounted) Navigator.pop(context);
    } catch (e) {
      if (mounted) setState(() => error = e.toString());
    } finally {
      if (mounted) setState(() => approving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final code = pending?.receiver.code;
    final fp = app.identity!['fingerprint'] as String;
    return PopScope(
      canPop: !approving,
      child: AlertDialog(
        scrollable: true,
        title: Text(
          'Место $number  •  ${peer != null
              ? 'Запрос телефона'
              : code == null
              ? 'Подключение'
              : 'Сканируйте QR'}',
        ),
        content: SizedBox(
          width: 440,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(seat.name, maxLines: 2, overflow: TextOverflow.ellipsis),
              gap,
              if (code == null) ...[
                SegmentedButton<bool>(
                  segments: const [
                    ButtonSegment(
                      value: false,
                      icon: Icon(Icons.wifi),
                      label: Text('По сети'),
                    ),
                    ButtonSegment(
                      value: true,
                      icon: Icon(Icons.usb),
                      label: Text('USB'),
                    ),
                  ],
                  selected: {usb},
                  onSelectionChanged: loading ? null : (s) => load(s.first),
                ),
                gap,
                Text(
                  usb
                      ? 'Подключите кабель с передачей данных. Включите отладку по USB и разрешите этот ПК на телефоне.'
                      : 'Подключите телефон к Wi-Fi того же роутера. Выберите адрес ПК в этой сети.',
                ),
                gap,
                if (routes.isNotEmpty)
                  picker(
                    usb ? 'Серийный номер телефона' : 'Сетевой адаптер',
                    routes,
                    selected,
                    (v) => setState(() => selected = v),
                  ),
                TextButton.icon(
                  onPressed: loading ? null : () => load(usb),
                  icon: const Icon(Icons.refresh),
                  label: const Text('Обновить список'),
                ),
                if (supportsInput)
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Клавиатура и мышь'),
                    subtitle: Text(
                      source.virtual
                          ? 'Касания и внешняя мышь перемещают общий курсор Windows. Для ввода текста сначала коснитесь окна на этом мониторе.'
                          : 'С экрана или подключённые к телефону',
                    ),
                    value: keyboard,
                    onChanged: (v) => setState(() => keyboard = v),
                  ),
                if (source.pad)
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Геймпад'),
                    subtitle: Text(
                      Platform.isWindows
                          ? 'Нужен ViGEmBus на ПК'
                          : 'Нужен доступ к uinput',
                    ),
                    value: pad,
                    onChanged: (v) => setState(() => pad = v),
                  ),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Звук на телефоне'),
                  subtitle: Text(
                    source.virtual
                        ? 'После переноса окна горячей клавишей'
                        : source.kind == 'Physical'
                        ? 'Системный звук этого ПК'
                        : 'Звук выбранного приложения',
                  ),
                  value: audio,
                  onChanged: (v) => setState(() => audio = v),
                ),
                if (loading) const LinearProgressIndicator(),
              ] else if (peer == null) ...[
                const Text(
                  'На телефоне откройте World Desktop → «Сканировать QR». Сверьте ключ ПК и отправьте запрос. Код действует 5 минут.',
                ),
                gap,
                Center(
                  child: SizedBox.square(
                    dimension: 228,
                    child: Qr(code.link, size: 228),
                  ),
                ),
                gap,
                SelectableText(
                  RegExp('.{4}').allMatches(fp).map((m) => m[0]).join(' '),
                  style: Theme.of(context).textTheme.bodySmall,
                ),
                TextButton.icon(
                  icon: const Icon(Icons.copy),
                  label: const Text('Скопировать код'),
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: code.link));
                    if (mounted) app.notify('Код скопирован');
                  },
                ),
              ] else ...[
                Text('Телефон  •  ${shortId(peer!.id)}'),
                gap,
                const Text(
                  'Сверьте отпечаток телефона. После подключения нажмите «Передать управление» в карточке места на ПК. Приём открыт 2 минуты.',
                ),
              ],
              if (error != null)
                Text(error!, style: TextStyle(color: colors(context).error)),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: approving ? null : () => Navigator.pop(context),
            child: const Text('Отмена'),
          ),
          if (code == null)
            FilledButton(
              onPressed: loading || selected == null ? null : issue,
              child: const Text('Показать QR'),
            ),
          if (peer != null)
            FilledButton(
              onPressed: approving ? null : approve,
              child: const Text('Это мой телефон'),
            ),
        ],
      ),
    );
  }
}
