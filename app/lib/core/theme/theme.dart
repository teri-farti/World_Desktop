import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:qr/qr.dart';
export 'package:material_ui/material_ui.dart';

export '../state/session_store.dart';
export '../state/permissions.dart';

const mint = Color(0xff60e3bb),
    coral = Color(0xffff756d),
    blue = Color(0xff8babff);
ThemeData desktopTheme(bool dark) {
  final scheme =
      ColorScheme.fromSeed(
        seedColor: mint,
        brightness: dark ? Brightness.dark : Brightness.light,
      ).copyWith(
        primary: dark ? mint : const Color(0xff006857),
        onPrimary: dark ? const Color(0xff052821) : Colors.white,
        surface: dark ? const Color(0xff161e28) : Colors.white,
        onSurface: dark ? const Color(0xffeff5fb) : const Color(0xff122332),
        onSurfaceVariant: dark
            ? const Color(0xffa4b2c5)
            : const Color(0xff536479),
        outlineVariant: dark
            ? const Color(0xff2b3747)
            : const Color(0xffdce4ec),
      );
  final shape = RoundedRectangleBorder(borderRadius: BorderRadius.circular(12));
  return ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    scaffoldBackgroundColor: dark
        ? const Color(0xff0e141d)
        : const Color(0xfff2f6fa),
    dividerColor: scheme.outlineVariant,
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        shape: shape,
        minimumSize: const Size(40, 46),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        shape: shape,
        minimumSize: const Size(40, 44),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: scheme.onSurface.withValues(alpha: .035),
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(12)),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: scheme.outlineVariant),
      ),
    ),
  );
}

const gap = SizedBox(height: 16), space = SizedBox(width: 10);
ColorScheme colors(BuildContext c) => Theme.of(c).colorScheme;
Widget title(String text) => Text(
  text,
  style: const TextStyle(
    fontWeight: FontWeight.w700,
    fontSize: 18,
    letterSpacing: -.35,
  ),
);

class Panel extends StatelessWidget {
  const Panel(
    this.children, {
    super.key,
    this.heading,
    this.icon,
    this.action,
    this.padding = 20,
  });
  final List<Widget> children;
  final String? heading;
  final IconData? icon;
  final Widget? action;
  final double padding;
  @override
  Widget build(BuildContext context) => Container(
    decoration: BoxDecoration(
      color: colors(context).surface,
      borderRadius: BorderRadius.circular(18),
      border: Border.all(color: colors(context).outlineVariant),
    ),
    padding: EdgeInsets.all(padding),
    child: Material(
      type: MaterialType.transparency,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (heading != null) ...[
            Row(
              children: [
                if (icon != null) ...[
                  Icon(icon, color: colors(context).primary, size: 22),
                  space,
                ],
                Expanded(child: title(heading!)),
                ?action,
              ],
            ),
            gap,
          ],
          ...children,
        ],
      ),
    ),
  );
}

class FlowPage extends StatelessWidget {
  const FlowPage(this.children, {super.key});
  final List<Widget> children;
  @override
  Widget build(BuildContext context) => ListView(
    padding: const EdgeInsets.only(bottom: 32),
    children: [
      for (final w in children) ...[w, gap],
    ],
  );
}

class Columns extends StatelessWidget {
  const Columns(this.left, this.right, {super.key, this.breakpoint = 760});
  final Widget left, right;
  final double breakpoint;
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (_, b) => b.maxWidth < breakpoint
        ? Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [left, gap, right],
          )
        : Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(child: left),
              const SizedBox(width: 18),
              Expanded(child: right),
            ],
          ),
  );
}

