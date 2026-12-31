import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'layout.dart';
import 'permissions.dart';
import 'pairing.dart';

/// Only display and input preferences belong on disk. A restored profile
/// never authorizes a remote peer, opens a listener or enables control.
class Preferences {
  Preferences(
    this.dark,
    this.hotkey,
    this.video,
    this.pen,
    this.layout, [
    this.endpoints = const {},
    this.mac = const {},
    this.profiles = const {},
    this.activeProfile = defaultProfile,
    this.controlsEnabled = true,
    this.fit = 'Fit',
  ]);
  final Map<String, String> endpoints;
  final Map<String, String> mac;
  final bool dark;
  final String hotkey;
  final Json video, pen;
  final List<Json> layout;
  final Map<String, List<Json>> profiles;
  final String activeProfile, fit;
  final bool controlsEnabled;

  static File _file(Directory dir) => File('${dir.path}/preferences.json');
  static const _limit = 2 * 1024 * 1024;
  static Future<Preferences?> read(Directory dir) async {
    final file = _file(dir);
    if (!await file.exists()) return null;
    if (await file.length() > _limit)
      throw const FormatException('Слишком большой файл настроек');
    final raw = jsonDecode(await file.readAsString());
    if (raw is! Json || raw['version'] != 1) return null;
    final key = raw['hotkey'];
    return Preferences(
      raw['dark'] != false,
      const ['W', 'S', 'T', 'M', 'G'].contains(key) ? key : 'W',
      _video(raw['video'] is Json ? raw['video'] : {}),
      _pen(raw['pen'] is Json ? raw['pen'] : {}),
      parseLayout(jsonEncode(raw['layout'] ?? [])),
      {
        if (raw['endpoints'] is Json)
          for (final entry in (raw['endpoints'] as Json).entries)
            if (RegExp(r'^[0-9a-f]{64}$').hasMatch(entry.key) &&
                entry.value is String &&
                entry.value.length <= 64)
              entry.key: entry.value as String,
      },
      {
        if (raw['mac'] is Json)
          for (final entry in (raw['mac'] as Json).entries)
            if (RegExp(r'^[0-9a-f]{64}$').hasMatch(entry.key) &&
                entry.value is String &&
                normalizeMac(entry.value) != null)
              entry.key: normalizeMac(entry.value)!,
      },
      readProfiles(raw['profiles']),
      raw['activeProfile'] is String &&
              raw['activeProfile'].length <= 32 &&
              raw['activeProfile'].trim().isNotEmpty
          ? raw['activeProfile']
          : defaultProfile,
      raw['controlsEnabled'] != false,
      const ['Fit', 'Fill', 'Stretch', '1:1'].contains(raw['fit'])
          ? raw['fit']
          : 'Fit',
    );
  }

  static Json _video(Json v) => {
    for (final k in ['width', 'height'])
      if (v[k] is int && v[k] >= 64 && v[k] <= 8192 && v[k].isEven) k: v[k],
    if (v['fps'] is int && const [30, 60, 90, 120, 144, 240].contains(v['fps']))
      'fps': v['fps'],
    if (v['max_kbps'] is int && v['max_kbps'] >= 128 && v['max_kbps'] <= 500000)
      'max_kbps': v['max_kbps'],
    if (v['grace'] is int) 'grace': v['grace'].clamp(0, 300),
    for (final k in ['adaptive', 'software_fallback'])
      if (v[k] is bool) k: v[k],
    if (const ['H264', 'Hevc', 'Av1'].contains(v['codec'])) 'codec': v['codec'],
    if (const ['420', '444'].contains(v['chroma'])) 'chroma': v['chroma'],
    if (const [
      'nvenc',
      'amf',
      'qsv',
      'vaapi',
      'software',
    ].contains(v['backend']))
      'backend': v['backend'],
  };

  static Json _pen(Json p) => {
    for (final k in ['enabled', 'palm', 'invertX', 'invertY'])
      if (p[k] is bool) k: p[k],
    for (final k in ['x', 'y'])
      if (p[k] is num) k: p[k].clamp(.1, 5.0).toDouble(),
    if (p['curve'] is num) 'curve': p['curve'].clamp(.3, 3.0).toDouble(),
    if (p['dead'] is num) 'dead': p['dead'].clamp(0.0, .5).toDouble(),
    if (p['dpi'] is int) 'dpi': p['dpi'].clamp(72, 960),
    if (const ['barrel', 'eraser'].contains(p['button'])) 'button': p['button'],
    if (const ['off', 'pad', 'mouse'].contains(p['gyro'])) 'gyro': p['gyro'],
    if (const ['always', 'aim', 'switch'].contains(p['activation']))
      'activation': p['activation'],
  };

  Future<void> write(Directory dir) async {
    final target = _file(dir);
    final data = utf8.encode(
      jsonEncode({
        'version': 1,
        'dark': dark,
        'hotkey': hotkey,
        'video': _video(video),
        'pen': _pen(pen),
        'layout': layout,
        'profiles': profiles,
        'activeProfile': activeProfile,
        'controlsEnabled': controlsEnabled,
        'fit': fit,
        'endpoints': endpoints,
        'mac': mac,
      }),
    );
    if (data.length > _limit)
      throw const FormatException('Слишком большая раскладка');
    final temp = File('${target.path}.${Random.secure().nextInt(1 << 32)}.tmp');
    await temp.create(exclusive: true);
    try {
      await temp.writeAsBytes(data, flush: true);
      await temp.rename(target.path);
    } finally {
      if (await temp.exists()) await temp.delete();
    }
  }
}
