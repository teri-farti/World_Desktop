import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:bloc/bloc.dart';
import 'package:flutter/services.dart';

import '../ffi/engine.dart';
import '../ffi/generated/api.dart' as api;
import '../../features/session/session.dart';
import 'permissions.dart';
import 'pairing.dart';
import 'station_bridge.dart';
import 'preferences.dart';
import 'startup.dart';
import 'layout.dart';

class Seat {
  Seat(this.display, this.id, this.name, {this.number, this.application});
  final int? number;
  final Source? application;
  final BigInt display;
  final String? id;
  final String name;
  Source get source =>
      application ??
      (id == null
          ? Source('VirtualDisplay', display.toInt(), name)
          : Source('Workspace', unhex(id!), name));
}

class Ticket {
  Ticket(this.code, this.source, this.expires);
  final String code, source;
  final DateTime expires;
  String get compact => base64Url.encode(unhex(code)).replaceAll('=', '');
  String link(String host) => Uri(
    scheme: 'wd',
    host: 'invite',
    path: '/$compact',
    queryParameters: {'host': host},
  ).toString();
}

class Desktop extends Cubit<int> {
  Desktop() : super(0);
  Directory? folder;
  Json? identity;
  String get id => identity?['id'] ?? '';
  String? failure;
  int page = 0, _active = 0;
  bool mixer = false;
  int get active => _active;
  set active(int i) {
    _active = i;
    for (final (index, s) in streams.values.indexed) {
      if (index != i) {
        s.pressed = false;
        s.microphone = false;
      }
    }
    syncAudio();
  }

  Future<void> _sound = Future.value();
  Future<void> syncAudio() {
    // Serialize control edges from multiple pointers and rapid tab changes.
    return _sound = _sound.then(
      (_) => run(() async {
        final all = streams.values.toList();
        if (all.isEmpty) return;
        if (Platform.isAndroid) {
          await native.invokeMethod('audio', {
            'listen': all.indexed.any(
              (e) => e.$2.listen && (mixer || e.$1 == active),
            ),
            'mic': all.any((s) => s.microphone),
          });
        }
        for (final (i, s) in all.indexed) {
          if (s.closed) continue;
          await run(
            () => api.audioConfig(
              sessionId: s.id,
              profile: jsonEncode(s.audioSettings(i == active, mixer)),
            ),
          );
        }
      }),
    );
  }

  Future<void> talk(Live s, bool pressed) async {
    if (s.closed || !s.microphone || s.audioProfile['ptt'] != true) return;
    s.pressed = pressed;
    await syncAudio();
  }

  Future<void> policy(Connection c, {bool? mic, bool? audio, bool? local}) =>
      run(
        () => api.audioConfig(
          sessionId: c.id,
          profile: jsonEncode({
            'host': {
              'mic_blocked': mic ?? c.micBlocked,
              'audio_blocked': audio ?? c.audioBlocked,
              'local_mute': local ?? c.localMute,
            },
          }),
        ),
      );
  bool _theater = false;
  bool get theater => _theater;
  set theater(bool value) {
    if (_theater == value) return;
    _theater = value;
    if (Platform.isAndroid)
      unawaited(run(() => native.invokeMethod<void>('fullscreen', value)));
  }

  bool dark = true, hosting = false, busy = false, pip = false;
  bool get connected => identity != null && failure == null;
  String pin = '', address = '127.0.0.1:7777', transport = 'tcp';
  String remote = '', method = 'pin', credential = '', certificate = '';
  final endpoints = <String, String>{};

  void selectPeer(String id) {
    remote = id;
    method = 'paired';
    credential = '';
    transport = 'tcp';
    address = endpoints[id] ?? '';
  }

