import 'dart:convert';
import 'dart:io';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';
import 'session.dart';

bool acceptsDrop(Live s) =>
    !s.closed &&
    s.control &&
    s.permissions['files'] == true &&
    s.permissions['drag_drop'] == true;

Future<void> confirmDrop(
  BuildContext context,
  Desktop app,
  List<Live> visible,
  List<String> paths,
) async {
  if (paths.isEmpty) return;
  if (paths.length > 16) throw 'Перетащите до 16 файлов за раз';
  final eligible = visible.where(acceptsDrop).toList();
  if (eligible.isEmpty)
    throw 'Нужны управление и разрешение на перетаскивание файлов';
  final receiver = await showDialog<Live>(
    context: context,
    builder: (c) => AlertDialog(
      title: const Text('Кому передать файлы?'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final path in paths) Text(path),
            const Divider(),
            for (final s in eligible)
              ListTile(
                leading: const Icon(Icons.send_outlined),
                title: Text(app.name(s.peer)),
                subtitle: Text('${app.label(s.target)} • ${shortId(s.id)}'),
                onTap: () => Navigator.pop(c, s),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(c),
          child: const Text('Отмена'),
        ),
      ],
    ),
  );
  if (receiver == null) return;
  for (final path in paths) {
    if (!acceptsDrop(receiver)) throw 'Доступ к передаче отозван';
    if (await FileSystemEntity.type(path, followLinks: false) !=
        FileSystemEntityType.file) {
      throw 'Передавать можно только обычные файлы';
    }
    final file = File(path);
    if (await file.length() > 64 * 1024 * 1024) throw 'Лимит файла • 64 МиБ';
    final data = await file.readAsBytes();
    if (!acceptsDrop(receiver)) throw 'Доступ к передаче отозван';
    await api.sendFile(
      sessionId: receiver.id,
      name: file.uri.pathSegments.last,
      data: data,
      drag: true,
    );
  }
  app.notify('Файлов в очереди • ${paths.length}');
}

/// The host clipboard never participates. Only explicitly selected content
/// is written to the remote, session-scoped buffer.
class Exchange extends StatelessWidget {
  const Exchange(this.app, this.live, {super.key});
  final Desktop app;
  final Live live;
  Future<void> send(BuildContext context, String kind) async {
    final text = kind == 'clipboard_text', image = kind == 'clipboard_images';
    final data = await ask(
      context,
      text
          ? 'Текст для буфера сеанса'
          : image
          ? 'Путь к файлу PNG'
          : 'Путь к файлу',
      lines: text ? 4 : 1,
    );
    if (data == null || data.isEmpty || live.closed || !live.control) return;
    if (text) {
      await api.sendClipboard(
        sessionId: live.id,
        image: false,
        data: utf8.encode(data),
      );
    } else {
      final file = File(data);
      final limit = image ? 8 : 64;
      if (await file.length() > limit * 1024 * 1024) throw 'Лимит • $limit МиБ';
      final bytes = await file.readAsBytes();
      if (live.closed || !live.control) return;
      if (image) {
        await api.sendClipboard(sessionId: live.id, image: true, data: bytes);
      } else {
        await api.sendFile(
          sessionId: live.id,
          name: file.uri.pathSegments.last,
          data: bytes,
          drag: false,
        );
      }
    }
    app.notify('Добавлено в очередь отправки');
  }

  @override
  Widget build(BuildContext context) {
    final items = {
      'clipboard_text': 'Передать текст',
      'clipboard_images': 'Передать PNG',
      'files': 'Передать файл',
    };
    items.removeWhere((k, _) => live.permissions[k] != true);
    return items.isEmpty
        ? const SizedBox.shrink()
        : PopupMenuButton<String>(
            tooltip: 'Передать в сеанс',
            icon: const Icon(Icons.attach_file),
            onSelected: (key) => app.run(() => send(context, key)),
            itemBuilder: (_) => [
              for (final e in items.entries)
                PopupMenuItem(value: e.key, child: Text(e.value)),
            ],
          );
  }
}

class Inbox extends StatelessWidget {
  const Inbox(this.app, this.session, {super.key});
  final Desktop app;
  final Connection session;
  Future<void> read(BuildContext c, bool image) async {
    final data = await api.sessionClipboard(
      sessionId: session.id,
      image: image,
    );
    if (!c.mounted) return;
    if (data.isEmpty) {
      app.notify('Буфер пуст');
      return;
    }
    await showDialog(
      context: c,
      builder: (_) => AlertDialog(
        title: Text('Буфер • ${app.name(session.peer)}'),
        content: SingleChildScrollView(
          child: image
              ? Image.memory(
                  data,
                  cacheWidth: 800,
                  errorBuilder: (_, _, _) =>
                      const Text('Некорректное изображение'),
                )
              : SelectableText(utf8.decode(data)),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext c) => chips([
    for (final e in {
      'clipboard_text': 'Текст сеанса',
      'clipboard_images': 'Изображение сеанса',
    }.entries)
      if (session.permissions[e.key] == true)
        TextButton(
          onPressed: () => app.run(() => read(c, e.key == 'clipboard_images')),
          child: Text(e.value),
        ),
    if (session.permissions['files'] == true)
      SelectableText('${app.folder?.path}/inbox/${session.id}'),
  ]);
}
