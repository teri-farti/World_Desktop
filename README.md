# <img src="assets/branding/64.png" width="40" height="40" alt=""> World Desktop

![Rust](https://img.shields.io/badge/Rust-000000?style=flat&logo=rust&logoColor=white)
![Flutter](https://img.shields.io/badge/Flutter-02569B?style=flat&logo=flutter&logoColor=white)
![Remote Desktop](https://img.shields.io/badge/Remote%20Desktop-8A2BE2?style=flat)
![Multi-Seat](https://img.shields.io/badge/Multi--Seat%20%26%20Co--op-00A896?style=flat)
![Zero-Knowledge](https://img.shields.io/badge/Zero--Knowledge%20E2EE-1D3557?style=flat)
![Ultra-Low Latency](https://img.shields.io/badge/Ultra--Low%20Latency-E63946?style=flat)
![Windows 10/11](https://img.shields.io/badge/Windows%2010%2F11-0078D6?style=flat&logo=windows&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-333333?style=flat&logo=linux&logoColor=white)
![Android](https://img.shields.io/badge/Android-3DDC84?style=flat&logo=android&logoColor=white)
[![Release v1.6.2](https://img.shields.io/badge/Release%20v1.6.2-brightgreen?style=flat)](https://github.com/teri-farti/World_Desktop/releases/tag/v1.6.2)

Cross-platform, ultra-low-latency remote desktop, game/application streaming, **Virtual Couch Co-op**, **Second Monitor / Graphics Tablet**, and isolated **Multi-Seat Virtual Workspaces** for **Windows**, **Linux**, and **Android**. Built with a high-performance **Rust** core, a **Zero-Knowledge** signaling server, and a **Flutter** UI.

---

**[Download World Desktop v1.6.2](https://github.com/teri-farti/World_Desktop/releases/tag/v1.6.2)** · [What's new](CHANGELOG.md)

Rust implements authenticated peer connections, encrypted signaling, local audit, media and input adapters. The [Flutter application](app/README.md) connects to wd-ffi and includes Android, Windows and Linux runners. The feature list below describes the product roadmap. Read the [runtime guide and current limits](docs/RUNTIME.md) before testing with other people. [Audio setup](docs/AUDIO.md) covers device requirements, permissions and the v2 protocol. End-to-end latency and device compatibility need hardware validation.

[Architecture](docs/ARCHITECTURE.md) · [Security model](docs/SECURITY_MODEL.md) · [Permissions](docs/PERMISSIONS_MATRIX.md)

## Start here · Быстрый старт

| Platform | Download and setup |
| --- | --- |
| Windows x64 | [Setup](https://github.com/teri-farti/World_Desktop/releases/download/v1.6.2/WorldDesktop-1.6.2-windows-x64-setup.exe) or [portable ZIP](https://github.com/teri-farti/World_Desktop/releases/download/v1.6.2/WorldDesktop-1.6.2-windows-x64-portable.zip). Extract the entire ZIP into a writable folder. Both builds include FFmpeg and the Visual C++ runtime. |
| Linux | Ubuntu 24.04 [amd64](https://github.com/teri-farti/World_Desktop/releases/download/v1.6.2/world-desktop-1.6.2-amd64.deb) or [arm64](https://github.com/teri-farti/World_Desktop/releases/download/v1.6.2/world-desktop-1.6.2-arm64.deb). Run `sudo apt install ./world-desktop-1.6.2-$(dpkg --print-architecture).deb`. [AppImages](https://github.com/teri-farti/World_Desktop/releases/tag/v1.6.2) offer dependency setup on apt desktops with polkit. |
| Android 11+ client | [ARM64 APK](https://github.com/teri-farti/World_Desktop/releases/download/v1.6.2/WorldDesktop-1.6.2-android-arm64-v8a.apk) or [ARMv7 APK](https://github.com/teri-farti/World_Desktop/releases/download/v1.6.2/WorldDesktop-1.6.2-android-armeabi-v7a.apk). Native libraries are included. |

For persistent access, exchange device cards and verify fingerprints on both sides. On the host, select **Contacts → Own devices → Permissions**, choose a screen and enable **Always allow without PIN**. Connect over TCP with **Trusted device**. Enable **Start at login** in Settings if needed. The current UI is in Russian.

### Обновление и управление на телефоне

Установите v1.6.2 поверх старой версии на обоих устройствах. На Windows сначала выберите «Завершить сеансы и выйти» в меню значка в трее. На Android выберите APK той же архитектуры и нажмите «Обновить». Не удаляйте приложение и не очищайте данные. После перезапуска выберите сохранённый ПК. При прежних ключах, разрешениях и сетевом адресе новый QR не нужен.

На телефоне поток открывается горизонтально на весь экран. Стрелка снизу справа открывает панель. Нажмите на спидометр для статистики или выберите **Вписать → Растянуть на весь экран**. Масштаб меняется двумя пальцами прямо в режиме ввода. Для возврата к исходному масштабу снова выберите режим отображения. Для выхода из полноэкранного режима нажмите «Назад».

Откройте **Настройки → Экранный геймпад → Профили**. Добавьте набор «Геймпад» или «WASD и мышь». В разделе «Настроить кнопки» нажмите + для нового элемента. Тап открывает выбор действия, формы и размера. Перетаскивание меняет положение. Изменения автоматически сохраняются в выбранном профиле. Доступны 16 профилей до 160 элементов каждый. Прежняя раскладка находится в профиле «Основной». Переключать наборы можно и через значок слоёв в сеансе.

Для ввода нужны права на соответствующее устройство. В Windows проверьте **Контакты → Мои устройства → Права** для телефона. Для виртуального геймпада требуется рабочий драйвер ViGEmBus. Обновите ПК и телефон до 1.6.2 для синхронизации курсора на физическом и дополнительном мониторах. Если Windows скрывает указатель или он на другом экране, стрелка на телефоне пропадает.

### Один ПК и два телефона

1. На Windows откройте **Телефон как монитор**. Для второго и третьего мониторов нужен Parsec VDD из компонентов установки. Выберите **Дополнительный монитор** или запустите игру в обычном окне и выберите **Игра на новом мониторе**. Режим **Только окно** работает без VDD и требует фокуса для ввода.
2. На месте 2 нажмите **Добавить телефон**. Выберите сеть ПК или USB. Для USB используйте кабель с передачей данных, включите отладку по USB, подтвердите свой ПК и выберите серийный номер телефона. Включите нужные устройства ввода и звук. Для одного экрана отключите ввод. Нажмите **Показать QR**.
3. На телефоне нажмите **Сканировать QR** и сверьте ключ ПК. На ПК сверьте ключ телефона и подтвердите запрос. Когда появится **Приём открыт**, нажмите **Подключиться** на телефоне. Для ввода нажмите **Передать управление** на ПК.
4. Если видите пустой рабочий стол, нажмите **Перенести окно** на карточке монитора и выберите приложение. Коснитесь окна на телефоне, чтобы ввести текст. Повторите настройку на месте 3 со вторым телефоном.

**Три удалённых ПК.** На первом играйте через обычное подключение с компьютера. На двух остальных выберите **World Desktop • экран этого ПК** и создайте по сетевому QR. Каждый телефон может подключиться напрямую. Если оба подключены кабелями к основному компьютеру, на нём выберите **Другой ПК через USB этого компьютера**. Вставьте код с нужного удалённого ПК, выберите телефон и сканируйте появившийся QR этим телефоном. Подтверждение и выдача управления остаются на удалённом ПК. Мост передаёт поток без перекодирования.

**Границы режима.** Используйте экранные кнопки или подключите к телефону мышь, клавиатуру, геймпад и наушники. Дополнительные мониторы в одном сеансе Windows делят клавиатуру и курсор. Управление рабочим столом можно передать только одному телефону одновременно. Для параллельной игры выберите отдельные игры, принимающие оконные сообщения в фоне, либо разные удалённые ПК. Слоты ViGEmBus общие для игр на одном хосте. Звук перенесённого окна захватывается по процессу и может также воспроизводиться на ПК. Изолированная песочница предназначена для совместимых приложений с отдельными аудиокабелями.

### Свои устройства без PIN

**Работа в фоне.** На Windows включите «Настройки → Запускать при входе в систему». После обновления со старой версии переключите этот пункт заново. Крестик скроет окно в трей. Левый клик по значку откроет окно, правый покажет команду «Завершить сеансы и выйти». На Android в активном сеансе нажмите «Свернуть без отключения». Вернуться можно через уведомление или значок приложения. Удаление задачи из недавних завершает сеанс. После принудительной остановки или перезагрузки подключитесь заново.

1. **На всех трёх устройствах** установите World Desktop 1.6.2. Для подключения через интернет войдите в один аккаунт [Tailscale](https://tailscale.com/download) на каждом устройстве. В установщике Windows отметьте **Tailscale**. Проброс портов на роутере не нужен.
2. **На основном ПК** нажмите **Начать настройку → Принимать подключения → Tailscale → Создать код ПК**. Оставьте окно открытым. Для работы только дома можно выбрать домашнюю сеть.
3. **На телефоне** нажмите **Сканировать QR** и наведите камеру на код ПК. Нажмите **Сверить и отправить запрос** и сравните отпечаток с экраном ПК. Код действует пять минут и принимает один ответ. Без камеры выберите **Начать настройку → Подключиться к ПК** и вставьте код.
4. **На основном ПК** выберите монитор. Для управления Windows включите **Управлять без подтверждения**. По желанию добавьте звук, файлы и запуск при входе. Нажмите **Разрешить управление** и сверьте отпечаток телефона. Когда увидите **Приём открыт**, нажмите **Подключиться** на телефоне.
5. **Для второго ПК** нажмите **Добавить устройство** на основном ПК и повторите шаги 2–4 с новым кодом. В следующий раз нажмите имя ПК в **Моих устройствах**. Для доступа в обратную сторону поменяйте роли и повторите настройку.

**Как включить ПК удалённо.** Откройте **Как включить ПК** на главном экране. Для пробуждения через интернет оставьте второй ПК включённым в той же домашней сети. Подключите к нему телефон как своё устройство с управлением. В правах телефона на втором ПК сохраните MAC проводной карты основного ПК. На телефоне подключитесь ко второму ПК и нажмите **Разбудить другой ПК**. Для проверки заранее усыпите основной ПК и отключите Wi-Fi на телефоне.

Пробуждение зависит от Wake-on-LAN на сетевой карте и настроек BIOS. После перезагрузки требуется вход в Windows. Защищённый экран и UAC недоступны. На Linux выберите один способ автозапуска без дублирующей службы systemd.

**Отозвать доступ** можно в карточке контакта. Это закроет приём и текущий сеанс. Смена ключа, группы или удаление контакта также сбрасывает допуск. **Остановить все сеансы** действует до следующего запуска хоста. Имя экрана должно оставаться уникальным. После изменения конфигурации мониторов проверьте выбор заново. Для окон, временных столов, PIN и приглашений разрешения остаются временными.

| Карточка устройства | Постоянный доступ | Автозапуск |
| --- | --- | --- |
| [![Пример QR с тестовым ключом](docs/screenshots/06-device-card.png)](docs/screenshots/06-device-card.png) | [![Выбор порта и доступа без PIN](docs/screenshots/07-own-device.png)](docs/screenshots/07-own-device.png) | [![Запуск при входе](docs/screenshots/08-startup.png)](docs/screenshots/08-startup.png) |

На снимках показаны демонстрационные данные. Нажмите на изображение, чтобы увеличить его.

### QR codes and downloads

The QR button shares the exact field value. Device cards carry a Device ID and public key. PIN codes appear only after you reveal the digits. Keep PIN, invite and session codes private. QR generation runs locally. Use an external scanner and paste the result into the matching field.

Windows Setup tests the bundled H.264 and Opus codecs and downloads [Android platform tools](https://developer.android.com/tools/releases/platform-tools), [Parsec VDD](drivers/windows-vdd/README.md), [VB-CABLE](https://vb-audio.com/Cable/), [VAC Lite](https://vac.muzychenko.net/en/download.htm) and [retired ViGEmBus](https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0) by default. The [downloader](packaging/windows/download.ps1) checks pinned SHA-256 values and runs `adb version`. The client uses adb directly from `extras/platform-tools`.

Interactive Setup checks for missing host drivers and verifies the Authenticode signature before offering each installer. Review the publisher and terms before accepting. VAC Lite is for private home use without income generation. For [virtual audio](docs/AUDIO.md), install both cables and approve their assignment. To finish after a reboot or retry a failed download, open **World Desktop - Components** from Start. Silent installs and portable builds only download the packages. Portable downloads run on first launch and can be repeated with `download.ps1` in the extracted folder. No certificates are imported.

Run **Диагностика** to check this machine. Optional devices and GPU encoders are reported separately. Use `wd-doctor --check-runtime` to test software H.264 and Opus, or `wd-doctor --strict` for the full hardware and network checks.

## Screenshots

| Connect and manage access | Stream and play |
| --- | --- |
| [![Dashboard with devices, contacts and quick connect](docs/screenshots/01-dashboard.png)](docs/screenshots/01-dashboard.png) **Dashboard** · Connect by Device ID or choose a saved contact. | [![Live H.264 stream and telemetry](docs/screenshots/02-stream-hud.png)](docs/screenshots/02-stream-hud.png) **Live session** · Inspect stage timings and adaptive bitrate, or stop sharing. |
| [![Virtual workspaces and controller slots](docs/screenshots/03-workspaces-coop.png)](docs/screenshots/03-workspaces-coop.png) **Workspaces** · Manage seats and swap players P1–P4. | [![Controller layout editor and gyroscope settings](docs/screenshots/04-controls-builder.png)](docs/screenshots/04-controls-builder.png) **Controls** · Arrange touch controls and configure the gyroscope. |
| [![Permission matrix, timed invitation and diagnostics](docs/screenshots/05-security-doctor.png)](docs/screenshots/05-security-doctor.png) **Host tools** · Limit access to a window, set an expiry and check device support. | Open any image for the full view. The [capture script](app/tool/screenshots.dart) renders the Flutter UI with example identities and groups three host panels in the Host tools image. The HUD shows a local encrypted H.264 loopback test. Timings depend on the machine and the test renderer. |

## Feature roadmap

### Isolated Virtual Desktops, Multi-Seat & Virtual Couch Co-op
* **Play & work simultaneously on one PC:** Spin up isolated virtual desktops with dedicated virtual monitors, independent input routing, and separate audio buses — one person works on the physical display while another plays or works remotely on the same machine without stealing focus, cursor, or sound.
* **Virtual Couch Co-op (Local Co-op over Network):** Host a split-screen game or multi-seat workspaces while connecting PC and Android players automatically receive virtual gamepad slots (P1–P4). Includes **live slot hot-swapping (`Player 1 ↔ Player 2`)** right from the overlay if a game picks up the wrong controller order.
* **Smart Window Transfer:** Press a global hotkey or tray button (**"Send active window to friend's session"**) to quickly share a browser, IDE, or game onto a virtual display without exposing your entire desktop.

### Second Monitor / Graphics Tablet & Mobile Gyroscope
* **Second Monitor / Graphics Tablet Mode:** Turn any Android tablet or phone into an extra virtual display over **USB (`adb reverse` for minimum latency)**, **Bluetooth**, **LAN**, or **Internet** — with full stylus passthrough (coordinates, pressure, tilt, hover, palm rejection).
* **Android Gyroscope Input:** Forward phone gyro data directly into virtual DualShock 4 motion axes (steering wheel / motion controls) or smooth relative mouse movement for aim assist.

### Access Control, Expiring Invites & Spectator Mode
* **Account tiers & accountless Device ID:** Organize contacts into **Own Devices**, **Close Friends**, and **Friends** with granular permission matrices — or connect without an account using a unique cryptographic **Device ID** and PIN.
* **One-Time Expiring Scoped Invites:** Generate links or short codes like *"2-hour access ONLY to the Blender window / ONLY to Workspace #2"* that automatically revoke upon expiration.
* **Spectator Mode & One-Click Handover:** Viewers watch the stream and draw temporary annotations or use a laser pointer on screen without hijacking the real mouse — ideal for pair programming and remote help, with instant control handover on demand.
* **Default Clipboard & File Guard:** Separate permission toggles for **text**, **images**, and **drag-and-drop files** (disabled by default for guests), plus an active filter preventing guests from pulling the host's main desktop clipboard.
* **Host Active Capture Indicator:** A compact, non-minimizable on-screen bar/border showing who is connected, which screen or window is being captured, and whether the microphone is active — with a one-click **instant kill-switch**.

### Security & Privacy Architecture
* **TOFU Key Pinning:** Peer public keys are stored locally in OS secure storage (**Windows Credential Manager**, **Linux Secret Service**, **Android Keystore**) and verified on every connection. If a known Device ID's key unexpectedly changes, the session is blocked until manual confirmation — neutralizing compromised-server MITM attacks.
* **Zero-Knowledge (Blind) Signaling Server:** The server only relays encrypted ICE/QUIC candidate envelopes and ephemeral routing tokens. It never stores session history, window names, app lists, or encryption keys.
* **Guest Workspace Process Sandbox:** Apps inside guest workspaces run under a separate unprivileged OS context (Windows Restricted Token / Linux dedicated UID + `systemd` slice) with zero access to the host owner's home folder, browser profiles, SSH keys, or crypto wallets.
* **Input Guard Shortcut Blocker:** Blocks dangerous system combinations (`Win+R`, `Ctrl+Shift+Esc`, `Alt+Tab`, `Win+X`, UAC dialogs) in guest sessions by default — preventing guests from spawning terminals over a single-window share.
* **Host-Side PIN Brute-Force Protection & Forward Secrecy:** Exponential backoff on failed PIN attempts is enforced directly on the host, paired with ephemeral per-session encryption keys.
* **Immutable Local Audit Log:** A local-only, hash-chained session log recording who connected, when, Device ID & key fingerprint, permissions used, transferred files, launched apps, and viewed window titles/sites — never uploaded to the cloud.

### Ultra-Low-Latency Streaming, Audio & Diagnostics
* **Hardware-accelerated pipeline & ABR:** Zero-copy capture/encode/decode (DXGI/WGC, PipeWire/DMA-BUF, NVENC, AMF, QSV, VA-API, Android MediaCodec) with full resolution, FPS (30–240 Hz), bitrate, and codec (H.264/HEVC/AV1) control plus real-time Adaptive Bitrate.
* **Live Stage-by-Stage Telemetry HUD:** Real-time overlay breaking down latency at every step — **Capture → Encode → Network (RTT + Jitter) → Decode → Render** — alongside the exact **ABR trigger reason** (packet loss, RTT spike, or encoder overload).
* **Isolated Low-Latency Audio:** 2.5/5/10 ms Opus frames with WASAPI per-app loopback / Virtual Audio routing (Windows), per-workspace PipeWire virtual sinks (Linux), AAudio (Android), mic passthrough with AEC/RNNoise/PTT, and multi-session mixing.
* **Background-Safe & Game-Safe Stability:** Android Foreground Service with QUIC connection migration keeps sessions alive when switching apps; host watchdog resets stuck inputs and keeps games/workspaces alive during a configurable grace period on disconnect.
* **Wake-on-LAN (Local & Relayed):** Wake sleeping PCs over local LAN or remotely via another online device on your network.
* **Environment Pre-Flight Check (`wd-doctor`):** CLI command and in-app screen that checks NVENC/AMF/QSV/VA-API, virtual display drivers, audio devices, gamepad backend, `/dev/uinput`, and NAT type before starting the host.

---

## Important Note on ViGEmBus (Windows)

> **Driver Status Notice:** The upstream [`nefarius/ViGEmBus`](https://github.com/nefarius/ViGEmBus) repository on GitHub was **archived and retired on November 2, 2023**.  
> Because of this, virtual controller emulation in `wd-input` is built behind an abstract **`GamepadBackend` trait** — ViGEmBus is treated strictly as a pluggable backend so a community replacement or custom World Desktop driver can be dropped in without rewriting the core.

---

## Access Tiers Overview

| Permission | Own Device | Close Friends | Friends | Device ID / Scoped Invite |
| :--- | :---: | :---: | :---: | :---: |
| Physical Desktop & Multi-Monitor | Configurable | Configurable | Configurable | Restricted |
| Isolated Virtual Desktop (Sandboxed) | Yes | Configurable | Configurable | Configurable |
| Specific Window / Game Share | Yes | Yes | Yes | Scoped / Timed |
| Spectator Mode (Pointer & Annotations) | Yes | Yes | Yes | Yes |
| Keyboard, Mouse, Stylus & Gyro Input | Configurable | Configurable | Configurable | Configurable |
| Virtual Couch Co-op Gamepad Slot | Yes | Yes | Yes | Configurable |
| Input Guard (Block `Win+R`, `Alt+Tab`, UAC) | Optional | Configurable | On by Default | Forced On |
| Clipboard (Text / Images) & Drag-Drop Files | Configurable | Separate Toggles | Off by Default | Off by Default |
| Isolated Audio & Mic Passthrough | Configurable | Configurable | Configurable | Configurable |
| Wake-on-LAN & Power Control | Yes | Optional | No | No |

---

## Architecture

```text
world-desktop/
├── core/                  # Rust workspace
│   ├── wd-protocol/       # Wire schemas, scoped invites, spectator pointer, stage telemetry
│   ├── wd-crypto/         # Device IDs, TOFU key pinning, forward secrecy, PIN rate-limiter
│   ├── wd-audit/          # Local-only tamper-evident (hash-chained) session audit log
│   ├── wd-net/            # QUIC/WebRTC, USB (adb reverse) & Bluetooth transport, ABR, WoL
│   ├── wd-workspace/      # Virtual displays, Multi-Seat desktops, guest OS process sandbox
│   ├── wd-capture/        # DXGI/WGC (Windows), PipeWire/DMA-BUF/X11 (Linux), MediaCodec
│   ├── wd-codec/          # NVENC, AMF, QSV, VA-API, software fallback
│   ├── wd-input/          # Abstract GamepadBackend, Couch Co-op swap, gyro, stylus, Input Guard
│   ├── wd-audio/          # Opus, WASAPI per-app loopback, PipeWire virtual sinks, AAudio
│   ├── wd-session/        # Multi-PC & Multi-Workspace manager, clipboard guard, watchdog
│   ├── wd-doctor/         # Pre-flight hardware, driver & NAT diagnostics (CLI + library)
│   └── wd-ffi/            # flutter_rust_bridge bindings
├── drivers/               # Windows VDD (IddCx) & Linux seat/sandbox/udev configs
├── server/                # Zero-Knowledge signaling, STUN/TURN & WoL relay
├── app/                   # Flutter client, host capture indicator, overlay & control builder
└── scripts/               # Cross-platform build, USB tablet helper & packaging scripts
```

---

## Getting Started

### Build and verify

Use stable Rust with rustfmt, clippy and a native C/C++ toolchain. Put FFmpeg with libx264 on PATH to exercise the media tests. The host adapters and Android bindings have additional [runtime dependencies](docs/RUNTIME.md).

```bash
cargo check --workspace --locked
cargo check --workspace --all-features --locked
cargo clippy --workspace --all-features --all-targets --locked -- -D warnings
cargo test --workspace --locked --features windows,linux,android
cargo run --locked -p wd-doctor
cargo build --locked -p wd-ffi
```

`cargo run --locked -p wd-signaling` starts the local relay on 127.0.0.1:8080 by default. See [server configuration](server/README.md).

```bash
cd app
flutter pub get
flutter analyze
flutter test
```

Set `WD_FFI_LIBRARY` to the absolute path of the built desktop library to include the native bridge test. The generated Rust and Dart files are committed. Regenerate them with `python scripts/generate_bridge.py` from the repository root using flutter_rust_bridge_codegen 2.11.1 and cargo-expand.

---

## Release builds

Install the prerequisites in [the packaging guide](docs/RELEASE.md), including Python 3, Flutter and Rust. Client builds use the checked-in bindings. From the repository root run the command for your host.

| Output | Command |
| --- | --- |
| Windows x64 portable ZIP and Inno Setup | `pwsh -File scripts/build.ps1 windows` |
| Linux x64 or arm64 AppImage and Debian package | `bash scripts/build.sh linux` |
| Signed ARMv7 and ARM64 APKs and AAB | `bash scripts/build.sh android` or `pwsh -File scripts/build.ps1 android` |
| Signaling binary | `bash scripts/build.sh server` |
| Regenerate bindings only | `bash scripts/build.sh bridge` or `pwsh -File scripts/build.ps1 bridge` |

Client artifacts go to `dist/`. For a tablet, authorize USB debugging and run `bash scripts/usb-tablet-connect.sh 7777` or `pwsh -File scripts/usb-tablet-connect.ps1 7777`. Connect to `127.0.0.1:7777` over USB. See [self-hosted signaling](server/README.md) for Docker Compose and TLS.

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
