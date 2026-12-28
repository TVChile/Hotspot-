//! Lectura de config.ini (formato `clave = valor`).

pub const PLANTILLA: &str = r#"# Ajustes de El Paso. Guarda el archivo y se aplican solos en unos segundos.

# Nombre de la red Wi-Fi (maximo 32 letras). Lleva la clave a la vista para los clientes.
nombre = El Paso clave 12345678

# Clave de la red (minimo 8 letras o numeros; Windows no permite redes sin clave)
clave = 12345678

# Velocidad maxima de cada dispositivo, en kbps (1000 = 1 Mbps)
velocidad_por_dispositivo = 1000

# Velocidad maxima de todos los clientes juntos, en kbps
velocidad_total = 4000

# Megas que puede gastar cada dispositivo antes de quedar en velocidad minima.
# Se reinicia con cada expulsion. 0 = sin tope.
megas_por_dispositivo = 100

# Velocidad minima al pasarse de los megas, en kbps
velocidad_minima = 128

# Cada cuantas horas se desconecta a todo el mundo. 0 = nunca.
expulsar_cada_horas = 4
"#;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub nombre: String,
    pub clave: String,
    pub kbps_dispositivo: u64,
    pub kbps_total: u64,
    pub megas: u64,
    pub kbps_minima: u64,
    pub horas: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            nombre: "El Paso clave 12345678".into(),
            clave: "12345678".into(),
            kbps_dispositivo: 1000,
            kbps_total: 4000,
            megas: 100,
            kbps_minima: 128,
            horas: 4,
        }
    }
}

impl Config {
    /// Los valores no validos se ignoran (queda el de fabrica) y se devuelven como avisos.
    pub fn leer(texto: &str) -> (Config, Vec<String>) {
        let mut c = Config::default();
        let mut avisos = Vec::new();
        for linea in texto.trim_start_matches('\u{feff}').lines() {
            let linea = linea.trim();
            if linea.is_empty() || linea.starts_with('#') {
                continue;
            }
            let Some((k, v)) = linea.split_once('=') else {
                avisos.push(format!("linea no entendida: {linea}"));
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let ok = match k {
                "nombre" => {
                    let ok = (1..=32).contains(&v.len());
                    if ok {
                        c.nombre = v.into();
                    }
                    ok
                }
                "clave" => {
                    let ok = (8..=63).contains(&v.len())
                        && v.bytes().all(|b| (0x20..0x7f).contains(&b));
                    if ok {
                        c.clave = v.into();
                    }
                    ok
                }
                "velocidad_por_dispositivo" => numero(v, 32, &mut c.kbps_dispositivo),
                "velocidad_total" => numero(v, 32, &mut c.kbps_total),
                "velocidad_minima" => numero(v, 32, &mut c.kbps_minima),
                "megas_por_dispositivo" => numero(v, 0, &mut c.megas),
                "expulsar_cada_horas" => numero(v, 0, &mut c.horas),
                _ => false,
            };
            if !ok {
                avisos.push(format!("ajuste no valido, se ignora: {linea}"));
            }
        }
        (c, avisos)
    }
}

fn numero(v: &str, minimo: u64, destino: &mut u64) -> bool {
    match v.parse::<u64>() {
        Ok(n) if (minimo..=1_000_000).contains(&n) => {
            *destino = n;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_plantilla_equivale_a_los_valores_de_fabrica() {
        assert_eq!(Config::leer(PLANTILLA), (Config::default(), vec![]));
    }

    #[test]
    fn ignora_valores_malos_y_acepta_bom() {
        let (c, avisos) = Config::leer(
            "\u{feff}nombre = Caf\u{e9}\r\nclave=corta\r\nexpulsar_cada_horas = 24\r\nvelocidad_total = 0\r\n",
        );
        assert_eq!(c.nombre, "Caf\u{e9}");
        assert_eq!(c.clave, "12345678");
        assert_eq!(c.horas, 24);
        assert_eq!(c.kbps_total, 4000);
        assert_eq!(avisos.len(), 2);
    }
}
