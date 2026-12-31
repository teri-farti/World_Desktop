import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:world_desktop/core/state/pairing.dart';
import 'package:world_desktop/core/theme/theme.dart';
import 'package:world_desktop/features/auth/setup_guide.dart';
import 'package:world_desktop/features/auth/qr_scanner.dart';

void main() {
  final card = deviceCard('aa' * 32, 'bc' * 32);
  final link = PairCode(
    '100.80.2.3',
    7777,
    '01' * 16,
    'ab' * 32,
    'ca' * 32,
    null,
  ).link;
  test('QR routes complete cards and pairing codes to the right flow', () {
    expect(scannedCode(card, ScanMode.contact), card);
    expect(scannedCode(link, ScanMode.pairing), link);
    expect(scannedCode(card, ScanMode.both), card);
    expect(scannedCode(link, ScanMode.both), link);
    expect(scannedCode(link, ScanMode.contact), isNull);
    expect(scannedCode(card, ScanMode.pairing), isNull);
  });
  test(
    'QR ignores incomplete cards, PINs, external links and ambiguous fields',
    () {
      for (final raw in [
        null,
        '12345678',
        'aa' * 32,
        'https://example.org',
        'wd://device?id=${'ab' * 32}',
        '$card&key=${'cd' * 32}',
        '$card#fragment',
        link.replaceFirst('7777', '80'),
        '$link&ip=127.0.0.1',
        'a' * 513,
      ]) {
        expect(scannedCode(raw, ScanMode.both), isNull);
      }
    },
  );
  testWidgets('scanned pairing code waits for review before sending', (
    t,
  ) async {
    final app = Desktop();
    await t.pumpWidget(
      MaterialApp(
        home: Scaffold(body: SetupGuide(app, scanned: link)),
      ),
    );
    expect(find.text(link), findsOneWidget);
    expect(find.text('Сверить и отправить запрос'), findsOneWidget);
    expect(app.contacts, isEmpty);
    expect(app.endpoints, isEmpty);
  });
  test('phone and PC each get their own port even on different adapters', () {
    expect(nextPort([]), 7777);
    expect(nextPort(['100.99.0.2:7777']), 7778);
    expect(nextPort(['[::]:7778', '192.168.10.2:7777']), 7779);
    expect(nextPort(['192.168.10.2:7778']), 7777);
  });
  test('pairing code carries only a private endpoint and public identity', () {
    final code = PairCode(
      '100.80.2.3',
      7778,
      '02' * 16,
      'aa' * 32,
      'bc' * 32,
      '02-11-22-33-44-55',
    );
    final decoded = PairCode.parse(code.link);
    expect(decoded.endpoint, '100.80.2.3:7778');
    expect(decoded.mac, '021122334455');
    expect(decoded.key, code.key);
    for (final ip in [
      '0.0.0.0',
      '127.0.0.1',
      '169.254.169.254',
      '8.8.8.8',
      '100.128.1.1',
      '::1',
    ]) {
      expect(
        () => PairCode.parse(code.link.replaceFirst(code.ip, ip)),
        throwsFormatException,
      );
    }
    expect(
      () => PairCode.parse(code.link.replaceFirst('7778', '22')),
      throwsFormatException,
    );
    expect(
      () => PairCode.parse(code.link.replaceFirst(code.token, 'xx')),
      throwsFormatException,
    );
    expect(normalizeMac('ff:ff:ff:ff:ff:ff'), isNull);
    expect(normalizeMac('00:00:00:00:00:00'), isNull);
  });
  test(
    'one public reply consumes a code and releases the listening port',
    () async {
      final receiver = await PairReceiver.open(
        '127.0.0.1',
        0,
        'ab' * 32,
        'ac' * 32,
        null,
      );
      addTearDown(receiver.close);
      final code = receiver.code;
      final wrong = PairCode(
        code.ip,
        code.port,
        'ef' * 16,
        code.id,
        code.key,
        null,
      );
      await expectLater(
        wrong.sendCard('de' * 32, 'df' * 32),
        throwsA(anything),
      );
      await code.sendCard('de' * 32, 'df' * 32);
      expect(await receiver.result, (id: 'de' * 32, key: 'df' * 32));
      final next = await ServerSocket.bind(
        InternetAddress.loopbackIPv4,
        code.port,
      );
      await next.close();
    },
  );
  test('closing the guide cancels the invitation', () async {
    final r = await PairReceiver.open(
      '127.0.0.1',
      0,
      '00' * 32,
      'ff' * 32,
      null,
    );
    r.close();
    expect(await r.result, isNull);
    await expectLater(
      r.code.sendCard('de' * 32, 'df' * 32),
      throwsA(
        isA<FormatException>().having(
          (e) => e.message,
          'endpoint',
          contains(r.code.endpoint),
        ),
      ),
    );
  });
  test('addresses survive restart without granting remote control', () async {
    final folder = await Directory.systemTemp.createTemp('wd-pair');
    addTearDown(() => folder.delete(recursive: true));
    final id = 'ca' * 32;
    final app = Desktop()..folder = folder;
    app.mac[id] = '021122334455';
    app.endpoints[id] = '100.99.11.4:7778';
    await app.flushPreferences();
    await app.close();
    final next = Desktop()..folder = folder;
    await next.restorePreferences();
    expect(next.mac[id], '021122334455');
    expect(next.endpoints[id], '100.99.11.4:7778');
    expect(next.saved, isEmpty);
    expect(next.hosting, isFalse);
    await next.close();
  });
  testWidgets('short phone walkthrough opens from first screen and goes back', (
    t,
  ) async {
    t.view.physicalSize = const Size(360, 640);
    t.view.devicePixelRatio = 1;
    addTearDown(t.view.reset);
    final app = Desktop()
      ..identity = {
        'id': 'aa' * 32,
        'public_key': 'bc' * 32,
        'fingerprint': 'de' * 32,
      };
    await t.pumpWidget(MaterialApp(home: Scaffold(body: SetupEntry(app))));
    await t.tap(find.text('Начать настройку'));
    await t.pumpAndSettle();
    await t.ensureVisible(find.text('Подключиться к ПК'));
    await t.tap(find.text('Подключиться к ПК'));
    await t.pumpAndSettle();
    expect(find.text('Код ПК'), findsOneWidget);
    expect(t.takeException(), isNull);
    await t.tap(find.text('Начать заново'));
    await t.pumpAndSettle();
    expect(find.text('С чего начать'), findsOneWidget);
  });
}
