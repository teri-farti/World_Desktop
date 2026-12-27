import '../../core/theme/theme.dart';
import 'doctor.dart';

class DoctorReport extends StatelessWidget {
  const DoctorReport(this.rows, {super.key});
  final List<String> rows;
  @override
  Widget build(BuildContext context) => Column(
    children: [
      if (rows.any((row) => row.contains(' Missing')))
        const ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(Icons.info_outline),
          title: Text('Базовый режим'),
          subtitle: Text(
            'Без ускорителя включите программный кодек. Если нет драйверов, выберите окно и отключите геймпад и виртуальный звук. Доступ к экрану выдаётся отдельно.',
          ),
        ),
      for (final row in rows)
        Builder(
          builder: (c) {
            final name = row.split(' ').first;
            final ok = row.startsWith('$name Available'),
                missing = row.startsWith('$name Missing');
            final color = ok
                ? colors(c).primary
                : missing
                ? colors(c).error
                : Colors.orange;
            return ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(
                ok
                    ? Icons.check_circle
                    : missing
                    ? Icons.cancel
                    : Icons.info,
                color: color,
              ),
              title: Text(
                const {
                      'Nvenc': 'NVENC',
                      'Amf': 'AMF',
                      'Qsv': 'QSV',
                      'VaApi': 'VA-API',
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
      field('STUN • host:port (необязательно)', stun, (v) => stun = v),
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
