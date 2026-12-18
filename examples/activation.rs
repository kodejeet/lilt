//! Parent-side clock includes process creation and GApplication forwarding.
//! Run through scripts/bench.sh, which puts a timeout around the group.
use gio::glib::monotonic_time;
use std::{
    io::{BufRead, BufReader},
    process::{Child, ChildStdout, Command, Stdio},
    thread,
    time::Duration,
};

fn command() -> Command {
    let mut cmd = Command::new("target/probe/release/lilt");
    cmd.env("LILT_PROBE_GROUP", std::process::id().to_string());
    cmd
}

struct Session(Child, BufReader<ChildStdout>);

impl Session {
    fn new(resident: bool) -> Self {
        let mut cmd = command();
        if resident {
            cmd.arg("--resident");
        }
        let mut child = cmd.stdout(Stdio::piped()).spawn().expect("start probe");
        let out = BufReader::new(child.stdout.take().unwrap());
        Self(child, out)
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        assert!(
            self.1.read_line(&mut line).unwrap() > 0,
            "probe exited early"
        );
        line.trim().to_owned()
    }

    fn frame(&mut self, start: i64) -> i64 {
        let line = self.line();
        let end: i64 = line
            .strip_prefix("frame ")
            .expect("frame signal")
            .parse()
            .unwrap();
        assert!(end >= start, "invalid measurement");
        end - start
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn report(label: &str, mut values: Vec<i64>) {
    values.sort_unstable();
    let n = values.len();
    println!(
        "{label} n={n} p50_us={} p95_us={} max_us={}",
        values[(n - 1) / 2],
        values[(95 * n).div_ceil(100) - 1],
        values[n - 1]
    );
}

// Separate memory sampling from the reported paint timestamp.
fn report_resources(pid: u32, phase: &str) {
    let base = format!("/proc/{pid}");
    let stat = std::fs::read_to_string(format!("{base}/stat")).unwrap();
    let fields: Vec<_> = stat
        .rsplit_once(") ")
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    let ticks = fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap();
    let fds = std::fs::read_dir(format!("{base}/fd")).unwrap().count();
    let maps = std::fs::read_to_string(format!("{base}/maps")).unwrap();
    let buffers = maps.lines().filter(|line| line.contains("memfd:")).count();
    println!("{phase} ticks={ticks} fds={fds} memfd={buffers}");
}

fn main() {
    let n: usize = std::env::var("SAMPLES")
        .unwrap_or_else(|_| "30".into())
        .parse()
        .unwrap();
    assert!((1..=1000).contains(&n));
    let cold_count = if std::env::var_os("LILT_WARM_ONLY").is_some() {
        0
    } else {
        n
    };
    let mut cold = Vec::with_capacity(cold_count);
    for _ in 0..cold_count {
        let start = monotonic_time();
        let mut session = Session::new(false);
        let elapsed = session.frame(start);
        assert!(session.0.wait().unwrap().success());
        println!("cold_us {elapsed}");
        cold.push(elapsed);
    }
    if cold_count > 0 {
        report("process-cold", cold);
    }

    let mut session = Session::new(true);
    assert_eq!(session.line(), "ready");
    let direct = std::env::var_os("LILT_DIRECT").is_some();
    let id = format!("{}.Probe.p{}", lilt::catalog::APP_ID, std::process::id());
    println!(
        "activation_command={}",
        if direct { "gapplication" } else { "lilt" }
    );
    report_resources(session.0.id(), "ready");
    let mut warm = Vec::with_capacity(n);
    for i in 0..=n {
        thread::sleep(Duration::from_millis(150));
        let start = monotonic_time();
        let mut activate = if direct {
            let mut cmd = Command::new("gapplication");
            cmd.args(["launch", &id]);
            cmd
        } else {
            command()
        };
        assert!(activate.status().unwrap().success());
        let elapsed = session.frame(start);
        if i == 0 {
            println!("resident_first_us {elapsed}");
        } else {
            println!("warm_us {elapsed}");
            warm.push(elapsed);
        }
    }
    report("resident-warm", warm);
    report_resources(session.0.id(), "after-warm");
    // Give GIO time to retire idle pool threads before sampling.
    thread::sleep(Duration::from_secs(3));
    let status = Command::new("scripts/bench.sh")
        .arg("idle")
        .arg(session.0.id().to_string())
        .status()
        .unwrap();
    assert!(status.success());
}
