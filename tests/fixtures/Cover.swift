// A window spanning the screen with an open panel on it, for the desktop contract on windows that cover others.
// It runs in the app sandbox, where the open panel comes from a separate system process.
import AppKit

final class Cover: NSObject, NSApplicationDelegate {
    var window: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let frame = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)
        let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "taperec cover"
        window.setFrame(frame, display: true)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        NSOpenPanel().beginSheetModal(for: window) { _ in }
        self.window = window
    }
}

let app = NSApplication.shared
let cover = Cover()
app.delegate = cover
app.setActivationPolicy(.regular)
app.run()
