import 'dart:convert';

import 'permissions.dart';

const types = {
  'ptt': 'Микрофон • удерживать',
  'stick': 'Стик',
  'dpad': 'D-Pad',
  'pad': 'Геймпад',
  'key': 'Клавиша',
  'mouse': 'Мышь',
  'touch': 'Тачпад',
  'macro': 'Макрос',
};
List<Json> parseLayout(String source) {
  final raw = jsonDecode(source);
  if (raw is! List || raw.length > 50)
    throw const FormatException('До 50 элементов');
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
          }.contains(key),
        ) ||
        !types.containsKey(b['kind']) ||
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
      if (n == null || n < 0 || n > 65535 || b['kind'] == 'mouse' && n > 7)
        throw const FormatException('Введите десятичные коды');
    }
  }
  return raw.cast<Json>();
}
