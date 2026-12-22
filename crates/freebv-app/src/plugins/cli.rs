//! `freebv plugin ...`: signing keys and packages for plugin authors.

use std::path::Path;

use freebv_plugin_host::package;

pub const USAGE: &str = "  freebv plugin new <dir> [id]\n  freebv plugin keygen <dir>\n  freebv plugin pack <plugin folder> <secret key file> [out.fbvp]";

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, dir] if cmd == "new" => new(Path::new(dir), None),
        [cmd, dir, id] if cmd == "new" => new(Path::new(dir), Some(id)),
        [cmd, dir] if cmd == "keygen" => keygen(Path::new(dir)),
        [cmd, folder, key] if cmd == "pack" => pack(Path::new(folder), Path::new(key), None),
        [cmd, folder, key, out] if cmd == "pack" => {
            pack(Path::new(folder), Path::new(key), Some(Path::new(out)))
        }
        _ => Err(format!("usage:\n{USAGE}")),
    }
}

fn keygen(dir: &Path) -> Result<(), String> {
    let (sk, pk) = package::generate_key().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let sk_path = dir.join("plugin.key");
    if sk_path.exists() {
        return Err(format!(
            "{} exists; not overwriting a key",
            sk_path.display()
        ));
    }
    freebv_store::write_private(&sk_path, sk.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("plugin.pub"), format!("{pk}\n")).map_err(|e| e.to_string())?;
    println!(
        "secret key: {} (keep it private and out of git)",
        sk_path.display()
    );
    println!("public key: {pk}");
    println!("key id:     {}", package::key_id(&pk));
    Ok(())
}

fn pack(folder: &Path, key: &Path, out: Option<&Path>) -> Result<(), String> {
    let (m, wasm) = super::read_folder(folder)?;
    let text = std::fs::read_to_string(folder.join("plugin.toml")).map_err(|e| e.to_string())?;
    let sk = std::fs::read_to_string(key).map_err(|e| format!("{}: {e}", key.display()))?;
    let bytes = package::pack(&text, &wasm, &sk).map_err(|e| e.to_string())?;
    let name = format!("{}-{}.{}", m.id, m.version, package::EXTENSION);
    let out = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| folder.join(&name));
    std::fs::write(&out, &bytes).map_err(|e| e.to_string())?;
    println!("wrote {}", out.display());
    println!("sha256 {}", package::sha256_hex(&bytes));
    Ok(())
}

const TEMPLATE_LIB: &str = include_str!("../../../../plugins/template/src/lib.rs");
const TEMPLATE_MANIFEST: &str = include_str!("../../../../plugins/template/plugin.toml");
const WIT: &[(&str, &str)] = &[
    ("package.wit", include_str!("../../../../wit/package.wit")),
    ("types.wit", include_str!("../../../../wit/types.wit")),
    ("viewer.wit", include_str!("../../../../wit/viewer.wit")),
    ("format.wit", include_str!("../../../../wit/format.wit")),
    ("server.wit", include_str!("../../../../wit/server.wit")),
    ("LICENSE", include_str!("../../../../wit/LICENSE")),
];

/// The files of a new plugin project called `id`.
pub fn template(id: &str) -> Vec<(String, String)> {
    let crate_name = id.replace('-', "_");
    let cargo = format!(
        "[package]\nname = \"{id}\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\n\n\
         [dependencies]\nwit-bindgen = {{ version = \"0.64\", default-features = false, features = [\"macros\", \"realloc\"] }}\n\n\
         [profile.release]\nopt-level = \"s\"\nlto = true\nstrip = true\ncodegen-units = 1\npanic = \"abort\"\n"
    );
    let manifest = TEMPLATE_MANIFEST
        .replace("id = \"my-plugin\"", &format!("id = \"{id}\""))
        .replace("my_plugin.wasm", &format!("{crate_name}.wasm"));
    let readme = format!(
        "# {id}\n\nA FreeBV plugin.\n\n\
         ```sh\n\
         rustup target add wasm32-unknown-unknown   # once\n\
         cargo build --release --target wasm32-unknown-unknown\n\
         cp target/wasm32-unknown-unknown/release/{crate_name}.wasm .\n\
         ```\n\n\
         Try it: in FreeBV open File > Plugins..., tick Developer mode, then \
         Load plugin folder... and pick this folder.\n\n\
         Publish it: `freebv plugin keygen ~/.freebv-keys` once (keep `plugin.key` \
         private), then `freebv plugin pack . ~/.freebv-keys/plugin.key`.\n\n\
         Edit `plugin.toml` (name, description, permissions) and `src/lib.rs`. \
         The interface is in `wit/`; FreeBV's docs/PLUGINS.md explains it.\n"
    );
    let mut files = vec![
        ("Cargo.toml".to_owned(), cargo),
        ("plugin.toml".to_owned(), manifest),
        (
            "src/lib.rs".to_owned(),
            TEMPLATE_LIB.replace("\"../../wit\"", "\"wit\""),
        ),
        ("README.md".to_owned(), readme),
        (
            ".gitignore".to_owned(),
            "/target\n*.wasm\n*.fbvp\nplugin.key\n".to_owned(),
        ),
    ];
    for (name, text) in WIT {
        files.push((format!("wit/{name}"), (*text).to_owned()));
    }
    files
}

fn new(dir: &Path, id: Option<&String>) -> Result<(), String> {
    let id = match id {
        Some(i) => i.clone(),
        None => dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_lowercase(),
    };
    if !freebv_plugin_host::valid_id(&id) {
        return Err(format!(
            "\"{id}\" can't be a plugin id: use 2 to 64 lowercase letters, digits and dashes"
        ));
    }
    if dir.exists() && dir.read_dir().map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("{} is not empty", dir.display()));
    }
    for (name, text) in template(&id) {
        let path = dir.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    println!("made {} ({id}); see its README.md", dir.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn template_is_a_valid_plugin() {
        let files = super::template("board-stats");
        let get = |n: &str| &files.iter().find(|(f, _)| f == n).unwrap().1;
        let m = freebv_plugin_host::Manifest::parse(get("plugin.toml")).unwrap();
        assert_eq!(m.id, "board-stats");
        assert_eq!(m.wasm, "board_stats.wasm");
        assert!(get("src/lib.rs").contains("path: \"wit\""));
        assert!(get("Cargo.toml").contains("name = \"board-stats\""));
        assert!(get(".gitignore").contains("plugin.key"));
        assert!(files.iter().any(|(f, _)| f == "wit/viewer.wit"));
    }
}
