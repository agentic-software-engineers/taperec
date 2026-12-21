//! End-to-end checks of the binary's exit codes and messages.

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use taperec::fixture::TAPE_FILE;

/// The outcome of a test, which fails on any error it meets.
type TestResult = Result<(), Box<dyn Error>>;

/// The usage text the binary shows for help and after a usage error.
const USAGE: &str =
    "usage: taperec <tape.yaml> [--out-dir DIR] [--failshot PNG] [--recorder auto|native|ffmpeg]
       taperec check <tape.yaml>...
       taperec launchers
       taperec render <name.timeline.yaml> [--edit FILE] [--out FILE]
       taperec schema [tape|edit]\n";

/// Runs the binary, returning its exit code and stderr.
#[expect(
    clippy::disallowed_methods,
    reason = "integration tests run the real binary"
)]
fn taperec(args: &[&str]) -> Result<(Option<i32>, String), Box<dyn Error>> {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_taperec"))
        .args(args)
        .output()?;
    // Expect every report on stderr, with stdout kept clean
    assert_eq!(stdout, b"");
    Ok((status.code(), String::from_utf8(stderr)?))
}

/// Writes `content` to a tape file unique to this test run.
fn tape(name: &str, content: &str) -> Result<String, Box<dyn Error>> {
    let dir = std::env::temp_dir().join(format!("taperec-cli-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let path: PathBuf = dir.join(format!("{name}.yaml"));
    fs::write(&path, content)?;
    path.into_os_string()
        .into_string()
        .map_err(|p| format!("non-UTF-8 path {}", p.display()).into())
}

// Help prints the usage and succeeds.
#[test]
fn help_prints_usage_and_succeeds() -> TestResult {
    let outcome = taperec(&["--help"])?;

    assert_eq!(outcome, (Some(0), USAGE.to_owned()));
    Ok(())
}

// The version option prints the name and the version.
#[test]
fn version_prints_name_and_version() -> TestResult {
    let outcome = taperec(&["--version"])?;

    assert_eq!(
        outcome,
        (Some(0), format!("taperec {}\n", env!("CARGO_PKG_VERSION")))
    );
    Ok(())
}

// A usage error exits with 2 and shows the usage.
#[test]
fn usage_errors_exit_2_with_usage() -> TestResult {
    let no_tape = taperec(&[])?;
    let unknown_option = taperec(&["--fast", TAPE_FILE])?;

    assert_eq!(
        no_tape,
        (Some(2), format!("taperec: no tape given\n{USAGE}"))
    );
    assert_eq!(
        unknown_option,
        (Some(2), format!("taperec: unknown option --fast\n{USAGE}"))
    );
    Ok(())
}

// A missing tape exits with 1 and names its path.
#[test]
fn missing_tape_exits_1() -> TestResult {
    let (code, message) = taperec(&["/nonexistent/demo.yaml"])?;

    assert_eq!(code, Some(1));
    assert!(
        message.starts_with("taperec: cannot read /nonexistent/demo.yaml: "),
        "{message}"
    );
    Ok(())
}

// A parse error names the file, the line, the column and the problem.
#[test]
fn parse_errors_name_file_line_column_and_problem() -> TestResult {
    let path = tape(
        "bad",
        "version: 1\noutput: a.mp4\nsteps:\n  - key: Return\n",
    )?;

    let outcome = taperec(&[&path])?;

    assert_eq!(
        outcome,
        (
            Some(1),
            format!(
                "taperec: {path}:4:10: expected keys like `return` or `primary+shift+p`, got `Return`\n"
            )
        )
    );
    Ok(())
}

// A broken rule names the step it concerns.
#[test]
fn rule_errors_name_the_step() -> TestResult {
    let path = tape("rule", "version: 1\noutput: a.mp4\nsteps:\n  - set: {}\n")?;

    let outcome = taperec(&[&path])?;

    assert_eq!(
        outcome,
        (
            Some(1),
            format!("taperec: {path}: steps[0]: `set` needs `typingSpeed` or `moveDuration`\n")
        )
    );
    Ok(())
}

// The README shows the example tape.
#[test]
fn the_readme_shows_the_example_tape() -> TestResult {
    let root = env!("CARGO_MANIFEST_DIR");
    let tape = fs::read_to_string(format!("{root}/examples/hello.yaml"))?;

    let readme = fs::read_to_string(format!("{root}/README.md"))?;

    assert!(readme.contains(&format!("# tutorials/hello.yaml\n{tape}```")));
    Ok(())
}

// The example tape passes the check.
#[test]
fn the_example_tape_passes_the_check() -> TestResult {
    let path = format!("{}/examples/hello.yaml", env!("CARGO_MANIFEST_DIR"));

    let outcome = taperec(&["check", &path])?;

    assert_eq!(outcome, (Some(0), String::new()));
    Ok(())
}

// Every tape among the tests passes the check.
#[test]
fn test_tapes_are_valid() -> TestResult {
    let mut tapes = Vec::new();
    // Gather every tape among the tests
    for entry in fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests"))? {
        let path = entry?.path();
        let edit = path.to_string_lossy().ends_with(".edit.yaml");
        // Take each YAML file but the edits, which the check covers through the tapes that name them
        if path.extension().is_some_and(|e| e == "yaml") && !edit {
            tapes.push(
                path.into_os_string()
                    .into_string()
                    .map_err(|p| format!("{p:?}"))?,
            );
        }
    }
    let args: Vec<&str> = ["check"]
        .into_iter()
        .chain(tapes.iter().map(String::as_str))
        .collect();

    let outcome = taperec(&args)?;

    assert_eq!(tapes.len(), 2, "{tapes:?}");
    assert_eq!(outcome, (Some(0), String::new()));
    Ok(())
}

// The check validates a tape alone.
#[test]
fn check_validates_without_recording() -> TestResult {
    let good = tape(
        "checkgood",
        "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 1s\n",
    )?;

    let outcome = taperec(&["check", &good])?;

    assert_eq!(outcome, (Some(0), String::new()));
    Ok(())
}

// The check names the first invalid tape.
#[test]
fn check_names_the_first_invalid_tape() -> TestResult {
    let good = tape(
        "checkfirstgood",
        "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 1s\n",
    )?;
    let bad = tape(
        "checkbad",
        "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 5x\n",
    )?;

    let (code, message) = taperec(&["check", &good, &bad])?;

    assert_eq!(code, Some(1));
    assert!(
        message.starts_with(&format!("taperec: {bad}:4:")),
        "{message}"
    );
    Ok(())
}

// The check refuses a tape from another version and names the version it reads.
#[test]
fn check_refuses_a_tape_from_another_version() -> TestResult {
    let newer = tape("newer", "version: 2\noutput: a.mp4\nsteps: []\n")?;

    let (code, message) = taperec(&["check", &newer])?;

    assert_eq!(code, Some(1));
    assert!(
        message.starts_with(&format!("taperec: {newer}:1:")),
        "{message}"
    );
    assert!(message.contains("reads version 1"), "{message}");
    Ok(())
}

// A render names a missing timeline.
#[test]
fn render_reports_a_missing_timeline() -> TestResult {
    let (code, message) = taperec(&["render", "/nonexistent/a.timeline.yaml"])?;

    assert_eq!(code, Some(1));
    assert!(
        message.starts_with("taperec: timeline /nonexistent/a.timeline.yaml: "),
        "{message}"
    );
    Ok(())
}

// The schema prints as JSON on stdout.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "integration tests run the real binary"
)]
fn schema_prints_json_on_stdout() -> TestResult {
    let output = Command::new(env!("CARGO_BIN_EXE_taperec"))
        .arg("schema")
        .output()?;

    assert_eq!(output.status.code(), Some(0));
    let schema = String::from_utf8(output.stdout)?;
    assert!(
        schema.starts_with('{') && schema.contains("\"steps\""),
        "{schema}"
    );
    Ok(())
}

// Recording on an OS without an implementation names that OS and points to rendering.
#[test]
#[cfg(not(target_os = "macos"))]
fn records_where_an_implementation_exists() -> TestResult {
    let path = tape("ok", "version: 1\noutput: a.mp4\nsteps:\n  - sleep: 1s\n")?;

    let (code, message) = taperec(&[&path])?;

    assert_eq!(code, Some(1));
    assert_eq!(
        message,
        format!(
            "taperec: taperec records on macOS so far, and renders anywhere: on {}, render a recording with `taperec render`\n",
            std::env::consts::OS
        )
    );
    Ok(())
}
