# World Desktop

![Rust](https://img.shields.io/badge/Rust-000000?style=flat&logo=rust&logoColor=white)
![Flutter](https://img.shields.io/badge/Flutter-02569B?style=flat&logo=flutter&logoColor=white)
![Remote Desktop](https://img.shields.io/badge/Remote%20Desktop-8A2BE2?style=flat)
![Multi-Seat](https://img.shields.io/badge/Multi--Seat%20%26%20Virtual%20Desktops-00A896?style=flat)
![Ultra-Low Latency](https://img.shields.io/badge/Ultra--Low%20Latency-E63946?style=flat)
![Windows 10/11](https://img.shields.io/badge/Windows%2010%2F11-0078D6?style=flat&logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-FCC624?style=flat&logo=linux&logoColor=black)
![Android](https://img.shields.io/badge/Android-3DDC84?style=flat&logo=android&logoColor=white)
![In Development](https://img.shields.io/badge/In%20Development-FFA500?style=flat)

Cross-platform, ultra-low-latency remote desktop, game/application streaming, and isolated virtual workspace (Multi-Seat) platform for **Windows**, **Linux**, and **Android**. Built with a high-performance **Rust** core and a **Flutter** UI for complete control over video, audio, input, virtual displays, multi-PC sessions, and granular access permissions.

---

## Features

### Isolated Virtual Desktops & Multi-Seat (Single PC)
* **Play & work simultaneously on one PC:** Spin up isolated virtual desktops with dedicated virtual monitors, independent input routing, and separate audio buses — so one person can work on the physical display while another plays a game or works remotely on the same machine without stealing window focus, cursor, or sound.
* **Dynamic virtual displays:** Automatically create virtual monitors (Windows IddCx / Virtual Display Driver & Linux headless Wayland/`gamescope` outputs) matched to the exact resolution and refresh rate of the connecting client (including mobile aspect ratios).
* **App launch & window transfer:** Launch games/apps directly inside an isolated workspace or move already open windows between physical and virtual displays.

### Access Control & Accountless Mode
* **Account-based access tiers:** Organize devices and contacts into **Own Devices**, **Close Friends**, and **Friends**, with fully customizable permission matrices per group or individual device — including restricting guests strictly to an isolated virtual workspace without exposing the host's main desktop.
* **No-account quick connect:** Every device gets a unique cryptographic **Device ID** for instant peer-to-peer connections with PIN protection and restricted guest permissions.
* **End-to-end encryption:** All video, audio, and control streams are encrypted with modern E2EE protocols.

### Ultra-Low-Latency Streaming
* **Hardware acceleration:** Native capture and zero-copy encoding/decoding via DXGI / Windows Graphics Capture, PipeWire / DMA-BUF / X11, NVENC, AMF, Intel QSV, VA-API, and Android MediaCodec.
* **Full stream control:** Configure resolution, FPS (30–240 Hz), bitrate, codec (H.264 / HEVC / AV1), and color space on the fly.
* **Real-time Adaptive Bitrate (ABR):** Automatically adjusts bitrate, frame rate, and resolution scaling during active sessions without dropping the connection.

### Multi-Session & Application Isolation
* **Multi-PC workspace:** Connect to multiple host machines (or multiple virtual desktops on one host) simultaneously from a single client with split-screen layouts and independent input routing.
* **Per-app & per-monitor streaming:** Share full physical displays, virtual workspaces, or specific already-running windows and games — isolating video, input, and application audio.

### Deep Input Emulation & Control Builder
* **Full virtual peripherals:** Keyboard (layout-independent scancodes), Mouse (absolute desktop, raw relative 3D gaming mode, and isolated virtual cursor), and virtual Gamepads (Xbox 360 / DualShock 4 via ViGEmBus & `uinput`).
* **Input Guard:** Prevents remote keyboard/mouse events inside a virtual workspace from leaking into the host user's active windows.
* **Visual layout editor (Android & PC):** Place, resize, and customize on-screen buttons, joysticks, touchpads, macros, deadzones, and key remappings right over a live stream. Save and share profiles as JSON.

### Session Stability & Wake-on-LAN
* **Background-safe on Android:** Persistent Foreground Service keeps connections alive when switching apps or locking the screen, resuming instantly via keyframe request and QUIC connection migration.
* **Game-safe disconnects on Host:** Watchdog safely releases held keys/buttons and keeps virtual workspaces, games, and virtual controllers alive during a configurable grace period so games never crash or get stuck inputs on disconnect.
* **Wake-on-LAN (Local & Relayed):** Wake sleeping PCs directly over LAN or remotely through another online device on your network.

### Low-Latency & Isolated Audio
* **Opus audio pipeline:** Sub-10ms framing with adaptive jitter buffering, packet loss concealment (PLC/FEC), and A/V sync.
* **Multi-Seat & per-app audio isolation:** Route each virtual desktop or isolated game through its own virtual audio sink/source (WASAPI Process Loopback / Virtual Audio Driver on Windows, per-workspace PipeWire sinks on Linux), forward microphones independently, and mix audio across multiple connected sessions.

---

## Access Tiers Overview

| Permission | Own Device | Close Friends | Friends | Device ID (Guest) |
| :--- | :---: | :---: | :---: | :---: |
| Full Physical Desktop & Multi-Monitor | Configurable | Configurable | Configurable | Restricted |
| Isolated Virtual Desktop (Multi-Seat) | Yes | Configurable | Configurable | Configurable |
| Specific Open App / Game Isolation | Yes | Yes | Yes | Yes |
| Keyboard & Mouse Input | Configurable | Configurable | Configurable | Configurable |
| Virtual Gamepad Slot | Configurable | Configurable | Configurable | Configurable |
| Isolated Audio & Mic Passthrough | Configurable | Configurable | Configurable | Configurable |
| Wake-on-LAN & Power Control | Yes | Optional | No | No |
| Auto-Accept Connection | Yes | Optional | No | PIN Required |

---

## Architecture

```text
world-desktop/
├── core/                  # Rust workspace (capture, workspaces, codecs, network, input, audio, FFI)
│   ├── wd-protocol/       # Wire schemas, permissions, stream & workspace profiles
│   ├── wd-crypto/         # Device IDs, key exchange, E2EE
│   ├── wd-net/            # Low-latency QUIC/WebRTC transport, ABR, Wake-on-LAN
│   ├── wd-workspace/      # Virtual displays & isolated Multi-Seat desktops (Windows/Linux)
│   ├── wd-capture/        # DXGI/WGC (Windows), PipeWire/DMA-BUF/X11 (Linux), MediaCodec (Android)
│   ├── wd-codec/          # NVENC, AMF, QSV, VA-API, software fallback
│   ├── wd-input/          # Virtual keyboard, mouse, ViGEmBus / uinput gamepads, Input Guard
│   ├── wd-audio/          # Opus, WASAPI per-app loopback, PipeWire virtual sinks, AAudio/Oboe
│   ├── wd-session/        # Multi-PC & Multi-Workspace session manager + disconnect watchdog
│   └── wd-ffi/            # flutter_rust_bridge bindings
├── drivers/               # Virtual Display (IddCx), virtual audio & Linux seat/udev configs
├── server/                # Signaling, auth, contacts, STUN/TURN & WoL relay
├── app/                   # Flutter client, workspace manager & visual control builder
└── scripts/               # Cross-platform build & packaging scripts
```

---

## Getting Started

### Prerequisites
* **Rust** (stable toolchain + `cargo-ndk` for Android)
* **Flutter SDK** (Windows, Linux, and Android targets)
* **Windows Host:** [ViGEmBus](https://github.com/nefarius/ViGEmBus) (virtual gamepads), Virtual Display Driver (IddCx) & Virtual Audio Driver for isolated Multi-Seat workspaces
* **Linux Host:** PipeWire, VA-API, `gamescope` / headless Wayland compositor, and `/dev/uinput` permissions

### Build Locally

```bash
# Clone the repository
git clone [https://github.com/teri-farti/world-desktop.git](https://github.com/teri-farti/world-desktop.git)
cd world-desktop

# Build Rust core
cargo build --workspace --release

# Run Flutter app (Windows / Linux / Android)
cd app
flutter pub get
flutter run -d windows   # or linux / android
```

### Self-Hosted Signaling Server

```bash
cd server
cp .env.example .env
docker compose up -d
```

---

## Support my projects

If you want to support the development, here are my crypto addresses:

![EVM](https://img.shields.io/badge/EVM%20(ETH%20%7C%20USDT%20%7C%20BNB%20%7C%20MATIC)-627EEA?style=flat&logo=ethereum&logoColor=white)  
`0x7a6D3A943fb0b83aeF9adfA01899a175daecbBBF`

![Solana](https://img.shields.io/badge/Solana%20(SOL)-9945FF?style=flat&logo=solana&logoColor=white)  
`3CAUvQYbE4kKQvaVErHvxBMPCxvvRYsYt4FpvdUZsYTq`

![TON](https://img.shields.io/badge/TON-0098EA?style=flat&logo=ton&logoColor=white)  
`UQDogqc3a9oA5nD5PUSBtkTqkOVMgHwLx5zGIYFQosZ68SBQ`

![TRON](https://img.shields.io/badge/TRON%20(TRC20)-EF0027?style=flat&logo=tron&logoColor=white)  
`TM8YHpAs9HUFF6MAPvukdUxqax233nRBQZ`

![Stellar](https://img.shields.io/badge/Stellar%20(XLM)-000000?style=flat&logo=stellar&logoColor=white)  
`GAQJG6576Q6OR3HPB6JDFN4K7VF4QH5YBLM6MXKZEEWKLNO6LJ72BQAZ`

![Bitcoin](https://img.shields.io/badge/Bitcoin%20(BTC)-F7931A?style=flat&logo=bitcoin&logoColor=white)  
`bc1qvu9vu6s9snfs5n7cytf2hqhkasg9qamwcyumpq`

---

**teri-farti — tf_game**

[![Website](https://img.shields.io/badge/Website-000000?style=flat&logo=googlechrome&logoColor=white)](https://teri-farti.github.io/tf_game_page/)
[![GitHub](https://img.shields.io/badge/GitHub-181717?style=flat&logo=github&logoColor=white)](https://github.com/teri-farti)
