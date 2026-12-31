//! Command-line session setup tests.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// Run the browser command with piped headers. Check private file permissions
// on Unix and verify that invalid input leaves the saved session intact.

use std::{
    io::Write,
    process::{Command, Stdio},
};
use ytmusicapi::Session;
const CLI: &str = env!("CARGO_BIN_EXE_ytmusicapi");

#[test]
fn cli_creates_a_private_session_and_keeps_it_on_invalid_input() {
    let dir = tempfile::tempdir().unwrap();
    // APFS requires valid UTF-8 filenames.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    let path = {
        use std::os::unix::ffi::OsStrExt;
        dir.path()
            .join(std::ffi::OsStr::from_bytes(b"session-\xff"))
    };
    #[cfg(any(not(unix), target_vendor = "apple"))]
    let path = dir.path().join("session-音楽");
    let command = |input: &[u8]| {
        let mut child = Command::new(CLI)
            .arg("browser")
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&result.stderr).contains("example-cookie"));
        result.status.success()
    };
    assert!(command(
        b"Cookie: __Secure-3PAPISID=example-cookie\nx-goog-authuser: 0\n"
    ));
    let data = std::fs::read(&path).unwrap();
    assert!(Session::from_file(&path, None).is_ok());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(!command(b"Cookie: example-cookie\nX-Goog-AuthUser: 0\n"));
    assert!(!command(b"Cookie: __Secure-3PAPISID=example-cookie\n"));
    assert_eq!(std::fs::read(&path).unwrap(), data);
}

#[test]
fn cli_reports_its_version_and_login_commands() {
    let output = |args: &[&str]| {
        let result = Command::new(CLI).args(args).output().unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap()
    };
    assert_eq!(
        output(&["--version"]).trim(),
        concat!("ytmusicapi ", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(output(&["-V"]), output(&["--version"]));
    let help = output(&["--help"]);
    assert_eq!(output(&[]), help);
    assert_eq!(output(&["-h"]), help);
    for command in ["browser", "oauth"] {
        for option in ["--help", "-h"] {
            assert_eq!(output(&[command, option]), help);
        }
    }
    assert!(help.contains("ytmusicapi browser"));
    assert!(help.contains("ytmusicapi oauth"));
}

#[test]
fn cli_rejects_bad_arguments_and_missing_oauth_credentials_without_writing_files() {
    let dir = tempfile::tempdir().unwrap();
    for (args, id, expected) in [
        (&["unknown"][..], None, "ytmusicapi browser"),
        (&["browser", "out", "extra"], None, "ytmusicapi browser"),
        (&["oauth"], None, "YTM_CLIENT_ID"),
        (&["oauth"], Some("client"), "YTM_CLIENT_SECRET"),
    ] {
        let mut command = Command::new(CLI);
        command
            .current_dir(dir.path())
            .args(args)
            .env_remove("YTM_CLIENT_ID")
            .env_remove("YTM_CLIENT_SECRET");
        if let Some(id) = id {
            command.env("YTM_CLIENT_ID", id);
        }
        let result = command.output().unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(err.contains(expected));
        assert!(!err.starts_with("invalid argument: ytmusicapi"));
    }
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn browser_refuses_terminal_input_before_reading_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let terminal = std::fs::File::open("/dev/ptmx").unwrap();
    let output = Command::new(CLI)
        .arg("browser")
        .current_dir(dir.path())
        .stdin(terminal)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("pipe headers to stdin"));
    assert!(!dir.path().join("browser.json").exists());
}

#[test]
fn browser_uses_default_name_and_rejects_oversized_input_before_replacing_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser.json");
    let run = |size| {
        let mut input = b"Cookie: __Secure-3PAPISID=test\nX-Goog-AuthUser: 0\n".to_vec();
        input.resize(size, b' ');
        let mut child = Command::new(CLI)
            .current_dir(dir.path())
            .arg("browser")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        child.wait_with_output().unwrap()
    };
    assert!(run(1024 * 1024).status.success());
    assert!(Session::from_file(&path, None).is_ok());
    std::fs::write(&path, "unchanged").unwrap();
    let rejected = run(1024 * 1024 + 1);
    assert!(!rejected.status.success());
    assert!(!String::from_utf8_lossy(&rejected.stderr).contains("Cookie"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "unchanged");
}
