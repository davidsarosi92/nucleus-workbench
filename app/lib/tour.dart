// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Nucleus shown step by step, on a scratch database.
library;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'model.dart';
import 'words.dart';

typedef TourStep = ({String title, String text, String sql});

List<TourStep> readTour(String file) => [
  for (final part in file.split(RegExp(r'^-- ## ', multiLine: true)).skip(1))
    () {
      final lines = part.trimRight().split('\n');
      final words = lines.skip(1).takeWhile((l) => l.startsWith('--')).toList();
      return (
        title: lines.first.trim(),
        text: words.map((l) => l.substring(2).trim()).join(' ').replaceAll('  ', '\n\n').trim(),
        sql: lines.skip(1 + words.length).join('\n').trim(),
      );
    }(),
];

class Tour {
  Tour(this.steps);
  final List<TourStep> steps;
  int at = 0;
  TourStep get step => steps[at];

  static Future<void> start(AppState app) async {
    final steps = readTour(await rootBundle.loadString('assets/tour.sql'));
    final w = app.scratch('Tour');
    w.tour = Tour(steps);
    w.sql.text = steps.first.sql;
    app.show(w);
  }
}

class TourCard extends StatelessWidget {
  const TourCard(this.w, {super.key});
  final Workspace w;

  void _go(int step) {
    w.tour!.at = step;
    w.sql.text = w.tour!.step.sql;
    w.poll();
  }

  @override
  Widget build(BuildContext context) {
    final tour = w.tour!;
    final c = Theme.of(context).colorScheme;
    return Container(
      margin: const EdgeInsets.fromLTRB(8, 4, 8, 4),
      padding: const EdgeInsets.fromLTRB(14, 8, 8, 8),
      decoration: BoxDecoration(color: c.secondaryContainer, borderRadius: BorderRadius.circular(8)),
      // Never more than a part of the page, however large the letters.
      constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.38),
      child: DefaultTextStyle.merge(
        style: TextStyle(color: c.onSecondaryContainer),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(tr(tour.step.title), style: const TextStyle(fontWeight: FontWeight.w600)),
                  ),
                  Text(tr('{0} of {1}', [tour.at + 1, tour.steps.length]), style: const TextStyle(fontSize: 12)),
                  IconButton(
                    tooltip: tr('Leave the tour'),
                    icon: const Icon(Icons.close, size: 16),
                    onPressed: () {
                      w.tour = null;
                      w.poll();
                    },
                  ),
                ],
              ),
              ConstrainedBox(
                constraints: BoxConstraints(maxHeight: (MediaQuery.sizeOf(context).height * 0.1).clamp(32, 96)),
                child: SingleChildScrollView(child: Text(tr(tour.step.text), style: const TextStyle(fontSize: 13))),
              ),
              const SizedBox(height: 4),
              Wrap(
                spacing: 8,
                children: [
                  FilledButton(onPressed: w.running ? null : w.executeAll, child: Text(tr('Run this step'))),
                  TextButton(
                    onPressed: tour.at == 0 || w.running ? null : () => _go(tour.at - 1),
                    child: Text(tr('Back')),
                  ),
                  TextButton(
                    onPressed: tour.at + 1 == tour.steps.length || w.running ? null : () => _go(tour.at + 1),
                    child: Text(tr('Next')),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
