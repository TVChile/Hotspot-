//! Traduccion de direcciones (NAT) para TCP y UDP. Sin dependencias de Windows.

use std::collections::HashMap;

/// Puertos del PC que usa el NAT; fuera del rango que Windows da a los programas.
pub const PUERTO_MIN: u16 = 30000;
pub const PUERTO_MAX: u16 = 39999;

const TCP: u8 = 6;
const UDP: u8 = 17;
const SEGUNDO: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Flujo {
    protocolo: u8,
    cliente: ([u8; 4], u16),
    remoto: ([u8; 4], u16),
}

struct Entrada {
    flujo: Flujo,
    caduca: u64,
    cerrando: bool,
}

#[derive(Default)]
pub struct Nat {
    puertos: HashMap<Flujo, u16>,
    entradas: HashMap<(u8, u16), Entrada>,
    siguiente: u16,
}

/// Posicion de la cabecera de transporte si es un TCP/UDP completo y sin fragmentar.
fn transporte(p: &[u8]) -> Option<usize> {
    if p.len() < 20 || p[0] >> 4 != 4 || (u16::from_be_bytes([p[6], p[7]]) & 0x3FFF) != 0 {
        return None;
    }
    let i = (p[0] & 15) as usize * 4;
    let minimo = match p[9] {
        TCP => 20,
        UDP => 8,
        _ => return None,
    };
    (i >= 20 && p.len() >= i + minimo).then_some(i)
}

fn extremo(p: &[u8], ip: usize, puerto: usize) -> ([u8; 4], u16) {
    (p[ip..ip + 4].try_into().unwrap(), u16::from_be_bytes([p[puerto], p[puerto + 1]]))
}

fn renovar(e: &mut Entrada, p: &[u8], t: usize, ahora: u64) {
    if e.flujo.protocolo == TCP && p[t + 13] & 0b101 != 0 {
        e.cerrando = true; // FIN o RST
    }
    let vida = match (e.flujo.protocolo, e.cerrando) {
        (TCP, false) => 900,
        (TCP, true) => 30,
        _ => 90,
    };
    e.caduca = ahora + vida * SEGUNDO;
}

impl Nat {
    /// Cliente -> Internet: pone la direccion del PC como origen. false = descartar.
    /// Las sumas de comprobacion quedan pendientes de recalcular.
    pub fn salida(&mut self, p: &mut [u8], pc: [u8; 4], ahora: u64) -> bool {
        let Some(t) = transporte(p) else { return false };
        let flujo = Flujo { protocolo: p[9], cliente: extremo(p, 12, t), remoto: extremo(p, 16, t + 2) };
        let puerto = match self.puertos.get(&flujo) {
            Some(&x) => x,
            None => {
                let Some(x) = self.puerto_libre(flujo.protocolo, ahora) else { return false };
                self.puertos.insert(flujo, x);
                self.entradas.insert((flujo.protocolo, x), Entrada { flujo, caduca: 0, cerrando: false });
                x
            }
        };
        renovar(self.entradas.get_mut(&(flujo.protocolo, puerto)).unwrap(), p, t, ahora);
        p[12..16].copy_from_slice(&pc);
        p[t..t + 2].copy_from_slice(&puerto.to_be_bytes());
        true
    }

    /// Internet -> cliente: devuelve el destino original. false = no es de un cliente.
    pub fn entrada(&mut self, p: &mut [u8], ahora: u64) -> bool {
        let Some(t) = transporte(p) else { return false };
        let puerto = u16::from_be_bytes([p[t + 2], p[t + 3]]);
        let Some(e) = self.entradas.get_mut(&(p[9], puerto)) else { return false };
        if e.flujo.remoto != extremo(p, 12, t) || e.caduca < ahora {
            return false;
        }
        renovar(e, p, t, ahora);
        p[16..20].copy_from_slice(&e.flujo.cliente.0);
        p[t + 2..t + 4].copy_from_slice(&e.flujo.cliente.1.to_be_bytes());
        true
    }

    fn puerto_libre(&mut self, protocolo: u8, ahora: u64) -> Option<u16> {
        for _ in PUERTO_MIN..=PUERTO_MAX {
            let x = PUERTO_MIN + self.siguiente;
            self.siguiente = (self.siguiente + 1) % (PUERTO_MAX - PUERTO_MIN + 1);
            match self.entradas.get(&(protocolo, x)) {
                None => return Some(x),
                Some(e) if e.caduca < ahora => {
                    self.puertos.remove(&e.flujo);
                    self.entradas.remove(&(protocolo, x));
                    return Some(x);
                }
                Some(_) => {}
            }
        }
        None
    }

    pub fn limpiar(&mut self, ahora: u64) {
        self.entradas.retain(|_, e| e.caduca >= ahora);
        let vivas = &self.entradas;
        self.puertos.retain(|f, x| vivas.contains_key(&(f.protocolo, *x)));
    }
}

/// Tamano maximo de paquete en Ethernet y Wi-Fi.
pub const MTU: usize = 1500;