  Json video = {
    'width': 1280,
    'height': 720,
    'fps': 60,
    'codec': 'H264',
    'max_kbps': 6000,
    'adaptive': true,
    'backend': 'nvenc',
    'software_fallback': true,
    'chroma': '420',
    'grace': 15,
  };
  Json pen = {
    'enabled': false,
    'palm': true,
    'curve': 1.0,
    'button': 'barrel',
    'gyro': 'off',
    'activation': 'always',
    'x': 1.0,
    'y': 1.0,
    'dead': 0.02,
    'invertX': false,
    'invertY': false,
    'dpi': 160,
  };
  List<Json> layout = [];
  final profiles = <String, List<Json>>{};
  String activeProfile = defaultProfile, fit = 'Fit';
  bool controlsEnabled = true;
  void switchProfile(String name, {bool copy = false}) {
    name = name.trim();
    if (name.isEmpty || name.length > 32)
      throw const FormatException('Укажите имя до 32 символов');
    if (copy && (name == activeProfile || profiles.containsKey(name)))
      throw const FormatException('Имя уже занято');
    if (name != activeProfile) {
      if (!profiles.containsKey(name) && profiles.length >= 15)
        throw const FormatException('До 16 профилей');
      profiles[activeProfile] = layout;
      layout =
          profiles.remove(name) ??
          (copy ? parseLayout(jsonEncode(layout)) : []);
      activeProfile = name;
    }
    controlsEnabled = true;
    savePreferences();
    update();
  }

  List<Json> contacts = [];
  List<Source> targets = [];
  List<List<dynamic>> outputs = [];
  final seats = <Seat>[];
  final tickets = <Ticket>[];
  final policies = <String, Map<String, bool>>{};
  final mac = <String, String>{};
  int get availablePort => availablePortAfter(null);
  int availablePortAfter(int? occupied) => nextPort([
    if (occupied != null) ':$occupied',
    for (final peer in saved) peer['access']['address'] as String,
    for (final listener in listeners.values)
      if (listener['address'] is String) listener['address'] as String,
  ]);
  Future<void> openPeer(String id) async {
    if (busy) return;
    selectPeer(id);
    final activeIndex = streams.values.toList().indexWhere((s) => s.peer == id);
    if (activeIndex >= 0) {
      active = activeIndex;
      go(2);
      return;
    }
    go(0);
    if (address.isEmpty) {
      notify(
        'Укажите адрес ПК в форме подключения или добавьте его через мастер.',
      );
    } else if (connected) {
      await connect();
    }
  }

  Future<void> saveOwner({
    required String id,
    required Source source,
    required Map<String, bool> flags,
    required String address,
    required bool automatic,
    String? wakeTarget,
  }) async {
    final target = wakeTarget?.trim() ?? '';
    if (target.isNotEmpty && normalizeMac(target) == null) {
      throw const FormatException(
        'Проверьте MAC-адрес. Пример — 02-11-22-33-44-55.',
      );
    }
    final rights = {...flags, 'wake': target.isNotEmpty};
    await api.saveAccess(
      deviceId: id,
      scope: source.scope(rights),
      address: address,
      autoControl:
          Platform.isWindows &&
          automatic &&
          (flags['mouse'] == true || flags['keyboard'] == true),
      wakeTarget: normalizeMac(target),
    );
    autoAccept.remove(id);
    reopen.removeWhere((_, v) => v.peer == id);
    policies[id] = rights;
    await reloadContacts();
    await startSaved(id);
  }

  final sleeping = <String>{};
  final autoAccept = <String>{};
  final reopen = <String, ({String peer, String address, String link})>{};
  final listeners = <String, Json>{};
  final bridges = <int, StationBridge>{};
  final stationLinks =
      <String, ({int number, Future<void> Function() release})>{};

  Future<void> _releaseStations() async {
    final activeBridges = bridges.values.toList();
    bridges.clear();
    await Future.wait(activeBridges.map((b) => b.close()));
    final links = stationLinks.values.toList();
    stationLinks.clear();
    await Future.wait(links.map((link) => run(link.release)));
  }

  List<Connection> incoming = [];
  final streams = <String, Live>{};
  final _anchors = <String, Json>{};
  final annotations = <String, Trail>{};
  List<String>? report;
  String hotkey = 'W';
  String? pinTarget;
  bool launchOnLogin = false;
  bool changingStartup = false;

  Future<void> changeStartup(bool value) async {
    changingStartup = true;
    update();
    try {
      launchOnLogin = await startup(value);
      if (launchOnLogin != value) throw 'Не удалось изменить автозапуск';
    } finally {
      changingStartup = false;
      update();
    }
  }

  Iterable<Json> get saved =>
      contacts.where((c) => c['tier'] == 'OwnDevice' && c['access'] != null);

  final _retry = <String, Timer>{};

