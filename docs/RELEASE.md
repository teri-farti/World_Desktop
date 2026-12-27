# Сборка релиза

Нужны Git, Python 3.10+, stable Rust с rustfmt и clippy, Flutter 3.50.4, CMake и C/C++ toolchain. Из корня проекта установите инструменты. Проверьте версии через `flutter doctor -v` и `rustup show`.

```sh
cargo install cargo-expand --locked
cargo install flutter_rust_bridge_codegen --version 2.11.1 --locked
```

Команды из [README](../README.md#release-builds) обновляют биндинги перед сборкой клиента. Генератор разрешает расширение макросов только для wd_ffi в дочернем процессе. Проверяйте изменения в Git. Сервер не требует Flutter и собирается в target/release. Linux и Windows собирайте на целевой ОС. С macOS доступны генерация, сервер и Android.

## Windows x64

Установите Visual Studio 2022 с Desktop development with C++, Windows SDK, C++ CMake tools, Inno Setup 6 и автономный ffmpeg.exe в PATH. Для нестандартного каталога задайте WD_CRT_DIR с DLL Microsoft.VC143.CRT x64. При нескольких установках VS задайте `$env:CMAKE_GENERATOR='Visual Studio 17 2022'` перед первой сборкой. Если в rustup есть aarch64-pc-windows-msvc, нужен и MSVC ARM64 для cargo check. Инсталлятор и ZIP предназначены для x64.

Запустите `pwsh -File scripts/build.ps1 windows`. В чистой VM проверьте установку, запуск и удаление. Для частной сети мастер предлагает входящий UDP 7777 с локальной подсети и исходящий UDP 9. Пробуждение также требует поддержки сетевой карты и прошивки. Для другого порта измените правило. Установщик ограничивает запись в каталог программы администраторами и SYSTEM. Отдельные профили AppContainer создаёт ядро при запуске гостя.

Мастер проверяет имена PnP и предлагает локальные подписанные установщики. Проверяйте издателя. Настройте [WD_VDD_CLI и GamepadBackend](../drivers/windows-vdd/README.md) и [WD_AUDIO_DEVICES](AUDIO.md). Драйверы в комплект не входят. Пункт службы рассчитан на отдельный подписанный автономный SCM-совместимый WorldDesktopHost.exe для LocalService с автозапуском. В проекте нет реализации такого агента, поэтому подключение до входа и после WoL без внешнего агента недоступно. Запуск GUI как службы не поддерживается.

## Linux Ubuntu 24.04 amd64 или arm64

```sh
sudo apt install build-essential clang cmake ninja-build pkg-config libgtk-3-dev libepoxy-dev libx11-dev libavcodec-dev libavutil-dev libdrm-dev libopus-dev libpipewire-0.3-dev dpkg-dev ffmpeg
# Установите appimagetool под архитектуру хоста в PATH.
bash scripts/build.sh linux
sudo apt install ./dist/world-desktop-$(dpkg --print-architecture).deb
sudo usermod -aG wd-input,render "$USER"
```

Добавляйте только доверенного владельца. Выйдите и войдите в сеанс, запустите `world-desktop`. Для автозапуска выполните `systemctl --user enable --now world-desktop.service`. Первый запуск показывает отчёт wd-doctor через Zenity. Повторная проверка — `wd-doctor --strict`. Для отдельного места зарезервирован wd-seat-1. Дополнительные UID, авторизация transient services и зависимости композитора описаны в [инструкции](../drivers/linux-seat/README.md). Не выдавайте гостям группы хоста. Пакет сохраняет UID при удалении для защиты оставшихся файлов.

Для AppImage выполните `chmod +x dist/*.AppImage`. Образ содержит Flutter и Rust. Ему нужны совместимые GTK, PipeWire, FFmpeg, Opus, libavcodec, libavutil, libdrm и Secret Service на хосте. Системные изменения выполняет только .deb. Для ручной установки используйте правила из packaging/linux и slice из drivers/linux-seat.

## Android

Установите JDK 17+, Android SDK с Command-line Tools (latest), build-tools и platform-tools, NDK 28.2.13676358, CMake и Ninja. Задайте ANDROID_HOME и ANDROID_NDK_HOME. Выполните `cargo install cargo-ndk --version 4.1.2 --locked`. Скопируйте app/android/key.properties.example в app/android/key.properties, укажите upload key и пароли. Используйте прямые слеши для пути Windows. Можно указать внешний файл через WD_KEY_PROPERTIES. Выполните `pwsh -File scripts/build.ps1 android` или `bash scripts/build.sh android`. Скрипт проверяет подписи и библиотеки обоих ABI и сохраняет отдельные wd-doctor-arm64-v8a и wd-doctor-armeabi-v7a для adb shell. Opus линкуется статически. Oboe и libc++ поставляются в APK, текущий аудиобэкенд вызывает AAudio напрямую. Проверьте обе архитектуры на устройствах с API 30+. Для выбора одного из нескольких USB-устройств задайте ANDROID_SERIAL. Удаление проброса — `adb reverse --remove tcp:7777`.

## Публикация

Для GitHub Actions задайте секреты ANDROID_KEYSTORE_BASE64 и ANDROID_KEY_PROPERTIES_BASE64 с содержимым keystore и файла properties в Base64. Путь storeFile задаёт CI. Обновите версию и build number в app/pubspec.yaml перед тегом vX.Y.Z. После успешных проверок и сборок workflow публикует файлы и SHA256SUMS в GitHub Releases. Образ сервера импортируется через `docker load -i wd-signaling-image.tar.gz`. Windows-файлы не подписываются. Перед распространением проверьте права на поставку и лицензии конкретных сборок FFmpeg, CRT и драйверов.
