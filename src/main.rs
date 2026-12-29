//! El Paso: red Wi-Fi para clientes con velocidad, consumo y tiempo limitados.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod config;
mod dhcp;
mod limitador;
mod nat;

#[cfg(windows)]
mod instalador;
#[cfg(windows)]
mod motor;
#[cfg(windows)]
mod red;
#[cfg(windows)]
mod registro;
#[cfg(windows)]
mod servicio;

#[cfg(windows)]
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--servicio") => servicio::ejecutar(),
        Some("--probar") => servicio::probar(std::env::args().nth(2)),
        Some("--instalar") => std::process::exit(instalador::instalar().is_err() as i32),
        Some("--desinstalar") => std::process::exit(instalador::desinstalar().is_err() as i32),
        _ => instalador::ventana(),
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("El Paso solo funciona en Windows.");
}
