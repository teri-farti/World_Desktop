import 'dart:async';
import 'dart:io';

import '../../core/ffi/engine.dart';
import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';

class TabletMode extends StatefulWidget {
  const TabletMode(this.app, {super.key});
  final Desktop app;
  @override
  State<TabletMode> createState() => _TabletState();
}

class _TabletState extends State<TabletMode> {
  Timer? poll;
  bool? usb;
  String transport = 'usb';
  @override
  void initState() {
    super.initState();
    if (Platform.isAndroid)
      poll = Timer.periodic(const Duration(seconds: 2), (_) async {
        final state = await native.invokeMethod<bool>('usb');
        if (mounted && state != usb) setState(() => usb = state);
      });
  }

  @override
  void dispose() {
    poll?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext c) {
    final a = widget.app, p = a.pen, v = a.video;
    void set(String key, dynamic value) {
      setState(() => p[key] = value);
      a.savePreferences();
    }

    Widget range(String label, String k, double min, double max) => Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('$label   ${p[k].toStringAsFixed(2)}'),
        Slider(
          value: p[k],
          min: min,
          max: max,
          onChanged: (value) => set(k, value),
        ),
      ],
    );
    Widget flag(String k, String label) => SwitchListTile(
      contentPadding: EdgeInsets.zero,
      title: Text(label),
      value: p[k],
      onChanged: (v) => set(k, v),
    );
    return FlowPage([
      Panel(heading: 'Второй монитор', icon: Icons.tablet_android, [
        choices(
          const {
            'usb': 'USB',
            'bluetooth-pan': 'Bluetooth',
            'lan': 'LAN',
            'internet': 'Интернет',
          },
          transport,
          (v) => setState(() => transport = v),
        ),
        gap,
        if (transport == 'usb') ...[
          if (Platform.isAndroid)
            badge(usb == true ? 'Питание по USB' : 'Питание USB не обнаружено'),
          const SelectableText(
            '1. Включите отладку по USB и подтвердите ПК.\n2. Проверьте adb devices на ПК.\n3. Откройте приём по USB. Хост выполнит adb reverse tcp:7777 tcp:7777 для порта 7777.\n4. Подключитесь к 127.0.0.1:7777 на планшете.',
          ),
        ],
        if (transport == 'bluetooth-pan')
          const Text(
            'Подключите устройства к Bluetooth PAN и укажите IP хоста в этой сети.',
          ),
        if (transport == 'internet')
          const Text(
            'Используйте доступный извне адрес и сертификат QUIC хоста.',
          ),
        gap,
        Row(
          children: [
            for (final k in ['width', 'height'])
              Expanded(
                child: field(
                  k == 'width' ? 'Ширина' : 'Высота',
                  v[k].toString(),
                  (s) {
                    v[k] = int.tryParse(s) ?? 0;
                    a.savePreferences();
                  },
                  key: ValueKey('$k${v[k]}'),
                ),
              ),
          ],
        ),
        gap,
        field(
          'Целевой DPI',
          p['dpi'].toString(),
          (s) => set('dpi', (int.tryParse(s) ?? 160).clamp(72, 960)),
        ),
        if (Platform.isAndroid)
          TextButton(
            onPressed: () {
              final size = View.of(c).physicalSize;
              setState(() {
                v['width'] = size.width.toInt() & ~1;
                v['height'] = size.height.toInt() & ~1;
                a.savePreferences();
              });
            },
            child: const Text('Размер экрана устройства'),
          ),
        gap,
        Text(
          "Выставьте ${v['width']} × ${v['height']} на хосте. Масштаб ОС • ${(p['dpi'] * 100 / 96).round()}% в параметрах дисплея.",
        ),
        gap,
        if (Platform.isAndroid)
          FilledButton(
            onPressed: () {
              a.transport = transport == 'lan'
                  ? 'tcp'
                  : transport == 'internet'
                  ? 'quic'
                  : transport;
              if (transport == 'usb') a.address = '127.0.0.1:7777';
              a.method = 'paired';
              a.go(0);
            },
            child: const Text('Перейти к подключению'),
          )
        else
          for (final s in a.seats.where((s) => s.source.virtual))
            OutlinedButton(
              onPressed: () => a.run(() async {
                await api.configureTablet(
                  displayId: s.display,
                  transport: transport,
                  pen: true,
                );
                a.notify('Назначьте стилус своему устройству в матрице прав');
              }),
              child: Text('Включить перо • ${s.name}'),
            ),
        if (!Platform.isAndroid)
          TextButton(
            onPressed: () => a.go(3),
            child: const Text('Создать монитор'),
          ),
      ]),
      Panel(heading: 'Перо', icon: Icons.draw_outlined, [
        flag('enabled', 'Захват стилуса'),
        flag('palm', 'Отклонение ладони'),
        range('Степень кривой давления', 'curve', .3, 3),
        picker<String>(
          'Основная / вторая кнопка',
          const {'barrel': 'Боковая / ластик', 'eraser': 'Ластик / боковая'},
          p['button'],
          (v) => set('button', v),
        ),
      ]),
      Panel(heading: 'Гироскоп', icon: Icons.screen_rotation, [
        choices(
          const {
            'off': 'Выкл.',
            'pad': 'Руль • DualShock 4',
            'mouse': 'Доводка мышью',
          },
          p['gyro'] as String,
          (v) => set('gyro', v),
        ),
        gap,
        picker<String>(
          'Активация',
          const {
            'always': 'Всегда',
            'aim': 'Удержание LT / ПКМ',
            'switch': 'Переключатель',
          },
          p['activation'],
          (v) => set('activation', v),
        ),
        gap,
        for (final axis in ['X', 'Y']) ...[
          range('Чувствительность $axis', axis.toLowerCase(), .1, 5),
          flag('invert$axis', 'Инверсия $axis'),
        ],
        range('Мёртвая зона', 'dead', 0, .5),
        const Text(
          'На Android центрирование доступно в панели активного сеанса.',
        ),
      ]),
    ]);
  }
}
