//! Decide cuando (o si) sale cada paquete de los clientes. Sin dependencias de Windows.

use crate::config::Config;

/// Red que Windows asigna a los clientes de la red compartida: 192.168.137.0/24.
pub const RED: [u8; 3] = [192, 168, 137];

/// Rafaga permitida antes de empezar a frenar.
const RAFAGA_US: u64 = 250_000;
/// Espera maxima en cola; lo que pase de ahi se descarta.
const COLA_US: u64 = 1_200_000;
/// A partir de esta espera se pierde un paquete suelto cada AVISO_CADA_US. TCP lo toma como
/// senal para frenar antes de llenar la cola, lo que causaria perdidas en masa y pausas.
const AVISO_US: u64 = 200_000;
const AVISO_CADA_US: u64 = 300_000;

#[derive(Clone, Copy, Default)]
struct Dispositivo {
    /// Instante teorico en que queda libre cada sentido (0 = bajada, 1 = subida).
    libre: [u64; 2],
    proximo_aviso: [u64; 2],
    /// Consumo del turno en cada sentido.
    bytes: [u64; 2],
}

pub struct Limitador {
    por_dispositivo: u64,
    total: u64,
    minima: u64,
    tope: u64,
    dispositivos: [Dispositivo; 256],
    libre_total: [u64; 2],
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    /// No es trafico de clientes.
    Ajeno,
    Descartar,
    /// Enviar cuando el reloj (en microsegundos) llegue a este valor.
    Enviar(u64),
}

fn privada(ip: [u8; 4]) -> bool {
    matches!(
        ip,
        // 26.x es la red de Radmin VPN
        [10, ..] | [26, ..] | [172, 16..=31, ..] | [192, 168, ..] | [169, 254, ..]
    )
}

impl Limitador {
    pub fn new(c: &Config) -> Self {
        let mut l = Limitador {
            por_dispositivo: 0,
            total: 0,
            minima: 0,
            tope: 0,
            dispositivos: [Dispositivo::default(); 256],
            libre_total: [0; 2],
        };
        l.ajustar(c);
        l
    }

    pub fn ajustar(&mut self, c: &Config) {
        self.por_dispositivo = c.kbps_dispositivo;
        self.total = c.kbps_total;
        self.minima = c.kbps_minima.min(c.kbps_dispositivo);
        self.tope = if c.megas == 0 { u64::MAX } else { c.megas * 1_000_000 };
    }

    /// Cierra el turno: devuelve el consumo y pone los contadores a cero.
    pub fn reiniciar(&mut self) -> (usize, u64, u64) {
        let r = self.consumo();
        for d in &mut self.dispositivos {
            d.bytes = [0; 2];
        }
        r
    }

    /// (dispositivos, bytes de bajada, bytes de subida) del turno.
    pub fn consumo(&self) -> (usize, u64, u64) {
        let usados = self.dispositivos.iter().filter(|d| d.bytes != [0; 2]);
        usados.fold((0, 0, 0), |(n, b, s), d| (n + 1, b + d.bytes[0], s + d.bytes[1]))
    }

