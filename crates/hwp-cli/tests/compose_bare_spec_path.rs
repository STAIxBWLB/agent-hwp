//! #837: `ahwp compose spec.yaml` run in the spec's folder (a bare spec name) resolves relative
//! assets against the current folder, as `ahwp compose ./spec.yaml` does. Containment below that
//! folder is unchanged.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::process::Command;

// 2x1 transparent GIF89a.
const GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x02, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

fn spec(path: &str) -> String {
    format!(
        "version: \"1.0\"\nsections:\n  - blocks:\n      - type: image\n        path: {path}\n        width_mm: 20\n"
    )
}

/// `<root>/work/i.yaml` naming `image`, run as `ahwp compose i.yaml` from `<root>/work`.
fn compose_bare(prefix: &str, image: &str) -> (std::process::Output, temp_path::TempPath) {
    let root = temp_path::TempPath::new(prefix, "root");
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("pixel.gif"), GIF).unwrap();
    std::fs::write(root.join("outside.gif"), GIF).unwrap();
    std::fs::write(work.join("i.yaml"), spec(image)).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&work)
        .args(["compose", "i.yaml", "-o", "out.hwpx"])
        .output()
        .unwrap();
    (run, root)
}

#[test]
fn compose_bare_spec_name_resolves_relative_image() {
    let (run, root) = compose_bare("ahwp-837-bare", "pixel.gif");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(root.join("work/out.hwpx").is_file());
}

#[test]
fn compose_bare_spec_name_still_refuses_an_asset_outside_the_folder() {
    let (run, root) = compose_bare("ahwp-837-escape", "../outside.gif");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(!root.join("work/out.hwpx").exists());
    assert!(stderr.contains("invalid_asset_path"), "{stderr}");
}

/// A link inside the folder that points out of it is refused by the snapshot itself, after the
/// base folder resolves.
#[cfg(unix)]
#[test]
fn compose_bare_spec_name_still_refuses_a_link_out_of_the_folder() {
    let root = temp_path::TempPath::new("ahwp-837-link", "root");
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(root.join("outside.gif"), GIF).unwrap();
    std::os::unix::fs::symlink("../outside.gif", work.join("link.gif")).unwrap();
    std::fs::write(work.join("i.yaml"), spec("link.gif")).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&work)
        .args(["compose", "i.yaml", "-o", "out.hwpx"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(!work.join("out.hwpx").exists());
    assert!(
        stderr.contains("asset_snapshot_") && !stderr.contains("asset_snapshot_base_unavailable"),
        "{stderr}"
    );
}
