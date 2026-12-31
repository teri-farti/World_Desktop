import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:world_desktop/features/session/session.dart';
import 'package:world_desktop/features/settings/settings.dart';
import 'package:world_desktop/features/session/audio.dart';
import 'package:world_desktop/features/session/exchange.dart';
import 'package:world_desktop/features/session/stream_view.dart';
import 'package:world_desktop/features/audit_log/audit_log.dart';
import 'package:world_desktop/main.dart';
import 'package:world_desktop/core/state/startup.dart';
import 'package:world_desktop/core/state/layout.dart';
import 'package:world_desktop/core/ffi/engine.dart' show linuxDataHome;
import 'package:world_desktop/core/theme/theme.dart';
import 'package:world_desktop/features/auth/auth.dart';
import 'package:world_desktop/features/contacts/contacts.dart';
import 'package:world_desktop/features/controls/controls.dart';
import 'package:world_desktop/features/doctor/doctor_screen.dart';
import 'package:world_desktop/features/invites/invites.dart';
import 'package:world_desktop/features/session/hud.dart';
import 'package:world_desktop/features/session/host_indicator.dart';

Widget wrap(Widget child) => MaterialApp(
  theme: desktopTheme(true),
  home: Scaffold(body: SingleChildScrollView(child: child)),
);

class _TriggerSession extends Live {
  _TriggerSession() : super('id', 'peer', {'Game': 7}, {}, (_) {});
  final axes = <List<int>>[];

  @override
  Future<void> input(Json event) async {
    axes.add(List<int>.from(event['Pad'][1]['axes']));
  }
}

class _InputSession extends Live {
  _InputSession([String kind = 'Physical'])
    : super(
        'id',
        'peer',
        {kind: 1},
        {'width': 1280, 'height': 720},
        failWithError,
        permissions: {
          'mouse': true,
          'keyboard': true,
          'gamepad': true,
          'request_control': true,
        },
      );
  final events = <Json>[];
  @override
  Future<void> input(Json event) async {
    events.add(event);
  }
}

class _SlowInput extends Live {
  _SlowInput() : super('id', 'peer', {'Physical': 1}, {}, failWithError) {
    control = true;
  }
  final blocked = Completer<void>();
  final sent = <Json>[];

  @override
  Future<void> writeInput(String json) async {
    sent.add(jsonDecode(json));
    await blocked.future;
  }
}

