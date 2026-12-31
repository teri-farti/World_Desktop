import 'dart:math';

import '../../core/theme/theme.dart';

class TelemetryHud extends StatelessWidget {
  const TelemetryHud(this.data, {super.key, this.expanded = false});
  final Json data;
  final bool expanded;
  @override
  Widget build(BuildContext context) {
    if (data.isEmpty) return const SizedBox.shrink();
    final Json? audio = data['audio_metrics'];
    final Json t = data['telemetry'];
    final List<double> samples = data['history'];
    final fps = samples.isEmpty
        ? 0
        : 1000 * samples.length / max(1, samples.reduce((a, b) => a + b));
    final times = [
      for (final k in ['capture', 'encode', 'rtt', 'decode', 'render'])
        (t['${k}_us'] as num) / 1000,
    ];
    final total = times.reduce((a, b) => a + b);
    final loss = data['loss'] == null
        ? '—'
        : '${(data['loss'] / 10).toStringAsFixed(1)}%';
    const palette = [mint, blue, Color(0xfff9c976), Color(0xffc19bff), coral];
    const labels = [
      'Захват',
      'Кодирование',
      'Сеть • RTT',
      'Декодирование',
      'Рендер',
    ];
    final reason =
        const {
          'Stable': 'Стабильно',
          'PacketLoss': 'Потери пакетов',
          'RttSpike': 'Рост RTT',
          'EncoderOverload': 'Перегруз энкодера',
          'Jitter': 'Джиттер',
          'Recovery': 'Восстановление',
          'UserLimit': 'Лимит',
        }[t['reason']] ??
        t['reason'];
    return Container(
      constraints: const BoxConstraints(maxWidth: 310),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: const Color(0xe5101722),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: Colors.white12),
      ),
      child: DefaultTextStyle(
        style: DefaultTextStyle.of(context).style.copyWith(
          color: Colors.white,
          height: 1.55,
          fontSize: 12,
          fontFeatures: const [FontFeature.tabularFigures()],
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '${fps.round()} FPS    ${total.toStringAsFixed(1)} мс ≈    ${(t['bitrate_kbps'] / 1000).toStringAsFixed(1)} Мбит/с',
              style: const TextStyle(fontWeight: FontWeight.w700),
            ),
            if (audio != null) ...[
              Text(
                'Opus ${audio['opus_kbps'].toStringAsFixed(0)} кбит/с  •  Буфер ${(audio['buffer_us'] / 1000).toStringAsFixed(1)} мс',
              ),
              if (expanded) ...[
                Text(
                  'Джиттер звука ${(audio['jitter_us'] / 1000).toStringAsFixed(1)} мс  •  Потери ${audio['lost']}/${audio['played']}',
                ),
                Text(
                  'A/V ${(audio['av_us'] / 1000).round()} мс  •  Коррекция ${audio['drift_ppm']} ppm',
                ),
              ],
            ],
            if (expanded) ...[
              const SizedBox(height: 8),
              ClipRRect(
                borderRadius: BorderRadius.circular(4),
                child: Row(
                  children: [
                    for (int i = 0; i < 5; i++)
                      Expanded(
                        flex: max(1, (times[i] * 1000).round()),
                        child: Container(height: 7, color: palette[i]),
                      ),
                  ],
                ),
              ),
              const SizedBox(height: 6),
              for (int i = 0; i < 5; i++)
                Row(
                  children: [
                    Icon(Icons.circle, color: palette[i], size: 8),
                    space,
                    Expanded(child: Text(labels[i])),
                    Text(
                      i == 4 && data['confirmed'] == false
                          ? '—'
                          : '${times[i].toStringAsFixed(2)} мс',
                    ),
                  ],
                ),
              Text(
                'Джиттер ${(t['jitter_us'] / 1000).toStringAsFixed(1)} мс  •  Потери $loss',
              ),
              Text(
                "${data['profile']['codec']}  •  ${data['encoder']} / ${data['decoder']}",
              ),
              if (data['frame_window'] != null)
                Text(
                  "${data['profile']['width']}×${data['profile']['height']}  •  Запросов: ${data['frame_window']}${data['congested'] == true ? '  •  Рост RTT' : ''}",
                ),
              const Text(
                'Оценка по сумме этапов с полным RTT',
                style: TextStyle(color: Colors.white60, fontSize: 11),
              ),
              const SizedBox(height: 6),
              SizedBox(
                height: 38,
                width: double.infinity,
                child: CustomPaint(painter: _Chart(samples)),
              ),
              const SizedBox(height: 8),
            ],
            if (expanded || t['reason'] != 'Stable')
              badge(
                "ABR: $reason${t['reason'] == 'PacketLoss' ? ' $loss' : ''}",
                t['reason'] == 'Stable' ? mint : coral,
              ),
          ],
        ),
      ),
    );
  }
}

class _Chart extends CustomPainter {
  _Chart(this.data);
  final List<double> data;
  @override
  void paint(Canvas canvas, Size size) {
    if (data.isEmpty) return;
    final path = Path(), peak = max(16.67, data.reduce(max));
    for (int i = 0; i < data.length; i++) {
      final x = i * size.width / max(1, data.length - 1),
          y = size.height * (1 - data[i] / peak);
      if (i == 0) {
        path.moveTo(x, y);
      } else {
        path.lineTo(x, y);
      }
    }
    canvas.drawPath(
      path,
      Paint()
        ..color = mint
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.6,
    );
  }

  @override
  bool shouldRepaint(_Chart old) => old.data != data;
}
