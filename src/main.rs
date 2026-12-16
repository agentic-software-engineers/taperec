//! Command-line entry point for `taperec`.

use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

use taperec::{app, cli, edit, tape};

fn main() -> ExitCode {
    // Run what the command line asks for
    match cli::parse(env::args_os().skip(1)) {
        Ok(cli::Invocation::Version) => {
            eprintln!("taperec {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(cli::Invocation::Help) => {
            eprintln!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(cli::Invocation::Schema(kind)) => {
            // Pick the schema for the file kind
            let schema = match kind {
                cli::SchemaKind::Tape => tape::schema(),
                cli::SchemaKind::Edit => edit::schema(),
            };
            // Print the schema and report a failed write
            match io::stdout().write_all(schema.as_bytes()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("taperec: cannot write the schema: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        // Render the timeline and report where the video went
        Ok(cli::Invocation::Render {
            timeline,
            edit,
            out,
        }) => match app::render(&timeline, &out, edit.as_deref()) {
            Ok(()) => {
                eprintln!("taperec: wrote {}", out.display());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("taperec: {error}");
                ExitCode::FAILURE
            }
        },
        // List the launchers one per line, for tapes and for scripts that wait on the desktop
        Ok(cli::Invocation::Launchers) => match app::launchers() {
            Ok(names) => {
                let lines = names.join("\n") + "\n";
                // Print the names and report a failed write
                match io::stdout().write_all(lines.as_bytes()) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("taperec: cannot write the launchers: {error}");
                        ExitCode::FAILURE
                    }
                }
            }
            Err(error) => {
                eprintln!("taperec: {error}");
                ExitCode::FAILURE
            }
        },
        Ok(cli::Invocation::Check(tapes)) => {
            let failures = app::check(&tapes);
            // Report each failure on its own line
            for failure in &failures {
                eprintln!("taperec: {failure}");
            }
            // Exit with failure when any tape fails
            if failures.is_empty() {
                ExitCode::SUCCESS
            } else {
                // Signal the failures to the caller
                ExitCode::FAILURE
            }
        }
        // Record the tape and report where the timeline went
        Ok(cli::Invocation::Record(args)) => match app::record(&args) {
            Ok(path) => {
                eprintln!("taperec: wrote {}", path.display());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("taperec: {error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("taperec: {error}\n{}", cli::USAGE);
            ExitCode::from(2)
        }
    }
}
