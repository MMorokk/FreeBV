//! `freebv plugin ...`: signing keys and packages for plugin authors.

use std::path::Path;

use freebv_plugin_host::package;

pub const USAGE: &str = "  freebv plugin keygen <dir>\n  freebv plugin pack <plugin folder> <secret key file> [out.fbvp]";

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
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
    std::fs::write(&sk_path, sk).map_err(|e| e.to_string())?;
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
