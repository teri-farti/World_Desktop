import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:world_desktop/core/state/pairing.dart';
import 'package:world_desktop/core/state/station_bridge.dart';
import 'package:world_desktop/core/state/station_link.dart';
import 'package:world_desktop/core/theme/theme.dart';
import 'package:world_desktop/features/workspaces/workspaces.dart';

void main() {
  test(
    'station QR binds the phone number and port, ordinary loopback rejected',
    () {
      for (final n in [2, 3]) {
        for (final ip in ['192.168.10.11', '127.0.0.1']) {
          final code = PairCode(
            ip,
            7777 + n,
            'ab' * 16,
            'ce' * 32,
            '42' * 32,
            null,
            station: n,
          );
          expect(PairCode.parse(code.link).station, n);
          expect(PairCode.parse(code.link).usb, ip == '127.0.0.1');
          for (final invalid in [
            code.link.replaceFirst('station=$n', 'station=4'),
            code.link.replaceFirst('station=$n', 'station=${5 - n}'),
            code.link.replaceFirst('&station=$n', ''),
            code.link.replaceFirst(ip, '127.0.0.2'),
            code.link.replaceFirst(ip, '8.8.8.8'),
          ]) {
            expect(() => PairCode.parse(invalid), throwsFormatException);
          }
        }
      }
    },
  );

  test('USB choices exclude offline and unauthorized devices', () {
    expect(
      authorizedPhones(
        'List of devices attached\r\n123a\tdevice\r\nusb2\tunauthorized\r\n3\toffline\nA-2 device\n',
      ),
      ['123a', 'A-2'],
    );
  });

  test('USB bridge forwards the card and the subsequent full-duplex session, cleans up', () async {
    final receiver = await PairReceiver.open(
      '127.0.0.1',
      0,
      'ab' * 32,
      'dd' * 32,
      null,
      station: 2,
    );
    addTearDown(receiver.close);
    var removed = 0;
    final hub = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    final bridge = StationBridge.forward(hub, receiver.code, 3, () async {
      removed++;
    });
    addTearDown(bridge.close);
    final errors = <Object>[];
    bridge.onError = errors.add;
    final ready = Completer<void>();
    bridge.onUpdate = ready.complete;
    await bridge.code.sendCard('de' * 32, 'db' * 32);
    expect(await receiver.result, (id: 'de' * 32, key: 'db' * 32));
    await ready.future.timeout(const Duration(seconds: 3));
    expect(bridge.connected, isTrue);
    final host = await ServerSocket.bind(
      InternetAddress.loopbackIPv4,
      receiver.code.port,
    );
    addTearDown(host.close);
    final accepted = host.first;
    final phone = await Socket.connect(InternetAddress.loopbackIPv4, hub.port);
    final peer = await accepted.timeout(const Duration(seconds: 3));
    phone.add([42, 12]);
    final response = phone.first;
    peer.add([99, 32]);
    final request = peer.first;
    expect(await response, [99, 32]);
    expect(await request, [42, 12]);
    phone.destroy();
    peer.destroy();
    await bridge.done.timeout(const Duration(seconds: 3));
    await bridge.close();
    expect(removed, 1);
    expect(errors, isEmpty);
  });

  testWidgets('phone slots, onboarding and game mode fit narrow layouts', (
    tester,
  ) async {
    final app = Desktop();
    tester.view.physicalSize = const Size(380, 840);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        theme: desktopTheme(true),
        home: Scaffold(body: Workspaces(app)),
      ),
    );
    expect(find.text('Добавить телефон'), findsNWidgets(2));
    expect(find.text('Место 2'), findsOneWidget);
    expect(find.text('Место 3'), findsOneWidget);
    expect(tester.takeException(), isNull);
    await app.close();
  });
}
