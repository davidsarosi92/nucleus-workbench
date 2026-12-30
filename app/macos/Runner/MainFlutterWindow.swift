import Cocoa
import FlutterMacOS

class MainFlutterWindow: NSWindow, NSWindowDelegate {
  private var channel: FlutterMethodChannel?

  override func awakeFromNib() {
    let flutterViewController = FlutterViewController()
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)
    self.contentMinSize = NSSize(width: 480, height: 420)
    // Where the user left it, else large enough to work in.
    if !self.setFrameUsingName("main") {
      self.setContentSize(NSSize(width: 1240, height: 820))
      self.center()
    }
    self.setFrameAutosaveName("main")

    self.delegate = self
    channel = FlutterMethodChannel(
      name: "workbench/window", binaryMessenger: flutterViewController.engine.binaryMessenger)

    RegisterGeneratedPlugins(registry: flutterViewController)

    super.awakeFromNib()
  }

  /// Its closing ends the app, unless that goes on without it. The app may
  /// ask first: the window stays till then.
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    channel?.invokeMethod("close", arguments: nil) { stays in
      if stays as? Bool != true { NSApp.terminate(nil) }
    }
    return false
  }
}
