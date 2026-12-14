use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let rc = "assets/SubSearch.rc";
    for asset in [rc, "assets/SubSearch.ico", "assets/SubSearch.manifest"] {
        println!("cargo:rerun-if-changed={asset}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let obj = out.join(if msvc { "sub.res" } else { "sub.o" });
    let status = if msvc {
        println!("cargo:rustc-link-arg=/MANIFEST:NO");
        Command::new("rc.exe").arg("/fo").arg(&obj).arg(rc).status()
    } else {
        let windres = if cfg!(windows) {
            "windres"
        } else {
            "x86_64-w64-mingw32-windres"
        };
        Command::new(windres)
            .arg("-i")
            .arg(rc)
            .args(["-O", "coff", "-o"])
            .arg(&obj)
            .status()
    };
    assert!(
        status.expect("Windows resource compiler").success(),
        "Could not embed Sub Search resources"
    );
    println!("cargo:rustc-link-arg={}", obj.display());
}
