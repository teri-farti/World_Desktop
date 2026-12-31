import 'dart:async';
import 'dart:io';

import 'pairing.dart';
import 'station_link.dart';

// A phone on this computer's USB port can be a native client of another
// LAN host. Only forward to the fixed destination selected by the local user.
// The host and phone still verify each other and negotiate their own keys.
class StationBridge {
  StationBridge._(this._listener, this.destination, this.code, this._release);
  final ServerSocket _listener;
  final PairCode destination;
  final PairCode code;
  final Future<void> Function() _release;
  Socket? _phone, _host;
  final _done = Completer<void>();
  Future<void> get done => _done.future;
  bool _closed = false;
  bool connected = false;
  Timer? _timer;
  void Function()? onUpdate;
  void Function(Object)? onError;

  static Future<StationBridge> open(
    int number,
    PairCode remote,
    String serial,
  ) async {
    if ((number != 2 && number != 3) ||
        remote.station == null ||
        !lanIp(InternetAddress(remote.ip))) {
      throw 'Скопируйте код места «По сети» на другом ПК.';
    }
    final port = 7777 + number;
    final usb = PhoneUsb(serial, port);
    final server = await ServerSocket.bind(
      InternetAddress.loopbackIPv4,
      port,
      backlog: 2,
    );
    try {
      await usb.start();
      return StationBridge.forward(server, remote, number, usb.close);
    } catch (_) {
      await server.close();
      rethrow;
    }
  }

  static StationBridge forward(
    ServerSocket server,
    PairCode remote,
    int number,
    Future<void> Function() release,
  ) {
    final local = PairCode(
      '127.0.0.1',
      server.port,
      remote.token,
      remote.id,
      remote.key,
      null,
      station: number,
    );
    final bridge = StationBridge._(server, remote, local, release);
    bridge._timer = Timer(const Duration(minutes: 5), bridge.close);
    server.listen(
      bridge._accept,
      onError: (Object error) {
        bridge.onError?.call(error);
        unawaited(bridge.close());
      },
    );
    return bridge;
  }

  Future<void> _accept(Socket phone) async {
    if (_closed || _phone != null) {
      phone.destroy();
      return;
    }
    _phone = phone;
    Socket? host;
    try {
      host = await Socket.connect(
        InternetAddress(destination.ip),
        destination.port,
        timeout: const Duration(seconds: 8),
      );
      if (_closed) return;
      _host = host;
      phone.setOption(SocketOption.tcpNoDelay, true);
      host.setOption(SocketOption.tcpNoDelay, true);
      if (connected) {
        _timer?.cancel();
        await _listener.close();
        await Future.any([host.addStream(phone), phone.addStream(host)]);
      } else {
        // Only a valid, one-use device card may precede the encrypted stream.
        final card = await phone
            .expand((bytes) => bytes)
            .take(160)
            .toList()
            .timeout(const Duration(seconds: 6));
        if (card.length != 160 ||
            !String.fromCharCodes(card).startsWith(destination.token))
          throw 'Неверный код телефона';
        host.add(card);
        await host.flush();
        final ack = await host.first.timeout(const Duration(seconds: 8));
        if (ack.length != 1 || ack.single != 1) throw 'Срок QR истёк';
        phone.add(ack);
        await phone.flush();
        connected = true;
        _timer?.cancel();
        _timer = Timer(const Duration(minutes: 5), close);
        onUpdate?.call();
        return;
      }
    } catch (e) {
      if (!_closed) onError?.call(e);
    } finally {
      host?.destroy();
      phone.destroy();
      _host = _phone = null;
    }
    await close();
  }

  Future<void> close() async {
    if (_closed) return done;
    _closed = true;
    _timer?.cancel();
    _phone?.destroy();
    _host?.destroy();
    try {
      await _listener.close();
      await _release();
    } catch (e) {
      onError?.call(e);
    } finally {
      _done.complete();
    }
  }
}