  Future<void> startSaved(String id, {int attempt = 0}) async {
    _retry.remove(id)?.cancel();
    if (!hosting || isClosed) return;
    late final Json info;
    try {
      info = jsonDecode(
        await api.listenSaved(deviceId: id, video: jsonEncode(video)),
      );
    } catch (e) {
      // The VPN interface can come up after login. Rebind the saved address
      // only, without widening the listener to other network interfaces.
      final reason = e.toString();
      final waiting =
          reason.contains('AddrNotAvailable') || reason.contains('10049');
      final rebinding =
          reason.contains('AddrInUse') || reason.contains('10048');
      if (!hosting || isClosed) return;
      if ((waiting && attempt < 30) || (rebinding && attempt < 2)) {
        if (attempt == 0 && waiting)
          notify('Ждём сетевой адрес ПК. Проверьте подключение Tailscale.');
        _retry[id] = Timer(Duration(seconds: waiting ? 4 : 1), () {
          if (saved.any((p) => p['device_id'] == id)) {
            run(() => startSaved(id, attempt: attempt + 1));
          }
        });
        return;
      }
      rethrow;
    }
    if (!hosting || isClosed) return;
    info['saved'] = id;
    listeners[info['listener']] = info;
    update();
  }

  Future<void> revokeSaved(String id) async {
    _retry.remove(id)?.cancel();
    await api.saveAccess(
      deviceId: id,
      address: '',
      scope: null,
      autoControl: false,
    );
    policies.remove(id);
    await reloadContacts();
  }

  StreamSubscription<String>? events;
  final messages = StreamController<String>.broadcast();
  final reviews = StreamController<Json>.broadcast();
  final drops = StreamController<List<String>>.broadcast();
  final transfers = StreamController<int>.broadcast();
  final rng = Random.secure();
  Timer? _save;
  Future<void> _writing = Future.value();

  Future<void> restorePreferences() async {
    final path = folder;
    if (path == null) return;
    final prefs = await Preferences.read(path);
    if (isClosed) return;
    if (prefs == null) {
      if (!await File('${path.path}/preferences.json').exists()) {
        await flushPreferences();
      }
      return;
    }
    dark = prefs.dark;
    hotkey = prefs.hotkey;
    video.addAll(prefs.video);
    pen.addAll(prefs.pen);
    layout = prefs.layout;
    activeProfile = prefs.activeProfile;
    profiles
      ..clear()
      ..addAll(prefs.profiles)
      ..remove(activeProfile);
    fit = prefs.fit;
    controlsEnabled = prefs.controlsEnabled;
    endpoints
      ..clear()
      ..addAll(prefs.endpoints);
    mac
      ..clear()
      ..addAll(prefs.mac);
    update();
  }

  void savePreferences() {
    if (folder == null || isClosed) return;
    _save?.cancel();
    _save = Timer(const Duration(milliseconds: 350), flushPreferences);
  }

  Future<void> flushPreferences() {
    _save?.cancel();
    _save = null;
    final path = folder;
    if (path == null) return Future.value();
    final prefs = Preferences(
      dark,
      hotkey,
      video,
      pen,
      layout,
      Map.of(endpoints),
      Map.of(mac),
      Map.of(profiles),
      activeProfile,
      controlsEnabled,
      fit,
    );
    return _writing = _writing.then((_) => run(() => prefs.write(path)));
  }

  void update() {
    if (!isClosed) emit(state + 1);
  }

  void go(int i) {
    if (i != 2) theater = false;
    page = i;
    update();
  }

  void notify(Object text) {
    if (!isClosed) messages.add(text.toString());
  }

  Future<void> run(Future<void> Function() task) async {
    try {
      await task();
    } catch (e) {
      notify(e);
    }
  }

  Future<void> boot() async {
    try {
      folder = await initialize();
      if (isClosed) return;
      await run(restorePreferences);
      if (isClosed) return;
      identity = jsonDecode(await api.device());
      await run(reloadContacts);
      native.setMethodCallHandler(platformEvent);
      events = api.events().listen(
        (line) => run(() => handle(jsonDecode(line))),
        onError: notify,
      );
      if (!Platform.isAndroid) {
        if (Platform.isWindows) unawaited(run(portableExtras));
        await run(refresh);
        await run(() => setHotkey(hotkey));
        await run(() async {
          launchOnLogin = await startup();
        });
        if (!isClosed && saved.isNotEmpty && !hosting) await run(host);
      }
    } catch (e) {
      failure = e.toString();
    }
    update();
  }

