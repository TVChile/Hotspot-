//! Bucle en segundo plano: mantiene la red encendida, limitada y con expulsion periodica.

use crate::{
    config::Config,
    limitador::Limitador,
    motor::Motor,
    red::{self, Red},
    registro::{anotar, carpeta},
};
use std::{
    fs,
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};
use windows::core::Result;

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

/// Enciende la red desde cero (lo que desconecta a todos) y pone el router a trabajar.
fn encender(red: &Red, c: &Config, motor: &mut Option<Motor>) -> Result<()> {
    red.apagar();
    sleep(Duration::from_secs(3)); // da tiempo a que los telefonos se desconecten
    red.encender(&c.nombre, &c.clave)?;
    sleep(Duration::from_secs(3)); // el adaptador virtual tarda en aparecer
    let interfaz = red.estado()?.interfaz()?;
    red::preparar(interfaz)?;
    match motor {
        Some(m) if m.clientes() == interfaz => {}
        Some(_) => {
            anotar("Cambio el adaptador Wi-Fi; el programa se reinicia solo");
            std::process::exit(1);
        }
        None => *motor = Some(Motor::abrir(&carpeta(), Limitador::new(c), interfaz)?),
    }
    Ok(())
}

pub fn ejecutar() {
    anotar("Programa iniciado");
    let (mut config, mut fecha) = leer_config();
    let red = match Red::abrir() {
        Ok(r) => r,
        Err(e) => {
            anotar(format!("El Wi-Fi de Windows no responde: {e}"));
            return; // la tarea programada lo reintenta cada minuto
        }
    };

    let mut motor: Option<Motor> = None;
    let mut encendida = false;
    let mut turno = Instant::now();
    let mut resumen = Instant::now();
    let mut ultimo_error = String::new();
    loop {
        let actual = fs::metadata(carpeta().join("config.ini")).and_then(|m| m.modified()).ok();
        if actual != fecha {
            let (nueva, f) = leer_config();
            fecha = f;
            if (&nueva.nombre, &nueva.clave) != (&config.nombre, &config.clave) {
                encendida = false;
            }
            if let Some(m) = &motor {
                m.limitador(|l| l.ajustar(&nueva));
            }
            config = nueva;
            anotar("Ajustes aplicados");
        }

        if config.horas > 0 && turno.elapsed() >= Duration::from_secs(config.horas * 3600) {
            turno = Instant::now();
            encendida = false;
            if let Some(m) = &motor {
                let (n, b, s) = m.limitador(|l| l.reiniciar());
                anotar(format!("Expulsion: {n} dispositivos usaron {} MB de bajada y {} MB de subida", b / 1_000_000, s / 1_000_000));
            }
        }

        let estado = red.estado();
        if !encendida || !estado.as_ref().is_ok_and(|e| e.activa) {
            match encender(&red, &config, &mut motor) {
                Ok(()) => {
                    encendida = true;
                    ultimo_error.clear();
                    anotar(format!("Red \"{}\" encendida | {}", config.nombre, red::describir()));
                }
                Err(e) => {
                    encendida = false;
                    red.apagar();
                    let e = e.to_string();
                    if e != ultimo_error {
                        anotar(format!("No se pudo encender la red, se seguira intentando: {e}"));
                        ultimo_error = e;
                    }
                }
            }
        }

        if let Some(m) = &motor {
            // Windows puede quitar la direccion al cambiar algo en la red: se repone.
            if encendida {
                if let Err(e) = red::preparar(m.clientes()) {
                    anotar(format!("Problema con la red: {e}"));
                    encendida = false;
                }
            }
            m.internet(red::salida_a_internet());
            if resumen.elapsed() >= RESUMEN {
                resumen = Instant::now();
                let conectados = estado.map_or(0, |e| e.conectados);
                let (n, b, s) = m.limitador(|l| l.consumo());
                if conectados > 0 {
                    anotar(format!("{conectados} conectados ahora; en este turno {n} dispositivos, {} KB de bajada, {} KB de subida", b / 1000, s / 1000));
                }
            }
        }
        sleep(REVISION);
    }
}

/// Diagnostico: 2 minutos de router en una interfaz cualquiera, sin Wi-Fi. Lo usa la prueba automatica.
pub fn probar(interfaz: Option<String>) {
    let interfaz = interfaz.and_then(|i| i.parse().ok()).expect("falta el indice de la interfaz");
    let (config, _) = leer_config();
    let r = red::preparar(interfaz).and_then(|_| Motor::abrir(&carpeta(), Limitador::new(&config), interfaz));
    match r {
        Ok(m) => {
            let salida = red::salida_a_internet();
            m.internet(salida);
            anotar(format!("Router de prueba en {interfaz}, Internet por {salida:?} | {}", red::describir()));
            for _ in 0..60 {
                sleep(Duration::from_secs(2));
                anotar(format!("Consumo: {:?}; separados, descartados y fallos: {:?}", m.limitador(|l| l.consumo()), m.cuentas()));
            }
        }
        Err(e) => anotar(format!("No se pudo iniciar el router: {e}")),
    }
}
