//! Registro de texto en registro.txt, con tamano acotado.

use std::{fs, io::Write, path::PathBuf};
use windows::Win32::System::SystemInformation::GetLocalTime;

const MAXIMO: u64 = 256 * 1024;

/// Carpeta de instalacion. Al estar en Archivos de programa solo la modifica un administrador.
pub fn carpeta() -> PathBuf {
    let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    PathBuf::from(base).join("ElPaso")
}

pub fn anotar(texto: impl AsRef<str>) {
    let ruta = carpeta().join("registro.txt");
    if fs::metadata(&ruta).is_ok_and(|m| m.len() > MAXIMO) {
        let _ = fs::rename(&ruta, carpeta().join("registro-anterior.txt"));
    }
    let t = unsafe { GetLocalTime() };
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(ruta) {
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {}\r",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond,
            texto.as_ref()
        );
    }
}
