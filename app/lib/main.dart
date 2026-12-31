import 'dart:async';
import 'dart:io';

import 'core/ffi/engine.dart' show native;

import 'core/theme/theme.dart';
import 'features/auth/auth.dart';
import 'features/contacts/contacts.dart';
import 'features/doctor/doctor_screen.dart';
import 'features/session/stream_view.dart';
import 'features/workspaces/workspaces.dart';
import 'features/invites/invites.dart';
import 'features/settings/settings.dart';
import 'features/tablet_mode/tablet_mode.dart';
import 'features/audit_log/audit_log.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(WorldDesktop(controller: Desktop()..boot()));
}

const screens = [
  ('Подключение', Icons.bolt_rounded),
  ('Контакты', Icons.people_outline),
  ('Сеансы', Icons.cast_connected),
  ('Рабочие столы', Icons.grid_view_rounded),
  ('Приглашения', Icons.confirmation_number_outlined),
  ('Планшет', Icons.tablet_android),
  ('Диагностика', Icons.health_and_safety_outlined),
  ('Журнал', Icons.history),
  ('Настройки', Icons.tune_rounded),
];

class WorldDesktop extends StatefulWidget {
  const WorldDesktop({super.key, this.controller});
  final Desktop? controller;
  @override
  State<WorldDesktop> createState() => _AppState();
}

class _AppState extends State<WorldDesktop> {
  late final a = widget.controller ?? Desktop();
  final nav = GlobalKey<NavigatorState>();
  final messenger = GlobalKey<ScaffoldMessengerState>();
  final subscriptions = <StreamSubscription>[];
  @override
  void initState() {
    super.initState();
    subscriptions.add(
      a.messages.stream.listen((m) {
        messenger.currentState
          ?..hideCurrentSnackBar()
          ..showSnackBar(SnackBar(content: Text(m)));
      }),
    );
    subscriptions.add(
      a.reviews.stream
          .asyncMap(
            (e) => a.run(() async {
              final c = nav.currentContext;
              if (c != null) await verify(c, a, e['peer'], e['key']);
            }),
          )
          .listen((_) {}),
    );
    subscriptions.add(
      a.transfers.stream.listen(
        (id) => a.run(() => transfer(nav.currentContext!, a, id)),
      ),
    );
  }

  @override
  void dispose() {
    for (final s in subscriptions) {
      s.cancel();
    }
    a.close();
    super.dispose();
  }

  @override
  Widget build(BuildContext c) => StreamBuilder<int>(
    stream: a.stream,
    builder: (c, _) => MaterialApp(
      title: 'World Desktop',
      debugShowCheckedModeBanner: false,
      navigatorKey: nav,
      scaffoldMessengerKey: messenger,
      theme: desktopTheme(false),
      darkTheme: desktopTheme(true),
      themeMode: a.dark ? ThemeMode.dark : ThemeMode.light,
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      supportedLocales: const [Locale('ru'), Locale('en')],
      locale: const Locale('ru'),
      home: Shell(a, a.state),
    ),
  );
}

