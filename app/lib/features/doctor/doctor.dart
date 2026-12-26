import '../../core/ffi/engine.dart';

abstract interface class DoctorController {
  Future<List<String>> runPreflight();
}

class EngineDoctor implements DoctorController {
  const EngineDoctor(this.engine);
  final Engine engine;
  @override
  Future<List<String>> runPreflight() => engine.diagnostics();
}
