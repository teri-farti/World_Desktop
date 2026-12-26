import '../../core/state/session_store.dart';

typedef StageStats = ({
  int captureUs,
  int encodeUs,
  int rttUs,
  int jitterUs,
  int decodeUs,
  int renderUs,
  int kbps,
  String abrReason,
});

abstract interface class SessionController {
  Stream<Map<String, StreamView>> get active;
  Stream<StageStats> telemetry(String sessionId);
  void pointer(String sessionId, double x, double y, {Duration? markLifetime});
  Future<void> requestControl(String sessionId);
  Future<void> handOver(String sessionId, String? peer);
  Future<void> stopCapture(String sessionId);
}
