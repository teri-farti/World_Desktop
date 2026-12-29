const guidance = {
  'Software': 'В Windows ffmpeg.exe должен находиться рядом с клиентом. Повторите установку. В Linux установите FFmpeg с поддержкой H.264.',
  'Nvenc': 'Проверьте драйвер NVIDIA и наличие h264_nvenc в FFmpeg. Временно выберите software.',
  'Amf': 'Проверьте драйвер AMD и кодировщик h264_amf в FFmpeg.',
  'Qsv': 'Включите встроенную графику Intel и проверьте h264_qsv в FFmpeg.',
  'VaApi': 'Проверьте доступ к render-узлу /dev/dri и вывод vainfo.',
  'MediaCodec':
      'Проверьте поддержку аппаратного декодирования H.264 на устройстве.',
  'VirtualDisplay': 'В Windows откройте «Пуск → World Desktop - Components» и установите Parsec VDD. В Linux проверьте PipeWire и gamescope.',
  'TabletDisplay': 'В Windows установите Parsec VDD через «Пуск → World Desktop - Components». Если задан WD_VDD_CLI, проверьте путь к утилите. В Linux нужны Sway и grim.',
  'GuestSeat': 'Проверьте AppContainer или отдельный UID и worlddesktop.slice.',
  'ProcessLoopback': 'На Windows требуется WASAPI Application Loopback. На Linux проверьте pw-dump, Python Xlib и XRes.',
  'AudioCodec': 'Проверка Opus на синтетическом сигнале. Проверьте сборку wd-ffi и libopus.',
  'PipeWire': 'Проверьте соединение с PipeWire и утилиты pw-cat и pw-dump.',
  'VirtualAudio': 'В Windows откройте «Пуск → World Desktop - Components». Установите VB-CABLE и VAC Lite, перезагрузите ПК и снова откройте Components для привязки кабелей. Не выбирайте их устройствами по умолчанию. Своя конфигурация WD_AUDIO_DEVICES имеет приоритет. На Linux требуется pipewire-pulse или PulseAudio с модулями null-sink и remap-source.',
  'Microphone': 'Проверьте устройство записи по умолчанию и разрешение приложения на использование микрофона.',
  'AudioDevices':
      'Проверьте устройство вывода WASAPI или доступность PipeWire.',
  'Uinput': 'Проверьте права пользователя на /dev/uinput и правила udev.',
  'GamepadBackend': 'В Windows откройте «Пуск → World Desktop - Components» для установки ViGEmBus (проект в архиве). На Linux проверьте /dev/uinput.',
  'NatType': 'Пустое поле включает автоматический выбор STUN. Серверы видят ваш внешний IP и порт. Для уточнения типа NAT можно указать свой сервер с поддержкой альтернативного адреса. Для локальной сети проверка не нужна.',
};
