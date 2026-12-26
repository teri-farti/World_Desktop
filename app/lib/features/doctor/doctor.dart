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
  'AudioDevices':
      'Проверьте устройство вывода WASAPI или доступность PipeWire.',
  'Uinput': 'Проверьте права пользователя на /dev/uinput и правила udev.',
  'GamepadBackend': 'Windows использует ViGEmBus (проект в архиве) или совместимый бэкенд. На Linux проверьте /dev/uinput.',
  'NatType': 'Укажите адрес STUN с поддержкой альтернативного адреса. Повторите проверку.',
};
