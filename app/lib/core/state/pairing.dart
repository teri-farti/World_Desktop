import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'permissions.dart';

String? normalizeMac(String? input) {
  final raw = input?.trim().toLowerCase().replaceAll(RegExp('[:-]'), '');
  if (raw == null ||
      !RegExp(r'^[0-9a-f]{12}$').hasMatch(raw) ||
      raw == '000000000000' ||
      int.parse(raw.substring(0, 2), radix: 16).isOdd)
    return null;
  return raw;
}

int nextPort(Iterable<String> addresses) {
  final ports = addresses.map((a) => int.tryParse(a.split(':').last)).toSet();
  for (int port = 7777; port <= 65535; port++) {
    if (!ports.contains(port)) return port;
  }
  throw StateError('Нет свободного порта');
}

bool tailIp(InternetAddress ip) =>
    ip.type == InternetAddressType.IPv4 &&
    ip.rawAddress[0] == 100 &&
    (ip.rawAddress[1] & 192) == 64;

bool lanIp(InternetAddress ip) {
  if (ip.type != InternetAddressType.IPv4) return false;
  final a = ip.rawAddress;
  return a[0] == 10 ||
      a[0] == 192 && a[1] == 168 ||
      a[0] == 172 && a[1] >= 16 && a[1] <= 31;
}

Future<Map<String, String>> localNetworks() async {
  final interfaces = await NetworkInterface.list(
    type: InternetAddressType.IPv4,
  );
  final entries = <String, String>{};
  for (final i in interfaces) {
    for (final ip in i.addresses) {
      if (tailIp(ip) && i.name.toLowerCase().contains('tailscale')) {
        entries[ip.address] = 'Tailscale • Интернет';
      } else if (lanIp(ip)) {
        entries[ip.address] = i.name;
      }
    }
  }
  return entries;
}

Future<List<String>> ethernetAddresses() async {
  if (!Platform.isWindows) return [];
  final root = Platform.environment['SystemRoot'];
  if (root == null) return [];
  final r = await Process.run(
    '$root/System32/WindowsPowerShell/v1.0/powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      "(Get-NetAdapter -Physical | Where-Object Status -eq Up).MacAddress",
    ],
  ).timeout(const Duration(seconds: 10));
  if (r.exitCode != 0) return [];
  return const LineSplitter()
      .convert(r.stdout as String)
      .map(normalizeMac)
      .whereType<String>()
      .toList();
}

// Public cards only. The temporary socket cannot grant access, send input or
// alter trust. The two users compare fingerprints before pinning either key.
class PairCode {
  const PairCode(
    this.ip,
    this.port,
    this.token,
    this.id,
    this.key,
    this.mac, {
    this.station,
  });
  final int? station;
  bool get usb => station != null && ip == '127.0.0.1';
  final String ip, token, id, key;
  final int port;
  final String? mac;
  String get endpoint => '$ip:$port';
  String get link => Uri(
    scheme: 'wd',
    host: 'pair',
    queryParameters: {
      'ip': ip,
      'port': '$port',
      'token': token,
      'id': id,
      'key': key,
      if (station != null) 'station': '$station',
      if (mac != null) 'mac': mac!,
    },
  ).toString();

  static PairCode parse(String text) {
    const bad = FormatException('Вставьте новый код из мастера на компьютере.');
    if (text.length > 512) throw bad;
    final u = Uri.tryParse(text.trim());
    if (u == null ||
        u.scheme != 'wd' ||
        u.authority != 'pair' ||
        u.path.isNotEmpty)
      throw bad;
    final q = u.queryParameters;
    final address = InternetAddress.tryParse(q['ip'] ?? '');
    final port = int.tryParse(q['port'] ?? '');
    final token = q['token'] ?? '';
    final station = int.tryParse(q['station'] ?? '');
    if (q.containsKey('station') && station != 2 && station != 3) throw bad;
    if (address == null ||
        !(lanIp(address) ||
            tailIp(address) ||
            (station != null && address.address == '127.0.0.1')) ||
        port == null ||
        (station == null
            ? port < 7777 || port > 7778
            : port != 7777 + station) ||
        !RegExp(r'^[0-9a-f]{32}$').hasMatch(token))
      throw bad;
    final card = readDevice(deviceCard(q['id'] ?? '', q['key'] ?? ''));
    return PairCode(
      address.address,
      port,
      token,
      card.id,
      card.key!,
      normalizeMac(q['mac']),
      station: station,
    );
  }

