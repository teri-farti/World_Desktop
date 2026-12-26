import '../../core/state/permissions.dart';

abstract interface class ContactsController {
  Future<void> assign(String deviceId, Tier tier);
  Future<void> setRight(
    String deviceId,
    String target,
    Right right,
    bool enabled,
  );
}
