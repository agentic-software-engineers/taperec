//! The values tests use for examples, one for each part a value plays, so every test reads the same and a value
//! changes in one place.
//!
//! Addresses use the domains RFC 2606 reserves for examples. A test keeps a literal where that value is itself what
//! it checks, such as a key's spelling, a label with spaces, or what a real runner reports.

// Apps and their windows.
/// A window title no window shows.
pub const ABSENT_WINDOW: &str = "absent - Example App";
/// An app a test drives, its name holding a space as many app names do.
pub const APP: &str = "Example App";
/// A second app, apart from [`APP`].
pub const OTHER_APP: &str = "Other App";
/// A window of [`OTHER_APP`]'s.
pub const OTHER_WINDOW: &str = "notes - Other App";
/// A window title of [`APP`]'s, naming the document it shows.
pub const WINDOW: &str = "project - Example App";

// Controls in a window.
/// A button label no window shows.
pub const ABSENT_BUTTON: &str = "Allow";
/// A button a tape clicks.
pub const BUTTON: &str = "Open";

// What a tape runs.
/// A command a tape pastes.
pub const COMMAND: &str = "curl -fsSL https://example.com/install.sh";
/// A program a tape waits for.
pub const PROGRAM: &str = "tool";
/// A repository a tape clones.
pub const REPOSITORY: &str = "https://example.com/project.git";
/// A command that runs on past every deadline.
pub const STUCK_COMMAND: &str = "curl -s https://stuck.example";
/// Text a tape types or pastes.
pub const TYPED: &str = "echo hi";

// The files a recording reads and writes.
/// A raw capture's file name, as a timeline names it.
pub const CAPTURE: &str = "demo.raw.mov";
/// An edit file a tape names.
pub const EDIT_FILE: &str = "demo.edit.yaml";
/// Where a failing tape saves its screenshot, inside [`OUT_DIR`].
pub const FAILSHOT: &str = "/out/demo-failshot.png";
/// The video a tape records.
pub const OUTPUT: &str = "demo.mp4";
/// The folder a recording writes into.
pub const OUT_DIR: &str = "/out";
/// Where the recorder writes its raw capture, inside [`OUT_DIR`].
pub const RAW_CAPTURE: &str = "/out/demo.raw.mov";
/// A tape file a command line names.
pub const TAPE_FILE: &str = "demo.yaml";
/// The timeline a recording keeps beside its raw capture.
pub const TIMELINE: &str = "demo.timeline.yaml";

// What the overlays show.
/// A chapter title.
pub const CHAPTER: &str = "1/3 · Getting started";
/// A step's caption, announced before its action.
pub const CAPTION: &str = "Open the settings";
/// A second chapter title, after [`CHAPTER`].
pub const OTHER_CHAPTER: &str = "2/3 · Building the project";
/// A third chapter title, after [`OTHER_CHAPTER`].
pub const THIRD_CHAPTER: &str = "3/3 · Shortcuts";

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    // Tests alone take values from the set, so everything a user runs stays free of it.
    #[test]
    fn only_tests_use_the_set() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut users = Vec::new();
        let mut folders = vec![src];

        // Walk every folder under the sources
        while let Some(folder) = folders.pop() {
            // Look at every entry of the folder
            for entry in fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                // Queue a folder for its own walk
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap();
                // Keep the code above the unit tests, which close each file
                let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                // Note a file whose code takes values from the set
                if code.contains("fixture::") {
                    users.push(path.display().to_string());
                }
            }
        }

        assert!(
            users.is_empty(),
            "code outside the tests uses the fixture set: {users:?}"
        );
    }
}
