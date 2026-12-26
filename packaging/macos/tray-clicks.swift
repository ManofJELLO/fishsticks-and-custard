// Clicks the running fscd's menu bar icon, as a mouse does, and checks what
// comes up: `swift packaging/macos/tray-clicks.swift "$(pgrep -x fscd)"`
// (ci.yml does, too; -v lists its windows, and a folder after that gets a
// picture of the screen at each step). A left click shows the popup and
// another hides it; a right click, and one with Control held, open the menu.
//
// Clicking needs the Accessibility permission. Where no click at all gets
// through, it says so and ends with 2: nothing was checked.
import AppKit

// By process: the system names a window's owner after the app, not fscd.
guard CommandLine.arguments.count > 1, let pid = Int(CommandLine.arguments[1]) else {
    print("::error::which process is fscd? (it isn't running?)")
    exit(2)
}
let verbose = CommandLine.arguments.contains("-v")
let pictures = CommandLine.arguments.count > 3 ? CommandLine.arguments[3] : nil
var step = 0

struct Shown {
    var icon: CGRect?
    var popup = false
    var menu = false
}

func shown() -> Shown {
    var s = Shown()
    let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
    for w in all where w[kCGWindowOwnerPID as String] as? Int == pid {
        guard let layer = w[kCGWindowLayer as String] as? Int,
              let bounds = w[kCGWindowBounds as String] as? NSDictionary,
              let rect = CGRect(dictionaryRepresentation: bounds) else { continue }
        if verbose { print("  layer \(layer): \(rect)") }
        switch layer {
        case Int(CGWindowLevelForKey(.statusWindow)): s.icon = rect
        case Int(CGWindowLevelForKey(.popUpMenuWindow)): s.menu = true
        default: if rect.width > 300 { s.popup = true }
        }
    }
    return s
}

func click(_ button: CGMouseButton, _ at: CGPoint, _ flags: CGEventFlags = []) {
    let (down, up): (CGEventType, CGEventType) = button == .left ? (.leftMouseDown, .leftMouseUp) : (.rightMouseDown, .rightMouseUp)
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: at, mouseButton: button)?.post(tap: .cghidEventTap)
    usleep(200_000)
    for type in [down, up] {
        let e = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: button)
        e?.flags = flags
        e?.post(tap: .cghidEventTap)
        usleep(80_000)
    }
    usleep(1_500_000) // also so the next isn't a double click
}

func escape() {
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: 0x35, keyDown: down)
        e?.flags = [] // else it can still have the last click's Control
        e?.post(tap: .cghidEventTap)
        usleep(80_000)
    }
    usleep(800_000)
}

guard let icon = shown().icon else {
    print("::error::no menu bar icon of fscd's in sight: its clicks aren't checked")
    for w in CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? [] {
        print("  \(w[kCGWindowOwnerName as String] ?? "?") \(w[kCGWindowOwnerPID as String] ?? 0) layer \(w[kCGWindowLayer as String] ?? "?") on screen \(w[kCGWindowIsOnscreen as String] ?? 0)")
    }
    exit(2)
}
let at = CGPoint(x: icon.midX, y: icon.midY)
print("the icon is at \(icon)")

var wrong: [String] = []
var got = false
func expect(_ what: String, popup: Bool, menu: Bool) {
    let s = shown()
    got = got || s.popup || s.menu
    let ok = s.popup == popup && s.menu == menu
    print("\(ok ? "ok   " : "WRONG") \(what): popup \(s.popup), menu \(s.menu)")
    if !ok { wrong.append(what) }
    step += 1
    if let pictures {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        p.arguments = ["-x", "\(pictures)/step-\(step).png"]
        try? p.run()
        p.waitUntilExit()
    }
}

click(.right, at)
expect("a right click opens the menu", popup: false, menu: true)
escape()
expect("Escape closes it", popup: false, menu: false)
click(.left, at)
expect("a left click shows the popup", popup: true, menu: false)
click(.left, at)
expect("another hides it", popup: false, menu: false)
click(.left, at, .maskControl)
expect("with Control, it opens the menu", popup: false, menu: true)
escape()
expect("Escape closes that too", popup: false, menu: false)
click(.left, at)
expect("and then a left click shows the popup", popup: true, menu: false)
click(.right, at)
expect("a right click opens the menu over it", popup: true, menu: true)
escape()
click(.left, at)
expect("and a left click hides it", popup: false, menu: false)

if !got {
    print("::error::no click got through (Accessibility: \(AXIsProcessTrusted())): the icon's clicks aren't checked")
    exit(2)
} else if !wrong.isEmpty {
    print("::error::the menu bar icon: \(wrong.joined(separator: "; "))")
    exit(1)
}
