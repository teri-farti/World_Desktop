abstract interface class SettingsController {
  void setVideo(String codec, int fps, int kbps, bool adaptive);
  void setAudio(bool aec, bool rnnoise, bool pushToTalk);
  void setWakeRelay(String? deviceId);
  void requireVerifiedPeer(bool enabled);
}
