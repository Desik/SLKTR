fn main() {
    println!("cargo:rerun-if-changed=assets/slktr.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        let mut resource = winres::WindowsResource::new();
        resource.set_icon("assets/slktr.ico");
        resource.set("ProductName", "SLKTR");
        resource.set("FileDescription", "SLKTR dub station");
        resource.set("CompanyName", "SLKTR");
        resource.set("LegalCopyright", "Copyright (c) 2026 Desik");
        resource.set("OriginalFilename", "slktr.exe");
        if let Err(error) = resource.compile() {
            panic!("could not compile Windows resources: {error}");
        }
    }
}