void main() {
  test(
    'stalled input keeps the latest position and exact drag edges',
    () async {
      final live = _SlowInput();
      addTearDown(live.dispose);
      Json pointer(int x, int buttons) => {
        'DesktopPointer': {'x': x, 'y': 10, 'buttons': buttons},
      };
      final first = live.input(pointer(1, 0));
      await Future<void>.delayed(Duration.zero);
      expect(live.sent, [pointer(1, 0)]);
      for (var x = 2; x <= 500; x++) {
        unawaited(live.input(pointer(x, 0)));
      }
      unawaited(live.input(pointer(501, 1)));
      for (var x = 502; x <= 1000; x++) {
        unawaited(live.input(pointer(x, 1)));
      }
      unawaited(live.input(pointer(1001, 0)));
      final last = live.input(pointer(1002, 0));
      live.blocked.complete();
      await first;
      await last;
      expect(live.sent, [
        pointer(1, 0),
        pointer(500, 0),
        pointer(501, 1),
        pointer(1000, 1),
        pointer(1001, 0),
        pointer(1002, 0),
      ]);
    },
  );

  test(
    'relative motion preserves totals, wheel order and host bounds',
    () async {
      final live = _SlowInput();
      addTearDown(live.dispose);
      Json move(int dx, int dy) => {
        'Mouse': {'dx': dx, 'dy': dy, 'buttons': 0},
      };
      for (var i = 0; i < 250; i++) {
        unawaited(live.input(move(2, -3)));
      }
      unawaited(live.input({'Wheel': 120}));
      unawaited(live.input(move(32768, 0)));
      final done = live.input(move(1, 2));
      live.blocked.complete();
      await done;
      expect(live.sent, [
        move(500, -750),
        {'Wheel': 120},
        move(32768, 0),
        move(1, 2),
      ]);
    },
  );

  test('pending motion is discarded when control is lost', () async {
    final live = _SlowInput();
    addTearDown(live.dispose);
    final done = live.input({
      'DesktopPointer': {'x': 1, 'y': 2, 'buttons': 0},
    });
    live.control = false;
    live.blocked.complete();
    await done;
    expect(live.sent, isEmpty);
  });

  testWidgets('latency preset refreshes fields and keeps device options', (
    t,
  ) async {
    final app = Desktop();
    app.video.addAll({
      'backend': 'qsv',
      'software_fallback': false,
      'grace': 42,
      'codec': 'Av1',
      'chroma': '444',
      'adaptive': false,
      'fps': 120,
    });
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(600, 1600);
    addTearDown(t.view.reset);
    await t.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: StreamBuilder<int>(
            stream: app.stream,
            builder: (_, _) => Settings(app),
          ),
        ),
      ),
    );
    await t.tap(find.text('Чёткий текст · 1080p'));
    await t.pumpAndSettle();
    expect(find.text('1920'), findsOneWidget);
    await t.tap(find.text('Низкая задержка · 720p'));
    await t.pumpAndSettle();
    for (final value in ['1280', '720', '3500']) {
      expect(find.text(value), findsOneWidget);
    }
    expect(app.video, {
      'width': 1280,
      'height': 720,
      'max_kbps': 3500,
      'fps': 60,
      'codec': 'H264',
      'chroma': '420',
      'adaptive': true,
      'backend': 'qsv',
      'software_fallback': false,
      'grace': 42,
    });
    await t.pumpWidget(const SizedBox.shrink());
    await app.close();
  });
  testWidgets('offline editor adds and moves a button on a phone', (t) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(720, 360);
    addTearDown(t.view.reset);
    final app = Desktop();
    await t.pumpWidget(
      MaterialApp(home: Scaffold(body: Controls(app, null, true))),
    );
    await t.tap(find.byTooltip('Добавить'));
    await t.pumpAndSettle();
    expect(find.text('Кнопка'), findsOneWidget);
    expect(find.byType(Slider), findsOneWidget);
    await t.ensureVisible(find.text('Сохранить'));
    await t.tap(find.text('Сохранить'));
    await t.pumpAndSettle();
    expect(app.layout.single['code'], '4096');
    await t.drag(find.text('A'), const Offset(95, 0));
    await t.pumpAndSettle();
    expect(app.layout.single['x'], greaterThan(.5));
    await t.tap(find.text(defaultProfile));
    await t.pumpAndSettle();
    await t.ensureVisible(find.text('+ Геймпад'));
    await t.tap(find.text('+ Геймпад'));
    await t.pumpAndSettle();
    expect(app.activeProfile, 'Геймпад');
    expect(find.text('RS'), findsOneWidget);
    expect(app.profiles[defaultProfile]!.single['x'], greaterThan(.5));
    await app.close();
  });
  test(
    'old preferences retain endpoints when switching named layouts and fit',
    () async {
      final dir = await Directory.systemTemp.createTemp('wd-profiles');
      addTearDown(() => dir.delete(recursive: true));
      final id = 'ca' * 32;
      await File('${dir.path}/preferences.json').writeAsString(
        jsonEncode({
          'version': 1,
          'layout': [
            {
              'kind': 'key',
              'code': '17',
              'label': 'W',
              'toggle': false,
              'x': .1,
              'y': .2,
            },
          ],
          'endpoints': {id: '100.96.0.5:7777'},
          'mac': {id: '021122334455'},
        }),
      );
      final app = Desktop()..folder = dir;
      await app.restorePreferences();
      app.switchProfile('Игры', copy: true);
      app.layout.single.addAll({'shape': 'wide', 'size': 80, 'x': .8});
      app.fit = 'Stretch';
      app.controlsEnabled = false;
      await app.flushPreferences();
      await app.close();
      final next = Desktop()..folder = dir;
      await next.restorePreferences();
      expect(next.activeProfile, 'Игры');
      expect(next.layout.single['shape'], 'wide');
      expect(next.layout.single['size'], 80);
      expect(next.controlsEnabled, isFalse);
      expect(next.fit, 'Stretch');
      next.switchProfile(defaultProfile);
      expect(next.layout.single['x'], .1);
      expect(next.endpoints[id], '100.96.0.5:7777');
      expect(next.mac[id], '021122334455');
      expect(next.hosting, isFalse);
      await next.close();
    },
  );
  test('both control templates and all presets round trip', () {
    for (final pad in [true, false]) {
      final items = starterLayout(pad);
      expect(parseLayout(jsonEncode(items)), items);
      expect(
        () => parseLayout(
          jsonEncode([
            {...items.first, 'size': 999},
          ]),
        ),
        throwsFormatException,
      );
      expect(
        () => parseLayout(
          jsonEncode([
            {...items.first, 'shape': 'bad'},
          ]),
        ),
        throwsFormatException,
      );
    }
    for (final e in bindings.entries) {
      final items = [
        for (final entry in e.value.entries)
          {
            'kind': e.key,
            'code': '${entry.key}',
            'label': entry.value,
            'toggle': false,
            'x': 0,
            'y': 1,
          },
      ];
      expect(parseLayout(jsonEncode(items)), items);
    }
    expect(keyboardCodes.length, greaterThanOrEqualTo(104));
  });
  test('virtual desktop input is reserved for Windows own devices', () {
    const source = Source('VirtualDisplay', 1, 'Second');
    expect(Access('OwnDevice').desktop(source), Platform.isWindows);
    for (final tier in ['Friend', 'CloseFriend', 'GuestById']) {
      expect(Access(tier).desktop(source), isFalse);
    }
    expect(Access('OwnDevice', {'stylus': true}).desktop(source), isFalse);
  });
  testWidgets(
    'virtual monitor maps taps and follows only Windows cursor snapshots',
    (t) async {
      final app = Desktop()
        ..theater = true
        ..controlsEnabled = false;
      final live = _InputSession('VirtualDisplay')..texture = 2;
      await t.pumpWidget(
        MaterialApp(home: Scaffold(body: StreamViewport(app, live))),
      );
      expect(find.textContaining('Передать управление'), findsOneWidget);
      await t.tapAt(const Offset(600, 300));
      expect(live.events, isEmpty);
      live.control = true;
      live.notifyListeners();
      await t.pump();
      expect(find.byIcon(Icons.near_me), findsNothing);
      live.updateMarks([
        {
          'Mark': {'x': 0.25, 'y': 0.5, 'ttl_ms': 0},
        },
      ]);
      await t.pump();
      final cursor = find.byIcon(Icons.near_me);
      final here = t.getTopLeft(cursor);
      await t.tapAt(const Offset(600, 300));
      await t.pump();
      expect(live.events.map((e) => e['DesktopPointer']['buttons']), [1, 0]);
      expect(live.events.last['DesktopPointer']['x'], 49151);
      expect(live.events.last['DesktopPointer']['y'], 32768);
      expect(t.getTopLeft(cursor), here);
      live.updateMarks([
        {
          'Mark': {'x': 0.75, 'y': 0.5, 'ttl_ms': 0},
        },
      ]);
      await t.pump();
      expect(t.getTopLeft(cursor).dx - here.dx, 400);
      live.updateMarks([]);
      await t.pump();
      expect(cursor, findsNothing);
      live.control = false;
      live.notifyListeners();
      await t.pump();
      await t.tapAt(const Offset(500, 300));
      expect(live.events.length, 2);
      live.control = true;
      live.notifyListeners();
      await t.pump();
      await t.tapAt(const Offset(500, 300));
      expect(live.events.length, 4);
      await t.pumpWidget(const SizedBox());
      live.dispose();
      await app.close();
    },
  );
  test('hardware gamepad follows assigned slot and control grant', () async {
    final app = Desktop();
    final live = _InputSession()..slot = 'P2';
    app.streams[live.id] = live;
    Future<void> pad(String slot) async {
      await app.platformEvent(
        MethodCall('gamepad', {
          'id': live.id,
          'slot': slot,
          'axes': [12, -43, 0, 0, 0, 32767],
          'buttons': 4096,
        }),
      );
    }

    await pad('P2');
    live.control = true;
    await pad('P1');
    await pad('P2');
    final report = live.events.single['Pad'];
    expect(report[0], 'P2');
    expect(report[1]['buttons'], 4096);
    expect(report[1]['axes'].last, 32767);
    app.streams.clear();
    live.dispose();
    await app.close();
  });
  testWidgets(
    'immersive controls collapse, host pointer stays visible and pinch sends no click',
    (t) async {
      final a = Desktop()..theater = true;
      final live = _InputSession()
        ..control = true
        ..texture = 23;
      await t.pumpWidget(
        MaterialApp(home: Scaffold(body: StreamViewport(a, live))),
      );
      await t.pumpAndSettle();
      expect(find.byType(TelemetryHud), findsNothing);
      expect(find.byIcon(Icons.near_me), findsNothing);
      live.updateMarks([
        {
          'Mark': {'x': 0.5, 'y': 0.5, 'ttl_ms': 0},
        },
      ]);
      await t.pump();
      expect(find.byIcon(Icons.near_me), findsOneWidget);
      expect(find.byTooltip('HUD'), findsNothing);
      final first = await t.startGesture(const Offset(320, 300));
      final second = await t.startGesture(const Offset(480, 300));
      await second.moveTo(const Offset(580, 300));
      await first.up();
      await second.up();
      await t.pump();
      expect(live.events, isEmpty);
      expect(
        t
            .widget<InteractiveViewer>(find.byType(InteractiveViewer))
            .transformationController!
            .value
            .getMaxScaleOnAxis(),
        greaterThan(1.0),
      );
      await t.tapAt(const Offset(380, 280));
      await t.pump();
      expect(live.events.map((e) => e['DesktopPointer']['buttons']), [1, 0]);
      await t.tap(find.byTooltip('Показать управление'));
      await t.pumpAndSettle();
      expect(find.byTooltip('HUD'), findsOneWidget);
      await t.tap(find.byTooltip('Скрыть управление'));
      await t.pumpAndSettle();
      expect(find.byTooltip('HUD'), findsNothing);
      await t.pumpWidget(const SizedBox.shrink());
      live.dispose();
      await a.close();
    },
  );
  test('mobile frame requests stay bounded over WAN', () {
    expect(frameWindow(0, 60), 2);
    expect(frameWindow(5000, 60), 2);
    expect(frameWindow(20000, 60), 3);
    expect(frameWindow(90000, 120), 3);
    expect(frameWindow(5000, 60, pathRttUs: 5000), 2);
    expect(frameWindow(41000, 60, pathRttUs: 40000), 4);
    expect(frameWindow(52000, 60, pathRttUs: 52000), 5);
    expect(frameWindow(140000, 60, pathRttUs: 40000), 4);
    expect(frameWindow(140000, 60, pathRttUs: 40000, congested: true), 3);
    expect(frameWindow(75000, 60, pathRttUs: 75000), 6);
    expect(frameWindow(500000, 240, pathRttUs: 200000), 6);
  });
  test('physical desktop input remains restricted to Windows owners', () {
    const monitor = Source('Physical', 9, 'Monitor');
    for (final tier in ['OwnDevice', 'GuestById', 'Friend', 'CloseFriend']) {
      final rights = Access(tier, {
        'keyboard': true,
        'mouse': true,
      }).forTarget(monitor);
      expect(rights['keyboard'], Platform.isWindows && tier == 'OwnDevice');
      expect(rights['mouse'], Platform.isWindows && tier == 'OwnDevice');
    }
  });
  test(
    'device cards contain only public identity and reject malformed input',
    () {
      final id = 'ab' * 32, key = '01' * 32;
      expect(readDevice(deviceCard(id, key)), (id: id, key: key));
      expect(readDevice(id.toUpperCase()).key, isNull);
      expect(() => readDevice('wd://device?id=$id'), throwsFormatException);
      expect(
        () => readDevice(deviceCard(id, 'zz' * 32)),
        throwsFormatException,
      );
      expect(() => readDevice('wd://invite/$id'), throwsFormatException);
    },
  );

  test(
    'startup entry quotes paths, escapes fields and rejects extra lines',
    () {
      expect(
        startupEntry('/tmp/My 100% App'),
        contains('Exec="/tmp/My 100%% App"'),
      );
      expect(() => startupEntry('relative'), throwsFormatException);
      expect(() => startupEntry('/tmp/bad\nExec=other'), throwsFormatException);
    },
  );

  testWidgets('PIN QR requires reveal and shows exact digits', (t) async {
    final app = Desktop()
      ..hosting = true
      ..pin = '00123456'
      ..identity = {
        'id': 'ab' * 32,
        'public_key': '12' * 32,
        'fingerprint': 'cd' * 32,
      };
    addTearDown(t.view.reset);
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(360, 780);
    await t.pumpWidget(WorldDesktop(controller: app));
    await t.pumpAndSettle();
    expect(find.byTooltip('QR • PIN'), findsNothing);
    await t.tap(find.byIcon(Icons.visibility));
    await t.pumpAndSettle();
    await t.tap(find.byTooltip('QR • PIN'));
    await t.pumpAndSettle();
    expect(t.widget<Qr>(find.byType(Qr)).data, '00123456');
    expect(t.takeException(), isNull);
    app.identity = null;
  });

  testWidgets('left and right triggers use independent axes and release', (
    t,
  ) async {
    final app = Desktop()
      ..layout = [
        for (final label in ['LT', 'RT'])
          {
            'kind': 'pad',
            'code': '0',
            'x': label == 'LT' ? 0.1 : 0.7,
            'y': 0.3,
            'label': label,
            'toggle': false,
          },
      ];
    final live = _TriggerSession();
    addTearDown(live.dispose);
    await t.pumpWidget(
      MaterialApp(home: Scaffold(body: Controls(app, live, false))),
    );
    await t.tap(find.text('LT'));
    await t.tap(find.text('RT'));
    expect(live.axes.map((a) => a.sublist(4)), [
      [32767, 0],
      [0, 0],
      [0, 32767],
      [0, 0],
    ]);
    await app.close();
  });

  test('data directories never fall back to the current directory', () {
    expect(linuxDataHome({}), isNull);
    expect(linuxDataHome({'HOME': ''}), isNull);
    expect(
      linuxDataHome({'HOME': '/home/Иван П', 'XDG_DATA_HOME': 'bad'}),
      '/home/Иван П/.local/share',
    );
    expect(linuxDataHome({'XDG_DATA_HOME': '/data/Иван П'}), '/data/Иван П');
  });

  test(
    'first boot creates preferences but preserves unknown formats',
    () async {
      final parent = await Directory.systemTemp.createTemp('Иван Петров ');
      addTearDown(() => parent.delete(recursive: true));
      final app = Desktop()..folder = parent;
      addTearDown(app.close);
      await app.restorePreferences();
      final file = File('${parent.path}/preferences.json');
      expect(jsonDecode(await file.readAsString())['version'], 1);
      const future = '{"version":99}';
      await file.writeAsString(future);
      await app.restorePreferences();
      expect(await file.readAsString(), future);
    },
  );

  testWidgets('dashboard shortcuts and workspaces at desktop DPI', (t) async {
    final app = Desktop()
      ..contacts = [
        {'account': 'Office', 'device_id': 'ab' * 32, 'tier': 'OwnDevice'},
      ];
    addTearDown(t.view.reset);
    t.view.physicalSize = const Size(1920, 1080);
    t.view.devicePixelRatio = 1;
    await t.pumpWidget(WorldDesktop(controller: app));
    await t.pumpAndSettle();
    await t.tap(find.text('Office'));
    await t.pumpAndSettle();
    expect(app.method, 'paired');
    expect(app.remote, 'ab' * 32);
    await t.tap(find.text('Проверить оборудование • wd-doctor'));
    await t.pumpAndSettle();
    expect(find.text('wd-doctor'), findsOneWidget);
    for (final ratio in [1.0, 1.25, 1.5, 2.0]) {
      t.view.devicePixelRatio = ratio;
      for (final page in [0, 3, 6]) {
        app.go(page);
        await t.pumpAndSettle();
        expect(t.takeException(), isNull);
      }
    }
  });

  testWidgets(
    'all pages fit phone, tablet and desktop without native services',
    (t) async {
      final app = Desktop();
      t.view.devicePixelRatio = 1;
      addTearDown(t.view.reset);
      await t.pumpWidget(WorldDesktop(controller: app));
      for (final width in [360.0, 800.0, 1440.0]) {
        t.view.physicalSize = Size(width, 760);
        for (int i = 0; i < screens.length; i++) {
          app.go(i);
          await t.pumpAndSettle();
          expect(t.takeException(), isNull, reason: '$i at $width');
        }
      }
      expect(find.text('World Desktop'), findsOneWidget);
    },
  );
  testWidgets('HUD reports actual loss, ABR and stage sum', (t) async {
    final data = <String, dynamic>{
      'telemetry': {
        'capture_us': 1250,
        'encode_us': 1750,
        'rtt_us': 12000,
        'jitter_us': 500,
        'decode_us': 2000,
        'render_us': 1000,
        'bitrate_kbps': 6000,
        'reason': 'PacketLoss',
      },
      'profile': {'codec': 'H264', 'width': 1280, 'height': 720},
      'frame_window': 3,
      'congested': true,
      'encoder': 'Nvenc',
      'decoder': 'D3D11',
      'loss': 32,
      'audio_metrics': {
        'buffer_us': 12500,
        'jitter_us': 1300,
        'opus_kbps': 123.5,
        'lost': 3,
        'played': 72,
        'drift_ppm': 80,
        'av_us': 1600,
      },
      'history': <double>[10, 10],
    };
    await t.pumpWidget(wrap(TelemetryHud(data, expanded: true)));
    expect(find.textContaining('100 FPS    18.0 мс'), findsOneWidget);
    expect(
      find.textContaining('1280×720  •  Запросов: 3  •  Рост RTT'),
      findsOneWidget,
    );
    expect(find.text('ABR: Потери пакетов 3.2%'), findsOneWidget);
    expect(find.text('Декодирование'), findsOneWidget);
    expect(find.textContaining('Opus 124 кбит/с'), findsOneWidget);
    expect(find.textContaining('Потери 3/72'), findsOneWidget);
    await t.pumpWidget(wrap(TelemetryHud(data)));
    expect(find.text('Декодирование'), findsNothing);
  });
  testWidgets('audio panel fits a phone and enforces a missing mic grant', (
    t,
  ) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(360, 640);
    addTearDown(t.view.reset);
    final app = Desktop();
    final live = Live(
      'session',
      'aa' * 32,
      {'Game': 42},
      {},
      (_) {},
      permissions: {'audio': true},
    )..listen = true;
    addTearDown(live.dispose);
    app.streams[live.id] = live;
    await t.pumpWidget(
      MaterialApp(theme: desktopTheme(true), home: AudioPanel(app, live)),
    );
    expect(find.text('Только активная сессия'), findsOneWidget);
    expect(find.byType(Slider), findsOneWidget);
    final mic = t.widget<SwitchListTile>(
      find.widgetWithText(SwitchListTile, 'Микрофон'),
    );
    expect(mic.onChanged, isNull);
    expect(t.takeException(), isNull);
  });
  test('inactive sessions only subscribe in mixer mode', () {
    final s = Live('id', 'peer', {'Game': 42}, {}, (_) {})..listen = true;
    addTearDown(s.dispose);
    expect(s.audioSettings(false, false)['listen'], isFalse);
    expect(s.audioSettings(false, true)['listen'], isTrue);
    expect(s.audioSettings(true, false)['listen'], isTrue);
    expect(s.audioProfile['frame_us'], 5000);
    expect(s.microphone, isFalse);
  });
  test('push to talk is a momentary layout control', () {
    const key = {
      'kind': 'ptt',
      'x': 0.1,
      'y': 0.2,
      'toggle': false,
      'code': '0',
      'label': 'PTT',
    };
    expect(parseLayout(jsonEncode([key])).single['kind'], 'ptt');
    expect(
      () => parseLayout(
        jsonEncode([
          {...key, 'toggle': true},
        ]),
      ),
      throwsFormatException,
    );
  });
  testWidgets('slots send one-based swap for buttons and drag', (t) async {
    final calls = <(int, int)>[];
    await t.pumpWidget(
      wrap(CouchSlots(const {1: 'A', 2: 'B'}, (a, b) => calls.add((a, b)))),
    );
    await t.tap(find.text('Поменять P1 и P2'));
    final drag = await t.startGesture(t.getCenter(find.text('B')));
    await drag.moveTo(t.getCenter(find.text('A')));
    await t.pump();
    await drag.up();
    await t.pump();
    expect(calls, [(1, 2), (2, 1)]);
  });
  testWidgets('invite filters physical screens and scopes a timed pad', (
    t,
  ) async {
    int ttl = 0;
    Map<String, bool>? permissions;
    await t.pumpWidget(
      wrap(
        InviteEditor(
          const [
            Source('Window', 123, 'Blender'),
            Source('Physical', 1, 'Private'),
          ],
          (s, n, p) async {
            expect(s.value, 123);
            ttl = n;
            permissions = p;
          },
        ),
      ),
    );
    await t.tap(find.text('Цель'));
    await t.pumpAndSettle();
    expect(find.text('Private'), findsNothing);
    await t.tap(find.text('Blender').last);
    await t.pumpAndSettle();
    for (final label in [
      'Далее',
      '15 мин',
      'Далее',
      'Геймпад',
      'Создать код',
    ]) {
      await t.tap(find.text(label));
      await t.pumpAndSettle();
    }
    expect(ttl, 900);
    expect(permissions, {'gamepad': true, ...observer});
  });
  test('grants follow the target input backend and device tier', () {
    const monitor = Source('VirtualDisplay', 2, 'Tablet');
    final access = Access('OwnDevice', {
      'mouse': true,
      'keyboard': true,
      'stylus': true,
      'gyro': true,
    });
    final tablet = access.forTarget(monitor);
    expect(tablet['stylus'], true);
    expect(tablet['mouse'], false);
    expect(tablet['keyboard'], Platform.isWindows);
    expect(tablet['gyro'], false);
    expect(
      Access('GuestById', access.flags).forTarget(monitor)['stylus'],
      false,
    );
    final seat = access.forTarget(const Source('Workspace', [0], 'Seat'));
    expect(seat['keyboard'], true);
    expect(seat['mouse'], true);
    expect(seat['stylus'], false);
  });
  testWidgets('guest matrix isolates transfer flags and guard', (t) async {
    final access = Access('GuestById');
    await t.pumpWidget(
      wrap(PermissionMatrix(access, const Source('Window', 1, 'test'))),
    );
    for (final k in ['clipboard_text', 'drag_drop', 'files']) {
      final item = find.byKey(ValueKey(k));
      await t.ensureVisible(item);
      await t.pumpAndSettle();
      await t.tap(item);
      await t.pumpAndSettle();
      if (k == 'drag_drop') expect(access.flags['files'], true);
    }
    expect(access.flags['clipboard_text'], true);
    expect(access.flags['clipboard_images'], isNot(true));
    expect(access.flags['drag_drop'], false);
    final guard = t.widget<SwitchListTile>(
      find.widgetWithText(SwitchListTile, 'Input Guard'),
    );
    expect(guard.value, true);
    expect(guard.onChanged, isNull);
  });
  testWidgets('wd-doctor shows statuses and contextual remediation', (t) async {
    await t.pumpWidget(
      wrap(
        const DoctorReport([
          'Nvenc Available("ok")',
          'GamepadBackend Missing("driver")',
          'NatType Inconclusive("unknown")',
        ]),
      ),
    );
    for (final icon in [Icons.check_circle, Icons.cancel, Icons.info]) {
      expect(find.byIcon(icon), findsOneWidget);
    }
    await t.tap(find.byTooltip('Открыть инструкцию').at(1));
    await t.pumpAndSettle();
    expect(find.textContaining('ViGEmBus'), findsOneWidget);
  });
  testWidgets('wd-doctor shows only available hardware codecs', (t) async {
    const codecs = {
      'Nvenc': 'NVENC',
      'Amf': 'AMF',
      'Qsv': 'QSV',
      'VaApi': 'VA-API',
      'MediaCodec': 'MediaCodec',
    };
    for (final active in codecs.keys) {
      await t.pumpWidget(
        wrap(
          DoctorReport([
            for (final name in codecs.keys)
              name == active
                  ? '$name Available("ok")'
                  : '$name Optional("off")',
          ]),
        ),
      );
      expect(find.text(codecs[active]!), findsOneWidget);
      expect(find.byType(ListTile), findsOneWidget);
    }
  });
  testWidgets('optional devices do not mask a failed runtime', (t) async {
    for (final works in [true, false]) {
      await t.pumpWidget(
        wrap(
          DoctorReport([
            'Software ${works ? "Available" : "Missing"}("H.264")',
            'AudioCodec Available("Opus")',
            'Amf Optional("encode=false")',
            'Qsv Missing("encode=false")',
            'Nvenc Inconclusive("unknown")',
            'MediaCodec Unsupported',
            'VirtualAudio Optional("cables")',
          ]),
        ),
      );
      for (final label in ['AMF', 'QSV', 'NVENC', 'MediaCodec']) {
        expect(find.text(label), findsNothing);
      }
      expect(find.text('Программный H.264'), findsOneWidget);
      expect(find.text('Виртуальный звук'), findsOneWidget);
      expect(find.textContaining('недоступно'), findsOneWidget);
      expect(find.byIcon(Icons.cancel), works ? findsNothing : findsOneWidget);
      expect(
        find.text(
          works ? 'Кодеки H.264 и Opus работают' : 'Не прошла проверка кодеков',
        ),
        findsOneWidget,
      );
    }
  });
  testWidgets('key replacement requires independent confirmation', (t) async {
    await t.pumpWidget(wrap(KeyReview('ab' * 32, 'cd' * 32, 'ef' * 32)));
    expect(find.textContaining('MITM'), findsOneWidget);
    expect(t.widget<FilledButton>(find.byType(FilledButton)).onPressed, isNull);
    await t.ensureVisible(find.byType(CheckboxListTile));
    await t.pumpAndSettle();
    await t.tap(find.byType(CheckboxListTile));
    await t.pump();
    expect(
      t.widget<FilledButton>(find.byType(FilledButton)).onPressed,
      isNotNull,
    );
  });
  testWidgets('landscape focus mode leaves the live texture attached', (
    t,
  ) async {
    final desktop = Desktop()..go(2);
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(780, 360);
    addTearDown(t.view.reset);
    final live = Live(
      '12' * 16,
      '23' * 32,
      {'Window': 2},
      desktop.video,
      failWithError,
    )..texture = 42;
    desktop.streams[live.id] = live;
    await t.pumpWidget(WorldDesktop(controller: desktop));
    await t.pumpAndSettle();
    expect(find.byTooltip('К подключению'), findsOneWidget);
    final initial = t.getSize(find.byType(Texture)).height;
    await t.tap(find.byTooltip('Развернуть поток'));
    await t.pumpAndSettle();
    expect(find.byTooltip('К подключению'), findsNothing);
    expect(t.getSize(find.byType(Texture)).height, greaterThan(initial));
    expect(t.widget<Texture>(find.byType(Texture)).textureId, 42);
    await t.tap(find.byTooltip('Показать управление'));
    await t.pumpAndSettle();
    await t.tap(find.byTooltip('Показать навигацию'));
    await t.pumpAndSettle();
    expect(find.byTooltip('К подключению'), findsOneWidget);
  });
  testWidgets('a scoped native texture switches to physical pixels', (t) async {
    final desktop = Desktop();
    final live = Live(
      '01' * 16,
      '02' * 32,
      {'Window': 7},
      desktop.video,
      failWithError,
      permissions: observer,
    )..texture = 1234;
    desktop.streams[live.id] = live;
    await t.pumpWidget(MaterialApp(home: Scaffold(body: Sessions(desktop))));
    await t.pumpAndSettle();
    expect(t.widget<Texture>(find.byType(Texture)).textureId, 1234);
    expect(find.byTooltip('Ввод'), findsNothing);
    expect(find.byTooltip('Лазер'), findsOneWidget);
    await t.tap(find.text('Вписать'));
    await t.pumpAndSettle();
    await t.tap(find.text('1:1'));
    await t.pumpAndSettle();
    expect(
      t.widget<Texture>(find.byType(Texture)).filterQuality,
      FilterQuality.none,
    );
    await t.pumpWidget(const SizedBox());
    await desktop.close();
  });
  testWidgets(
    'file drops require the active grant, both file flags and a receiver',
    (t) async {
      final desktop = Desktop()..go(2);
      final live =
          Live(
              '12' * 16,
              '34' * 32,
              {'Window': 2},
              desktop.video,
              failWithError,
              permissions: {'files': true, 'drag_drop': false},
            )
            ..control = true
            ..texture = 1;
      expect(acceptsDrop(live), isFalse);
      live.permissions['drag_drop'] = true;
      live.control = false;
      expect(acceptsDrop(live), isFalse);
      live.control = true;
      desktop.streams[live.id] = live;
      await t.pumpWidget(MaterialApp(home: Scaffold(body: Sessions(desktop))));
      await desktop.platformEvent(
        const MethodCall('drop', ['/home/test/export.csv']),
      );
      await t.pumpAndSettle();
      expect(find.text('/home/test/export.csv'), findsOneWidget);
      expect(find.text(desktop.name(live.peer)), findsNWidgets(2));
      await t.tap(find.text('Отмена'));
      await t.pumpAndSettle();
      expect(find.text('Кому передать файлы?'), findsNothing);
      await t.pumpWidget(const SizedBox());
      await desktop.close();
      expect(acceptsDrop(live), isFalse);
    },
  );
  test('late surface feedback stays with its own frame and encoder', () {
    final live = Live('12', '34', {'Window': 2}, {}, failWithError);
    Json packet(int n) => {
      'telemetry': {'frame': n},
      'encoder': 'enc$n',
      'texture': 1,
    };
    live.sample(packet(1));
    live.sample(packet(2));
    live.sample({
      'telemetry': {'frame': 1, 'render_us': 1320},
      'presented': 1,
    });
    live.refresh = -300000;
    live.sample(packet(3));
    expect(live.hud.value['encoder'], 'enc1');
    expect(live.hud.value['telemetry']['render_us'], 1320);
    live.sample({
      'telemetry': {'frame': 3, 'render_us': 800},
      'presented': 3,
      'latency': {'render_ms': .8},
    });
    live.refresh = -300000;
    live.sample(packet(4));
    expect(live.hud.value['latency']['render_ms'], .8);
    live.sample({
      'telemetry': {'frame': 2, 'render_us': 5000},
      'presented': 2,
    });
    live.refresh = -300000;
    live.sample(packet(5));
    expect(live.hud.value['encoder'], 'enc5');
    expect(live.hud.value['confirmed'], isFalse);
    live.dispose();
  });
  test(
    'pen content bounds match fitted, cropped, stretched and pixel views',
    () {
      const wide = Size(1920, 1080), square = Size(800, 800);
      expect(
        videoRect(wide, square, 'Fit', 2),
        const Rect.fromLTWH(0, 175, 800, 450),
      );
      expect(videoRect(wide, square, 'Stretch', 2), Offset.zero & square);
      expect(
        videoRect(wide, square, '1:1', 2),
        const Rect.fromLTWH(-80, 130, 960, 540),
      );
      final cropped = videoRect(wide, square, 'Fill', 2);
      expect(cropped.center, const Offset(400, 400));
      expect(cropped.left, lessThan(0));
      expect(cropped.height, closeTo(800, 0.001));
      expect(videoRect(square, wide, 'Fit', 1).left, closeTo(420, 0.001));
    },
  );
  test('overlay retains one pointer and clears all timers on dispose', () {
    final trail = Trail();
    for (var i = 0; i < 250; i++) {
      trail.add({
        'Mark': {'x': .5, 'y': .2, 'ttl_ms': 300},
      });
    }
    for (var i = 0; i < 5; i++) {
      trail.add({
        'Pointer': {'x': .1, 'y': .2},
      });
    }
    expect(trail.points.length, 200);
    expect(trail.points.where((pt) => pt.laser), hasLength(1));
    trail.dispose();
    expect(trail.timer, isNull);
    expect(trail.points, isEmpty);
  });
  testWidgets('active host, co-op and clipboard on small screens', (t) async {
    final d = Desktop()
      ..hosting = true
      ..pin = '12345678';
    d.incoming = [
      Connection({
        'session': {
          'id': List.filled(16, 5),
          'client': List.filled(32, 8),
          'scope': {
            'permissions': {'mouse': true, 'clipboard_text': true},
            'target': {'Window': 456},
          },
          'slot': 'P1',
        },
        'controlling': true,
        'suspended': false,
        'microphone': false,
      }),
    ];
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(360, 780);
    addTearDown(t.view.reset);
    await t.pumpWidget(WorldDesktop(controller: d));
    await t.pumpAndSettle();
    d.go(2);
    await t.pumpAndSettle();
    expect(find.text('Забрать управление'), findsOneWidget);
    expect(find.text('Остановить все сеансы'), findsOneWidget);
    expect(find.text('Отключить'), findsOneWidget);
    expect(find.text('Текст сеанса'), findsOneWidget);
    expect(find.text('P1'), findsOneWidget);
    expect(t.takeException(), isNull);
  });
  test('compact ticket is lossless and audit CSV quotes names', () {
    final ticket = Ticket('ab' * 32, 'Blender', DateTime.utc(2040));
    final compact = Uri.parse(ticket.link('ff' * 32)).pathSegments.single;
    expect(hex(base64Url.decode('$compact=')), ticket.code);
    expect(
      csv([
        {
          'index': 1,
          'digest': [1],
          'record': {
            'peer': [1],
            'session': [2],
            'event': {
              'File': {'name': 'one,two'},
            },
            'at_unix_ms': 1234,
          },
        },
      ]),
      contains('""one,two""'),
    );
  });
  test('maps USB keyboard events in release without debugName', () {
    expect(scanCode(PhysicalKeyboardKey.controlLeft), 29);
    expect(scanCode(PhysicalKeyboardKey.keyZ), 44);
    expect(scanCode(PhysicalKeyboardKey.space), 57);
  });
  test(
    'preferences round-trip preserves profile without retaining access',
    () async {
      final folder = await Directory.systemTemp.createTemp('wd-prefs-');
      addTearDown(() => folder.delete(recursive: true));
      final desktop = Desktop()
        ..folder = folder
        ..dark = false
        ..hotkey = 'T'
        ..pin = '56789012'
        ..credential = 'invite-secret';
      desktop.video['fps'] = 144;
      desktop.video['width'] = -1;
      desktop.pen['dead'] = 5.0;
      desktop.pen['gyro'] = 'mouse';
      desktop.autoAccept.add('secret-peer');
      final id = 'a' * 64;
      desktop.endpoints[id] = '100.70.40.10:7777';
      desktop.layout = parseLayout(
        '[{"kind":"stick","x":0.1,"y":0.8,"code":"0","label":"L","toggle":false}]',
      );
      await desktop.flushPreferences();
      desktop.savePreferences();
      await desktop.close();
      final saved = await File('${folder.path}/preferences.json')
          .readAsString();
      for (final secret in ['56789012', 'invite-secret', 'secret-peer']) {
        expect(saved, isNot(contains(secret)));
      }
      final fresh = Desktop()..folder = folder;
      await fresh.restorePreferences();
      expect(fresh.autoAccept, isEmpty);
      fresh.selectPeer(id);
      expect(fresh.address, '100.70.40.10:7777');
      expect(fresh.method, 'paired');
      expect(fresh.credential, isEmpty);
      fresh.selectPeer('b' * 64);
      expect(fresh.address, isEmpty);
      expect(fresh.hotkey, 'T');
      expect(fresh.dark, isFalse);
      expect(fresh.video['width'], 1280);
      expect(fresh.video['fps'], 144);
      expect(fresh.pen['dead'], .5);
      expect(fresh.pen['gyro'], 'mouse');
      expect(fresh.layout.single['kind'], 'stick');
      await fresh.close();
    },
  );
  test('invalid layout cannot escape the viewport', () {
    expect(
      () => parseLayout('[{"kind":"stick","x":2}]'),
      throwsFormatException,
    );
  });
}

void failWithError(Object error) => fail(error.toString());
