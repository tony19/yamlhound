//! What only shows when the program runs: files, output and threads.

use std::fs;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// A folder for one test, with some files.
struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        for name in ["a.yaml", "b.yaml", "c.yaml"] {
            fs::write(path.join(name), "a:  1\n").unwrap();
        }
        // Reading this waits until something writes to it, so forever.
        let status = Command::new("mkfifo").arg(path.join("pipe")).status();
        assert!(status.unwrap().success());
        Folder(path)
    }

    fn command(&self, args: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yamlhound"));
        command
            .current_dir(&self.0)
            .env_clear()
            .env("HOME", &self.0)
            .args(["-d", "rules: {colons: enable}", "-f", "parsable"])
            .args(args.split(' '))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

/// Fails if the program doesn't end.
fn run(command: &mut Command) -> Output {
    let mut child = command.spawn().unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            panic!("still running: {command:?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
    child.wait_with_output().unwrap()
}

fn problem(file: &str) -> String {
    format!("{file}:1:4: [error] too many spaces after colon (colons)\n")
}

#[test]
fn stops_at_unreadable_file() {
    let folder = Folder::new("unreadable");
    for jobs in ["1", "2", "8"] {
        let args = format!("-j {jobs} a.yaml b.yaml none.yaml c.yaml pipe pipe");
        let output = run(&mut folder.command(&args));
        assert_eq!(output.status.code(), Some(255));
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout, problem("a.yaml") + &problem("b.yaml"));
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "[Errno 2] No such file or directory: 'none.yaml'\n"
        );
    }
}

#[test]
fn stops_when_stdout_is_closed() {
    let folder = Folder::new("closed");
    for jobs in ["1", "4"] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let args = format!("-j {jobs} a.yaml b.yaml pipe pipe");
        let output = run(folder.command(&args).stdout(writer));
        assert_eq!(output.status.code(), Some(255));
        assert_eq!(output.stderr, b"");
    }
}

#[test]
fn reports_failed_writes() {
    let folder = Folder::new("failed");
    for args in [
        "a.yaml pipe",
        "a.yaml none.yaml",
        "-j 4 a.yaml pipe pipe",
        "--list-files a.yaml",
        "--help",
        "--version",
    ] {
        // Files can't grow with this limit, and XFSZ would end the program.
        let script = "trap '' XFSZ; ulimit -f 0; exec \"$@\" > out";
        let command = folder.command(args);
        let mut shell = Command::new("/bin/sh");
        shell
            .current_dir(&folder.0)
            .args(["-c", script, "sh"])
            .arg(command.get_program())
            .args(command.get_args())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let output = run(&mut shell);
        assert_eq!(output.status.code(), Some(255), "{args}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "[Errno 27] File too large\n",
            "{args}"
        );
    }
}

#[test]
fn writes_once_for_each_file() {
    let folder = Folder::new("writes");
    fs::write(folder.0.join("b.yaml"), "a: 1\n").unwrap();
    fs::write(folder.0.join("c.yaml"), "a:  1\nb:  1\n").unwrap();
    for jobs in ["1", "3"] {
        // Every write is one message.
        let (reader, writer) = UnixDatagram::pair().unwrap();
        let args = format!("-j {jobs} a.yaml b.yaml c.yaml");
        run(folder.command(&args).stdout(OwnedFd::from(writer)));
        reader.set_nonblocking(true).unwrap();
        let mut writes = Vec::new();
        let mut buffer = [0; 4096];
        while let Ok(length @ 1..) = reader.recv(&mut buffer) {
            writes.push(String::from_utf8_lossy(&buffer[..length]).into_owned());
        }
        let second = problem("c.yaml").replace(":1:4", ":2:4");
        assert_eq!(writes, [problem("a.yaml"), problem("c.yaml") + &second]);
    }
}

#[test]
fn home_folder_of_others() {
    let folder = Folder::new("home");
    fs::write(folder.0.join("conf"), "rules: {}\n").unwrap();
    let run_with = |value: &str, args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yamlhound"));
        command
            .current_dir(&folder.0)
            .env_clear()
            .env("HOME", &folder.0)
            .env("YAMLLINT_CONFIG_FILE", value)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = run(&mut command);
        let stderr = String::from_utf8(output.stderr).unwrap();
        (output.status.code(), stderr)
    };
    for (value, name) in [("~root/conf", "~root"), ("~é", "~é"), ("~~/x", "~~")] {
        let error = format!("{name} in YAMLLINT_CONFIG_FILE is not supported\n");
        assert_eq!(run_with(value, &["a.yaml"]), (Some(255), error));
        // Not used, so not an error.
        assert_eq!(run_with(value, &["-c", "conf", "a.yaml"]).0, Some(0));
    }
    assert_eq!(run_with("~/conf", &["a.yaml"]), (Some(0), String::new()));
}
