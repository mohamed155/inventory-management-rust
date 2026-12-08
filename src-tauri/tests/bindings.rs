use std::error::Error;

use inventory_management::specta_builder;
use specta_typescript::Typescript;

#[test]
fn exports_typescript_bindings() -> Result<(), Box<dyn Error>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("src")
        .join("lib")
        .join("bindings.ts");
    specta_builder().export(Typescript::default(), path)?;
    Ok(())
}
