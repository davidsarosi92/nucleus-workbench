// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The files that come with the app. Another app that is built on this one
/// has them under this package's name; they are asked for the same way.
library;

import 'package:flutter/services.dart';

final AssetBundle ours = _Ours();

class _Ours extends CachingAssetBundle {
  static const _package = 'packages/workbench/';
  Future<String>? _before;

  Future<String> _find() async {
    final all = (await AssetManifest.loadFromAssetBundle(rootBundle)).listAssets();
    return all.contains('${_package}assets/workbench.svg') ? _package : '';
  }

  @override
  Future<ByteData> load(String key) async => rootBundle.load('${await (_before ??= _find())}$key');
}
