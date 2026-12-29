import '../../core/theme/theme.dart';
import 'doctor.dart';

class DoctorReport extends StatelessWidget {
  const DoctorReport(this.rows, {super.key});
  final List<String> rows;

  static const _hardwareCodecs = {
    'Nvenc': 'NVENC',
    'Amf': 'AMF',
    'Qsv': 'QSV',
    'VaApi': 'VA-API',
    'MediaCodec': 'MediaCodec',
  };

  static bool _showRow(String row) {
    if (row.endsWith(' Unsupported')) return false;
    final name = row.split(' ').first;
    return !_hardwareCodecs.containsKey(name) ||
        row.startsWith('$name Available');
  }

  @override
  Widget build(BuildContext context) => Column(
    children: [
      if (rows.any(
        (row) =>
            row.startsWith('Software Missing') ||
            row.startsWith('AudioCodec Missing'),
      ))
        const ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(Icons.error_outline),
          title: Text('Не прошла проверка кодеков'),
          subtitle: Text(
            'Проверьте FFmpeg и Opus. В Windows повторно запустите установщик World Desktop.',
          ),
        )
      else if (rows.any((row) => row.startsWith('Software Available')) &&
          rows.any((row) => row.startsWith('AudioCodec Available')))
        const ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(Icons.check_circle_outline),
          title: Text('Кодеки H.264 и Opus работают'),
          subtitle: Text(
            'Для передачи экрана можно использовать программный кодек. Ускорение зависит от видеокарты. Дополнительные драйверы нужны для второго экрана, виртуального звука и геймпада.',
          ),
        ),
      for (final row in rows.where(_showRow))
        Builder(
          builder: (c) {
            final name = row.split(' ').first;
            final ok = row.startsWith('$name Available'),
                missing = row.startsWith('$name Missing'),
                optional = row.startsWith('$name Optional');
            final color = ok
                ? colors(c).primary
                : missing
                ? colors(c).error
                : colors(c).onSurfaceVariant;
            return ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(
                ok
                    ? Icons.check_circle
                    : missing
                    ? Icons.cancel
                    : optional
                    ? Icons.remove_circle_outline
                    : Icons.info,
                color: color,
              ),
              title: Text(
                const {
                      ..._hardwareCodecs,
                      'Software': 'Программный H.264',
                      'TabletDisplay': 'Управление вторым экраном',
                      'VirtualDisplay': 'Виртуальный дисплей',
                      'VirtualAudio': 'Виртуальный звук',
                      'AudioCodec': 'Звуковой кодек',
                      'GamepadBackend': 'Виртуальный геймпад',
                      'NatType': 'NAT',
                    }[name] ??
                    name,
              ),
              subtitle: Text(
                row
                    .substring(name.length)
                    .trim()
                    .replaceFirst('Available("', '')
                    .replaceFirst('Missing("', '')
                    .replaceFirst('Optional("', 'Дополнительно • недоступно — ')
                    .replaceFirst('Inconclusive("', '')
                    .replaceFirst(RegExp(r'"\)$'), ''),
              ),
              trailing: IconButton(
                tooltip: 'Открыть инструкцию',
                icon: const Icon(Icons.menu_book_outlined),
                onPressed: () => showDialog(
                  context: c,
                  builder: (_) => AlertDialog(
                    title: Text(name),
                    content: Text(guidance[name] ?? row),
                  ),
                ),
              ),
            );
          },
        ),
    ],
  );
}

class DoctorScreen extends StatefulWidget {
  const DoctorScreen(this.app, {super.key});
  final Desktop app;
  @override
  State<DoctorScreen> createState() => _DoctorState();
}

class _DoctorState extends State<DoctorScreen> {
  String stun = '';
  bool running = false;
  @override
  Widget build(BuildContext c) => FlowPage([
    Panel(heading: 'wd-doctor', icon: Icons.health_and_safety_outlined, [
      field('STUN • авто или host:port', stun, (v) => stun = v),
      const Text(
        'Автопроверка обращается к Google и Cloudflare. Чтобы отключить её, введите off.',
      ),
      gap,
      FilledButton.icon(
        icon: const Icon(Icons.play_arrow),
        label: const Text('Запустить проверку'),
        onPressed: running
            ? null
            : () async {
                setState(() => running = true);
                await widget.app.run(
                  () => widget.app.diagnose(stun.isEmpty ? null : stun),
                );
                if (mounted) setState(() => running = false);
              },
      ),
      if (running) const LinearProgressIndicator(),
      if (widget.app.report != null) DoctorReport(widget.app.report!),
    ]),
  ]);
}
