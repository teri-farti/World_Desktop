import 'dart:convert';

import 'permissions.dart';

const types = {
  'ptt': 'Микрофон • удерживать',
  'stick': 'Стик',
  'dpad': 'D-Pad',
  'pad': 'Геймпад',
  'key': 'Клавиша',
  'mouse': 'Мышь',
  'wheel': 'Прокрутка',
  'trigger': 'Курок',
  'touch': 'Тачпад',
  'macro': 'Макрос',
};
List<Json> parseLayout(String source) {
  final raw = jsonDecode(source);
  if (raw is! List || raw.length > 160)
    throw const FormatException('До 160 элементов');
  for (final b in raw) {
    if (b is! Json ||
        b.keys.any(
          (key) => !const {
            'kind',
            'x',
            'y',
            'code',
            'label',
            'toggle',
            'shape',
            'size',
          }.contains(key),
        ) ||
        !types.containsKey(b['kind']) ||
        (b.containsKey('shape') && !shapes.containsKey(b['shape'])) ||
        (b.containsKey('size') &&
            (b['size'] is! num || b['size'] < 32 || b['size'] > 160)) ||
        b['label'] is! String ||
        b['label'].length > 32 ||
        b['toggle'] is! bool ||
        (b['kind'] == 'ptt' && b['toggle'] == true) ||
        b['code'] is! String ||
        b['code'].length > 120 ||
        !['x', 'y'].every((k) => b[k] is num && b[k] >= 0 && b[k] <= 1))
      throw const FormatException('Некорректная раскладка');
    for (final part in b['code'].split(',')) {
      final n = int.tryParse(part.trim());
      if (n == null ||
          n < 0 ||
          n > 65535 ||
          b['kind'] == 'mouse' && n > 31 ||
          b['kind'] == 'trigger' && n != 4 && n != 5 ||
          b['kind'] == 'wheel' && n != 1 && n != 2)
        throw const FormatException('Введите десятичные коды');
    }
  }
  return raw.cast<Json>();
}

const shapes = {
  'circle': 'Круг',
  'square': 'Квадрат',
  'round': 'Скруглённая',
  'wide': 'Широкая',
};
final keyboardCodes = <int, String>{
  1: 'Esc',
  for (final row in {
    2: '1234567890-=',
    16: 'QWERTYUIOP[]',
    30: "ASDFGHJKL;'",
    44: 'ZXCVBNM,./',
  }.entries)
    for (var i = 0; i < row.value.length; i++) row.key + i: row.value[i],
  14: 'Backspace',
  15: 'Tab',
  28: 'Enter',
  29: 'Ctrl L',
  41: '`',
  42: 'Shift L',
  43: '\\',
  54: 'Shift R',
  55: 'Num *',
  56: 'Alt L',
  57: 'Space',
  58: 'Caps Lock',
  for (var i = 1; i <= 10; i++) 58 + i: 'F$i',
  87: 'F11',
  88: 'F12',
  69: 'Num Lock',
  70: 'Scroll Lock',
  for (final entry in {71: '789', 75: '456', 79: '123'}.entries)
    for (var i = 0; i < 3; i++) entry.key + i: 'Num ${entry.value[i]}',
  74: 'Num −',
  78: 'Num +',
  82: 'Num 0',
  83: 'Num .',
  86: 'ISO <>',
  284: 'Num Enter',
  285: 'Ctrl R',
  309: 'Num /',
  311: 'Print Screen',
  312: 'Alt R',
  327: 'Home',
  328: '↑',
  329: 'Page Up',
  331: '←',
  333: '→',
  335: 'End',
  336: '↓',
  337: 'Page Down',
  338: 'Insert',
  339: 'Delete',
  347: 'Win L',
  348: 'Win R',
  349: 'Menu',
  325: 'Pause',
  for (var i = 13; i <= 23; i++) 87 + i: 'F$i',
  118: 'F24',
};
const padCodes = <int, String>{
  4096: 'A',
  8192: 'B',
  16384: 'X',
  32768: 'Y',
  256: 'LB',
  512: 'RB',
  64: 'L3',
  128: 'R3',
  16: 'Start',
  32: 'Back',
  1024: 'Guide',
  1: 'D ↑',
  2: 'D ↓',
  4: 'D ←',
  8: 'D →',
};
final bindings = <String, Map<int, String>>{
  'key': keyboardCodes,
  'pad': padCodes,
  'trigger': {4: 'LT', 5: 'RT'},
  'stick': {0: 'LS', 1: 'RS'},
  'mouse': {1: 'ЛКМ', 2: 'ПКМ', 4: 'СКМ', 8: 'Назад', 16: 'Вперёд'},
  'wheel': {1: 'Колесо ↑', 2: 'Колесо ↓'},
};

const defaultProfile = 'Основной';
// Positions are fractions of the movable area, so the same layout follows
// the viewport when the toolbar opens or the phone changes orientation.
List<Json> starterLayout(bool gamepad) {
  Json item(String kind, int code, double x, double y, [double size = 48]) => {
    'kind': kind,
    'code': '$code',
    'label': bindings[kind]?[code] ?? types[kind],
    'size': size,
    'shape': kind == 'key' ? 'round' : 'circle',
    'x': x,
    'y': y,
    'toggle': false,
  };
  if (gamepad)
    return [
      item('stick', 0, .05, .80, 92),
      item('stick', 1, .67, .80, 92),
      item('dpad', 0, .24, .64, 82),
      item('trigger', 4, .03, .04),
      item('trigger', 5, .97, .04),
      item('pad', 256, .15, .04),
      item('pad', 512, .85, .04),
      item('pad', 32, .38, .06, 42),
      item('pad', 1024, .50, .06, 42),
      item('pad', 16, .62, .06, 42),
      item('pad', 64, .38, .74, 44),
      item('pad', 128, .52, .74, 44),
      item('pad', 4096, .88, .76),
      item('pad', 8192, .97, .54),
      item('pad', 16384, .79, .54),
      item('pad', 32768, .88, .32),
    ];
  return [
    item('key', 1, .03, .04),
    item('key', 15, .15, .04),
    item('key', 18, .27, .04),
    item('key', 17, .15, .46),
    item('key', 30, .05, .68),
    item('key', 31, .15, .68),
    item('key', 32, .25, .68),
    item('key', 42, .07, .91),
    item('key', 29, .22, .91),
    item('key', 57, .73, .85, 58)..['shape'] = 'wide',
    item('mouse', 1, .94, .62, 64),
    item('mouse', 2, .82, .39, 56),
    item('mouse', 4, .94, .20),
    item('key', 19, .72, .16),
    item('wheel', 1, .6, .48),
    item('wheel', 2, .6, .73),
  ];
}

Map<String, List<Json>> readProfiles(Object? raw) {
  final profiles = <String, List<Json>>{};
  if (raw is Json) {
    for (final entry in raw.entries.take(16)) {
      if (entry.key.trim().isEmpty || entry.key.length > 32) continue;
      try {
        profiles[entry.key] = parseLayout(jsonEncode(entry.value));
      } on FormatException {
        // A damaged optional profile must not discard saved PC addresses.
      }
    }
  }
  return profiles;
}
