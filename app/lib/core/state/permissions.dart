import 'dart:convert';
import 'dart:io';

typedef Json = Map<String, dynamic>;

String hex(List bytes) =>
    bytes.map((v) => (v as int).toRadixString(16).padLeft(2, '0')).join();
List<int> unhex(String key) {
  if (!RegExp(r'^(?:[0-9a-fA-F]{2})+$').hasMatch(key))
    throw const FormatException('Нужен hex-код');
  return [
    for (int i = 0; i < key.length; i += 2)
      int.parse(key.substring(i, i + 2), radix: 16),
  ];
}

String deviceCard(String id, String key) => Uri(
  scheme: 'wd',
  host: 'device',
  queryParameters: {'id': id, 'key': key},
).toString();

({String id, String? key}) readDevice(String input) {
  final uri = Uri.tryParse(input.trim());
  final card = uri != null && uri.scheme == 'wd' && uri.host == 'device';
  final id = (card ? uri.queryParameters['id'] ?? '' : input.trim())
      .toLowerCase();
  final key = card ? uri.queryParameters['key'] ?? '' : null;
  final valid = RegExp(r'^[a-fA-F0-9]{64}$');
  if (!valid.hasMatch(id) || key != null && !valid.hasMatch(key)) {
    throw const FormatException('Проверьте Device ID или карточку устройства');
  }
  return (id: id, key: key);
}

String shortId(String id) => id.length <= 14
    ? id
    : '${id.substring(0, 7)}…${id.substring(id.length - 5)}';
const groups = {
  'OwnDevice': 'Мои устройства',
  'CloseFriend': 'Близкие друзья',
  'Friend': 'Друзья',
};
const inputFlags = ['keyboard', 'mouse', 'stylus', 'gyro', 'gamepad'];
const observer = {'pointer': true, 'annotate': true, 'request_control': true};
const rights = {
  'Ввод': {
    'keyboard': 'Клавиатура',
    'mouse': 'Мышь',
    'gamepad': 'Геймпад',
    'stylus': 'Стилус',
    'gyro': 'Гироскоп',
  },
  'Наблюдение': {
    'pointer': 'Лазерная указка',
    'annotate': 'Пометки',
    'request_control': 'Запросить управление',
  },
  'Обмен': {
    'clipboard_text': 'Текст',
    'clipboard_images': 'Картинки',
    'files': 'Файлы',
    'drag_drop': 'Drag-and-Drop файлов',
  },
  'Сеанс': {
    'audio': 'Слушать звук выбранной цели',
    'microphone': 'Передавать микрофон клиента',
    'wake': 'Wake-on-LAN',
    'launch_app': 'Запуск приложений',
    'transfer_window': 'Перенос окон',
  },
};

class Source {
  const Source(this.kind, this.value, this.name);
  final String kind, name;
  final Object value;
  Json get wire => {kind: value};
  String get key => jsonEncode(wire);
  String scope(Map<String, bool> permissions) =>
      jsonEncode({'target': wire, 'permissions': permissions});
  bool get guest => kind != 'Physical';
  bool get seat => kind == 'Workspace';
  bool get pad => !seat;
  bool get virtual => kind == 'VirtualDisplay';
  bool get desktopInput =>
      seat || (Platform.isWindows && (kind == 'Window' || kind == 'Game'));
}

class Access {
  Access(this.tier, [Map<String, bool> initial = observer])
    : flags = {...initial};
  final String tier;
  final Map<String, bool> flags;
  bool get restricted => tier == 'Friend' || tier == 'GuestById';
  bool tablet(Source s) => s.virtual && tier == 'OwnDevice';
  bool desktop(Source s) =>
      s.desktopInput ||
      (Platform.isWindows &&
          tier == 'OwnDevice' &&
          (s.kind == 'Physical' || (s.virtual && flags['stylus'] != true)));
  bool supports(Source s, String key) => switch (key) {
    'keyboard' =>
      desktop(s) ||
          (Platform.isWindows && tablet(s) && flags['stylus'] == true),
    'mouse' => desktop(s),
    'stylus' => tablet(s),
    'gyro' =>
      flags['mouse'] == true && desktop(s) || flags['gamepad'] == true && s.pad,
    'gamepad' => s.pad,
    'launch_app' => s.seat,
    'transfer_window' => s.virtual && tier != 'GuestById',
    'wake' => !restricted && s.kind != 'Physical',
    _ => true,
  };
  void toggle(String k, bool on) {
    flags[k] = on;
    if (k == 'drag_drop' && on) flags['files'] = true;
    if (k == 'files' && !on) flags['drag_drop'] = false;
  }

  Map<String, bool> forTarget(Source s) => {
    ...flags,
    if (restricted) ...{'bypass_input_guard': false, 'wake': false},
    for (final key in flags.keys)
      if (!supports(s, key)) key: false,
    if (flags['files'] != true) 'drag_drop': false,
  };
}

class Connection {
  Connection(Json row)
    : id = hex(row['session']['id']),
      peer = hex(row['session']['client']),
      target = row['session']['scope']['target'],
      permissions = row['session']['scope']['permissions'],
      slot = row['session']['slot'],
      control = row['controlling'],
      paused = row['suspended'],
      mic = row['microphone'] == true,
      listening = row['listening'] == true,
      audioBlocked = row['audio_blocked'] == true,
      micBlocked = row['mic_blocked'] == true,
      localMute = row['local_mute'] == true;
  final String id, peer;
  final String? slot;
  final bool control,
      paused,
      mic,
      listening,
      audioBlocked,
      micBlocked,
      localMute;
  final Json target, permissions;
  bool get canControl => [
    ...inputFlags,
    'files',
    'clipboard_text',
    'clipboard_images',
  ].any((f) => permissions[f] == true);
}
