//! The identity this build is installed under, and on Windows the icon and version of the exe.

use std::env;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=VERRE_PACKAGE_IDENTITY");
    // A packaging test builds under its own name, so its installer, single-instance names and
    // login entry never meet those of an installed Verre.
    let test = env::var("VERRE_PACKAGE_IDENTITY")
        .ok()
        .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("Verre"));
    if let Some(name) = &test {
        assert!(
            name.chars().all(|c| c.is_ascii_alphanumeric()),
            "VERRE_PACKAGE_IDENTITY must be letters and digits"
        );
    }
    let product = test.as_deref().unwrap_or("Verre");
    let suffix = test.as_deref().map(str::to_lowercase);
    let app_id = match &suffix {
        Some(suffix) => format!("io.github.eveningstudy.verre.{suffix}"),
        None => "io.github.eveningstudy.verre".to_owned(),
    };
    let stem = format!("{}-desktop", suffix.as_deref().unwrap_or("verre"));
    let socket = format!("/tmp/{}_si.sock", app_id.replace(['.', '-'], "_"));
    println!("cargo::rustc-env=VERRE_PRODUCT_NAME={product}");
    println!("cargo::rustc-env=VERRE_APP_ID={app_id}");
    println!("cargo::rustc-env=VERRE_BINARY_STEM={stem}");
    println!("cargo::rustc-env=VERRE_SOCKET={socket}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = "../desktop/src-tauri/icons/icon.ico";
        println!("cargo::rerun-if-changed={icon}");
        // GPUI loads resource 1 as the window icon and embeds the manifest itself, so none here.
        tauri_winres::WindowsResource::new()
            .set_icon_with_id(icon, "1")
            .set("ProductName", product)
            .set("FileDescription", product)
            .set("OriginalFilename", &format!("{stem}.exe"))
            .set("LegalCopyright", "MIT License")
            .compile()
            .expect("Could not compile the Windows resources");
    }
}
