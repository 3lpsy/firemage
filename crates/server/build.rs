use std::{
    env,
    error::Error,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

fn main() -> Result<(), Box<dyn Error>> {
    if env::var_os("CARGO_FEATURE_PACKAGED").is_some() {
        println!("cargo:rerun-if-changed=build.rs");
        return Ok(());
    }
    println!("cargo:rerun-if-env-changed=FIREMAGE_WEBUI_EMBED_DIR");
    let root = match env::var_os("FIREMAGE_WEBUI_EMBED_DIR") {
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.join("index.html").is_file() {
                return Err("FIREMAGE_WEBUI_EMBED_DIR must contain a built index.html".into());
            }
            path
        }
        None => PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../../dist/webui"),
    };
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    if root.is_dir() {
        collect(&root, &root, &mut files)?;
    }
    files.sort();
    let mut output = String::from("pub(super) static EMBEDDED: &[(&str, &[u8])] = &[\n");
    for (name, path) in files {
        let source = path.to_str().ok_or("asset source path is not UTF-8")?;
        writeln!(
            output,
            "({name:?}, include_bytes!({source:?}) as &'static [u8]),"
        )?;
    }
    output.push_str("];\n");
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("webui.rs"), output)?;
    Ok(())
}

fn collect(
    root: &Path,
    directory: &Path,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), Box<dyn Error>> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect(root, &path, files)?;
        } else if kind.is_file() {
            let name = path
                .strip_prefix(root)?
                .to_str()
                .ok_or("asset name is not UTF-8")?;
            println!("cargo:rerun-if-changed={}", path.display());
            files.push((name.to_owned(), fs::canonicalize(path)?));
        } else {
            return Err("webui bundles must contain regular files and directories".into());
        }
    }
    Ok(())
}
