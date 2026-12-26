import 'package:material_ui/material_ui.dart';

import 'session.dart';

class StreamViewport extends StatelessWidget {
  const StreamViewport({
    super.key,
    required this.textureId,
    required this.stats,
  });
  final int textureId;
  final Stream<StageStats> stats;

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      Texture(textureId: textureId),
      Align(
        alignment: Alignment.topLeft,
        child: IgnorePointer(
          child: StreamBuilder<StageStats>(
            stream: stats,
            builder: (context, snapshot) {
              final s = snapshot.data;
              if (s == null) return const SizedBox.shrink();
              return ColoredBox(
                color: Colors.black87,
                child: Padding(
                  padding: const EdgeInsets.all(8),
                  child: Text(
                    'Capture ${s.captureUs} Вµs В· Encode ${s.encodeUs} Вµs\n'
                    'RTT ${s.rttUs} Вµs В· Jitter ${s.jitterUs} Вµs\n'
                    'Decode ${s.decodeUs} Вµs В· Render ${s.renderUs} Вµs\n'
                    '${s.kbps} kbps В· ABR ${s.abrReason}',
                    style: const TextStyle(color: Colors.white),
                  ),
                ),
              );
            },
          ),
        ),
      ),
    ],
  );
}