    pub fn decidir(&mut self, ahora: u64, paquete: &[u8]) -> Decision {
        if paquete.len() < 20 || paquete[0] >> 4 != 4 {
            return Decision::Ajeno;
        }
        let origen: [u8; 4] = paquete[12..16].try_into().unwrap();
        let destino: [u8; 4] = paquete[16..20].try_into().unwrap();
        let (cliente, otro, sentido) = if destino[..3] == RED {
            (destino, origen, 0)
        } else if origen[..3] == RED {
            (origen, destino, 1)
        } else {
            return Decision::Ajeno;
        };
        // Los clientes solo salen a Internet, nunca a la red interna del negocio.
        if privada(otro) {
            return Decision::Descartar;
        }

        let d = &mut self.dispositivos[cliente[3] as usize];
        let velocidad = if d.bytes[0] + d.bytes[1] >= self.tope { self.minima } else { self.por_dispositivo };
        let libre = d.libre[sentido].max(ahora);
        let libre_total = self.libre_total[sentido].max(ahora);
        let salida = libre.max(libre_total).saturating_sub(RAFAGA_US).max(ahora);
        if salida - ahora > COLA_US {
            return Decision::Descartar;
        }
        if salida - ahora > AVISO_US && ahora >= d.proximo_aviso[sentido] {
            d.proximo_aviso[sentido] = ahora + AVISO_CADA_US;
            return Decision::Descartar;
        }
        // bits / kbps = milisegundos
        let bits = paquete.len() as u64 * 8;
        d.libre[sentido] = libre + bits * 1000 / velocidad;
        self.libre_total[sentido] = libre_total + bits * 1000 / self.total;
        d.bytes[sentido] += paquete.len() as u64;
        Decision::Enviar(salida)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEB: [u8; 4] = [200, 1, 2, 3];

    fn paquete(origen: [u8; 4], destino: [u8; 4], largo: usize) -> Vec<u8> {
        let mut p = vec![0; largo];
        p[0] = 0x45;
        p[12..16].copy_from_slice(&origen);
        p[16..20].copy_from_slice(&destino);
        p
    }

    fn config() -> Config {
        Config { megas: 0, ..Config::default() }
    }

    /// Bytes entregados a `n` clientes que piden 20 Mbps cada uno durante `segundos`.
    fn descargar(l: &mut Limitador, n: u8, segundos: u64) -> u64 {
        let mut total = 0;
        let mut t = 0;
        while t < segundos * 1_000_000 {
            for i in 0..n {
                let p = paquete(WEB, [192, 168, 137, 10 + i], 1500);
                if let Decision::Enviar(s) = l.decidir(t, &p) {
                    assert!(s >= t && s - t <= COLA_US);
                    total += 1500;
                }
            }
            t += 600;
        }
        total
    }

    fn cerca(valor: u64, esperado: u64) {
        assert!(valor.abs_diff(esperado) * 10 < esperado, "{valor} vs {esperado}");
    }

    #[test]
    fn respeta_velocidad_por_dispositivo() {
        // 1 Mbps = 125 000 bytes/s
        cerca(descargar(&mut Limitador::new(&config()), 1, 20), 2_500_000);
    }

    #[test]
    fn respeta_velocidad_total() {
        cerca(descargar(&mut Limitador::new(&config()), 8, 20), 10_000_000);
    }

    #[test]
    fn al_pasar_el_tope_queda_lento_y_se_reinicia() {
        let mut l = Limitador::new(&Config { megas: 1, ..Config::default() });
        // 1 MB en ~8 s y 92 s a 128 kbps
        cerca(descargar(&mut l, 1, 100), 1_000_000 + 92 * 16_000);
        assert_eq!(l.reiniciar().0, 1);
        assert_eq!(l.consumo(), (0, 0, 0));
    }

    #[test]
    fn mantiene_el_orden() {
        let mut l = Limitador::new(&config());
        let mut previo = 0;
        for t in (0..3_000_000).step_by(900) {
            if let Decision::Enviar(s) = l.decidir(t, &paquete(WEB, [192, 168, 137, 5], 1200)) {
                assert!(s >= previo);
                previo = s;
            }
        }
    }

    #[test]
    fn protege_la_red_interna_e_ignora_lo_ajeno() {
        let mut l = Limitador::new(&config());
        let cliente = [192, 168, 137, 5];
        let caja = [192, 168, 1, 20];
        assert_eq!(l.decidir(0, &paquete(cliente, caja, 60)), Decision::Descartar);
        assert_eq!(l.decidir(0, &paquete(cliente, [26, 1, 2, 3], 60)), Decision::Descartar);
        assert_eq!(l.decidir(0, &paquete(caja, cliente, 60)), Decision::Descartar);
        assert_eq!(l.decidir(0, &paquete(caja, WEB, 60)), Decision::Ajeno);
        assert_eq!(l.decidir(0, &paquete(cliente, WEB, 60)), Decision::Enviar(0));
        assert_eq!(l.decidir(0, &[0x60; 40]), Decision::Ajeno);
    }
}
