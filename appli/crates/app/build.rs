fn main() {
    println!("cargo:rerun-if-changed=canape.ico");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = image::ImageReader::open("canape.ico").unwrap().decode().unwrap();
    std::fs::write(out.join("icone.rgba"), ico.resize_exact(64, 64, image::imageops::FilterType::Lanczos3).to_rgba8().into_raw()).unwrap();
    let mut r = winresource::WindowsResource::new();
    r.set_icon("canape.ico").set("ProductName", "Canapé").set("FileDescription", "Canapé").set("OriginalFilename", "Canape.exe");
    r.compile().unwrap();
    // absente des Windows « N » : chargee seulement chez l'hote qui en a besoin, sinon l'appli n'y demarrerait pas
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfplat.dll");
    println!("cargo:rustc-link-lib=delayimp");
}
