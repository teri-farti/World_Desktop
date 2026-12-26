# Linux seat templates

Review before installation. Provision a distinct unprivileged user per instance. The example broker path is reserved. The slice shares resource limits across guests. Isolation requires the service namespaces, per-seat compositor sockets and a separate PipeWire sink. Pass only approved render handles through the broker. Keep uinput restricted to the trusted input broker. A global virtual keyboard on the owner seat breaks isolation.
