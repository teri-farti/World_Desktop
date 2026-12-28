import 'dart:async';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';

class InviteEditor extends StatefulWidget {
  const InviteEditor(this.sources, this.issue, {super.key});
  final List<Source> sources;
  final Future<void> Function(Source, int, Map<String, bool>) issue;
  @override
  State<InviteEditor> createState() => _EditorState();
}

class _EditorState extends State<InviteEditor> {
  int step = 0, minutes = 60, custom = 30;
  String mode = 'watch';
  String? target;
  bool busy = false;
  @override
  Widget build(BuildContext context) {
    final list = widget.sources.where((s) => s.guest);
    final source = list.where((s) => s.key == target).firstOrNull;
    final ttl = minutes == 0 ? custom : minutes;
    return Panel(
      heading: ['Что показать', 'Срок действия', 'Права гостя'][step],
      icon: Icons.confirmation_number_outlined,
      action: badge('${step + 1} / 3'),
      [
        LinearProgressIndicator(value: (step + 1) / 3),
        gap,
        if (step == 0) ...[
          picker<String>(
            'Цель',
            {for (final s in list) s.key: s.name},
            target,
            (s) => setState(() {
              target = s;
              mode = 'watch';
            }),
          ),
          gap,
          const Text(
            'Для гостя доступны окно, изолированный стол или виртуальный монитор. Физический экран требует доверенного контакта.',
          ),
        ],
        if (step == 1) ...[
          choices(
            const {15: '15 мин', 60: '1 ч', 120: '2 ч', 0: 'Свой срок'},
            minutes,
            (v) => setState(() => minutes = v),
          ),
          if (minutes == 0) ...[
            gap,
            field(
              'Минуты',
              custom.toString(),
              (v) => setState(() => custom = int.tryParse(v) ?? 0),
            ),
          ],
        ],
        if (step == 2) ...[
          Text('${source?.name ?? 'Цель недоступна'}  •  $ttl мин'),
          gap,
          choices(
            {
              'watch': 'Наблюдатель',
              if (source?.desktopInput == true) 'control': 'Управление',
              if (source?.pad == true) 'pad': 'Геймпад',
            },
            mode,
            (v) => setState(() => mode = v),
          ),
          gap,
          const Text(
            'Сеанс начнётся с наблюдения. Хост передаёт управление вручную.',
          ),
        ],
        gap,
        chips([
          if (step > 0)
            TextButton(
              onPressed: busy ? null : () => setState(() => step--),
              child: const Text('Назад'),
            ),
          FilledButton(
            onPressed:
                source == null ||
                    busy ||
                    step > 0 && (ttl <= 0 || ttl > 71582788)
                ? null
                : () async {
                    if (step < 2) {
                      setState(() => step++);
                      return;
                    }
                    setState(() => busy = true);
                    try {
                      await widget.issue(source, ttl * 60, {
                        ...observer,
                        if (mode == 'control') ...{
                          'keyboard': true,
                          'mouse': true,
                        },
                        if (mode == 'pad' && source.pad) 'gamepad': true,
                      });
                      if (mounted)
                        setState(() {
                          step = 0;
                          target = null;
                          mode = 'watch';
                        });
                    } catch (e) {
                      if (mounted)
                        ScaffoldMessenger.of(
                          context,
                        ).showSnackBar(SnackBar(content: Text(e.toString())));
                    } finally {
                      if (mounted) setState(() => busy = false);
                    }
                  },
            child: Text(step < 2 ? 'Далее' : 'Создать код'),
          ),
        ]),
      ],
    );
  }
}

class Invites extends StatefulWidget {
  const Invites(this.app, {super.key});
  final Desktop app;
  @override
  State<Invites> createState() => _InvitesState();
}

class _InvitesState extends State<Invites> {
  late final Timer clock;
  @override
  void initState() {
    super.initState();
    clock = Timer.periodic(const Duration(seconds: 1), (_) {
      if (widget.app.tickets.isNotEmpty) setState(() {});
    });
  }

  @override
  void dispose() {
    clock.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext c) {
    final a = widget.app;
    return FlowPage([
      if (a.hosting)
        InviteEditor(a.sources, (s, seconds, rights) async {
          final expires = DateTime.now().add(Duration(seconds: seconds));
          final code = await api.invite(
            scope: s.scope(rights),
            ttlSeconds: seconds,
          );
          a.tickets.insert(0, Ticket(code, s.name, expires));
          a.update();
        })
      else
        Panel([
          const Text('Запустите хост на ПК, чтобы выдать приглашение.'),
          gap,
          FilledButton(
            onPressed: () {
              a.method = 'invite';
              a.go(0);
            },
            child: const Text('Ввести код'),
          ),
        ]),
      for (final t in a.tickets)
        Builder(
          builder: (_) {
            final left = t.expires.difference(DateTime.now());
            final url = t.link(a.id);
            return Panel(
              heading: t.source,
              action: badge(
                left.isNegative ? 'Истекло' : left.toString().split('.').first,
              ),
              [
                if (!left.isNegative) ...[
                  Qr(url),
                  gap,
                  Row(
                    children: [
                      Expanded(child: SelectableText(t.compact)),
                      qrButton('Код приглашения', t.compact),
                      copy(t.compact),
                    ],
                  ),
                  Row(
                    children: [
                      const Expanded(child: Text('Ссылка на приглашение')),
                      copy(url),
                    ],
                  ),
                  const Text(
                    'Отдельно откройте приём для Device ID гостя и сообщите ему адрес хоста.',
                  ),
                  gap,
                ],
                OutlinedButton(
                  onPressed: () => a.run(() async {
                    await api.revoke(code: t.code);
                    a.tickets.remove(t);
                    a.update();
                  }),
                  child: Text(left.isNegative ? 'Убрать' : 'Отозвать сейчас'),
                ),
              ],
            );
          },
        ),
    ]);
  }
}
