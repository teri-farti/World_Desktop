import 'package:material_ui/material_ui.dart';

import 'core/l10n/strings.dart';
import 'core/theme/theme.dart';

void main() => runApp(const WorldDesktop());

class WorldDesktop extends StatelessWidget {
  const WorldDesktop({super.key});
  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'World Desktop',
    theme: desktopTheme,
    localizationsDelegates: GlobalMaterialLocalizations.delegates,
    supportedLocales: const [Locale('en'), Locale('ru')],
    home: Builder(
      builder: (context) => Scaffold(
        appBar: AppBar(title: const Text('World Desktop')),
        body: Center(child: Text(pending(context))),
      ),
    ),
  );
}
