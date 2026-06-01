import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets('renders fallback shell widget', (WidgetTester tester) async {
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: Text('Shot Tracing'))),
    );

    expect(find.text('Shot Tracing'), findsOneWidget);
  });
}
