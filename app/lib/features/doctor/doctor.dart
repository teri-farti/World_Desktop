const guidance = {
  'Nvenc': 'Проверьте драйвер NVIDIA и наличие h264_nvenc в FFmpeg. Временно выберите software.',
  'Amf': 'Проверьте драйвер AMD и кодировщик h264_amf в FFmpeg.',
  'Qsv': 'Включите встроенную графику Intel и проверьте h264_qsv в FFmpeg.',
  'VaApi': 'Проверьте доступ к render-узлу /dev/dri и вывод vainfo.',
  'MediaCodec':
      'Проверьте поддержку аппаратного декодирования H.264 на устройстве.',
  'VirtualDisplay': 'Проверьте установку подписанного IddCx на Windows или запуск Sway на Linux.',
  'TabletDisplay': 'Создайте монитор, выберите транспорт и разрешите стилус для своего устройства.',
  'GuestSeat': 'Проверьте AppContainer или отдельный UID и worlddesktop.slice.',
  'ProcessLoopback': 'На Windows требуется WASAPI Application Loopback. На Linux проверьте pw-dump, Python Xlib и XRes.',
  'AudioCodec': 'Проверка Opus на синтетическом сигнале. Проверьте сборку wd-ffi и libopus.',
  'PipeWire': 'Проверьте соединение с PipeWire и утилиты pw-cat и pw-dump.',
  'VirtualAudio': 'На Windows проверьте свободную пару кабелей в WD_AUDIO_DEVICES. На Linux требуется pipewire-pulse или PulseAudio с модулями null-sink и remap-source.',
  'Microphone': 'Проверьте устройство записи по умолчанию и разрешение приложения на использование микрофона.',
  'AudioDevices':
      'Проверьте устройство вывода WASAPI или доступность PipeWire.',
  'Uinput': 'Проверьте права пользователя на /dev/uinput и правила udev.',
  'GamepadBackend': 'Windows использует ViGEmBus (проект в архиве) или совместимый бэкенд. На Linux проверьте /dev/uinput.',
  'NatType': 'Укажите адрес STUN с поддержкой альтернативного адреса. Повторите проверку.',
};
