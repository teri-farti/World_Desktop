enum GyroTarget { dualShock4, relativeMouse }

abstract interface class ControlsController {
  void moveButton(String layout, String button, double x, double y);
  void configureGyro(GyroTarget target, double sensitivity, double smoothing);
}
