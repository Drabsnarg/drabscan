#[allow(dead_code)]
#[path = "src/icon.rs"]
mod icon;

fn main() {
    println!("cargo::rerun-if-changed=src/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let out = std::env::var("OUT_DIR").expect("cargo sets this");
        let path = format!("{out}/drabscan.ico");
        std::fs::write(&path, icon::ico()).expect("write the icon");
        winresource::WindowsResource::new()
            .set_icon(&path)
            .set("ProductName", "drabscan")
            .set("FileDescription", "drabscan")
            .compile()
            .expect("put the icon into the program");
    }
}
