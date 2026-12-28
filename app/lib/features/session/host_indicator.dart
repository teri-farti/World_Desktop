import 'dart:io';

import 'package:flutter/services.dart';

import '../../core/ffi/generated/api.dart' as api;
import '../../core/theme/theme.dart';
import 'exchange.dart';

class CouchSlots extends StatelessWidget {
  const CouchSlots(this.players, this.swap, {super.key});
  factory CouchSlots.forHost(Desktop app) => CouchSlots({
    for (final c in app.incoming)
      if (c.slot != null) int.parse(c.slot![1]): app.name(c.peer),
  }, (a, b) => app.run(() => api.swapGamepadSlots(slotA: a, slotB: b)));

  final Map<int, String> players;
  final void Function(int, int) swap;
  @override
  Widget build(BuildContext context) =>
      Panel(heading: 'Couch Co-op', icon: Icons.sports_esports_outlined, [
        chips([
          for (int slot = 1; slot <= 4; slot++)
            DragTarget<int>(
              onWillAcceptWithDetails: (d) =>
                  players.containsKey(slot) && d.data != slot,
              onAcceptWithDetails: (d) => swap(d.data, slot),
              builder: (c, over, _) {
                final tile = Container(
                  padding: const EdgeInsets.all(12),
                  width: 152,
                  decoration: BoxDecoration(
                    color: colors(c).primary
                        .withValues(alpha: over.isEmpty ? .08 : .3),
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Row(
                    children: [
                      Text(
                        'P$slot',
                        style: TextStyle(
                          color: colors(c).primary,
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                      space,
                      Expanded(
                        child: Text(
                          players[slot] ?? 'Свободно',
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ],
                  ),
                );
                return players.containsKey(slot)
                    ? Draggable<int>(
                        data: slot,
                        feedback: Material(child: tile),
                        child: tile,
                      )
                    : tile;
              },
            ),
        ]),
        gap,
        OutlinedButton.icon(
          icon: const Icon(Icons.swap_horiz),
          label: const Text('Поменять P1 и P2'),
          onPressed: players[1] != null && players[2] != null
              ? () => swap(1, 2)
              : null,
        ),
      ]);
}

class HostIndicator extends StatelessWidget {
  const HostIndicator(this.app, {super.key});
  final Desktop app;
  @override
  Widget build(BuildContext context) => FlowPage([
    if (app.incoming.isEmpty)
      Panel(heading: 'Нет сеансов', icon: Icons.cast, [
        const Text(
          'Подключитесь к партнёру или примите подключение на главной странице.',
        ),
        gap,
        FilledButton(
          onPressed: () => app.go(0),
          child: const Text('К подключению'),
        ),
      ]),
    if (app.incoming.isNotEmpty)
      FilledButton.icon(
        style: FilledButton.styleFrom(
          backgroundColor: colors(context).error,
          foregroundColor: colors(context).onError,
        ),
        onPressed: () => app.run(app.stop),
        icon: const Icon(Icons.stop_circle_outlined),
        label: const Text('Остановить все сеансы'),
      ),
    for (final c in app.incoming)
      Panel(
        heading: app.name(c.peer),
        icon: c.mic ? Icons.mic : Icons.mic_off,
        action: badge(
          c.paused
              ? 'Ожидание'
              : c.control
              ? 'Управление'
              : 'Наблюдатель',
        ),
        [
          Row(
            children: [
              Expanded(child: Text(app.label(c.target))),
              qrButton('Session ID', c.id),
              copy(c.id),
            ],
          ),
          gap,
          chips([
            badge(c.listening ? 'Звук передаётся' : 'Звук выключен'),
            badge(c.mic ? 'Микрофон активен' : 'Микрофон выключен'),
          ]),
          if (!c.paused && c.permissions['audio'] == true)
            SwitchListTile(
              title: const Text('Запретить прослушивание'),
              value: c.audioBlocked,
              onChanged: (v) => app.policy(c, audio: v),
            ),
          if (!c.paused && c.permissions['microphone'] == true)
            SwitchListTile(
              title: const Text('Заглушить микрофон'),
              value: c.micBlocked,
              onChanged: (v) => app.policy(c, mic: v),
            ),
          if (!c.paused &&
              Platform.isWindows &&
              c.target.containsKey('Physical') &&
              c.permissions['audio'] == true)
            SwitchListTile(
              title: const Text('Заглушить звук локально на хосте'),
              value: c.localMute,
              onChanged: (v) => app.policy(c, local: v),
            ),
          if (c.control && !c.paused) Inbox(app, c),
          gap,
          chips([
            if (c.canControl && !c.paused)
              OutlinedButton(
                onPressed: () => app.run(
                  () => api.grantControl(sessionId: c.id, enabled: !c.control),
                ),
                child: Text(
                  c.control ? 'Забрать управление' : 'Передать управление',
                ),
              ),
            FilledButton.icon(
              style: FilledButton.styleFrom(
                backgroundColor: colors(context).error,
                foregroundColor: colors(context).onError,
              ),
              onPressed: () => app.platformEvent(MethodCall('kill', c.id)),
              icon: const Icon(Icons.stop_circle),
              label: const Text('Отключить'),
            ),
          ]),
        ],
      ),
    if (app.incoming.isNotEmpty) CouchSlots.forHost(app),
  ]);
}
