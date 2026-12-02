use std::path::PathBuf;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=assets/ns-raster-viewer.ico");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }

    let target = env::var("TARGET").expect("Cargo sets TARGET");
    let resource_compiler = find_msvc_tools::find_tool(&target, "rc.exe")
        .expect("The Windows SDK resource compiler (rc.exe) is required");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));

    fs::write(
        out_dir.join("app-icon.ico"),
        include_bytes!("assets/ns-raster-viewer.ico"),
    )
    .expect("Write the Windows icon to OUT_DIR");
    fs::write(out_dir.join("app-icon.rc"), "1 ICON \"app-icon.ico\"\n")
        .expect("Write the Windows icon resource definition");

    let status = resource_compiler
        .to_command()
        .current_dir(&out_dir)
        .args(["/nologo", "/fo", "app-icon.res", "app-icon.rc"])
        .status()
        .expect("Run the Windows resource compiler");
    assert!(
        status.success(),
        "Windows icon compilation failed ({status})"
    );
    println!(
        "cargo:rustc-link-arg-bins={}",
        out_dir.join("app-icon.res").display()
    );
}
