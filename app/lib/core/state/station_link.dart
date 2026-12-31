import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'pairing.dart';

List<String> authorizedPhones(String listing) => [
  for (final line in const LineSplitter().convert(listing))
    if (RegExp(r'^[A-Za-z0-9._-]+\s+device(\s|$)').hasMatch(line))
      line.split(RegExp(r'\s+')).first,
];

class PhoneUsb {
  PhoneUsb(this.serial, this.port);
  final String serial;
  final int port;
  bool _active = false;

  static Future<String> _run(List<String> args) async {
    final folder = File(Platform.resolvedExecutable).parent.path;
    final sdk = Platform.environment['LOCALAPPDATA'];
    final candidates = [
      if (Platform.isWindows) ...[
        '$folder/extras/platform-tools/adb.exe',
        if (sdk != null) '$sdk/Android/Sdk/platform-tools/adb.exe',
      ] else ...[
        '/usr/bin/adb',
        '/usr/local/bin/adb',
      ],
    ];
    final path = candidates.where((p) => File(p).existsSync()).firstOrNull;
    if (path == null) throw 'Установите Android Platform Tools через компоненты World Desktop или Android SDK.';
    final result = await Process.run(
      path,
      args,
      stdoutEncoding: systemEncoding,
      stderrEncoding: systemEncoding,
    ).timeout(const Duration(seconds: 12));
    if (result.exitCode != 0) throw 'ADB • ${result.stderr}';
    return result.stdout as String;
  }

  static Future<List<String>> devices() async =>
      authorizedPhones(await _run(['devices']));

  Future<void> start() async {
    await _run([
      '-s',
      serial,
      'reverse',
      '--no-rebind',
      'tcp:$port',
      'tcp:$port',
    ]);
    _active = true;
  }

  Future<void> close() async {
    if (!_active) return;
    _active = false;
    await _run(['-s', serial, 'reverse', '--remove', 'tcp:$port']);
  }
}

class StationCode {
  StationCode._(this.receiver, this.usb);
  final PairReceiver receiver;
  final PhoneUsb? usb;
  static Future<StationCode> open({
    required int number,
    required String id,
    required String key,
    required String ip,
    String? serial,
  }) async {
    if (number != 2 && number != 3) throw ArgumentError.value(number);
    if (serial == null ? !lanIp(InternetAddress(ip)) : ip != '127.0.0.1') {
      throw 'Выберите локальную сеть или телефон по USB';
    }
    final port = 7777 + number;
    final receiver = await PairReceiver.open(
      ip,
      port,
      id,
      key,
      null,
      station: number,
    );
    final usb = serial == null ? null : PhoneUsb(serial, port);
    try {
      await usb?.start();
      return StationCode._(receiver, usb);
    } catch (_) {
      receiver.close();
      rethrow;
    }
  }

  Future<void> close() async {
    receiver.close();
    await usb?.close();
  }
}
