import 'dart:io';

import '../../core/theme/theme.dart';
import '../controls/controls.dart';

class Settings extends StatelessWidget {
  const Settings(this.app, {super.key});
  final Desktop app;
  @override
  Widget build(BuildContext context) {
    final v = app.video;
    void set(String key, dynamic value) {
      v[key] = value;
      app.savePreferences();
      app.update();
    }

    void preset(int width, int height, int kbps) {
      // Replace the map once so only a preset change resets the text fields.
      // Leave the selected encoder, fallback policy and reconnect grace alone.
      app.video = {
        ...v,
        'width': width,
        'height': height,
        'fps': 60,
        'max_kbps': kbps,
        'adaptive': true,
        'codec': 'H264',
        'chroma': '420',
      };
      app.savePreferences();
      app.update();
    }

    return FlowPage([
      if (Platform.isLinux || Platform.isWindows)
        Panel(heading: 'Запуск', icon: Icons.power_settings_new, [
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('Запускать при входе в систему'),
            subtitle: Text(
              Platform.isWindows
                  ? 'Запуск в трее. Крестик оставит приём для своих устройств в фоне. Для выхода нажмите правой кнопкой на значок в трее → «Завершить сеансы и выйти». Если включали до 1.4.2, выключите и включите снова.'
                  : 'Открывает World Desktop для текущего пользователя. Приём включится только для устройств с постоянным доступом.',
            ),
            value: app.launchOnLogin,
            onChanged: app.changingStartup
                ? null
                : (v) => app.run(() => app.changeStartup(v)),
          ),
        ]),
      Panel(heading: 'Экранный геймпад', icon: Icons.sports_esports_outlined, [
        Text(
          'Профиль «${app.activeProfile}» • ${app.controlsEnabled ? "включён" : "выключен"}',
        ),
        const Text(
          'Выберите готовый набор или добавьте кнопки по одной. Для передачи ввода нужны соответствующие права на ПК.',
        ),
        gap,
        chips([
          OutlinedButton.icon(
            icon: const Icon(Icons.layers_outlined),
            label: const Text('Профили'),
            onPressed: () => profileMenu(context, app),
          ),
          FilledButton.icon(
            icon: const Icon(Icons.tune),
            label: const Text('Настроить кнопки'),
            onPressed: () => Navigator.of(context).push(
              MaterialPageRoute<void>(
                builder: (c) => Scaffold(
                  backgroundColor: const Color(0xff172c36),
                  appBar: AppBar(
                    title: const Text('Редактор раскладки'),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.pop(c),
                        child: const Text('Готово'),
                      ),
                    ],
                  ),
                  body: SafeArea(child: Controls(app, null, true)),
                ),
              ),
            ),
          ),
        ]),
      ]),
      Panel(
        key: ObjectKey(v),
        heading: 'Профиль хоста',
        icon: Icons.videocam_outlined,
        [
          const Text('Для новых подключений и виртуальных мониторов'),
          gap,
          chips([
            FilledButton.tonalIcon(
              icon: const Icon(Icons.bolt_outlined),
              label: const Text('Низкая задержка · 720p'),
              onPressed: () => preset(1280, 720, 3500),
            ),
            OutlinedButton.icon(
              icon: const Icon(Icons.monitor_outlined),
              label: const Text('Чёткий текст · 1080p'),
              onPressed: () => preset(1920, 1080, 6000),
            ),
          ]),
          const Text('60 Гц, H.264, 4:2:0 · 3,5 или 6 Мбит/с'),
          if (app.hosting)
            const Text(
              'Для сохранённых устройств после смены профиля остановите и снова запустите приём. Активные сеансы завершатся.',
            ),
          gap,
          Row(
            children: [
              for (final k in ['width', 'height'])
                Expanded(
                  child: field(
                    k == 'width' ? 'Ширина' : 'Высота',
                    v[k].toString(),
                    (s) => set(k, int.tryParse(s) ?? 0),
                  ),
                ),
            ],
          ),
          gap,
          choices(
            {
              for (final n in [30, 60, 90, 120, 144, 240]) n: '$n Гц',
            },
            v['fps'] as int,
            (n) => set('fps', n),
          ),
          gap,
          choices(
            const {'H264': 'H.264', 'Hevc': 'HEVC', 'Av1': 'AV1'},
            v['codec'] as String,
            (s) => set('codec', s),
          ),
          gap,
          picker<String>(
            'Энкодер',
            const {
              'nvenc': 'NVENC',
              'amf': 'AMF',
              'qsv': 'QSV',
              'vaapi': 'VA-API',
              'software': 'Software',
            },
            v['backend'],
            (s) => set('backend', s),
          ),
          gap,
          field(
            'Лимит • кбит/с',
            v['max_kbps'].toString(),
            (s) => set('max_kbps', int.tryParse(s) ?? 0),
          ),
          for (final e in const {
            'adaptive': 'Адаптивный битрейт',
            'software_fallback': 'Резервный программный кодек',
          }.entries)
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              value: v[e.key],
              title: Text(e.value),
              onChanged: (b) => set(e.key, b),
            ),
          choices(
            const {'420': '4:2:0', '444': '4:4:4'},
            v['chroma'] as String,
            (s) => set('chroma', s),
          ),
          if ([
            'width',
            'height',
          ].any((key) => v[key] < 64 || v[key] > 8192 || v[key] % 2 != 0))
            Text(
              'Нужны чётные размеры от 64 до 8192 пикселей',
              style: TextStyle(color: colors(context).error),
            ),
          if (v['max_kbps'] < 128 || v['max_kbps'] > 500000)
            Text(
              'Лимит должен быть от 128 до 500 000 кбит/с',
              style: TextStyle(color: colors(context).error),
            ),
        ],
      ),
    ]);
  }
}
