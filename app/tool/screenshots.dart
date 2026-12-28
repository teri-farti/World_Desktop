// Run from app with flutter test tool/screenshots.dart. Requires cargo and FFmpeg.
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart' show RenderRepaintBoundary;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:world_desktop/core/theme/theme.dart';
import 'package:world_desktop/features/contacts/contacts.dart';
import 'package:world_desktop/features/doctor/doctor_screen.dart';
import 'package:world_desktop/features/invites/invites.dart';
import 'package:world_desktop/features/session/session.dart';
import 'package:world_desktop/main.dart';

void main() {
  testWidgets('capture public screens with isolated example identities', (
    t,
  ) async {
    final env = Platform.environment;
    final fonts = '${env['FLUTTER_ROOT']}/bin/cache/artifacts/material_fonts';
    final tmp = Directory.systemTemp.createTempSync('wd-render-');
    final out = Directory('../docs/screenshots')..createSync(recursive: true);
    addTearDown(() => tmp.deleteSync(recursive: true));
    await t.runAsync(() async {
      for (final family in ['Roboto', 'Segoe UI', 'Ahem', 'MaterialIcons']) {
        final loader = FontLoader(family);
        for (final file
            in family == 'MaterialIcons'
                ? ['materialicons-regular.otf']
                : ['roboto-regular.ttf', 'roboto-bold.ttf']) {
          final bytes = File('$fonts/$file').readAsBytesSync();
          loader.addFont(Future.value(ByteData.sublistView(bytes)));
        }
        await loader.load();
      }
    });
    final key = GlobalKey();
    final app = Desktop()
      ..address = 'localhost:7777'
      ..identity = {
        'id': '8cb4107e' * 8,
        'public_key': 'ab' * 32,
        'fingerprint': 'cd' * 32,
      }
      ..contacts = [
        {'account': 'Studio PC', 'device_id': '34' * 32, 'tier': 'OwnDevice'},
        {'account': 'Алексей', 'device_id': '45' * 32, 'tier': 'CloseFriend'},
      ]
      ..remote = '';
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1440, 976);
    addTearDown(t.view.reset);
    Future<void> settle() async {
      await t.pumpAndSettle();
      await t.runAsync(
        () async => Future<void>.delayed(const Duration(milliseconds: 90)),
      );
      await t.pumpAndSettle();
      expect(t.takeException(), isNull);
    }

    Future<void> shot(String name, {bool raw = false}) async {
      await settle();
      final boundary =
          key.currentContext!.findRenderObject()! as RenderRepaintBoundary;
      await t.runAsync(() async {
        final frame = await boundary.toImage();
        final bytes = (await frame.toByteData(
          format: raw ? ui.ImageByteFormat.rawRgba : ui.ImageByteFormat.png,
        ))!;
        File(raw ? '${tmp.path}/surface.rgba' : '${out.path}/$name.png')
            .writeAsBytesSync(bytes.buffer.asUint8List());
        frame.dispose();
      });
    }

    await t.pumpWidget(
      RepaintBoundary(
        key: key,
        child: WorldDesktop(controller: app),
      ),
    );
    await shot('01-dashboard');
    app.hosting = true;
    app.pin = '00123456';
    app.targets = [const Source('Physical', 9, 'Экран • Studio Display')];
    app.contacts.first['access'] = {
      'monitor': 'Studio Display',
      'address': '0.0.0.0:7777',
      'permissions': observer,
    };
    app.update();
    await settle();
    await t.tap(find.text('Ключ и отпечаток'));
    await settle();
    await t.tap(find.byTooltip('QR • Карточка устройства'));
    await shot('06-device-card');
    await t.tap(find.text('Закрыть'));
    await settle();
    app.go(1);
    await settle();
    await t.tap(find.text('Права'));
    await settle();
    await t.ensureVisible(find.text('Всегда разрешать без PIN'));
    await shot('07-own-device');
    await t.tap(find.text('Отмена'));
    await settle();
    app.go(8);
    await shot('08-startup');
    app.contacts.first.remove('access');
    app.targets = [];
    app.pin = '';

    app.incoming = [
      for (final n in [0x34, 0x45])
        Connection({
          'session': {
            'id': List.filled(16, n),
            'client': List.filled(32, n),
            'scope': {
              'permissions': observer,
              'target': {'Window': 7},
            },
            'slot': n == 0x34 ? 'P1' : 'P2',
          },
          'controlling': false,
          'suspended': false,
        }),
    ];
    app.seats.addAll([
      Seat(BigInt.one, '01' * 16, 'Игровой стол #1'),
      Seat(BigInt.two, null, 'Монитор #2'),
    ]);
    app.go(3);
    await shot('03-workspaces-coop');
    t.view.physicalSize = const Size(1280, 800);
    app.dark = false;
    app.pen['gyro'] = 'pad';
    app.go(5);
    await settle();
    await t.drag(find.byType(ListView).last, const Offset(0, -900));
    await shot('surface', raw: true);
    final live = Live(
      '01' * 16,
      '34' * 32,
      {'Window': 7},
      {...app.video, 'height': 800},
      app.notify,
      permissions: observer,
    );
    final session = await t.runAsync(() async {
      final worker = Process.run(
        'cargo',
        [
          'test',
          '--locked',
          '--release',
          '-p',
          'wd-session',
          'paired_and_pin_over_loopback',
        ],
        workingDirectory: '..',
        environment: {'WD_SCREENSHOT_DIR': tmp.path},
      );
      final file = File('${tmp.path}/sample.json');
      await Future.any([
        worker.then(
          (result) => throw StateError('${result.stdout} ${result.stderr}'),
        ),
        () async {
          while (!file.existsSync()) {
            await Future<void>.delayed(const Duration(milliseconds: 100));
          }
        }(),
      ]).timeout(const Duration(minutes: 3));
      final Json sample = jsonDecode(file.readAsStringSync());
      sample['history'] = List<double>.from(sample['history']);
      final bytes = File('${tmp.path}/frame.bgra').readAsBytesSync();
      final buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
      final desc = ui.ImageDescriptor.raw(
        buffer,
        width: 1280,
        height: 800,
        pixelFormat: ui.PixelFormat.bgra8888,
      );
      final codec = await desc.instantiateCodec();
      live.image = (await codec.getNextFrame()).image;
      codec.dispose();
      desc.dispose();
      buffer.dispose();
      live.hud.value = sample;
      return (result: worker);
    });
    expect(session, isNotNull);
    try {
      t.view.physicalSize = const Size(1570, 990);
      app.dark = true;
      app.incoming = app.incoming.take(1).toList();
      app.streams[live.id] = live;
      final decoded = live.image;
      live.image = null;
      app.go(2);
      await t.pump();
      await t.pump();
      // Measure one Flutter frame without counting navigation and page creation.
      final render = Stopwatch()..start();
      live.image = decoded;
      app.update();
      await t.pump();
      render.stop();
      live.hud.value['telemetry']['render_us'] = render.elapsedMicroseconds;
      await settle();
      await t.tap(find.byTooltip('HUD'));
      await shot('02-stream-hud');
      await t.tap(find.byTooltip('HUD'));
      app.layout = [
        for (final b in [
          ('stick', 'L', '0', .075, .65),
          ('dpad', 'D-Pad', '0', .19, .78),
          ('pad', 'X', '16384', .76, .66),
          ('pad', 'Y', '32768', .83, .54),
          ('pad', 'A', '4096', .83, .78),
          ('pad', 'B', '8192', .90, .66),
          ('pad', 'LT', '0', .06, .08),
          ('pad', 'RT', '0', .94, .08),
        ])
          {
            'kind': b.$1,
            'label': b.$2,
            'code': b.$3,
            'x': b.$4,
            'y': b.$5,
            'toggle': false,
          },
      ];
      await t.tap(find.byTooltip('Редактор раскладки'));
      await settle();
      await t.tap(find.text('A'));
      await shot('04-controls-builder');
    } finally {
      File('${tmp.path}/done').writeAsStringSync('');
      final result = await t.runAsync(() => session!.result);
      expect(result?.exitCode, 0, reason: result?.stderr);
    }
    app.identity = null;
    const source = Source('Window', 7, 'Studio PC');
    app.report = [
      'Nvenc Available("H.264 encode=true decode=true (FFmpeg)")',
      'Qsv Missing("H.264 encode=false decode=false (FFmpeg)")',
      'AudioCodec Available("Opus 48 kHz mono/stereo/5.1/7.1, 2.5/5/10 ms, PLC")',
      'ProcessLoopback Available("WASAPI Application Loopback")',
      'GamepadBackend Available("ViGEmBus service (retired, archived 2023-11-02)")',
    ];
    t.view.physicalSize = const Size(1312, 1384);
    // Display independent production panels side by side for the README.
    await t.pumpWidget(
      RepaintBoundary(
        key: key,
        child: MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: desktopTheme(true),
          localizationsDelegates: GlobalMaterialLocalizations.delegates,
          supportedLocales: const [Locale('ru')],
          locale: const Locale('ru'),
          home: Scaffold(
            body: Padding(
              padding: const EdgeInsets.all(24),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(
                    child: FlowPage([
                      Panel(
                        heading: 'Доступ по PIN',
                        icon: Icons.lock_outline,
                        [PermissionMatrix(Access('GuestById'), source)],
                      ),
                    ]),
                  ),
                  const SizedBox(width: 16),
                  Expanded(
                    child: Column(
                      children: [
                        InviteEditor(const [source], (_, _, _) async {}),
                        gap,
                        Expanded(child: DoctorScreen(app)),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    await settle();
    await t.tap(find.text('Цель'));
    await settle();
    await t.tap(find.text('Studio PC').last);
    await settle();
    await t.tap(find.text('Далее'));
    await settle();
    await t.tap(find.text('2 ч'));
    await settle();
    await t.tap(find.text('Далее'));
    await shot('05-security-doctor');
  }, timeout: const Timeout(Duration(minutes: 5)));
}
