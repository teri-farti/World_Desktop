import 'dart:ffi';
import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:world_desktop/core/ffi/generated/api.dart' as api;
import 'package:world_desktop/core/ffi/generated/frb_generated.dart';

void main() {
  final library = Platform.environment['WD_FFI_LIBRARY'];
  test('native bridge checks version and rejects malformed IDs', () async {
    final ffi = DynamicLibrary.open(library!);
    expect(ffi.providesSymbol('wd_texture_submit'), isTrue);
    await RustLib.init(externalLibrary: ExternalLibrary.open(library));
    addTearDown(RustLib.dispose);
    expect(api.protocolVersion(), 2);
    await expectLater(
      api.audioConfig(
        sessionId: '00' * 16,
        profile: '{"listen":true,"profile":{}}',
      ),
      throwsA('Session has ended'),
    );
    await expectLater(
      api.disconnect(sessionId: 'invalid'),
      throwsA(isA<String>()),
    );
    await expectLater(api.indicators(), throwsA(isA<String>()));
    await expectLater(
      api.takeFrame(sessionId: '00' * 16, frame: BigInt.one),
      throwsA('Disconnected'),
    );
    await expectLater(
      api.framePresented(sessionId: '00' * 16, frame: BigInt.one),
      throwsA('Disconnected'),
    );
  }, skip: library == null);
}
