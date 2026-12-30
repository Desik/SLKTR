fn main() {
    println!("cargo:rerun-if-changed=../../assets/slktr.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    #[cfg(windows)]
    {
        // Unoptimized Rune view construction and the headless renderer share
        // the Windows main thread. Reserve stack space without committing it.
        if cfg!(debug_assertions) && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        {
            println!("cargo:rustc-link-arg-bin=slktr=/STACK:16777216");
        }
        let mut resource = winres::WindowsResource::new();
        resource.set_icon("../../assets/slktr.ico");
        resource.set("ProductName", "SLKTR");
        resource.set("FileDescription", "SLKTR dub console");
        resource.set("CompanyName", "SLKTR");
        resource.set("LegalCopyright", "Copyright (c) 2026 Desik");
        resource.set("OriginalFilename", "slktr.exe");
        if let Err(error) = resource.compile() {
            panic!("could not compile Windows resources: {error}");
        }
        // `slktr-app` defines both `lib.rs` and `main.rs`; Cargo applies `winres`'s
        // `rustc-link-lib=dylib=resource` to the library target, so link `resource.lib`
        // directly into the `slktr` binary so icon and VersionInfo survive linking.
        if let Ok(out_dir) = std::env::var("OUT_DIR") {
            let res_lib = std::path::Path::new(&out_dir).join("resource.lib");
            if res_lib.exists() {
                println!("cargo:rustc-link-arg-bin=slktr={}", res_lib.display());
            }
        }
    }
}
