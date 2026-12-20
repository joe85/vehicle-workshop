fn main() {
    println!("cargo:rerun-if-changed=vendor/vise");
    println!("cargo:rerun-if-changed=src/stock.cpp");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .flag_if_supported("/EHsc")
        .flag_if_supported("/utf-8")
        .opt_level(2)
        .include("vendor/vise")
        .file("vendor/vise/ttpf.cpp")
        .file("src/stock.cpp")
        .compile("stock_pictures");
    tauri_build::build()
}
