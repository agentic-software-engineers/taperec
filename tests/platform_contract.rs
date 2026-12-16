//! The desktop contract against the OS's own desktop and recorder, witnessed by the fixture app. It runs on a
//! desktop session that grants input and screen capture, with `TAPEREC_FIXTURE` naming the built fixture bundle:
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

    use taperec::platform::contract::{platform_contracts, recorder_contracts, Witness};
    use taperec::platform::{desktop, recorder, RecorderChoice};

    /// The fixture app's name, as its bundle and its process carry it.
    const FIXTURE: &str = "taperec-fixture";
    /// Where the fixture logs what reaches it.
    const LOG: &str = "/tmp/taperec-fixture.log";

    /// The macOS fixture app, its log, and ffprobe to read recordings.
    struct Fixture;

    impl Witness for Fixture {
        fn fixture_app(&self) -> &'static str {
            FIXTURE
        }

        fn other_app(&self) -> &'static str {
            "Terminal"
        }

        fn standard_launcher(&self) -> &'static str {
            "Finder"
        }

        // The fixture names modifiers as macOS does, so ⌘ reads as tapes' `primary`
        fn log(&mut self) -> Vec<String> {
            fs::read_to_string(LOG)
                .unwrap_or_default()
                .lines()
                .map(|line| match line.strip_prefix("chord ") {
                    Some(rest) => {
                        let mut parts = rest.splitn(2, ' ');
                        let held: BTreeSet<&str> = parts
                            .next()
                            .unwrap_or_default()
                            .split('+')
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
            // Measure from the first video packet to the last, as a live Matroska capture records no duration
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
            #[expect(
                clippy::disallowed_methods,
                reason = "the contract quits the fixture app it started"
            )]
            let _ = Command::new("pkill").args(["-x", FIXTURE]).status();
        }
    }

    /// Starts the fixture bundle named by `TAPEREC_FIXTURE` through Launch Services, as apps start on a desktop,
    /// and waits until it logs that it is ready.
    fn fixture() -> Fixture {
        #[expect(
            clippy::disallowed_methods,
            reason = "the contract runs on a runner that builds the fixture and names it in the environment"
        )]
        let path = PathBuf::from(
            std::env::var("TAPEREC_FIXTURE").expect("TAPEREC_FIXTURE names the fixture app"),
        );
        let _ = fs::remove_file(LOG);
        #[expect(
            clippy::disallowed_methods,
            reason = "the contract starts the fixture app it drives"
        )]
        let opened = Command::new("open")
            .arg("-n")
            .arg(path)
            .status()
            .expect("open runs");
        assert!(opened.success(), "the fixture app opens");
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
        Fixture
    }

    /// The OS's own desktop and recorder keep every contract.
    pub(super) fn the_native_desktop_keeps_every_contract() {
        let mut witness = fixture();
        let mut platform = desktop().expect("the OS's desktop");
        let mut recorder = recorder(RecorderChoice::Auto).expect("the OS's recorder");
        let dir = std::env::temp_dir().join(format!("taperec-contract-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a scratch directory");
        let mut outcomes = platform_contracts(&mut platform, &mut witness);
        outcomes.extend(recorder_contracts(
            &mut platform,
            &mut recorder,
            &mut witness,
            &dir,
        ));
        // Report every contract, so one run shows each broken one
        for (name, kept) in &outcomes {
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
