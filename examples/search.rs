use lilt::{catalog::App, search::Index};
use std::{hint::black_box, time::Instant};

fn main() {
    let names = [
        "Terminal",
        "Brave Browser",
        "Firefox",
        "Visual Studio Code",
        "Settings",
        "Google Chrome",
        "Kitty",
        "Document Viewer",
        "Calendar",
        "Calculator",
        "Image Editor",
        "Text Editor",
        "Software Center",
        "Maps",
        "Café",
        "Screen Reader",
        "Music",
        "設定",
        "System Monitor",
        "Passwords and Keys",
    ];
    let apps = (0..1000)
        .map(|i| App {
            id: format!("test-{i}.desktop").into(),
            name: format!("{} {}", names[i % names.len()], i / names.len()).into(),
            icon: None,
        })
        .collect();
    let index = Index::new(apps);
    for query in [
        "", "t", "te", "term", "bave", "barve", "kity", "firfx", "vsc", "stng", "chrme",
        "settnigs", "café", "設定", "qxyp",
    ] {
        for _ in 0..50 {
            black_box(index.top(black_box(query), 7));
        }
        let mut times = [0_u128; 500];
        for elapsed in &mut times {
            let start = Instant::now();
            black_box(index.top(black_box(query), 7));
            *elapsed = start.elapsed().as_nanos();
        }
        times.sort_unstable();
        println!(
            "query={query:?} n=500 p50_ns={} p95_ns={} max_ns={}",
            times[249], times[474], times[499]
        );
    }
}
