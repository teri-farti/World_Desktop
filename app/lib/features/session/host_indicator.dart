import 'package:material_ui/material_ui.dart';

import '../../core/state/session_store.dart';

class HostIndicator extends StatelessWidget {
  const HostIndicator({super.key, required this.view, required this.onStop});
  final StreamView view;
  final VoidCallback onStop;
  @override
  Widget build(BuildContext context) => ListTile(
    leading: Icon(view.mic ? Icons.mic : Icons.mic_off),
    title: Text(view.peer),
    subtitle: Text(view.target),
    trailing: IconButton(
      onPressed: onStop,
      icon: const Icon(Icons.stop_circle),
      tooltip: MaterialLocalizations.of(context).closeButtonTooltip,
    ),
  );
}
