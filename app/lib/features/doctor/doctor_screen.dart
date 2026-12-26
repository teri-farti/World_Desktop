import 'package:material_ui/material_ui.dart';

import 'doctor.dart';

class DoctorScreen extends StatefulWidget {
  const DoctorScreen({super.key, required this.controller});
  final DoctorController controller;
  @override
  State<DoctorScreen> createState() => _DoctorScreenState();
}

class _DoctorScreenState extends State<DoctorScreen> {
  late final Future<List<String>> report = widget.controller.runPreflight();

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('wd-doctor')),
    body: FutureBuilder<List<String>>(
      future: report,
      builder: (context, snapshot) {
        if (snapshot.hasError)
          return const Center(child: Icon(Icons.error_outline));
        final rows = snapshot.data;
        if (rows == null)
          return const Center(child: CircularProgressIndicator());
        return ListView(
          children: [for (final row in rows) ListTile(title: Text(row))],
        );
      },
    ),
  );
}
