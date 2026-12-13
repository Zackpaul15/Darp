//! Builds the program's icon into `Darp.exe`: `assets/darp.rc` names
//! `assets/darp.ico`; the resource compiler turns it into `darp.res` in
//! `OUT_DIR`, and the linker takes that file with the program's objects.
//!
//! The resource compiler is `rc.exe` of the newest Windows Kits
//! (`C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64`), found as
//! `apps/larp/build.rs` finds dxc there. Without it a debug build warns and
//! goes on without the icon; a release build fails, so no release ships
//! without it.

use std::path::{Path, PathBuf};
use std::process::Command;

/// `rc.exe` of the newest Windows Kits version that has one.
fn rc() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut found: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(kits)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|version| {
            // Versions are compared by their numbers, not as text.
            let numbers = version
                .file_name()
                .to_str()?
                .split('.')
                .map(|n| n.parse().ok())
                .collect::<Option<_>>()?;
            Some((numbers, version.path().join("x64").join("rc.exe")))
        })
        .filter(|(_, exe)| exe.is_file())
        .collect();
    found.sort();
    found.pop().map(|(_, exe)| exe)
}

/// A debug build goes on without the icon and says so; a release build stops.
fn missing(why: &str) {
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        panic!("{why}: a release Darp.exe must have its icon");
    }
    println!("cargo:warning={why}: this debug Darp.exe has no icon");
}

fn main() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let script = assets.join("darp.rc");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", script.display());
    println!(
        "cargo:rerun-if-changed={}",
        assets.join("darp.ico").display()
    );
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        missing("the icon is built only for the windows-msvc target");
        return;
    }
    let Some(rc) = rc() else {
        missing("rc.exe was not found under the Windows Kits (install the Windows SDK)");
        return;
    };
    let out =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("darp.res");
    // Run in `assets`, so the `.rc` finds the `.ico` beside it.
    let run = Command::new(&rc)
        .current_dir(&assets)
        .arg("/nologo")
        .arg("/fo")
        .arg(&out)
        .arg(&script)
        .output()
        .unwrap_or_else(|e| panic!("{} did not start: {e}", rc.display()));
    assert!(
        run.status.success(),
        "{} failed on {}:\n{}{}",
        rc.display(),
        script.display(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
