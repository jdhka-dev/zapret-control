fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Zapret Control Setup");
        res.set("FileDescription", "Zapret Control Installer");
        res.set("LegalCopyright", "Copyright (c) 2026 jdhka-dev (MIT)");
        res.set("OriginalFilename", "ZapretControl-Setup.exe");
        res.set_icon("../zapret-ui/assets/zapret.ico");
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
        res.compile().expect("failed to compile Windows installer resources");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../zapret-ui/assets/zapret.ico");
    println!("cargo:rerun-if-changed=../zapret-ui/target/release/zapret-control.exe");
}
