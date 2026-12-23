fn main() {
    println!("cargo:rerun-if-changed=../../assets/slktr.ico");
    println!("cargo:rerun-if-changed=build.rs");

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
    }
}
