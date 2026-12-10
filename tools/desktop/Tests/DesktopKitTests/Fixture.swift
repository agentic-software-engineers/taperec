import Foundation

/// The example values taperec's tests use, from the copy of its fixture set that a Rust test keeps current.
enum Fixture {
    /// Every value by its name, read from `fixture.txt` beside this file.
    static let values: [String: String] = {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("fixture.txt")
        let text = (try? String(contentsOf: url, encoding: .utf8)) ?? ""
        var values: [String: String] = [:]
        // Take every line that holds a name and a value
        for line in text.split(separator: "\n") {
            let parts = line.split(separator: "=", maxSplits: 1).map(String.init)
            // Keep a line split into a name and its value
            if parts.count == 2 { values[parts[0]] = parts[1] }
        }
        return values
    }()

    /// An app a test drives.
    static var app: String { values["APP", default: ""] }
    /// A command a tape pastes.
    static var command: String { values["COMMAND", default: ""] }
    /// Text a tape types.
    static var typed: String { values["TYPED", default: ""] }
}
