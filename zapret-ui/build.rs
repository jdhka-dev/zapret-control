fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Zapret Control");
        res.set("FileDescription", "Zapret Control - DPI Bypass GUI");
        res.set("LegalCopyright", "Copyright (c) 2026 jdhka-dev (MIT)");
        res.set("OriginalFilename", "zapret-control.exe");
        res.set_icon("assets/zapret.ico");
        if std::env::var("PROFILE").as_deref() == Ok("release") {
            res.set_manifest(
                r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#,
            );
        }
        res.compile().expect("failed to compile Windows resources");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/zapret.ico");
}
