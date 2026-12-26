import '../../core/state/permissions.dart';

abstract interface class InvitesController {
  Future<String> issueOnce(
    String target,
    DateTime expiresUtc,
    Set<Right> rights,
  );
  Future<void> redeem(String code);
  Future<void> revoke(String inviteId);
}