/// Las tarjetas de red juntan varios segmentos TCP en un paquete enorme que no cabe al
/// reenviarlo: los vuelve a separar. None si no hace falta o no es TCP.
pub fn separar(p: &[u8]) -> Option<Vec<Vec<u8>>> {
    let t = transporte(p).filter(|_| p.len() > MTU && p[9] == TCP)?;
    let datos = t + (p[t + 12] >> 4) as usize * 4;
    if datos < t + 20 || datos >= MTU || datos > p.len() {
        return None;
    }
    let id = u16::from_be_bytes([p[4], p[5]]);
    let seq = u32::from_be_bytes(p[t + 4..t + 8].try_into().unwrap());
    let paso = MTU - datos;
    let total = (p.len() - datos).div_ceil(paso);
    let trozos = p[datos..].chunks(paso).enumerate().map(|(i, trozo)| {
        let mut q = [&p[..datos], trozo].concat();
        let largo = q.len() as u16;
        q[2..4].copy_from_slice(&largo.to_be_bytes());
        q[4..6].copy_from_slice(&id.wrapping_add(i as u16).to_be_bytes());
        q[t + 4..t + 8].copy_from_slice(&seq.wrapping_add((i * paso) as u32).to_be_bytes());
        if i + 1 < total {
            q[t + 13] &= !0b1001; // FIN y PSH solo en el ultimo
        }
        q
    });
    Some(trozos.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PC: [u8; 4] = [192, 168, 1, 50];
    const CLIENTE: [u8; 4] = [192, 168, 137, 5];
    const WEB: [u8; 4] = [200, 1, 2, 3];

    fn tcp(o: [u8; 4], po: u16, d: [u8; 4], pd: u16, banderas: u8) -> Vec<u8> {
        let mut p = vec![0; 40];
        p[0] = 0x45;
        p[9] = TCP;
        p[12..16].copy_from_slice(&o);
        p[16..20].copy_from_slice(&d);
        p[20..22].copy_from_slice(&po.to_be_bytes());
        p[22..24].copy_from_slice(&pd.to_be_bytes());
        p[33] = banderas;
        p
    }

    fn puerto(p: &[u8], i: usize) -> u16 {
        u16::from_be_bytes([p[i], p[i + 1]])
    }

    #[test]
    fn ida_y_vuelta() {
        let mut n = Nat::default();
        let mut p = tcp(CLIENTE, 5555, WEB, 443, 2);
        assert!(n.salida(&mut p, PC, 0));
        assert_eq!(p[12..16], PC);
        let x = puerto(&p, 20);
        assert!((PUERTO_MIN..=PUERTO_MAX).contains(&x));

        let mut r = tcp(WEB, 443, PC, x, 16);
        assert!(n.entrada(&mut r, 10));
        assert_eq!((&r[16..20], puerto(&r, 22)), (&CLIENTE[..], 5555));

        // Otro servidor no puede colarse por ese puerto, ni otro cliente compartirlo.
        assert!(!n.entrada(&mut tcp([9, 9, 9, 9], 443, PC, x, 16), 10));
        let mut q = tcp([192, 168, 137, 6], 5555, WEB, 443, 2);
        assert!(n.salida(&mut q, PC, 0));
        assert_ne!(puerto(&q, 20), x);
    }

    #[test]
    fn caduca_y_reutiliza_puertos() {
        let mut n = Nat::default();
        for i in 0..10_000u16 {
            assert!(n.salida(&mut tcp(CLIENTE, i, WEB, 443, 2), PC, 0));
        }
        assert!(!n.salida(&mut tcp(CLIENTE, 20_000, WEB, 443, 2), PC, 1));
        assert!(n.salida(&mut tcp(CLIENTE, 7, WEB, 443, 4), PC, 1)); // RST: caduca en 30 s
        assert!(n.salida(&mut tcp(CLIENTE, 20_000, WEB, 443, 2), PC, 31 * SEGUNDO));
        n.limpiar(1000 * SEGUNDO);
        assert!(n.entradas.is_empty() && n.puertos.is_empty());
    }

    #[test]
    fn descarta_fragmentos_y_otros_protocolos() {
        let mut n = Nat::default();
        let mut p = tcp(CLIENTE, 1, WEB, 2, 2);
        p[7] = 1;
        assert!(!n.salida(&mut p, PC, 0));
        p[7] = 0;
        p[9] = 1;
        assert!(!n.salida(&mut p, PC, 0));
        assert!(!n.salida(&mut p[..19], PC, 0));
    }

    #[test]
    fn separa_paquetes_enormes() {
        let mut p = tcp(WEB, 443, CLIENTE, 5, 0b11001);
        p[32] = 5 << 4;
        p[24..28].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(separar(&p).is_none());
        p.extend((0..3000u32).map(|i| i as u8));
        let trozos = separar(&p).unwrap();
        assert_eq!(trozos.iter().map(Vec::len).collect::<Vec<_>>(), [1500, 1500, 120]);
        assert_eq!(trozos.iter().flat_map(|q| q[40..].to_vec()).collect::<Vec<_>>(), p[40..]);
        assert_eq!(trozos[1][24..28], 1459u32.to_be_bytes());
        assert_eq!(trozos.iter().map(|q| q[33]).collect::<Vec<_>>(), [16, 16, 0b11001]);
        assert_eq!(trozos[2][2..4], 120u16.to_be_bytes());
    }
}
