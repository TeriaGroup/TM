use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest.in");
    println!("cargo:rerun-if-changed=app.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let [major, minor, patch] = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    ]
    .map(|part| {
        part.parse::<u16>()
            .expect("Windows version components must fit in a WORD")
    });
    fs::write(
        out.join("tm-version.h"),
        format!(
            "#define TM_VERSION {major},{minor},{patch},0\n#define TM_VERSION_TEXT \"{}\\0\"\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .expect("write VERSIONINFO constants");
    fs::write(
        out.join("tm-application.manifest"),
        include_str!("app.manifest.in")
            .replace("@ASSEMBLY_VERSION@", &format!("{major}.{minor}.{patch}.0")),
    )
    .expect("write Windows manifest");
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Windows application resources could not be compiled");
}
