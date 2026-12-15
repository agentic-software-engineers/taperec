import XCTest
@testable import DesktopKit

final class CommandTests: XCTestCase {
    // Chords parse as tapes write them.
    func testChordsParseLikeTapes() {
        XCTAssertEqual(Chord("return"), Chord("return"))
        XCTAssertEqual(Chord("return")?.key, .named("return"))
        XCTAssertEqual(Chord("primary+shift+p")?.modifiers, [.primary, .shift])
        XCTAssertEqual(Chord("primary+shift+p")?.key, .character("p"))
        XCTAssertEqual(Chord("ctrl+`")?.key, .character("`"))
        // Refuse every chord a tape would refuse
        for bad in ["", "cmd+", "+p", "cmd++p", "Return", "ctrl+shift", "cmd+cmd+a", "hyper+a", "ab", "cmd+é"] {
            XCTAssertNil(Chord(bad), bad)
        }
    }

    // Each command parses its own arguments.
    func testCommandsParseTheirArguments() {
        XCTAssertEqual(Command(["move", "10", "20"]), .move(x: 10, y: 20))
        XCTAssertEqual(Command(["type", Fixture.typed, "30"]), .type(Fixture.typed, delay: 30))
        XCTAssertEqual(Command(["type", "x", "0"]), .type("x", delay: 0))
        XCTAssertEqual(Command(["paste", Fixture.command]), .paste(Fixture.command))
        XCTAssertEqual(Command(["focus", Fixture.app]), .focus(Fixture.app))
        XCTAssertEqual(Command(["record", "/out/demo.raw.mov"]), .record("/out/demo.raw.mov"))
        XCTAssertEqual(Command(["encoder"]), .encoder)
        XCTAssertEqual(Command(["window-at", "960", "540"]), .windowAt(x: 960, y: 540))
        // Refuse every command with missing, extra or invalid arguments
        for bad in [[], ["move", "1"], ["move", "-1", "2"], ["type", "ab"], ["type", "", "30"],
                    ["type", "ab", "-1"], ["type", "ab", "fast"], ["focus", ""], ["jump"], ["click", "x"],
                    ["record"], ["record", ""], ["encoder", "x"], ["window-at", "1"], ["window-at", "1", "-2"]] {
            XCTAssertNil(Command(bad), "\(bad)")
        }
    }

    // Every output keeps one record per line, with tabs and line breaks inside a field turned to spaces.
    func testOutputsStayOneRecordPerLine() {
        let button = Button(app: "Core\tServices", frontmost: false, label: "Open\nnow",
                            frame: Frame(x: 963, y: 432, width: 112, height: 30))
        XCTAssertEqual(formatButtons([button]), "Core Services\tfalse\tOpen now\t963\t432\t112\t30\n")
        XCTAssertEqual(formatDock([(name: Fixture.app, frame: Frame(x: 1, y: 2, width: 3, height: 4))]),
                       "\(Fixture.app)\t1\t2\t3\t4\n")
        XCTAssertEqual(formatWindows(["a", "b"]), "a\nb\n")
        XCTAssertEqual(formatWindow(Frame(x: 10, y: 20, width: 300, height: 200)), "10\t20\t300\t200\n")
        XCTAssertEqual(formatWindow(nil), "")
    }

    // The tests read the fixture set.
    func testTheFixtureSetIsRead() {
        XCTAssertFalse(Fixture.app.isEmpty)
        XCTAssertFalse(Fixture.command.isEmpty)
        XCTAssertFalse(Fixture.typed.isEmpty)
    }

    // The named keys match the copy taperec keeps.
    func testNamedKeysMatchTaperec() throws {
        // Read the copy of NAMED_KEYS that a Rust test of taperec keeps current
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().appendingPathComponent("named-keys.txt")
        let rust = try String(contentsOf: url, encoding: .utf8).split(separator: "\n").map(String.init)
        XCTAssertEqual(namedKeys, rust)
    }
}
