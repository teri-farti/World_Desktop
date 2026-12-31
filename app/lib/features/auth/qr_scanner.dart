import 'package:mobile_scanner/mobile_scanner.dart';

import '../../core/state/pairing.dart';
import '../../core/theme/theme.dart';

enum ScanMode { contact, pairing, both }

// Accept only complete World Desktop cards. Never open external URLs.
String? scannedCode(String? raw, ScanMode mode) {
  if (raw == null || raw.length > 512) return null;
  final text = raw.trim();
  try {
    final uri = Uri.parse(text);
    if (uri.scheme != 'wd' ||
        uri.path.isNotEmpty ||
        uri.hasFragment ||
        uri.queryParametersAll.values.any((values) => values.length != 1))
      return null;
    if (mode != ScanMode.contact && uri.authority == 'pair') {
      return PairCode.parse(text).link;
    }
    if (mode != ScanMode.pairing && uri.authority == 'device') {
      final card = readDevice(text);
      if (card.key != null) return deviceCard(card.id, card.key!.toLowerCase());
    }
  } on FormatException {
    return null;
  }
  return null;
}

Future<String?> scanQr(BuildContext context, ScanMode mode) =>
    Navigator.of(context).push<String>(
      MaterialPageRoute(fullscreenDialog: true, builder: (_) => _Scanner(mode)),
    );

class _Scanner extends StatefulWidget {
  const _Scanner(this.mode);
  final ScanMode mode;

  @override
  State<_Scanner> createState() => _ScannerState();
}

class _ScannerState extends State<_Scanner> {
  bool finished = false, invalid = false;

  void detect(BarcodeCapture capture) {
    if (!mounted || finished || ModalRoute.of(context)?.isCurrent != true)
      return;
    for (final barcode in capture.barcodes) {
      if (barcode.format != BarcodeFormat.qrCode) continue;
      final code = scannedCode(barcode.rawValue, widget.mode);
      if (code != null) {
        finished = true;
        Navigator.pop(context, code);
        return;
      }
    }
    if (!invalid) setState(() => invalid = true);
  }

  @override
  Widget build(BuildContext context) {
    final hint = switch (widget.mode) {
      ScanMode.contact => 'Покажите QR из «Карточки устройства».',
      ScanMode.pairing => 'Покажите QR из мастера на ПК.',
      ScanMode.both => 'Покажите QR из карточки устройства или мастера на ПК.',
    };
    return Scaffold(
      appBar: AppBar(title: const Text('Сканировать QR')),
      body: SafeArea(
        child: Column(
          children: [
            Expanded(
              child: Stack(
                fit: StackFit.expand,
                children: [
                  MobileScanner(
                    onDetect: detect,
                    errorBuilder: (context, error) => Center(
                      child: SingleChildScrollView(
                        padding: const EdgeInsets.all(24),
                        child: Text(
                          error.errorCode ==
                                  MobileScannerErrorCode.permissionDenied
                              ? 'Разрешите камеру в настройках Android для World Desktop или вернитесь и вставьте код вручную.'
                              : 'Камера недоступна. Закройте другие приложения с камерой или введите код вручную.',
                          textAlign: TextAlign.center,
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(18),
              child: Text(
                invalid ? 'Код не подходит. $hint' : hint,
                textAlign: TextAlign.center,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
