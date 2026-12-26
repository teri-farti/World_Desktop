/// Adapter to the generated crate::api bindings. Media stays on native surfaces.
abstract interface class Engine {
  int protocolVersion();
  Future<List<String>> diagnostics();
  Future<void> disconnect(String sessionId);
}