  Future<void> portableExtras() async {
    final path = File(Platform.resolvedExecutable).parent.path;
    if (await File('$path/components.ps1').exists() ||
        !await File('$path/download.ps1').exists() ||
        (await File('$path/extras/ready-v2').exists() &&
            await File('$path/extras/platform-tools/adb.exe').exists()))
      return;
    final shell = Platform.environment['SystemRoot'];
    if (shell == null) return;
    final result = await Process.run(
      '$shell/System32/WindowsPowerShell/v1.0/powershell.exe',
      [
        '-NoProfile',
        '-NonInteractive',
        '-ExecutionPolicy',
        'RemoteSigned',
        '-File',
        '$path/download.ps1',
      ],
    );
    if (result.exitCode != 0)
      notify(
        'Не все дополнительные пакеты загружены. Проверьте сеть и запустите download.ps1 из папки приложения.',
      );
  }

  Future<void> reloadContacts() async {
    contacts = (jsonDecode(await api.accounts()) as List).cast<Json>();
    update();
  }

  Future<void> refresh() async {
    Json raw = {};
    try {
      raw = jsonDecode(await api.displayTargets());
    } catch (e) {
      if (!Platform.isLinux) rethrow;
    }
    if (Platform.isLinux)
      raw['windows'] = await native.invokeListMethod<dynamic>('windows') ?? [];
    outputs = (raw['outputs'] as List? ?? raw['monitors'] as List? ?? [])
        .cast<List<dynamic>>();
    targets = [
      for (final pair in raw['monitors'] ?? [])
        Source('Physical', pair[0], 'Экран • ${pair[1]}'),
      for (final pair in raw['windows'] ?? [])
        if (pair[1] != '') Source('Window', pair[0], pair[1]),
    ];
    update();
  }

  List<Source> get sources => [
    for (final s in seats)
      if (s.application == null || s.source.kind == 'Game') s.source,
    ...targets,
  ];
  String label(Json t) =>
      sources.where((s) => s.key == jsonEncode(t)).firstOrNull?.name ??
      '${t.keys.first} • ${t.values.first is List ? shortId(hex(t.values.first)) : t.values.first}';
  String name(String id) =>
      contacts.where((c) => c['device_id'] == id).firstOrNull?['account'] ??
      shortId(id);
  Future<void> setHotkey(String key) async {
    await native.invokeMethod('hotkey', key);
    if (hotkey != key) {
      hotkey = key;
      savePreferences();
    }
    update();
  }

  Future<dynamic> platformEvent(MethodCall c) async {
    switch (c.method) {
      case 'gamepad':
        final data = c.arguments as Map;
        final live = streams[data['id']];
        if (live == null ||
            !live.control ||
            live.permissions['gamepad'] != true ||
            live.slot == null ||
            live.slot != data['slot'])
          return;
        await live.input({
          'Pad': [
            live.slot,
            {
              'buttons': data['buttons'],
              'axes': data['axes'],
              'motion': [0, 0, 0],
            },
          ],
        });
      case 'releasePtt':
        for (final live in streams.values) {
          live.pressed = false;
        }
        await syncAudio();
      case 'pipMode':
        pip = c.arguments == true;
        update();
      case 'swap':
        await run(() => api.swapGamepadSlots(slotA: 1, slotB: 2));
      case 'killAll':
        await run(stop);
      case 'kill':
        final id = c.arguments as String;
        final found = incoming.where((item) => item.id == id).firstOrNull;
        if (found != null) {
          autoAccept.remove(found.peer);
          reopen.removeWhere((_, v) => v.peer == found.peer);
        }
        await run(() => api.disconnect(sessionId: id));
      case 'muteAudio':
      case 'muteMic':
        final connection = incoming
            .where((x) => x.id == c.arguments)
            .firstOrNull;
        if (connection != null) {
          if (c.method == 'muteMic') {
            await policy(connection, mic: !connection.micBlocked);
          } else {
            await policy(connection, audio: !connection.audioBlocked);
          }
        }
      case 'pause':
        await run(
          () => api.grantControl(sessionId: c.arguments, enabled: false),
        );
      case 'restore':
        await run(api.restoreWindow);
      case 'drop':
        if (page == 2 && !pip) drops.add((c.arguments as List).cast<String>());
      case 'transfer':
        transfers.add(c.arguments as int);
      case 'idr':
        streams[c.arguments]?.requestIdr();
    }
  }