Widget chips(List<Widget> items) => Wrap(
  spacing: 8,
  runSpacing: 8,
  crossAxisAlignment: WrapCrossAlignment.center,
  children: items,
);
Widget badge(String text, [Color? tint]) => Builder(
  builder: (c) {
    final color = tint ?? colors(c).primary;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration: BoxDecoration(
        color: color.withValues(alpha: .12),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        text,
        style: TextStyle(
          color: color,
          fontSize: 12,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  },
);
Widget field(
  String label,
  String value,
  ValueChanged<String> change, {
  bool obscure = false,
  Widget? suffix,
  Key? key,
  int lines = 1,
}) => TextFormField(
  key: key,
  initialValue: value,
  onChanged: change,
  maxLines: lines,
  obscureText: obscure,
  autocorrect: false,
  enableSuggestions: false,
  decoration: InputDecoration(labelText: label, suffixIcon: suffix),
);
Widget choices<T>(Map<T, String> options, T selected, ValueChanged<T> choose) =>
    chips([
      for (final e in options.entries)
        ChoiceChip(
          label: Text(e.value),
          selected: selected == e.key,
          showCheckmark: false,
          onSelected: (_) => choose(e.key),
        ),
    ]);
Widget picker<T>(
  String label,
  Map<T, String> values,
  T? selected,
  ValueChanged<T> choose,
) => DropdownButtonFormField<T>(
  key: ValueKey(selected),
  initialValue: values.containsKey(selected) ? selected : null,
  isExpanded: true,
  decoration: InputDecoration(labelText: label),
  items: [
    for (final e in values.entries)
      DropdownMenuItem(
        value: e.key,
        child: Text(e.value, overflow: TextOverflow.ellipsis),
      ),
  ],
  onChanged: (v) {
    if (v != null) choose(v);
  },
);
Future<String?> ask(
  BuildContext context,
  String label, {
  String initial = '',
  int lines = 1,
}) async {
  String value = initial;
  return showDialog<String>(
    context: context,
    builder: (c) => AlertDialog(
      title: Text(label),
      content: SizedBox(
        width: 420,
        child: field(label, value, (v) => value = v, lines: lines),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(c),
          child: const Text('Отмена'),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(c, value.trim()),
          child: const Text('Применить'),
        ),
      ],
    ),
  );
}

Widget copy(String text) => Builder(
  builder: (c) => IconButton(
    tooltip: 'Скопировать',
    onPressed: () async {
      await Clipboard.setData(ClipboardData(text: text));
      if (c.mounted)
        ScaffoldMessenger.of(c).showSnackBar(
          const SnackBar(
            content: Text('Скопировано'),
            duration: Duration(seconds: 1),
          ),
        );
    },
    icon: const Icon(Icons.copy_rounded, size: 19),
  ),
);

Widget qrButton(String label, String data) => Builder(
  builder: (context) => IconButton(
    icon: const Icon(Icons.qr_code_2),
    tooltip: 'QR • $label',
    onPressed: () => showDialog<void>(
      context: context,
      builder: (c) => AlertDialog(
        title: Text(label),
        scrollable: true,
        content: SizedBox(width: 380, child: Qr(data, size: 360)),
        actions: [
          copy(data),
          TextButton(
            onPressed: () => Navigator.pop(c),
            child: const Text('Закрыть'),
          ),
        ],
      ),
    ),
  ),
);

class Qr extends StatelessWidget {
  const Qr(this.data, {super.key, this.size = 192});
  final String data;
  final double size;
  @override
  Widget build(BuildContext context) => Center(
    child: Semantics(
      label: 'QR-код',
      child: SizedBox(
        width: size,
        child: AspectRatio(
          aspectRatio: 1,
          child: CustomPaint(painter: _Qr(data)),
        ),
      ),
    ),
  );
}

class _Qr extends CustomPainter {
  _Qr(this.data)
    : image = QrImage(
        QrCode(
          payload: QrPayload.fromString(data),
          errorCorrectLevel: QrErrorCorrectLevel.medium,
        ),
      );
  final QrImage image;
  final String data;
  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = Colors.white);
    final unit = size.shortestSide / (image.moduleCount + 8),
        paint = Paint()..isAntiAlias = false;
    for (var y = 0; y < image.moduleCount; y++) {
      for (var x = 0; x < image.moduleCount; x++) {
        if (image.isDark(y, x))
          canvas.drawRect(
            Rect.fromLTWH((4 + x) * unit, (4 + y) * unit, unit, unit),
            paint,
          );
      }
    }
  }

  @override
  bool shouldRepaint(_Qr old) => old.data != data;
}
