import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import 'generated/api.dart' as api;
import 'generated/frb_generated.dart';

const native = MethodChannel('world.desktop/native');
Future<Directory> initialize() async {
  final env = Platform.environment;

  final home = Platform.isAndroid
      ? await native.invokeMethod<String>('vault')
      : Platform.isWindows
      ? env['LOCALAPPDATA']
      : env['XDG_DATA_HOME'] ?? '${env['HOME']}/.local/share';
  if (home == null) throw StateError('Домашний каталог недоступен');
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
  if (api.protocolVersion() != 1)
    throw StateError('Несовместимая версия wd-ffi');
  return dir;
}
