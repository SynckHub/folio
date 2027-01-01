use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    windows_resources::embed("SynckHub Folio", "icon/Folio.ico");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    println!("cargo:rerun-if-changed={}", source.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut directories = fs::read_dir(source)?.collect::<io::Result<Vec<_>>>()?;
    directories.sort_unstable_by_key(fs::DirEntry::file_name);
    let mut catalog = String::from("&[\n");
    for entry in directories {
        if entry.file_type()?.is_dir() {
            let name = format!("{}.folio", entry.file_name().to_string_lossy());
            let destination = out.join(&name);
            folio_package::build_template(&entry.path(), &destination)?;
            let folio = folio_package::Folio::open(&destination)?;
            let description = folio.description();
            catalog.push_str(&format!(
                "({name:?}, {description:?}, include_bytes!({name:?})),\n",
            ));
        }
    }
    catalog.push_str("]\n");
    fs::write(out.join("templates.rs"), catalog)
}