  Future<void> indicators() async {
    if (Platform.isAndroid) return;
    await native.invokeMethod('indicators', [
      for (final c in incoming)
        {
          'id': c.id,
          'title':
              '${c.slot == null ? '' : '${c.slot}  •  '}${name(c.peer)}  •  ${label(c.target)}',
          'swap':
              c.slot == 'P1' &&
              incoming.any((p) => p.slot == 'P2' && !p.paused) &&
              !c.paused,
          'mic': c.mic,
          'listening': c.listening,
          'micBlocked': c.micBlocked,
          'audioBlocked': c.audioBlocked,
          'control': c.control,
          'paused': c.paused,
          'window': c.target['Window'] ?? c.target['Game'] ?? 0,
          'monitor': c.target['Physical'] ?? 0,
          ...?_anchors[c.id],
        },
    ]);
  }

  Future<void> handle(Json e) async {
    if (isClosed) return;
    if (e['wake_sent'] != null) {
      notify(
        e['wake_sent'] == true
            ? 'Второй ПК отправил сигнал. Дождитесь запуска и подключитесь к основному ПК.'
            : 'Пробуждение отклонено. Проверьте права или повторите через 10 секунд.',
      );
      return;
    }
    final String? sid = e['session'];
    if (e.containsKey('key')) {
      reviews.add(e);
      return;
    }
    if (e['accepted'] != null) {
      listeners.remove(e['accepted']);

      update();
    }
    if (e['listener_done'] != null) {
      final key = e['listener_done'];
      listeners.remove(key);
      final station = stationLinks.remove(key);
      if (station != null) await run(station.release);

      final next = reopen.remove(key);
      update();
      if (next != null && hosting && autoAccept.contains(next.peer)) {
        await Future<void>.delayed(const Duration(seconds: 1));
        if (hosting && autoAccept.contains(next.peer))
          await listen(next.peer, next.address, next.link);
      }
      return;
    }
    if (e['error'] != null) {
      if (!reopen.containsKey(e['listener']) ||
          !e['error'].toString().contains('Elapsed'))
        notify(e['error']);
    }
    if (e['connections'] != null) {
      incoming = [for (final row in e['connections']) Connection(row)];
      _anchors.removeWhere((k, _) => !incoming.any((c) => c.id == k));
      for (final k in annotations.keys.toList()) {
        if (!incoming.any((c) => c.id == k)) annotations.remove(k)?.dispose();
      }
      for (final c in incoming) {
        annotations.putIfAbsent(c.id, Trail.new);
      }
      update();
      await indicators();
      return;
    }
    if (sid != null && e['overlay_anchor'] is Json) {
      if (incoming.any((c) => c.id == sid)) {
        _anchors[sid] = e['overlay_anchor'];
        await indicators();
      }
      return;
    }
    if (e['overlay'] != null) {
      if (e['overlay'] == 'RequestControl') {
        notify(
          'Запрос управления • ${name(incoming.where((c) => c.id == sid).firstOrNull?.peer ?? '')}',
        );
      } else {
        annotations[sid]?.add(e['overlay']);
        await native.invokeMethod('mark', {'id': sid, ...e['overlay']});
      }
      return;
    }
    if (e['disconnected'] != null) {
      streams.remove(e['disconnected'])?.dispose();
      active = 0;
      if (streams.isEmpty) theater = false;
      update();
      return;
    }
    if (sid == null) return;
    if (e['ready'] != null) {
      final live = Live(
        sid,
        e['remote'],
        e['target'],
        e['ready'],
        notify,
        permissions: e['permissions'] ?? {},
      );
      streams[sid] = live;
      live.listen = live.permissions['audio'] == true;
      _active = streams.length - 1;
      if (Platform.isAndroid) theater = true;
      go(2);
      try {
        await live.start();
        if (!live.closed) active = streams.values.toList().indexOf(live);
      } catch (err) {
        await api.disconnect(sessionId: sid);
        rethrow;
      }
    } else if (e['audio_metrics'] is Json) {
      streams[sid]?.audioMetrics = e['audio_metrics'];
    } else if (e['audio_error'] != null) {
      notify('Аудио • ${e['audio_error']}');
    } else if (e['sound'] is Json) {
      final live = streams[sid];
      if (live != null) {
        live.listening = e['sound']['listen'] == true;
        live.transmitting = e['sound']['mic'] == true;
        if (!live.listening) live.audioMetrics = null;
        update();
      }
    } else if (e['telemetry'] != null) {
      final live = streams[sid];
      try {
        await live?.frame(e);
      } catch (err) {
        if (live?.closed == false) {
          await api.disconnect(sessionId: sid);
          rethrow;
        }
      }
    } else if (e['denied'] != null) {
      notify('Отклонено • ${e['denied']}');
    }
  }

