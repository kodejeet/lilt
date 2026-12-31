//! Run the actual isolated renderer with no PATH, desktop session or converter.
#![cfg(feature = "ui")]

use std::{fs, io::Write, process::Command};

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn isolated_svg_and_svgz_render_without_system_tools() {
    let root = std::env::temp_dir().join(format!("lilt-svg-child-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("icon with spaces.svg");
    let render = |size: &str, bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        Command::new(env!("CARGO_BIN_EXE_lilt-ui"))
            .env_clear()
            .env("PATH", &root)
            .args(["--render-svg", size])
            .arg(&path)
            .output()
            .unwrap()
    };
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 1"><path d="M0 0H2V1H0Z" fill="red" opacity="0.5"/></svg>"#;
    let output = render("24", svg);
    assert!(output.status.success());
    assert_eq!(output.stdout.len(), 24 * 24 * 4);
    assert_eq!(&output.stdout[..4], &[0; 4]); // Centered, no stretch
    let center = (12 * 24 + 12) * 4;
    let pixel = &output.stdout[center..center + 4];
    assert!((127..=128).contains(&pixel[0]));
    assert_eq!(pixel, &[pixel[3], 0, 0, pixel[3]]);
    assert_eq!(render("24", &gzip(svg)).stdout, output.stdout);
    let external = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><image href="/etc/hosts" width="24" height="24"/></svg>"#;
    for output in [
        render("0", svg),
        render("513", svg),
        render("32", b"broken"),
        render("32", external),
        render("32", &gzip(&vec![b' '; 1024 * 1024 + 1])),
    ] {
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    fs::remove_dir_all(root).unwrap();
}
