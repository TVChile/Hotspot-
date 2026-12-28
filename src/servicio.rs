//! Bucle en segundo plano: mantiene la red encendida, limitada y con expulsion periodica.

use crate::{
    config::Config,
    divert::Filtro,
    limitador::Limitador,
    red::{self, Red},
    registro::{anotar, carpeta},
};
use std::{
    fs,
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    core::GUID,
    Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
};

const REVISION: Duration = Duration::from_secs(15);
const RESUMEN: Duration = Duration::from_secs(600);

fn leer_config() -> (Config, Option<SystemTime>) {
    let ruta = carpeta().join("config.ini");
    let fecha = fs::metadata(&ruta).and_then(|m| m.modified()).ok();
    let texto = fs::read(&ruta).unwrap_or_default();
    let (c, avisos) = Config::leer(&String::from_utf8_lossy(&texto));
    for a in avisos {
        anotar(a);
    }
    (c, fecha)
}

/// Enciende la red y le da Internet.
fn encender(red: &Red, c: &Config, internet: GUID) -> windows::core::Result<()> {
    red.apagar();
    sleep(Duration::from_secs(3)); // da tiempo a que los telefonos se desconecten
    red.encender(&c.nombre, &c.clave)?;
    sleep(Duration::from_secs(3)); // el adaptador virtual tarda en aparecer
    let r = red.estado().and_then(|e| red::compartir(internet, &e));
    if r.is_err() {
        red.apagar();
    }
    r
}

pub fn ejecutar() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    anotar("Programa iniciado");
    let (mut config, mut fecha) = leer_config();

    // Primero el limitador: sin el no se enciende la red.
    let filtro = match Filtro::abrir(&carpeta(), Limitador::new(&config)) {
        Ok(f) => f,
        Err(e) => {
            anotar(format!("No se pudo iniciar el limitador (revisa el antivirus): {e}"));
            return; // la tarea programada lo reintenta cada minuto
        }
    };
    let red = match Red::abrir() {
        Ok(r) => r,
        Err(e) => {
            anotar(format!("El servicio Wi-Fi de Windows no responde: {e}"));
            return;
        }
    };

    let mut compartida: Option<GUID> = None; // adaptador de Internet en uso, si la red esta encendida
    let mut turno = Instant::now();
    let mut resumen = Instant::now();
    let mut ultimo_error = String::new();
    loop {
        if !filtro.vivo() {
            red.apagar();
            anotar("El limitador se detuvo; se apaga la red y se reinicia el programa");
            return;
        }

        let actual = fs::metadata(carpeta().join("config.ini")).and_then(|m| m.modified()).ok();
        if actual != fecha {
            let (nueva, f) = leer_config();
            fecha = f;
            if (&nueva.nombre, &nueva.clave) != (&config.nombre, &config.clave) {
                compartida = None;
            }
            filtro.con(|l| l.ajustar(&nueva));
            config = nueva;
            anotar("Ajustes aplicados");
        }

        if config.horas > 0 && turno.elapsed() >= Duration::from_secs(config.horas * 3600) {
            let (n, b, s) = filtro.con(|l| l.reiniciar());
            anotar(format!("Expulsion: {n} dispositivos usaron {} MB de bajada y {} MB de subida", b / 1_000_000, s / 1_000_000));
            compartida = None;
            turno = Instant::now();
        }

        let estado = red.estado();
        let activa = estado.as_ref().is_ok_and(|e| e.activa);
        // Sin Internet se deja todo como esta hasta que vuelva.
        if let Some(internet) = red::salida_a_internet() {
            if !activa || compartida != Some(internet) {
                match encender(&red, &config, internet) {
                    Ok(()) => {
                        compartida = Some(internet);
                        ultimo_error.clear();
                        anotar(format!("Red \"{}\" encendida", config.nombre));
                    }
                    Err(e) => {
                        compartida = None;
                        let e = e.to_string();
                        if e != ultimo_error {
                            anotar(format!("No se pudo encender la red, se seguira intentando: {e}"));
                            ultimo_error = e;
                        }
                    }
                }
            }
        }

        if resumen.elapsed() >= RESUMEN {
            resumen = Instant::now();
            let conectados = estado.map_or(0, |e| e.conectados);
            let (n, b, s) = filtro.con(|l| l.consumo());
            if conectados > 0 {
                anotar(format!("{conectados} conectados ahora; en este turno {n} dispositivos, {} KB de bajada, {} KB de subida", b / 1000, s / 1000));
                if b == 0 {
                    anotar("AVISO: hay clientes pero el limitador no ve su trafico");
                }
            }
        }
        sleep(REVISION);
    }
}

/// Diagnostico: 90 s de limitador sin tocar el Wi-Fi. Lo usa la prueba automatica.
pub fn solo_limitador() {
    let (config, _) = leer_config();
    match Filtro::abrir(&carpeta(), Limitador::new(&config)) {
        Ok(f) => {
            anotar("Limitador abierto");
            sleep(Duration::from_secs(90));
            anotar(format!("Consumo visto: {:?}, vivo: {}", f.con(|l| l.consumo()), f.vivo()));
        }
        Err(e) => anotar(format!("No se pudo iniciar el limitador: {e}")),
    }
}
