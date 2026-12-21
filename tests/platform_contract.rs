//! The desktop contract against the OS's own desktop and recorder, witnessed by the fixture app. It runs on a
//! desktop session that grants input and screen capture, with `TAPEREC_FIXTURE` and `TAPEREC_COVER` naming the
//! built fixture and cover bundles:
//! `cargo test --features contract --test platform_contract`.
//!
//! The contract runs on the main thread, as taperec plays its tapes there: the OS keeps some of what the desktop
//! reports, such as the running apps, up to date through the main thread's run loop.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::the_native_desktop_keeps_every_contract();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use taperec::platform::contract::{
        platform_contracts, recorder_contracts, Broken, Witness, PANEL_BUTTON,
    };
    use taperec::platform::{desktop, recorder, RecorderChoice};
    use taperec_macos::access;

    /// The fixture app's name, as its bundle and its process carry it.
    const FIXTURE: &str = "taperec-fixture";
    /// The app focus switches to, started before the contracts so focus meets it running.
    const OTHER: &str = "Terminal";
    /// The cover app's name, as its bundle and its process carry it.
    const COVER: &str = "taperec-cover";
    /// Where the fixture logs what reaches it.
    const LOG: &str = "/tmp/taperec-fixture.log";

    /// The macOS fixture app, its log, the cover app's bundle, and ffprobe to read recordings.
    struct Fixture {
        cover: PathBuf,
    }

    impl Witness for Fixture {
        fn fixture_app(&self) -> &'static str {
            FIXTURE
        }

        fn other_app(&self) -> &'static str {
            OTHER
        }

        fn standard_launcher(&self) -> &'static str {
            "Finder"
        }

        fn cover_app(&self) -> &'static str {
            COVER
        }

        fn cover(&mut self, shown: bool) {
            // Open the cover app and wait until its panel answers, or quit it
            if shown {
                open(&self.cover);
                ready(COVER, PANEL_BUTTON);
            } else {
                quit(COVER);
            }
        }

        // The fixture names modifiers as macOS does, so ⌘ reads as tapes' `primary`
        fn log(&mut self) -> Vec<String> {
            fs::read_to_string(LOG)
                .unwrap_or_default()
                .lines()
                // Rewrite each chord line in tapes' names, and keep every other line as logged
                .map(|line| match line.strip_prefix("chord ") {
                    Some(rest) => {
                        let mut parts = rest.splitn(2, ' ');
                        let held: BTreeSet<&str> = parts
                            .next()
                            .unwrap_or_default()
                            .split('+')
                            // Read ⌘ as `primary` and keep every other modifier
                            .map(|m| if m == "cmd" { "primary" } else { m })
                            .collect();
                        let held: Vec<&str> = held.into_iter().collect();
                        format!(
                            "chord {} {}",
                            held.join("+"),
                            parts.next().unwrap_or_default()
                        )
                    }
                    None => line.to_owned(),
                })
                .collect()
        }

        fn video(&mut self, path: &Path) -> Option<(Duration, Duration)> {
            let probe = |entries: &[&str]| {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the contract reads recordings with ffprobe, as the render does"
                )]
                let output = Command::new("ffprobe")
                    .args(["-v", "error"])
                    .args(entries)
                    .args(["-of", "csv=p=0"])
                    .arg(path)
                    .output()
                    .ok()?;
                output
                    .status
                    .success()
                    .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            };
            let seconds = |text: String| text.parse::<f64>().ok().map(Duration::from_secs_f64);
            // Read the start from the tag a ScreenCaptureKit recording carries, else from the container, as the render does
            let start = probe(&["-show_entries", "format_tags=com.taperec.start"])
                .filter(|tag| !tag.is_empty())
                .or_else(|| probe(&["-show_entries", "format=start_time"]))
                .and_then(seconds)?;
            // Measure from the first video packet to the last, as a live Matroska capture carries its length in its packets alone
            let packets = probe(&["-select_streams", "v:0", "-show_entries", "packet=pts_time"])?;
            let times: Vec<f64> = packets
                .lines()
                .filter_map(|t| t.trim().parse().ok())
                .collect();
            let length = Duration::from_secs_f64(times.last()? - times.first()?);
            Some((start, length))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            quit(COVER);
            quit(FIXTURE);
        }
    }

    /// Opens the app bundle at `path` through Launch Services, as apps start on a desktop.
    fn open(path: &Path) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the contract starts the apps it drives"
        )]
        let opened = Command::new("open")
            .arg("-n")
            .arg(path)
            .status()
            .expect("open runs");
        assert!(opened.success(), "{} opens", path.display());
    }

    /// Starts the installed app `name` in the background and waits until it shows a window, however long a cold
    /// start takes on the runner, so the window lies beneath every app opened after it.
    fn launch(name: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the contract starts the apps it drives"
        )]
        let opened = Command::new("open")
            .args(["-g", "-a", name])
            .status()
            .expect("open runs");
        assert!(opened.success(), "{name} opens");
        let deadline = Instant::now() + Duration::from_secs(120);
        // Wait for the app's first window
        while !access::has_window(name) {
            assert!(
                Instant::now() < deadline,
                "{name} never showed a window. Window titles: {:?}",
                access::window_titles()
            );
            #[expect(
                clippy::disallowed_methods,
                reason = "the contract waits in real time for a real app"
            )]
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Waits until the app `name` shows a button labelled `label` to accessibility. A sandboxed app answers
    /// accessibility only once its first start completes, which takes tens of seconds on a fresh runner.
    fn ready(name: &str, label: &str) {
        let deadline = Instant::now() + Duration::from_secs(120);
        // Look again until the button shows
        while !access::buttons()
            .iter()
            .any(|b| b.app == name && b.label == label)
        {
            // Name what accessibility shows once the wait for the button runs out
            if Instant::now() >= deadline {
                let shown: Vec<(String, String)> = access::buttons()
                    .into_iter()
                    .map(|b| (b.app, b.label))
                    .collect();
                panic!(
                    "{name} never showed {label}. Buttons: {shown:?}. Window titles: {:?}",
                    access::window_titles()
                );
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "the contract waits in real time for a real app"
            )]
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// Quits the app named `name`.
    fn quit(name: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the contract quits the apps it started"
        )]
        let _ = Command::new("pkill").args(["-x", name]).status();
    }

    /// The app bundle the environment variable `name` points at.
    fn bundle(name: &str) -> PathBuf {
        #[expect(
            clippy::disallowed_methods,
            reason = "the contract runs on a runner that builds the apps and names them in the environment"
        )]
        let path = std::env::var(name).unwrap_or_else(|_| panic!("{name} names an app bundle"));
        PathBuf::from(path)
    }

    /// Starts the app focus switches to in the background, then the fixture bundle named by `TAPEREC_FIXTURE`
    /// through Launch Services, as apps start on a desktop, and waits until the fixture logs that it is ready.
    fn fixture() -> Fixture {
        launch(OTHER);
        let _ = fs::remove_file(LOG);
        open(&bundle("TAPEREC_FIXTURE"));
        let deadline = Instant::now() + Duration::from_secs(20);
        // Wait for the fixture's first line
        while !fs::read_to_string(LOG)
            .unwrap_or_default()
            .lines()
            .any(|l| l == "ready")
        {
            assert!(Instant::now() < deadline, "the fixture never started");
            #[expect(
                clippy::disallowed_methods,
                reason = "the contract waits in real time for a real app"
            )]
            std::thread::sleep(Duration::from_millis(250));
        }
        Fixture {
            cover: bundle("TAPEREC_COVER"),
        }
    }

    /// The OS's own desktop and each of its recorders keep every contract.
    pub(super) fn the_native_desktop_keeps_every_contract() {
        let mut witness = fixture();
        let mut platform = desktop().expect("the OS's desktop");
        let mut outcomes: Vec<(String, Result<(), Broken>)> =
            platform_contracts(&mut platform, &mut witness)
                .into_iter()
                .map(|(name, kept)| (name.to_owned(), kept))
                .collect();
        // Hold each recorder to the recorder contracts, named by the choice that picks it
        for (choice, named) in [
            (RecorderChoice::Ffmpeg, "ffmpeg"),
            (RecorderChoice::Native, "native"),
        ] {
            let mut recorder = recorder(choice).expect("the OS's recorder");
            let dir = std::env::temp_dir()
                .join(format!("taperec-contract-{}-{named}", std::process::id()));
            fs::create_dir_all(&dir).expect("a scratch directory");
            outcomes.extend(
                recorder_contracts(&mut platform, &mut recorder, &mut witness, &dir)
                    .into_iter()
                    .map(|(name, kept)| (format!("{named}: {name}"), kept)),
            );
        }
        // Report every contract, so one run shows each broken one
        for (name, kept) in &outcomes {
            // Print each contract as kept or broken
            match kept {
                Ok(()) => eprintln!("kept    {name}"),
                Err(broken) => eprintln!("BROKEN  {name}: {broken}"),
            }
        }
        assert!(
            outcomes.iter().all(|(_, kept)| kept.is_ok()),
            "{} contracts",
            outcomes.len()
        );
    }
}
