# Сборка релиза

Нужны Git, Python 3.10+, stable Rust с rustfmt и clippy, Flutter 3.50.4, CMake и C/C++ toolchain. Проверьте версии через `flutter doctor -v` и `rustup show`. Только для обновления биндингов понадобятся дополнительные инструменты.

```sh
cargo install cargo-expand --locked
cargo install flutter_rust_bridge_codegen --version 2.11.1 --locked
```

Команды из [README](../README.md#release-builds) используют биндинги из Git. После изменения API выполните `python scripts/build.py bridge` и проверьте изменения. Генератор разрешает расширение макросов только для wd_ffi в дочернем процессе. Сервер не требует Flutter и собирается в target/release. Linux и Windows собирайте на целевой ОС. С macOS доступны генерация, сервер и Android.

## Windows x64

Для проверки интернет-доступа войдите в Tailscale до установки и отметьте задачу Tailscale в мастере. Правило WorldDesktop-Tailscale ограничено исполняемым файлом, интерфейсом Tailscale, диапазоном 100.64.0.0/10 и TCP 7777 и 7778. Создайте два кода по очереди, сверьте оба отпечатка и проверьте повторное подключение телефона и второго ПК после перезапуска. Проверьте подключение Android через мобильную сеть, отзыв управления и удаление правила при деинсталляции.

Установите Visual Studio 2022 с Desktop development with C++, Windows SDK, C++ CMake tools, Inno Setup 6 и автономный ffmpeg.exe в PATH. Если менеджер пакетов подставляет программу запуска, задайте `WD_FFMPEG` с полным путём к автономному ffmpeg.exe. Для нестандартного каталога задайте WD_CRT_DIR с DLL Microsoft.VC143.CRT x64. При нескольких установках VS задайте `$env:CMAKE_GENERATOR='Visual Studio 17 2022'` перед первой сборкой. Если в rustup есть aarch64-pc-windows-msvc, нужен и MSVC ARM64 для cargo check. Инсталлятор и ZIP предназначены для x64.

Запустите `pwsh -File scripts/build.ps1 windows`. В чистой VM проверьте установку, запуск и удаление. Для частной сети мастер предлагает входящие TCP 7777 и 7778, UDP 7777 с локальной подсети и исходящий UDP 9. Пробуждение также требует поддержки сетевой карты и прошивки. Для другого порта измените правило. Установщик ограничивает запись в каталог программы администраторами и SYSTEM. Отдельные профили AppContainer создаёт ядро при запуске гостя.

Сборка и мастер запускают `wd-doctor --check-runtime` для проверки программного H.264 и Opus. По умолчанию мастер проверяет SHA-256 [пяти пакетов](../packaging/windows/download.ps1), запускает `adb version` и предлагает подписанные установщики недостающих драйверов. Подтвердите установку нужных компонентов и выделение [виртуальных кабелей](AUDIO.md). [Parsec VDD](../drivers/windows-vdd/README.md) работает без отдельной CLI. Для повторной загрузки или завершения настройки звука после перезагрузки откройте «Пуск → World Desktop - Components». Ошибки загрузки сохраняются в `extras/errors.log`. В тихом режиме драйверы не запускаются, код 10 означает сбой настройки. Переносимая версия запускает только загрузчик при первом старте.

Проверка загрузчика без установки драйверов — `powershell.exe -NoProfile -File packaging/windows/test-components.ps1 -DownloadTestDir target/check-extras`. Без параметра каталогов тесты работают без сети.

Пункт службы рассчитан на отдельный подписанный автономный SCM-совместимый WorldDesktopHost.exe для LocalService с автозапуском. В проекте нет реализации такого агента, поэтому подключение до входа и после WoL без внешнего агента недоступно. Запуск GUI как службы не поддерживается.

## Linux Ubuntu 24.04 amd64 или arm64

```sh
sudo apt install build-essential clang cmake ninja-build pkg-config libgtk-3-dev libepoxy-dev libx11-dev libavcodec-dev libavutil-dev libdrm-dev libopus-dev libpipewire-0.3-dev dpkg-dev ffmpeg
# Установите appimagetool под архитектуру хоста в PATH.
bash scripts/build.sh linux
sudo apt install ./dist/world-desktop-1.4.0-$(dpkg --print-architecture).deb
sudo usermod -aG wd-input,render "$USER"
```

Добавляйте только доверенного владельца. Выйдите и войдите в сеанс, запустите `world-desktop`. Включите автозапуск в настройках приложения или выполните `systemctl --user enable --now world-desktop.service`. Первый запуск показывает отчёт wd-doctor через Zenity. Повторная проверка — `wd-doctor --strict`. Для отдельного места зарезервирован wd-seat-1. Дополнительные UID, авторизация transient services и зависимости композитора описаны в [инструкции](../drivers/linux-seat/README.md). Не выдавайте гостям группы хоста. Пакет сохраняет UID при удалении для защиты оставшихся файлов.

Для AppImage выполните `chmod +x dist/*.AppImage`. Образ содержит Flutter и Rust. Ему нужны совместимые GTK, PipeWire, FFmpeg, Opus, libavcodec, libavutil, libdrm и Secret Service на хосте. На системах с apt AppImage предлагает установить доступные зависимости через pkexec. Учетную запись и правила доступа настраивает только .deb. Для ручной установки используйте правила из packaging/linux и slice из drivers/linux-seat.

## Android

Установите JDK 17+, Android SDK с Command-line Tools (latest), build-tools и platform-tools, NDK 28.2.13676358, CMake и Ninja. Задайте ANDROID_HOME и ANDROID_NDK_HOME. Выполните `cargo install cargo-ndk --version 4.1.2 --locked`. Скопируйте app/android/key.properties.example в app/android/key.properties, укажите upload key и пароли. Используйте прямые слеши для пути Windows. Можно указать внешний файл через WD_KEY_PROPERTIES. Выполните `pwsh -File scripts/build.ps1 android` или `bash scripts/build.sh android`. Скрипт проверяет подписи и библиотеки обоих ABI и сохраняет отдельные wd-doctor-arm64-v8a и wd-doctor-armeabi-v7a для adb shell. Opus линкуется статически. Oboe и libc++ поставляются в APK, текущий аудиобэкенд вызывает AAudio напрямую. Проверьте обе архитектуры на устройствах с API 30+. Для выбора одного из нескольких USB-устройств задайте ANDROID_SERIAL. Удаление проброса — `adb reverse --remove tcp:7777`.

## Иконки и скриншоты

Мастер-иконка хранится в `assets/branding/world_desktop_icon.svg`. Установите Pillow и resvg-py и запустите `python scripts/branding.py` из корня проекта.

Для обновления восьми PNG выполните `flutter test tool/screenshots.dart` из каталога `app` с Cargo и FFmpeg с libx264 в PATH. Тест использует демонстрационные профили. Он отправляет отрисованный Flutter кадр через локальное зашифрованное соединение и показывает измеренные задержки в HUD. Для сжатия без потерь из корня проекта выполните `oxipng -o 3 --strip safe docs/screenshots/*.png`.

## Публикация

Синхронизируйте версии проекта, обновите номер сборки в app/pubspec.yaml и CHANGELOG.md. Ручной запуск Release в GitHub Actions проверяет сборки без публикации. Для Android выберите один вариант подписи.

1. **Локальная подпись.** Соберите Android из финального коммита, отправьте ветку и до отправки тега создайте черновик GitHub Release для `vX.Y.Z`. Укажите полный SHA коммита в `--target`. Загрузите в черновик только два подписанных APK, AAB и два бинарника wd-doctor для Android. Храните резервную копию ключа и файла properties за пределами репозитория.
2. **Подпись на CI.** Задайте секреты ANDROID_KEYSTORE_BASE64 и ANDROID_KEY_PROPERTIES_BASE64 с содержимым keystore и файла properties в Base64. Путь storeFile задаёт CI.

Отправьте аннотированный тег `vX.Y.Z` на тот же коммит. После успешных проверок и сборок workflow публикует файлы и SHA256SUMS в GitHub Releases. Образ сервера импортируется через `docker load -i wd-signaling-image.tar.gz`. Windows-файлы не подписываются. Перед распространением проверьте права на поставку и лицензии конкретных сборок FFmpeg, CRT и драйверов.