  Future<void> diagnose([String? stun]) async {
    report = null;
    update();
    report = await api.runDiagnostics(stun: stun);
    update();
  }

  Future<void> host() async {
    pin = List.generate(8, (_) => rng.nextInt(10)).join();
    await api.startHost(auditPath: '${folder!.path}/sessions.wda', pin: pin);
    hosting = true;
    update();
    for (final c in saved.toList()) {
      await run(() => startSaved(c['device_id']));
    }
    await refresh();
  }

  void _cancelRetries() {
    for (final timer in _retry.values) {
      timer.cancel();
    }
    _retry.clear();
  }

  Future<void> stop() async {
    _cancelRetries();
    // Disable automatic reopening before native workers signal listener_done.
    hosting = false;
    reopen.clear();
    autoAccept.clear();
    await api.stopAll();
    await _releaseStations();
    pin = '';
    listeners.clear();
    pinTarget = null;
    tickets.clear();
    policies.clear();
    update();
  }

  Future<void> connect({bool rememberAddress = true}) async {
    if (busy) return;
    busy = true;
    update();
    try {
      if (Platform.isAndroid) {
        if (transport == 'bluetooth-pan' &&
            await native.invokeMethod<bool>('bluetoothPermission') != true) {
          throw 'Разрешите доступ к устройствам Bluetooth или выберите TCP по Wi-Fi.';
        }
        if (await native.invokeMethod<bool>('notificationPermission') != true) {
          notify('Уведомления отключены. Завершайте сеанс в приложении.');
        }
      }
      var secret = credential.trim();
      if (method == 'invite' && secret.length == 43)
        secret = hex(base64Url.decode('$secret='));
      final endpoint = address.trim();
      final peer = remote.trim();
      final remember =
          rememberAddress && method == 'paired' && transport == 'tcp';
      if (endpoint.isEmpty || endpoint.startsWith('0.0.0.0:')) {
        throw 'Введите IP компьютера и порт. Для доступа через Tailscale используйте адрес ПК 100.x.x.x:7777.';
      }
      try {
        await api.connect(
          address: endpoint,
          certificate: transport == 'quic' ? certificate.trim() : null,
          expectedHost: peer,
          method: method,
          credential: method == 'paired' ? '' : secret,
        );
      } catch (e) {
        if (e.toString().toLowerCase().contains('refused') ||
            e.toString().contains('10061')) {
          throw 'Соединение с $endpoint отклонено. Проверьте адрес ПК, порт и приём на хосте. 127.0.0.1 на телефоне подходит только для USB.';
        }
        rethrow;
      }
      if (remember && endpoints[peer] != endpoint) {
        endpoints[peer] = endpoint;
        savePreferences();
      }
      credential = '';
    } finally {
      busy = false;
      update();
    }
  }

  Future<void> listen(String expected, String bind, String link) async {
    final key = expected.trim().toLowerCase();
    final Json info = jsonDecode(
      await api.listenOnce(
        address: bind,
        transport: link,
        expectedDevice: key,
        video: jsonEncode(video),
      ),
    );
    if (!hosting) return;

    listeners[info['listener']] = info;
    if (autoAccept.contains(key) && link != 'quic') {
      reopen[info['listener']] = (
        peer: key,
        address: info['address'],
        link: link,
      );
    }
    update();
  }

  @override
  Future<void> close() async {
    _cancelRetries();
    native.setMethodCallHandler(null);
    await events?.cancel();
    if (_save != null) await flushPreferences();
    await _writing;
    for (final live in streams.values) {
      live.dispose();
    }
    for (final t in annotations.values) {
      t.dispose();
    }
    if (identity != null) await api.stopAll();
    await _releaseStations();
    for (final seat in seats) {
      if (seat.display != BigInt.zero)
        await run(() => api.destroyDisplay(id: seat.display));
    }
    await messages.close();
    await reviews.close();
    await transfers.close();
    await drops.close();
    return super.close();
  }
}