class Shell extends StatelessWidget {
  const Shell(this.a, this.revision, {super.key});
  final Desktop a;
  final int revision;
  Widget get page => [
    Home(a),
    Contacts(a),
    Sessions(a),
    Workspaces(a),
    Invites(a),
    TabletMode(a),
    DoctorScreen(a),
    AuditLog(a),
    Settings(a),
  ][a.page];
  Widget rail(BuildContext c, bool full) => SizedBox(
    width: full ? 234 : 78,
    child: Material(
      color: colors(c).surface,
      child: Column(
        children: [
          const SizedBox(height: 24),
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Image.asset('assets/planet.png', width: 40, height: 40),
              if (full) ...[
                space,
                Flexible(
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: title('World Desktop'),
                  ),
                ),
              ],
            ],
          ),
          const SizedBox(height: 24),
          Expanded(
            child: ListView(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              children: [
                for (int i = 0; i < screens.length; i++)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 5),
                    child: Tooltip(
                      message: screens[i].$1,
                      child: !full
                          ? IconButton(
                              isSelected: i == a.page,
                              color: i == a.page ? colors(c).primary : null,
                              icon: Icon(screens[i].$2),
                              onPressed: () => a.go(i),
                            )
                          : ListTile(
                              selected: i == a.page,
                              selectedTileColor: colors(c).primary
                                  .withValues(alpha: .12),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(12),
                              ),
                              leading: Icon(screens[i].$2),
                              title: full
                                  ? Text(
                                      screens[i].$1,
                                      style: const TextStyle(
                                        fontSize: 15,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    )
                                  : null,
                              onTap: () => a.go(i),
                            ),
                    ),
                  ),
              ],
            ),
          ),
          if (full)
            Padding(
              padding: const EdgeInsets.all(18),
              child: Row(
                children: [
                  Icon(
                    Icons.shield_outlined,
                    color: colors(c).primary,
                    size: 17,
                  ),
                  space,
                  Flexible(
                    child: Text(a.hosting ? 'Хост запущен' : 'Хост выключен'),
                  ),
                ],
              ),
            ),
        ],
      ),
    ),
  );
  Future<void> more(BuildContext c) => showModalBottomSheet(
    context: c,
    showDragHandle: true,
    builder: (b) => SafeArea(
      child: ListView(
        shrinkWrap: true,
        children: [
          for (int i = 3; i < screens.length; i++)
            ListTile(
              leading: Icon(screens[i].$2),
              title: Text(screens[i].$1),
              onTap: () {
                Navigator.pop(b);
                a.go(i);
              },
            ),
        ],
      ),
    ),
  );
  @override
  Widget build(BuildContext c) {
    final size = MediaQuery.sizeOf(c),
        mobile = size.width < 760,
        full = size.width >= 1040;
    if ((a.pip || size.width < 320 && size.height < 260) &&
        a.streams.isNotEmpty) {
      final v = a.streams.values.elementAt(a.active);
      return ColoredBox(
        color: Colors.black,
        child: Center(
          child: AspectRatio(
            aspectRatio: v.profile['width'] / v.profile['height'],
            child: v.texture == null
                ? const SizedBox()
                : Texture(textureId: v.texture!),
          ),
        ),
      );
    }
    final watching = a.page == 2 && a.streams.isNotEmpty;
    final landscape = watching && size.height < 500 && size.width > size.height;
    final theater = watching && a.theater;
    final compact = theater || landscape;
    return PopScope(
      canPop: !theater && !(Platform.isAndroid && a.streams.isNotEmpty),
      onPopInvokedWithResult: (popped, _) {
        if (!popped && theater) {
          a.theater = false;
          a.update();
        } else if (!popped && Platform.isAndroid && a.streams.isNotEmpty) {
          unawaited(
            a.run(() async {
              if (await native.invokeMethod<bool>('background') != true) {
                a.notify('Для сворачивания нажмите кнопку «Домой».');
              }
            }),
          );
        }
      },
      child: Scaffold(
        resizeToAvoidBottomInset: true,
        body: SafeArea(
          top: !theater,
          bottom: !theater,
          left: !theater,
          right: !theater,
          child: Row(
            children: [
              if (!mobile && !compact) rail(c, full),
              Expanded(
                child: Center(
                  child: ConstrainedBox(
                    constraints: BoxConstraints(
                      maxWidth: compact ? double.infinity : 1560,
                    ),
                    child: Padding(
                      padding: EdgeInsets.symmetric(
                        horizontal: compact
                            ? 0
                            : mobile
                            ? 14
                            : 28,
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          if (!theater)
                            SizedBox(
                              height: landscape
                                  ? 48
                                  : mobile
                                  ? 64
                                  : 86,
                              child: Row(
                                children: [
                                  if (landscape)
                                    IconButton(
                                      tooltip: 'К подключению',
                                      onPressed: () => a.go(0),
                                      icon: const Icon(Icons.arrow_back),
                                    ),
                                  Expanded(
                                    child: Text(
                                      screens[a.page].$1,
                                      style: TextStyle(
                                        fontSize: mobile ? 22 : 28,
                                        letterSpacing: -.8,
                                        fontWeight: FontWeight.w700,
                                      ),
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ),
                                  if (a.incoming.isNotEmpty)
                                    TextButton.icon(
                                      onPressed: () => a.go(2),
                                      label: Text('${a.incoming.length}'),
                                      icon: const Icon(
                                        Icons.fiber_manual_record,
                                        color: coral,
                                        size: 13,
                                      ),
                                    ),
                                  IconButton(
                                    tooltip: 'Сменить тему',
                                    onPressed: () {
                                      a.dark = !a.dark;
                                      a.savePreferences();
                                      a.update();
                                    },
                                    icon: Icon(
                                      a.dark
                                          ? Icons.light_mode_outlined
                                          : Icons.dark_mode_outlined,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          Expanded(child: page),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
        bottomNavigationBar: mobile && !compact
            ? NavigationBar(
                selectedIndex: a.page.clamp(0, 3),
                height: 66,
                onDestinationSelected: (i) => i == 3 ? more(c) : a.go(i),
                destinations: const [
                  NavigationDestination(icon: Icon(Icons.bolt), label: 'Связь'),
                  NavigationDestination(
                    icon: Icon(Icons.people_outline),
                    label: 'Контакты',
                  ),
                  NavigationDestination(
                    icon: Icon(Icons.cast),
                    label: 'Сеансы',
                  ),
                  NavigationDestination(icon: Icon(Icons.menu), label: 'Ещё'),
                ],
              )
            : null,
      ),
    );
  }
}
