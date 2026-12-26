abstract interface class AuditLogController {
  Stream<String> readLocal(String sessionId);
  Future<bool> verifyChain();
}
