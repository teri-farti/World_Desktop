import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import 'generated/api.dart' as api;
import 'generated/frb_generated.dart';

String? linuxDataHome(Map<String, String> env) {
  final xdg = env['XDG_DATA_HOME'];
  if (xdg != null && xdg.startsWith('/')) return xdg;
  final home = env['HOME'];
  return home != null && home.startsWith('/') ? '$home/.local/share' : null;
}

const native = MethodChannel('world.desktop/native');
Future<Directory> initialize() async {
  final env = Platform.environment;

  final home = Platform.isAndroid
      ? await native.invokeMethod<String>('vault')
      : Platform.isWindows
      ? env['LOCALAPPDATA']
      : linuxDataHome(env);
  if (home == null || home.isEmpty || !Directory(home).isAbsolute) {
    throw StateError('Домашний каталог недоступен');
  }
  final dir = await Directory('$home/WorldDesktop').create(recursive: true);
  if (Platform.isLinux) {
    final result = await Process.run('chmod', ['700', dir.path]);
    if (result.exitCode != 0)
      throw StateError('Проверьте права на каталог журнала');
  }
  final file = Platform.isWindows ? 'wd_ffi.dll' : 'libwd_ffi.so';
  final path = Platform.isAndroid
      ? file
      : '${File(Platform.resolvedExecutable).parent.path}/${Platform.isLinux ? 'lib/' : ''}$file';
  await RustLib.init(
    externalLibrary: ExternalLibrary.open(env['WD_FFI_LIBRARY'] ?? path),
  );
  if (api.protocolVersion() != 2)
    throw StateError('Несовместимая версия wd-ffi');
  return dir;
}
