import 'dart:io';

import '../../core/ffi/engine.dart';
import '../../core/theme/theme.dart';
import 'session.dart';

class AudioPanel extends StatefulWidget {
  const AudioPanel(this.app, this.live, {super.key});
  final Desktop app;
  final Live live;
  @override
  State<AudioPanel> createState() => _AudioPanelState();
}

class _AudioPanelState extends State<AudioPanel> {
  Live get s => widget.live;
  Desktop get app => widget.app;
  void change(VoidCallback apply) {
    if (!mounted || s.closed) return;
    setState(apply);
    app.update();
    app.syncAudio();
  }

  Future<void> enableMic(bool on) async {
    if (on &&
        Platform.isAndroid &&
        await native.invokeMethod<bool>('recordPermission') != true) {
      app.notify('Нет разрешения на запись звука');
      return;
    }
    change(() {
      s.microphone = on;
      s.pressed = false;
    });
  }

  @override
  Widget build(BuildContext context) {
    final profile = s.audioProfile;
    return AlertDialog(
      title: const Text('Аудио'),
      content: SizedBox(
        width: 430,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('Микшер'),
                subtitle: Text(
                  app.mixer
                      ? 'Все подключённые сеансы'
                      : 'Только активная сессия',
                ),
                value: app.mixer,
                onChanged: (v) => change(() => app.mixer = v),
              ),
              for (final item in app.streams.values)
                if (item.permissions['audio'] == true) ...[
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          app.name(item.peer),
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      Text('${(item.volume * 100).round()} %'),
                      IconButton(
                        tooltip: item.muted ? 'Включить звук' : 'Заглушить',
                        onPressed: () => change(() => item.muted = !item.muted),
                        icon: Icon(
                          item.muted ? Icons.volume_off : Icons.volume_up,
                        ),
                      ),
                    ],
                  ),
                  Slider(
                    value: item.volume,
                    onChanged: (v) => change(() => item.volume = v),
                  ),
                ],
              const Divider(),
              Text(
                app.label(s.target),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('Слушать звук'),
                value: s.listen,
                onChanged: s.permissions['audio'] == true
                    ? (v) => change(() => s.listen = v)
                    : null,
              ),
              if (!Platform.isAndroid && s.permissions['audio'] == true)
                picker(
                  'Каналы • 48 кГц',
                  const {'2': 'Стерео', '6': '5.1', '8': '7.1'},
                  profile['channels'].toString(),
                  (v) => change(() {
                    profile['channels'] = int.parse(v);
                    profile['opus_kbps'] = {'2': 128, '6': 320, '8': 448}[v];
                  }),
                ),
              gap,
              picker(
                'Кадр Opus',
                const {
                  '2500': '2,5 мс',
                  '5000': '5 мс',
                  '10000': '10 мс • FEC для речи',
                },
                profile['frame_us'].toString(),
                (v) => change(() => profile['frame_us'] = int.parse(v)),
              ),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: const Text('Микрофон'),
                subtitle: Text(
                  s.permissions['microphone'] == true
                      ? 'Только для активного сеанса'
                      : 'Хост не предоставил доступ',
                ),
                value: s.microphone,
                onChanged: s.permissions['microphone'] == true
                    ? (v) => app.run(() => enableMic(v))
                    : null,
              ),
              if (s.microphone)
                for (final e in const {
                  'ptt': 'Говорить при удержании PTT',
                  'aec': 'Эхоподавление',
                  'rnnoise': 'Шумоподавление RNNoise',
                }.entries)
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: Text(e.value),
                    value: profile[e.key],
                    onChanged: (v) => change(() {
                      s.pressed = false;
                      profile[e.key] = v;
                    }),
                  ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Готово'),
        ),
      ],
    );
  }
}
