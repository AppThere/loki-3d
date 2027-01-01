//! `loki3d-cli`: Loki 3D without a window.
//!
//! * `loki3d-cli commands` prints every command as JSON.
//! * `loki3d-cli mcp --automation-read-root DIR --automation-write-root DIR` serves MCP on stdin and stdout over one
//!   document. Both folders are required, and files are read and written only inside them. Either flag may be given
//!   more than once.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use l3d_engine::{Roots, Session};
use serde_json::json;

const USAGE: &str = "usage: loki3d-cli commands\n       loki3d-cli mcp --automation-read-root DIR --automation-write-root DIR";

/// The folders `mcp` was given.
#[derive(Debug, Default, PartialEq)]
struct Folders {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
}

fn folders(args: &[String]) -> Result<Folders, String> {
    let mut out = Folders::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let (flag, value) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };
        let list = match flag {
            "--automation-read-root" => &mut out.read,
            "--automation-write-root" => &mut out.write,
            _ => return Err(format!("mcp doesn't take {arg}\n{USAGE}")),
        };
        let value = value.or_else(|| rest.next().cloned()).filter(|v| !v.is_empty()).ok_or_else(|| format!("{flag} needs a folder"))?;
        list.push(PathBuf::from(value));
    }
    if out.read.is_empty() || out.write.is_empty() {
        return Err(format!("mcp needs both --automation-read-root and --automation-write-root: files are kept inside them\n{USAGE}"));
    }
    Ok(out)
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("commands") if args.len() == 1 => {
            let commands = Session::new().call("engine.commands", &json!({}))?;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{commands:#}").map_err(|e| e.to_string())
        }
        Some("mcp") => {
            let given = folders(&args[1..])?;
            let roots = Roots::required(&given.read, &given.write).map_err(|e| e.to_string())?;
            let mut server = l3d_automation::Mcp::new(roots).server();
            server.serve(std::io::stdin().lock(), std::io::stdout().lock()).map_err(|e| format!("mcp: {e}"))
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn mcp_refuses_to_start_without_both_folders() {
        assert!(folders(&args(&[])).is_err());
        assert!(folders(&args(&["--automation-read-root", "/a"])).is_err());
        assert!(folders(&args(&["--automation-write-root=/b"])).is_err());
        assert!(folders(&args(&["--automation-read-root", "/a", "--automation-write-root"])).is_err());
        assert!(folders(&args(&["--automation-read-root", "/a", "--automation-write-root", "/b", "--other"])).is_err());
        let given = folders(&args(&["--automation-read-root", "/a", "--automation-write-root=/b"])).unwrap();
        assert_eq!((given.read.len(), given.write.len()), (1, 1));
    }
}
