//! Servidor DHCP minimo: da direccion, puerta de enlace y DNS a los clientes.

use crate::limitador::RED;

pub const PUERTA: [u8; 4] = [RED[0], RED[1], RED[2], 1];
const DURACION: u32 = 3600;
const MAGIA: [u8; 4] = [99, 130, 83, 99];

#[derive(Clone, Copy, Default)]
struct Prestamo {
    mac: [u8; 6],
    caduca: u64,
}

pub struct Dhcp {
    /// Indexado por el ultimo numero de la direccion (se usan 2..=254).
    prestamos: [Prestamo; 255],
}

impl Dhcp {
    pub fn new() -> Self {
        Dhcp { prestamos: [Prestamo::default(); 255] }
    }

    /// Recibe un paquete IPv4 completo al puerto 67 y devuelve la respuesta, tambien
    /// como paquete IPv4 (sin sumas de comprobacion). `ahora` en segundos.
    pub fn responder(&mut self, p: &[u8], ahora: u64) -> Option<Vec<u8>> {
        let b = p.get((*p.first()? & 15) as usize * 4 + 8..)?;
        if b.len() < 240 || b[0] != 1 || b[2] != 6 || b[236..240] != MAGIA {
            return None;
        }
        let mac: [u8; 6] = b[28..34].try_into().unwrap();
        let (mut tipo, mut pedida, mut servidor) = (0, None, None);
        let mut o = &b[240..];
        while let [codigo, resto @ ..] = o {
            match codigo {
                0 => o = resto,
                255 => break,
                _ => {
                    let largo = *resto.first()? as usize;
                    let v = resto.get(1..1 + largo)?;
                    match (codigo, largo) {
                        (53, 1) => tipo = v[0],
                        (50, 4) => pedida = Some([v[0], v[1], v[2], v[3]]),
                        (54, 4) => servidor = Some([v[0], v[1], v[2], v[3]]),
                        _ => {}
                    }
                    o = &resto[1 + largo..];
                }
            }
        }
        let actual: [u8; 4] = b[12..16].try_into().unwrap();
        match tipo {
            1 => {
                let n = self.asignar(mac, pedida, ahora)?;
                Some(respuesta(b, 2, n))
            }
            3 => {
                if servidor.is_some_and(|s| s != PUERTA) {
                    return None; // eligio a otro servidor
                }
                let quiere = pedida.unwrap_or(actual);
                let n = self.asignar(mac, Some(quiere), ahora)?;
                if quiere != [RED[0], RED[1], RED[2], n] {
                    return Some(respuesta(b, 6, 0));
                }
                self.prestamos[n as usize].caduca = ahora + DURACION as u64;
                Some(respuesta(b, 5, n))
            }
            _ => None,
        }
    }

    /// La que ya tenia, la que pide si esta libre, o cualquiera libre.
    fn asignar(&mut self, mac: [u8; 6], pedida: Option<[u8; 4]>, ahora: u64) -> Option<u8> {
        let suyo = |p: &Prestamo| p.mac == mac;
        let libre = |p: &Prestamo| p.caduca < ahora || p.mac == [0; 6];
        let pedida = pedida.filter(|d| d[..3] == RED && (2..=254).contains(&d[3])).map(|d| d[3] as usize);
        let n = (2..=254)
            .find(|&i| suyo(&self.prestamos[i]))
            .or(pedida.filter(|&i| libre(&self.prestamos[i])))
            .or_else(|| (2..=254).find(|&i| self.prestamos[i].mac == [0; 6]))
            .or_else(|| (2..=254).find(|&i| libre(&self.prestamos[i])))?;
        let p = &mut self.prestamos[n];
        *p = Prestamo { mac, caduca: p.caduca.max(ahora + 60) };
        Some(n as u8)
    }
}

