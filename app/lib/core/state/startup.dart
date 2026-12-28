import 'dart:io';

import '../ffi/engine.dart';

String startupEntry(String path) {
  if (!path.startsWith('/') || path.contains(RegExp(r'[\r\n\x00]'))) {
    throw const FormatException('Некорректный путь автозапуска');
  }
  // Exec quoting is decoded after the desktop entry's string escapes.
  final quoted = path
      .replaceAll('%', '%%')
      .replaceAllMapped(RegExp(r'["$\\\x60]'), (m) => '\\' + m[0]!)
      .replaceAll('\\', '\\\\');
  return '[Desktop Entry]\nType=Application\nName=World Desktop\nExec="$quoted"\nTerminal=false\n';
}

Future<bool> startup([bool? enabled]) async {
  if (Platform.isWindows) {
    return await native.invokeMethod<bool>('startup', enabled ?? 'read') ??
        false;
  }
  if (!Platform.isLinux) return false;
  final env = Platform.environment;
  final xdg = env['XDG_CONFIG_HOME'];
  final config = xdg != null && xdg.startsWith('/')
      ? xdg
      : '${env['HOME']}/.config';
  if (!config.startsWith('/')) throw StateError('Нет каталога настроек');
  final file = File(
    '$config/autostart/io.github.teri_farti.WorldDesktop.desktop',
  );
  final entry = startupEntry(env['APPIMAGE'] ?? Platform.resolvedExecutable);
  if (enabled == true) {
    await file.parent.create(recursive: true);
    final tmp = await file.parent.createTemp('wd-startup-');
    try {
      final draft = File('${tmp.path}/startup.desktop');
      await draft.writeAsString(entry, flush: true);
      await draft.rename(file.path);
    } finally {
      await tmp.delete(recursive: true);
    }
  } else if (enabled == false && await file.exists()) {
    await file.delete();
  }
  return await file.exists() && await file.readAsString() == entry;
}