  Future<void> sendCard(String clientId, String publicKey) async {
    final address = InternetAddress(ip);
    final hint = usb
        ? 'Проверьте кабель и разрешение отладки USB на выбранном телефоне.'
        : tailIp(address)
        ? 'Проверьте связь в Tailscale. Если вы дома, выберите Ethernet или Wi-Fi на ПК и создайте новый код.'
        : 'Подключите телефон к Wi-Fi того же роутера. Для подключения из другой сети создайте код на ПК с адресом Tailscale.';
    final Socket socket;
    try {
      socket = await Socket.connect(
        address,
        port,
        timeout: const Duration(seconds: 15),
      );
    } on SocketException catch (e) {
      if (const [111, 10061, 61].contains(e.osError?.errorCode)) {
        throw FormatException(
          'ПК отклонил подключение к $endpoint. Создайте новый код и оставьте окно с QR открытым.',
        );
      }
      throw FormatException('Не удалось подключиться к $endpoint. $hint');
    } on TimeoutException {
      throw FormatException('Нет ответа от $endpoint. $hint');
    }
    try {
      socket.write('$token$clientId$publicKey');
      await socket.flush();
      final response = await socket.first.timeout(const Duration(seconds: 6));
      if (response.length != 1 || response.first != 1)
        throw const FormatException('Создайте новый код на ПК.');
    } on StateError {
      throw const FormatException(
        'ПК закрыл соединение. Проверьте, что QR ещё открыт, и создайте новый код.',
      );
    } on TimeoutException {
      throw FormatException(
        'Соединение с $endpoint установлено, но мастер не ответил. Создайте новый код.',
      );
    } on SocketException {
      throw FormatException(
        'Связь с $endpoint прервалась. Создайте новый код.',
      );
    } finally {
      socket.destroy();
    }
  }
}

class PairReceiver {
  PairReceiver._(this.server, this.code);
  final ServerSocket server;
  final PairCode code;
  final _pending = <Socket>{};
  final _result = Completer<({String id, String key})?>();
  Future<({String id, String key})?> get result => _result.future;
  Timer? _timer;
  bool _closed = false;
  static Future<PairReceiver> open(
    String ip,
    int port,
    String id,
    String publicKey,
    String? mac, {
    int? station,
  }) async {
    final rng = Random.secure();
    final token = hex(List.generate(16, (_) => rng.nextInt(256)));
    final server = await ServerSocket.bind(
      InternetAddress(ip),
      port,
      backlog: 4,
    );
    final receiver = PairReceiver._(
      server,
      PairCode(ip, server.port, token, id, publicKey, mac, station: station),
    );
    receiver._timer = Timer(const Duration(minutes: 5), receiver.close);
    server.listen(receiver._receive, onError: (Object _) => receiver.close());
    return receiver;
  }

  Future<void> _receive(Socket socket) async {
    if (_closed || _pending.length >= 4) {
      socket.destroy();
      return;
    }
    _pending.add(socket);
    var accepted = false;
    try {
      final bytes = await socket
          .expand((chunk) => chunk)
          .take(160)
          .toList()
          .timeout(const Duration(seconds: 5));
      if (_closed || bytes.length != 160) return;
      final data = ascii.decode(bytes);
      if (!data.startsWith(code.token) ||
          !RegExp(r'^[0-9a-f]{160}$').hasMatch(data))
        return;
      final id = data.substring(32, 96);
      if (id == code.id) return;
      accepted = true;
      _closed = true;
      _timer?.cancel();
      for (final other in _pending) {
        if (other != socket) other.destroy();
      }
      await server.close();
      socket.add([1]);
      await socket.flush();
      if (!_result.isCompleted)
        _result.complete((id: id, key: data.substring(96)));
    } catch (_) {
      if (accepted && !_result.isCompleted) _result.complete(null);
    } finally {
      _pending.remove(socket);
      socket.destroy();
    }
  }

  void close() {
    _timer?.cancel();
    if (!_closed) unawaited(server.close());
    _closed = true;
    for (final s in _pending) {
      s.destroy();
    }
    if (!_result.isCompleted) _result.complete(null);
  }
}
