use lilt::{
    catalog::App,
    search::{Index, MAX_QUERY, MAX_RESULTS},
};
use std::process::Command;

fn fixture(i: usize) -> App {
    let stem = [
        "Terminal",
        "Editor",
        "System Settings",
        "Café",
        "Kitty",
        "Visual Studio Code",
    ][i % 6];
    App {
        id: format!("org.test.App{i:05}.desktop").into(),
        name: format!("{stem} {i:05}").into(),
        icon: None,
    }
}

#[test]
fn exact_priority_and_stable_order_across_reindexing() {
    let n = 4_096;
    let forward = Index::new((0..n).map(fixture).collect());
    let reverse = Index::new((0..n).rev().map(fixture).collect());
    for i in (0..n).step_by(73) {
        let app = fixture(i);
        let hits = forward.top(&app.name, MAX_RESULTS);
        assert_eq!(forward.app(hits[0].unwrap()).id, app.id);
        assert_eq!(hits, reverse.top(&app.name, MAX_RESULTS));
    }
    for input in [
        "",
        " t ",
        "kity",
        "vsc",
        "cafe\u{301}",
        "termnia",
        "ss",
        "term",
        "Σ",
    ] {
        let full = forward.top(input, usize::MAX);
        assert_eq!(full, reverse.top(input, MAX_RESULTS));
        for k in 0..=MAX_RESULTS {
            let hits = forward.top(input, k);
            assert_eq!(&hits[..k], &full[..k]);
            assert!(hits[k..].iter().all(Option::is_none));
        }
    }
}

#[test]
fn repeated_edit_and_clear_has_no_stale_hits() {
    let index = Index::new((0..256).map(fixture).collect());
    let blank = index.top("", 7);
    let miss = "x".repeat(MAX_QUERY + 1);
    for i in 0..500 {
        let k = 6 + i % 3;
        let hit = index.top("vsc", k);
        assert_eq!(hit.iter().flatten().count(), k);
        assert!(
            hit.into_iter()
                .flatten()
                .all(|j| index.app(j).name.starts_with("Visual Studio Code"))
        );
        assert_eq!(index.top(&miss, k), [None; MAX_RESULTS]);
        assert_eq!(index.top("", 7), blank);
    }
}

#[test]
fn command_line_never_activates_on_invalid_options() {
    let binary = env!("CARGO_BIN_EXE_lilt");
    for (args, success) in [
        (&["--help"][..], true),
        (&["-h"], true),
        (&["--resident", "--resident"], false),
        (&["--unknown"], false),
        (&["file:///tmp"], false),
    ] {
        let out = Command::new(binary)
            .args(args)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_RUNTIME_DIR")
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success);
        let output = if success { out.stdout } else { out.stderr };
        assert!(output.starts_with(b"Usage: lilt"));
    }
    for flag in ["--version", "-V"] {
        let out = Command::new(binary)
            .arg(flag)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_RUNTIME_DIR")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("lilt {}", env!("CARGO_PKG_VERSION"))
        );
    }
}