fn respuesta(pedido: &[u8], tipo: u8, n: u8) -> Vec<u8> {
    let mut b = vec![0u8; 240];
    b[0] = 2;
    b[1] = 1;
    b[2] = 6;
    b[4..8].copy_from_slice(&pedido[4..8]); // identificador
    b[10..12].copy_from_slice(&pedido[10..12]); // banderas
    b[28..44].copy_from_slice(&pedido[28..44]); // MAC
    b[236..240].copy_from_slice(&MAGIA);
    b.extend([53, 1, tipo, 54, 4]);
    b.extend(PUERTA);
    if tipo != 6 {
        b[16..20].copy_from_slice(&[RED[0], RED[1], RED[2], n]);
        b.extend([51, 4]);
        b.extend(DURACION.to_be_bytes());
        b.extend([1, 4, 255, 255, 255, 0, 3, 4]);
        b.extend(PUERTA);
        b.extend([6, 8, 1, 1, 1, 1, 8, 8, 8, 8]);
    }
    b.push(255);
    b.resize(b.len().max(300), 0);

    let udp = (b.len() + 8) as u16;
    let mut p = vec![0x45, 0];
    p.extend((udp + 20).to_be_bytes());
    p.extend([0, 0, 0, 0, 64, 17, 0, 0]);
    p.extend(PUERTA);
    p.extend([255; 4]);
    p.extend([0, 67, 0, 68]);
    p.extend(udp.to_be_bytes());
    p.extend([0, 0]);
    p.extend(b);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pedido(mac: u8, tipo: u8, ip: Option<[u8; 4]>) -> Vec<u8> {
        let mut p = vec![0u8; 28 + 240];
        p[0] = 0x45;
        p[28] = 1;
        p[29] = 1;
        p[30] = 6;
        p[28 + 28..28 + 34].copy_from_slice(&[2, 0, 0, 0, 0, mac]);
        p[28 + 236..].copy_from_slice(&MAGIA);
        p.extend([53, 1, tipo]);
        if let Some(ip) = ip {
            p.extend([50, 4]);
            p.extend(ip);
        }
        p.push(255);
        p
    }

    fn leer(r: &[u8]) -> (u8, [u8; 4]) {
        (r[28 + 242], r[28 + 16..28 + 20].try_into().unwrap())
    }

    #[test]
    fn entrega_direcciones_distintas_y_estables() {
        let mut d = Dhcp::new();
        let (t, a) = leer(&d.responder(&pedido(1, 1, None), 0).unwrap());
        assert_eq!((t, a), (2, [192, 168, 137, 2]));
        assert_eq!(leer(&d.responder(&pedido(1, 3, Some(a)), 0).unwrap()), (5, a));
        let (_, b) = leer(&d.responder(&pedido(2, 1, Some(a)), 0).unwrap());
        assert_ne!(a, b);
        assert_eq!(leer(&d.responder(&pedido(1, 1, None), 9000).unwrap()).1, a);
    }

    #[test]
    fn tras_reiniciar_respeta_la_direccion_y_rechaza_otras_redes() {
        let mut d = Dhcp::new();
        let ip = [192, 168, 137, 77];
        assert_eq!(leer(&d.responder(&pedido(1, 3, Some(ip)), 0).unwrap()), (5, ip));
        assert_eq!(leer(&d.responder(&pedido(2, 3, Some(ip)), 0).unwrap()).0, 6);
        assert_eq!(leer(&d.responder(&pedido(3, 3, Some([10, 0, 0, 4])), 0).unwrap()).0, 6);
    }

    #[test]
    fn con_la_red_llena_no_quita_direcciones_en_uso() {
        let mut d = Dhcp::new();
        for m in 0..253 {
            let ip = leer(&d.responder(&pedido(m, 1, None), 0).unwrap()).1;
            assert_eq!(leer(&d.responder(&pedido(m, 3, Some(ip)), 0).unwrap()).0, 5);
        }
        assert!(d.responder(&pedido(254, 1, None), 10).is_none());
        assert!(d.responder(&pedido(254, 1, None), 4000).is_some());
    }

    #[test]
    fn ignora_basura() {
        let mut d = Dhcp::new();
        assert!(d.responder(&[], 0).is_none());
        assert!(d.responder(&[0x4F; 60], 0).is_none());
        let mut p = pedido(1, 1, None);
        p.pop();
        p.extend([50, 200, 1]);
        assert!(d.responder(&p, 0).is_none());
    }
}
