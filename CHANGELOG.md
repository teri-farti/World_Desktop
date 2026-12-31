# World Desktop v1.6.0

Обновите приложение на ПК и телефонах. На Windows завершите старую версию через значок в трее. Для подключения по сети разрешите частную сеть в установщике.

- **Рабочие места.** Откройте «Телефон как монитор», добавьте телефон на место 2 или 3 и выберите локальную сеть или USB. Сканируйте отдельный QR каждым телефоном. После сверки ключей нажмите «Подключиться», затем «Передать управление» на ПК.
- **Игры.** На Windows можно перенести игру в обычном окне на новый монитор Parsec VDD с захватом звука процесса. Выберите экранные кнопки или подключите аксессуары к телефону. Игры, требующие фокуса или Raw Input, могут игнорировать фоновый ввод.
- **Три разных ПК.** Подключайтесь к каждому напрямую или используйте основной компьютер как USB-мост для двух телефонов. Видеопоток проходит через мост без повторного кодирования.
- **Задержка и звук.** Захват и кодирование больше не блокируют обработку ввода и пинга. Улучшены межкадровое кодирование H.264, адаптация к перегрузке TCP, приоритет Opus и восстановление воспроизведения после задержек.

[Инструкция и загрузки](https://github.com/teri-farti/World_Desktop/blob/v1.6.0/README.md)

---

# World Desktop v1.5.0

**Обновление.** Завершите World Desktop через значок в трее и установите новую версию поверх старой. На Android откройте APK той же архитектуры и выберите «Обновить». Не удаляйте приложение и не очищайте данные. Активный сеанс прервётся, после обновления нажмите имя ПК в «Моих устройствах». Повторная привязка для сохранённого доступа не требуется.

- **На весь экран.** На Android поток открывается горизонтально. Статистика и панель скрыты. Стрелка в правом нижнем углу показывает инструменты, стрелка вниз прячет их. Выберите «Вписать → Растянуть на весь экран» или измените масштаб двумя пальцами.
- **Курсор.** Указатель виден сразу. Для физического экрана Windows с правом на мышь передаётся позиция курсора ПК.
- **Настройки → Экранный геймпад.** Можно создать до 16 профилей, скопировать существующий или начать с готового набора. Доступны клавиши, мышь с боковыми кнопками и прокруткой, два стика, крестовина и курки. Перетащите кнопку или коснитесь её, чтобы поменять назначение, форму, размер и подпись.
- **Плавность.** Android запрашивает два или три кадра параллельно при аппаратном выводе. Уменьшено ожидание захвата Windows и ускорено уменьшение разрешения при 60 FPS и выше.

[Инструкция и загрузки](https://github.com/teri-farti/World_Desktop/blob/v1.5.0/README.md)

---

# World Desktop v1.4.2

- **Windows.** Включите «Настройки → Запускать при входе в систему». Если пункт уже включён в старой версии, выключите и включите его снова. После входа программа запускается в трее, крестик скрывает окно. Для полного выхода нажмите правой кнопкой на значок и выберите «Завершить сеансы и выйти».
- **Android.** В активном сеансе нажмите «Свернуть без отключения» или «Назад» вне полноэкранного режима. Нажмите уведомление, чтобы вернуться. Кнопка «Отключиться» в уведомлении завершает соединения. Удаление приложения из недавних или принудительная остановка завершает сеанс.
- **Мастер.** Для первого соединения выделено 15 секунд. При отказе или тайм-ауте приложение показывает адрес и подсказывает, что проверить.

[Инструкция и загрузки](https://github.com/teri-farti/World_Desktop/blob/v1.4.2/README.md)

---

# World Desktop v1.4.1

**Сканер QR на Android.** Нажмите «Сканировать QR» на главной странице или в контактах. Разрешите доступ к камере и наведите её на экран ПК.

- **Для добавления контакта** откройте на ПК «Ключ и отпечаток → Добавить в контакты» и покажите QR карточки. На телефоне сверьте отпечаток и укажите имя.
- **Для постоянного доступа** создайте код в мастере на ПК. Сканируйте его с главной страницы телефона, сверьте отпечатки и подтвердите доступ на ПК.
- Если камера недоступна, код можно вставить вручную.

[Инструкция и загрузки](https://github.com/teri-farti/World_Desktop/blob/v1.4.1/README.md)

---

# World Desktop v1.4.0

1. Обновите World Desktop на ПК, телефоне и втором компьютере. Для подключения через интернет войдите в один аккаунт [Tailscale](https://tailscale.com/download) на всех устройствах и отметьте Tailscale в установщике Windows.
2. На основном ПК выберите **Начать настройку → Принимать подключения → Создать код ПК**. Выберите сеть Tailscale для доступа из поездки.
3. На телефоне выберите **Начать настройку → Подключиться к ПК**. Вставьте код, сверьте отпечатки на обоих устройствах. На ПК включите **Управлять без подтверждения** и при необходимости **Запускать при входе в систему**.
4. Для второго ПК нажмите **Добавить устройство** и создайте отдельный код. Каждый код действует пять минут. Повторное подключение доступно по имени ПК из **Моих устройств**.

**Пробуждение.** Откройте **Как включить ПК**. Для Wake-on-LAN через интернет понадобится второй включённый ПК в домашней сети. Он отправляет пакет только на заранее указанный MAC. После перезагрузки требуется вход в Windows.

**Управление.** Пока хост ждёт времени следующего кадра, он продолжает принимать ввод. Фактическая задержка зависит от сети, кодирования и декодирования. Защищённые экраны и UAC недоступны.

[Инструкция и загрузки](https://github.com/teri-farti/World_Desktop/blob/v1.4.0/README.md)

---

# World Desktop v1.3.0

- **Свой ПК с телефона.** В Windows откройте «Контакты → Мои устройства → Права», выберите экран, включите «Всегда разрешать без PIN» и «Управлять сразу при подключении». При обновлении ранее выданные разрешения не включают автоуправление. Отозвать доступ можно в любой момент с ПК.
- **Ввод на экране Windows.** Касание нажимает в точке на экране, перетаскивание двигает объект. На панели доступны правый клик, прокрутка, текст, Enter, Backspace, Esc и Tab. Клавиатура работает с активным окном Windows. Защищённые экраны и UAC недоступны.
- **Через интернет.** Войдите в Tailscale на обоих устройствах. В установщике Windows отметьте отдельный пункт Tailscale для TCP 7777. В правах контакта нажмите «Подставить адрес Tailscale». После успешного подключения по TCP телефон запомнит адрес ПК для этого контакта.
- **Задержка.** Клиент отправляет ввод во время ожидания видео и ответа на проверку связи. На Android число одновременных запросов видео меняется от одного до трёх по времени отклика и частоте кадров.

Обновите оба устройства. ПК должен быть включён, пользователь Windows должен войти в систему, а хост должен работать. Перед поездкой проверьте подключение по мобильной сети с выключенным Wi-Fi.

[Инструкция и загрузки](https://github.com/teri-farti/World_Desktop/blob/v1.3.0/README.md)

---

# World Desktop v1.2.1

- **Windows.** Установщик проверяет H.264 и Opus, повторяет загрузку при сбоях и предлагает подписанные драйверы. Повторная настройка доступна через «Пуск → World Desktop - Components».
- **Виртуальный звук и дисплей.** Исправлено распознавание VAC Lite и VB-CABLE в локализованной Windows. Мастер проверяет пару до сохранения. Добавлена поддержка Parsec VDD без отдельной CLI.
- **Диагностика.** В приложении видны только доступные аппаратные видеокодеки. Полный отчёт доступен через `wd-doctor --strict`.
- **Проверка NAT.** По умолчанию диагностика использует STUN Google и Cloudflare. Серверы видят внешний IP и порт. Можно указать свой сервер или ввести `off` для отключения.

[Установка](https://github.com/teri-farti/World_Desktop/blob/v1.2.1/README.md) · [Настройка звука](https://github.com/teri-farti/World_Desktop/blob/v1.2.1/docs/AUDIO.md)

---

# World Desktop v1.2.0

- **Свои устройства без PIN.** В контактах выберите своё устройство, откройте «Права», выберите экран и включите «Всегда разрешать без PIN». Хост запоминает ключ, права и адрес TCP. Отозвать разрешение можно в карточке контакта.
- **Автозапуск.** Включается в настройках Windows и Linux при входе пользователя. Постоянные подключения возобновляются при запуске приложения. Передача управления остаётся ручной.
- **QR-коды.** Добавлены карточка устройства, публичный ключ, отпечаток, раскрытый PIN, короткое приглашение, адрес, сертификат QUIC, Session ID и небольшие раскладки. Сканируйте внешней камерой и вставляйте результат.
- **Зависимости.** Windows загружает ADB, пакеты виртуального дисплея, VB-CABLE и ViGEmBus с проверкой SHA-256. Установка драйверов остаётся ручной. Linux получает расширенный список зависимостей через apt. Android включает нативные библиотеки.

[Установка и подключение](https://github.com/teri-farti/World_Desktop/blob/v1.2.0/README.md#start-here--быстрый-старт) · [Ограничения](https://github.com/teri-farti/World_Desktop/blob/v1.2.0/docs/RUNTIME.md)

---

# World Desktop v1.1.0

## First launch and streaming

- Windows portable builds include the Visual C++ runtime, Rust library and standalone FFmpeg. The app can start from a different working directory, including paths with spaces and Cyrillic characters.
- First launch creates user settings and private storage for local state. Unknown settings versions are preserved.
- Open **Diagnostics** or run `wd-doctor` to check codecs, audio, virtual displays and controller support. Software video is available when hardware encoding is unavailable. Missing optional drivers only affect the features that need them.
- An idle Windows desktop can keep streaming without new frames. If DXGI cannot start, Windows Graphics Capture tries the same monitor. Closing a shared window stops its capture.
- Both on-screen triggers now send independent press and release events. The telemetry overlay and controller swap actions have clearer labels.

## Desktop and mobile

- The mint and dark green globe (build 4) appears on the dashboard, capture indicator, Windows executable, tray, shortcuts and installer, Linux desktop entries and AppImage, and Android launcher. Android uses a monochrome notification icon.
- Desktop layouts adapt to display scaling. Android requests notification and Bluetooth access at runtime.
- The README includes five screenshots from the Flutter app, including a local stream with stage timings.

## Installation

- **Windows x64** — choose the installer or extract the entire portable ZIP. Windows binaries are unsigned. Virtual display, audio and gamepad drivers are separate.
- **Linux amd64 and arm64** — choose the Debian package or make the AppImage executable. The AppImage uses the host's GTK and media libraries.
- **Android 11+** — choose the ARM64 APK for most devices or ARMv7 for compatible 32-bit devices. The AAB is for distribution. These builds use a new release signing key. An older LocalTest build cannot be upgraded in place. Save any needed data before uninstalling it.
- **Self-hosting** — the Linux amd64 signaling binary, systemd unit and Docker image are included. Check downloads against `SHA256SUMS`.

See the [runtime guide](https://github.com/teri-farti/World_Desktop/blob/v1.1.0/docs/RUNTIME.md) for platform requirements and current limitations.
