#!/usr/bin/env bash
set -euo pipefail
port=${1:-7777}
[[ $port =~ ^[1-9][0-9]{0,4}$ && $port -le 65535 ]] || exit 2
adb reverse "tcp:$port" "tcp:$port"
echo "USB 127.0.0.1:$port"
