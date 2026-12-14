//! Workspace automation tasks for Teburu.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["fixtures", "verify"] => fixtures_verify(),
        [] | ["--help"] | ["-h"] => {
            println!("usage: cargo xtask fixtures verify");
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown xtask command: {other:?}");
            ExitCode::FAILURE
        }
    }
}

fn fixtures_verify() -> ExitCode {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures/wild/verify_demo_set_1.py");
    match Command::new("python3").arg(script).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("failed to run fixture verifier: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn package_name_is_xtask() {
        assert_eq!(env!("CARGO_PKG_NAME"), "xtask");
    }
}
