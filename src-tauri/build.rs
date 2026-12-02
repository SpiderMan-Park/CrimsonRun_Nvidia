use std::path::Path;

fn main() {
    let bundled = [
        ("crimson_embedded_engine", &["assets/crimson-portable/engine.deflate"][..]),
        ("crimson_embedded_streamline", &["assets/nvidia-streamline-2.14.16.bin", "assets/vc-runtime.bin"][..]),
    ];
    println!("cargo:rerun-if-changed=assets");
    for (cfg, files) in bundled {
        println!("cargo:rustc-check-cfg=cfg({cfg})");
        if files.iter().all(|file| Path::new(file).is_file()) {
            println!("cargo:rustc-cfg={cfg}");
        }
    }
    if Path::new("assets/crimson-portable/engine.deflate").is_file() {
        for path in ["../engine/apps", "../engine/crates", "../engine/Cargo.toml", "../engine/Cargo.lock",
            "../engine/UPSTREAM.json", "../engine/rust-toolchain.toml",
            "../tools/build_crimson_portable.py"] {
            println!("cargo:rerun-if-changed={path}");
        }
        let checked = std::process::Command::new("python")
            .args(["-X", "utf8", "../tools/build_crimson_portable.py", "--verify"])
            .status().expect("Python 3 is required to check the bundled engine");
        assert!(checked.success(), "Rebuild the portable launcher with tools/build_fusion.ps1");
    } else if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("PROFILE").as_deref() == Ok("release") {
        panic!("The Windows release requires its engine. Use tools/build_fusion.ps1");
    }
    println!("cargo:rustc-check-cfg=cfg(crimson_offline_runtime)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        for required in ["assets/webview2-x64.cab", "assets/vc-runtime.bin", "assets/nvidia-streamline-2.14.16.bin"] {
            assert!(Path::new(required).is_file(), "Missing release input: {required}");
        }
        println!("cargo:rustc-cfg=crimson_offline_runtime");
        // RCDATA keeps the large cabinet out of the Rust compiler and the JS bundle.
        let cab = std::env::current_dir().unwrap().join("assets/webview2-x64.cab");
        let resource = format!("24001 RCDATA \"{}\"", cab.to_string_lossy().replace('\\', "/"));
        let attrs = tauri_build::WindowsAttributes::new()
            .static_vc_runtime(true).append_rc_content(resource);
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(attrs))
            .expect("Cannot build offline Windows client");
    } else {
        tauri_build::build();
    }
}
