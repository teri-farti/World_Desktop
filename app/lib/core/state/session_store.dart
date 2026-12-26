import 'package:flutter/foundation.dart';

typedef StreamView = ({
  String host,
  String peer,
  String target,
  int textureId,
  bool mic,
});

class SessionStore extends ValueNotifier<Map<String, StreamView>> {
  SessionStore() : super(const {});
}
