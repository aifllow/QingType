fn main() {
    println!("cargo:rerun-if-changed=src/keyboard/libime.cpp");
    cc::Build::new()
        .cpp(true)
        .std("c++20")
        .include("/usr/include/LibIME")
        .include("/usr/include/Fcitx5/Utils")
        .file("src/keyboard/libime.cpp")
        .compile("sentence");
    for lib in [
        "libIMEPinyin.so.0",
        "libIMECore.so.0",
        "libFcitx5Utils.so.2",
    ] {
        println!("cargo:rustc-link-lib=dylib:+verbatim={lib}");
    }
}
