use std::path::Path;

fn main() {
    let bundled = [
        ("crimson_embedded_engine", &["assets/crimson-portable/engine.deflate"][..]),
        ("crimson_embedded_streamline", &["assets/nvidia-streamline-2.14.16.bin"][..]),
        ("crimson_embedded_prompts", &[
            "assets/crimson-prompts/data.rpf.xor",
            "assets/crimson-prompts/platform.ttpf.xor",
        ][..]),
    ];
    println!("cargo:rerun-if-changed=assets");
    for (cfg, files) in bundled {
        println!("cargo:rustc-check-cfg=cfg({cfg})");
        if files.iter().all(|file| Path::new(file).is_file()) {
            println!("cargo:rustc-cfg={cfg}");
        }
    }
    tauri_build::build();
}
