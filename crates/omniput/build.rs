//! On Windows, embeds the program icon and version details. Where no
//! resource compiler is available (some cross builds), the program is built
//! without them and a warning says so.

fn main() {
    println!("cargo:rerun-if-changed=omniput.rc");
    println!("cargo:rerun-if-changed=../../assets/logo/omniput.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && let Err(e) =
            embed_resource::compile("omniput.rc", embed_resource::NONE).manifest_optional()
    {
        println!("cargo:warning=built without the Windows icon: {e}");
    }
}
