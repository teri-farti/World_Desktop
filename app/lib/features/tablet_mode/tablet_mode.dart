enum LinkType { usbAdbReverse, bluetooth, lan, internet }

abstract interface class TabletModeController {
  Future<void> extendDisplay(LinkType link, int displayId);
  void pen(
    double x,
    double y,
    double pressure,
    double tiltX,
    double tiltY,
    bool hover,
  );
}
