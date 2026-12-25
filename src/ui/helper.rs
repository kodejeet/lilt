//! Bounded stdout and runtime for font, settings and SVG helpers.
use std::{
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn query(program: &str, args: &[&str], limit: usize) -> Option<String> {
    let bytes = capture(
        Command::new(program).args(args),
        limit,
        Duration::from_millis(200),
    )?;
    String::from_utf8(bytes).ok()
}

pub fn capture(command: &mut Command, max_output: usize, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now().checked_add(timeout)?;
    let mut child = command
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::sync_channel(1);
    // Drain concurrently so a full pipe cannot deadlock the helper. Only
    // the parent waits on a deadline, even if a grandchild keeps stdout open.
    let reader = thread::Builder::new()
        .name("lilt-helper-read".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let mut data = Vec::new();
            if lilt::limited::read_reader_limited(stdout, max_output, &mut data).is_ok() {
                let _ = sender.send(data);
            }
        });
    let remaining = || deadline.saturating_duration_since(Instant::now());
    if reader.is_ok()
        && let Ok(data) = receiver.recv_timeout(remaining())
    {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success().then_some(data),
                Ok(None) if !remaining().is_zero() => {
                    thread::sleep(remaining().min(Duration::from_millis(2)))
                }
                _ => break,
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}
