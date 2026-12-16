fn main() {
    println!("cargo:rerun-if-changed=src/session/wgc.cpp");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        cc::Build::new()
            .cpp(true)
            .flag("/std:c++17")
            .flag("/EHsc")
            .file("src/session/wgc.cpp")
            .compile("aib_wgc");
        for lib in [
            "windowsapp",
            "dxgi",
            "d3d11",
            "windowscodecs",
            "user32",
            "ole32",
            "dwmapi",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
