abstract interface class WorkspacesController {
  Future<String> createSandboxedSeat(int displayId);
  Future<int> createMonitor(int width, int height, int hz);
  Future<void> joinCouch(String seat, int slot);
  Future<void> swapPlayers(String seat, int first, int second);
  Future<void> sendActiveWindow(int displayId);
  void bindTransferHotkey(String shortcut);
}
