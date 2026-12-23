// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// Builds the Rust core for the target and puts it into the app.

import 'dart:io';

import 'package:code_assets/code_assets.dart';
import 'package:hooks/hooks.dart';

String triple(CodeConfig c) => switch ((c.targetOS, c.targetArchitecture)) {
  (OS.macOS, Architecture.arm64) => 'aarch64-apple-darwin',
  (OS.macOS, Architecture.x64) => 'x86_64-apple-darwin',
  (OS.iOS, Architecture.arm64) =>
    c.iOS.targetSdk == IOSSdk.iPhoneSimulator ? 'aarch64-apple-ios-sim' : 'aarch64-apple-ios',
  (OS.iOS, Architecture.x64) => 'x86_64-apple-ios',
  (OS.android, Architecture.arm64) => 'aarch64-linux-android',
  (OS.android, Architecture.x64) => 'x86_64-linux-android',
  (OS.linux, Architecture.x64) => 'x86_64-unknown-linux-gnu',
  (OS.linux, Architecture.arm64) => 'aarch64-unknown-linux-gnu',
  (OS.windows, Architecture.x64) => 'x86_64-pc-windows-msvc',
  (final os, final arch) => throw UnsupportedError('no core for $os on $arch'),
};

void main(List<String> args) => build(args, (input, output) async {
  if (!input.config.buildCodeAssets) return;
  final code = input.config.code;
  final target = triple(code);
  final root = input.packageRoot.resolve('../');
  final env = <String, String>{};
  if (code.targetOS == OS.macOS) env['MACOSX_DEPLOYMENT_TARGET'] = '11.0';
  if (code.targetOS == OS.macOS) {
    // Flutter runs hooks with a bare environment: the C compiler finds no SDK in it.
    final sdk = await Process.run('/usr/bin/xcrun', ['--sdk', 'macosx', '--show-sdk-path']);
    if (sdk.exitCode == 0) env['SDKROOT'] = (sdk.stdout as String).trim();
  }
  if (code.targetOS == OS.iOS) env['IPHONEOS_DEPLOYMENT_TARGET'] = '13.0';
  if (code.targetOS == OS.android) {
    // The NDK's compiler links; it is named for the API level.
    final clang = code.cCompiler!.compiler;
    final linker = File.fromUri(clang.resolve('$target${code.android.targetNdkApi}-clang'));
    env['CARGO_TARGET_${target.toUpperCase().replaceAll('-', '_')}_LINKER'] = linker.path;
    env['CC_${target.replaceAll('-', '_')}'] = linker.path;
    env['AR_${target.replaceAll('-', '_')}'] = code.cCompiler!.archiver.toFilePath();
  }
  final cargo = '${Platform.environment['HOME'] ?? Platform.environment['USERPROFILE']}/.cargo/bin/cargo';
  final r = await Process.run(
    File(cargo).existsSync() ? cargo : 'cargo',
    ['build', '--release', '--locked', '-p', 'wb-ffi', '--target', target],
    workingDirectory: root.toFilePath(),
    environment: env,
  );
  if (r.exitCode != 0) throw Exception('cargo: ${r.stderr}');
  final file = root.resolve('target/$target/release/${code.targetOS.dylibFileName('workbench')}');
  output.assets.code.add(
    CodeAsset(package: input.packageName, name: 'core', linkMode: DynamicLoadingBundled(), file: file),
  );
  output.dependencies.addAll([
    root.resolve('Cargo.lock'),
    root.resolve('Cargo.toml'),
    for (final d in ['crates/wb-core/', 'crates/wb-ffi/'])
      for (final f in Directory.fromUri(root.resolve(d)).listSync(recursive: true).whereType<File>())
        if (f.path.endsWith('.rs') || f.path.endsWith('.toml')) f.uri,
  ]);
});
