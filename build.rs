fn main() {
    println!("cargo:rerun-if-changed=assets/icon.png");
    #[cfg(windows)]
    {
        let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon.ico");
        let img = image::open("assets/icon.png").unwrap().resize(256, 256, image::imageops::FilterType::Lanczos3);
        img.save(&out).unwrap();
        let mut res = winresource::WindowsResource::new();
        res.set_icon(out.to_str().unwrap()).set("ProductName", "Stenhugger").set("FileDescription", "Stenhugger");
        res.compile().unwrap();
    }
}
