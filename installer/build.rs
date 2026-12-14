use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    assert_eq!(env::var("CARGO_CFG_TARGET_ARCH").unwrap(), "x86_64");
    println!("cargo:rerun-if-env-changed=SUB_SEARCH_PAYLOAD");
    let dir = PathBuf::from(env::var_os("SUB_SEARCH_PAYLOAD").expect("Set SUB_SEARCH_PAYLOAD"));
    assert!(dir.is_absolute(), "SUB_SEARCH_PAYLOAD must be absolute");
    for name in [
        "Sub Search.exe",
        "WebView2Loader.dll",
        "THIRD-PARTY.txt",
        "update.json",
    ] {
        let path = dir.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        assert!(
            path.symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0),
            "Missing or empty payload file {}",
            path.display()
        );
    }

    for name in ["setup.rc", "setup.manifest", "../assets/SubSearch.ico"] {
        println!("cargo:rerun-if-changed={name}");
    }
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(if msvc {
        "setup.res"
    } else {
        "setup.o"
    });
    let result = if msvc {
        println!("cargo:rustc-link-arg=/MANIFEST:NO");
        Command::new("rc.exe")
            .arg("/fo")
            .arg(&out)
            .arg("setup.rc")
            .status()
    } else {
        Command::new(if cfg!(windows) {
            "windres"
        } else {
            "x86_64-w64-mingw32-windres"
        })
        .args(["-i", "setup.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status()
    };
    assert!(
        result
            .expect("Windows resource compiler required")
            .success()
    );
    println!("cargo:rustc-link-arg={}", out.display());
}
