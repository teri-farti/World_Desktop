import 'package:flutter_test/flutter_test.dart';
import 'package:world_desktop/main.dart';

void main() {
  testWidgets('starts without native services', (tester) async {
    await tester.pumpWidget(const WorldDesktop());
    await tester.pumpAndSettle();
    expect(find.text('World Desktop'), findsOneWidget);
  });
}
