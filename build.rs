use embed_manifest::{embed_manifest, manifest::ExecutionLevel, new_manifest};

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // El manifiesto por defecto ya incluye los controles comunes v6 (TaskDialog).
        embed_manifest(
            new_manifest("ElPaso").requested_execution_level(ExecutionLevel::RequireAdministrator),
        )
        .expect("no se pudo incrustar el manifiesto");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
