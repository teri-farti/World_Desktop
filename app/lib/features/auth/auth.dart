abstract interface class AuthController {
  Future<void> signIn(String account);
  Future<void> connectById(String deviceId, String pin);
  Future<void> confirmKeyChange(
    String deviceId,
    String oldFingerprint,
    String newFingerprint,
  );
}
