use std::fs;
use std::io;
use std::path::Path;

fn main() -> io::Result<()> {
    let manifest_path = std::env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?;
    let manifest_dir = Path::new(&manifest_path);
    let migrations_dir = manifest_dir.join("migrations");
    println!("cargo:rerun-if-changed={}", migrations_dir.display());

    let mut migrations = fs::read_dir(migrations_dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    migrations.sort_by(|left, right| left.file_name().cmp(&right.file_name()));

    let mut generated = String::from("pub const MIGRATIONS: &[(&str, &str)] = &[\n");
    for migration in migrations {
        let Some(name) = migration.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let sql_path = migration.join("migration.sql");
        if !sql_path.is_file() {
            continue;
        }
        println!("cargo:rerun-if-changed={}", sql_path.display());
        generated.push_str(&format!(
            "    ({name:?}, include_str!({sql_path:?})),\n",
            name = name,
            sql_path = sql_path.to_string_lossy().to_string()
        ));
    }
    generated.push_str("];\n");
    fs::write(
        Path::new(&std::env::var("OUT_DIR").map_err(io::Error::other)?).join("migrations.rs"),
        generated,
    )?;

    tauri_build::build();
    Ok(())
}
