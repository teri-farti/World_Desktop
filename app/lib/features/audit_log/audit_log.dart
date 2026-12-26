import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../../core/theme/theme.dart';
import '../../core/ffi/generated/api.dart' as api;

String date(Json e) =>
    DateTime.fromMillisecondsSinceEpoch(e['record']['at_unix_ms'])
        .toLocal()
        .toString();
String event(Json e) => jsonEncode(e['record']['event']);
String csv(List<Json> entries) {
  String escape(String s) => '"${s.replaceAll('"', '""')}"';
  return [
    'index,date,peer,session,event,digest',
    for (final e in entries)
      [
        e['index'].toString(),
        date(e),
        hex(e['record']['peer']),
        hex(e['record']['session']),
        event(e),
        hex(e['digest']),
      ].map(escape).join(','),
  ].join('\r\n');
}

class AuditLog extends StatefulWidget {
  const AuditLog(this.app, {super.key});
  final Desktop app;
  @override
  State<AuditLog> createState() => _AuditState();
}

class _AuditState extends State<AuditLog> {
  String filter = '', day = '';
  bool loading = false, verified = false;
  Object? failure;
  List<Json> entries = [];
  @override
  void initState() {
    super.initState();
    if (widget.app.hosting) load();
  }

  Future<void> load() async {
    setState(() {
      loading = true;
      failure = null;
      verified = false;
      entries = [];
    });
    try {
      final result = <Json>[];
      while (mounted) {
        final data = await api.audit(
          index: BigInt.from(result.length),
          count: 200,
        );
        final page = (jsonDecode(data) as List).cast<Json>();
        result.addAll(page);
        if (page.length < 200) break;
      }
      entries = result.reversed.toList();
      verified = true;
    } catch (e) {
      failure = e;
    } finally {
      if (mounted) setState(() => loading = false);
    }
  }

  Future<void> export(String ext, List<Json> list) async {
    final name =
        '${widget.app.folder!.path}/audit-${DateTime.now().millisecondsSinceEpoch}.$ext';
    final text = await compute(ext == 'csv' ? csv : _json, list);
    await File(name).writeAsString(text, flush: true);
    widget.app.notify(name);
  }

  static String _json(List<Json> entries) =>
      const JsonEncoder.withIndent('  ').convert(entries);
  @override
  Widget build(BuildContext context) {
    final rows = entries.where((e) {
      final id = hex(e['record']['peer']);
      return date(e).startsWith(day) &&
          '$id ${widget.app.name(id)}'.toLowerCase().contains(filter);
    }).toList();
    return ListView.builder(
      itemCount: rows.length + 1,
      itemBuilder: (c, i) {
        if (i == 0)
          return Panel(heading: 'Локальный журнал', icon: Icons.history, [
            chips([
              if (verified)
                badge('Цепочка проверена')
              else if (failure != null)
                badge('Проверка не пройдена', colors(c).error),
              IconButton(
                tooltip: 'Проверить заново',
                onPressed: loading ? null : load,
                icon: const Icon(Icons.refresh),
              ),
              for (final ext in ['json', 'csv'])
                OutlinedButton(
                  onPressed: verified
                      ? () => widget.app.run(() => export(ext, rows))
                      : null,
                  child: Text(ext.toUpperCase()),
                ),
            ]),
            if (failure != null) Text(failure.toString()),
            if (loading) const LinearProgressIndicator(),
            if (!widget.app.hosting)
              const Text('Для проверки журнала запустите хост.'),
            gap,
            field(
              'Пир • имя или ID',
              filter,
              (s) => setState(() => filter = s.toLowerCase()),
            ),
            gap,
            field('Дата • ГГГГ-ММ-ДД', day, (v) => setState(() => day = v)),
            gap,
            Text('Записей • ${rows.length}'),
          ]);
        final row = rows[i - 1];
        return ExpansionTile(
          title: Text(event(row), maxLines: 2, overflow: TextOverflow.ellipsis),
          subtitle: Text(
            '${date(row)}  •  ${widget.app.name(hex(row['record']['peer']))}',
          ),
          children: [
            SelectableText(_json([row])),
          ],
        );
      },
    );
  }
}
