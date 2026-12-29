//! El "router": recoge con WinDivert los paquetes de los clientes, los limita, los
//! traduce y los entrega. Windows no reenvia nada por su cuenta, asi que si este
//! proceso no corre los clientes no tienen Internet.

use crate::{
    dhcp::Dhcp,
    limitador::{Decision, Limitador, RED},
    nat::{separar, Nat, PUERTO_MAX, PUERTO_MIN},
};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    ffi::{c_void, CString},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{s, Error, Result, HSTRING, PCSTR},
    Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW},
};

const CAPA_RED: i32 = 0;
const CAPA_REENVIO: i32 = 1;
const PAQUETE_MAX: usize = 40 + 0xFFFF;
const SALIENTE: u32 = 1 << 17;

/// WINDIVERT_ADDRESS (80 bytes).
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Direccion {
    hora: i64,
    /// capa:8, evento:8, observado:1, saliente:1, bucle:1, impostor:1, ipv6:1, sumas:3
    datos: u32,
    reservado: u32,
    interfaz: u32,
    subinterfaz: u32,
    resto: [u8; 56],
}

type FnOpen = unsafe extern "C" fn(PCSTR, i32, i16, u64) -> isize;
type FnRecv = unsafe extern "C" fn(isize, *mut c_void, u32, *mut u32, *mut Direccion) -> i32;
type FnSend = unsafe extern "C" fn(isize, *const c_void, u32, *mut u32, *const Direccion) -> i32;
type FnSumas = unsafe extern "C" fn(*mut c_void, u32, *mut Direccion, u64) -> i32;

/// (instante de salida, orden de llegada, interfaz de salida, paquete)
type Pendiente = (u64, u64, u32, Box<[u8]>);

struct Tablas {
    limitador: Limitador,
    nat: Nat,
    dhcp: Dhcp,
    /// Interfaz y direccion del PC hacia Internet.
    internet: Option<(u32, [u8; 4])>,
    ultima_limpieza: u64,
}

#[derive(Default)]
struct Cola {
    pendientes: BinaryHeap<Reverse<Pendiente>>,
    orden: u64,
}

struct Interno {
    manija: isize,
    recv: FnRecv,
    send: FnSend,
    sumas: FnSumas,
    clientes: u32,
    tablas: Mutex<Tablas>,
    cola: Mutex<Cola>,
    aviso: Condvar,
    inicio: Instant,
    /// Paquetes agrupados que hubo que separar, descartados por velocidad y fallos al enviar.
    cuentas: [AtomicU64; 3],
}

impl Interno {
    fn ahora(&self) -> u64 {
        self.inicio.elapsed().as_micros() as u64
    }

    /// Emite un paquete nuestro por la interfaz indicada.
    fn emitir(&self, paquete: &mut [u8], interfaz: u32) {
        let mut dir = Direccion { hora: 0, datos: SALIENTE, reservado: 0, interfaz, subinterfaz: 0, resto: [0; 56] };
        unsafe {
            (self.sumas)(paquete.as_mut_ptr().cast(), paquete.len() as u32, &mut dir, 0);
            // Un fallo aqui equivale a un paquete perdido; TCP lo repite.
            if (self.send)(self.manija, paquete.as_ptr().cast(), paquete.len() as u32, std::ptr::null_mut(), &dir) == 0 {
                self.cuentas[2].fetch_add(1, Relaxed);
            }
        }
    }

    fn programar(&self, paquete: &mut [u8], interfaz: u32, salida: u64, ahora: u64) {
        let mut cola = self.cola.lock().unwrap();
        if salida <= ahora && cola.pendientes.is_empty() {
            self.emitir(paquete, interfaz);
        } else {
            cola.orden += 1;
            let orden = cola.orden;
            cola.pendientes.push(Reverse((salida, orden, interfaz, (&*paquete).into())));
            self.aviso.notify_one();
        }
    }

    /// Paquete que llega desde un cliente.
    fn de_cliente(&self, p: &mut [u8]) {
        if p.len() < 28 || p[0] >> 4 != 4 {
            return;
        }
        let ahora = self.ahora();
        let mut t = self.tablas.lock().unwrap();
        let i = (p[0] & 15) as usize * 4;
        if p[9] == 17 && p.get(i + 2..i + 4) == Some(&[0, 67]) {
            let respuesta = t.dhcp.responder(p, ahora / 1_000_000);
            drop(t);
            if let Some(mut r) = respuesta {
                self.emitir(&mut r, self.clientes);
            }
            return;
        }
        // Todo lo dirigido a este PC se descarta: los clientes solo salen a Internet.
        if p[12..15] != RED || p[16..19] == RED || p[16] >= 224 {
            return;
        }
        let Some((interfaz, pc)) = t.internet else { return };
        let Decision::Enviar(salida) = t.limitador.decidir(ahora, p) else { return };
        if t.nat.salida(p, pc, ahora) {
            drop(t);
            self.programar(p, interfaz, salida, ahora);
        }
    }

    /// Paquete de Internet al rango de puertos del NAT. false = no era para un cliente.
    fn de_internet(&self, p: &mut [u8]) -> bool {
        let ahora = self.ahora();
        let mut t = self.tablas.lock().unwrap();
        if ahora.saturating_sub(t.ultima_limpieza) > 60_000_000 {
            t.ultima_limpieza = ahora;
            t.nat.limpiar(ahora);
        }
        if !t.nat.entrada(p, ahora) {
            return false;
        }
        let mut uno = |p: &mut [u8]| match t.limitador.decidir(ahora, p) {
            Decision::Enviar(salida) => self.programar(p, self.clientes, salida, ahora),
            _ => {
                self.cuentas[1].fetch_add(1, Relaxed);
            }
        };
        match separar(p) {
            Some(trozos) => {
                self.cuentas[0].fetch_add(1, Relaxed);
                trozos.into_iter().for_each(|mut q| uno(&mut q));
            }
            None => uno(p),
        }
        true
    }

    fn recibir(&self, manija: isize, reenvio: bool) {
        let mut buf = vec![0u8; PAQUETE_MAX];
        let mut dir: Direccion = unsafe { std::mem::zeroed() };
        loop {
            let mut n = 0u32;
            if unsafe { (self.recv)(manija, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, &mut dir) } == 0 {
                crate::registro::anotar(format!("El filtro de red se detuvo: {}", Error::from_thread()));
                std::process::exit(1); // la tarea programada lo vuelve a abrir
            }
            let p = &mut buf[..n as usize];
            if reenvio || dir.interfaz == self.clientes {
                self.de_cliente(p);
            } else if !self.de_internet(p) {
                // Era de otro programa del PC: se devuelve intacto.
                unsafe { (self.send)(manija, p.as_ptr().cast(), n, std::ptr::null_mut(), &dir) };
            }
        }
    }

    fn despachar(&self) {
        let mut cola = self.cola.lock().unwrap();
        loop {
            let ahora = self.ahora();
            let espera = match cola.pendientes.peek() {
                None => None,
                Some(Reverse(p)) if p.0 > ahora => Some(p.0 - ahora),
                Some(_) => {
                    let Reverse((_, _, interfaz, mut paquete)) = cola.pendientes.pop().unwrap();
                    self.emitir(&mut paquete, interfaz);
                    continue;
                }
            };
            cola = match espera {
                None => self.aviso.wait(cola).unwrap(),
                Some(us) => self.aviso.wait_timeout(cola, Duration::from_micros(us)).unwrap().0,
            };
        }
    }
}

/// Router en marcha. Vive hasta que termina el proceso.
pub struct Motor(Arc<Interno>);

impl Motor {
    /// `clientes`: indice de la interfaz donde estan los clientes.
    pub fn abrir(carpeta: &Path, limitador: Limitador, clientes: u32) -> Result<Motor> {
        let [a, b, c] = RED;
        let filtro_red = CString::new(format!(
            "inbound and (ifIdx == {clientes} or (ip and ((tcp.DstPort >= {PUERTO_MIN} and tcp.DstPort <= {PUERTO_MAX}) or (udp.DstPort >= {PUERTO_MIN} and udp.DstPort <= {PUERTO_MAX}))))"
        )).unwrap();
        let filtro_reenvio = CString::new(format!("ip.SrcAddr >= {a}.{b}.{c}.0 and ip.SrcAddr <= {a}.{b}.{c}.255")).unwrap();
        let (interno, reenvio) = unsafe {
            let dll = LoadLibraryW(&HSTRING::from(carpeta.join("WinDivert.dll").as_os_str()))?;
            let abrir: FnOpen = std::mem::transmute(GetProcAddress(dll, s!("WinDivertOpen")).ok_or_else(Error::from_thread)?);
            let recv: FnRecv = std::mem::transmute(GetProcAddress(dll, s!("WinDivertRecv")).ok_or_else(Error::from_thread)?);
            let send: FnSend = std::mem::transmute(GetProcAddress(dll, s!("WinDivertSend")).ok_or_else(Error::from_thread)?);
            let sumas: FnSumas = std::mem::transmute(GetProcAddress(dll, s!("WinDivertHelperCalcChecksums")).ok_or_else(Error::from_thread)?);
            let abrir = |filtro: &CString, capa| match abrir(PCSTR(filtro.as_ptr().cast()), capa, 0, 0) {
                -1 => Err(Error::from_thread()),
                h => Ok(h),
            };
            let reenvio = abrir(&filtro_reenvio, CAPA_REENVIO)?;
            let manija = abrir(&filtro_red, CAPA_RED)?;
            let interno = Interno {
                manija,
                recv,
                send,
                sumas,
                clientes,
                tablas: Mutex::new(Tablas { limitador, nat: Nat::default(), dhcp: Dhcp::new(), internet: None, ultima_limpieza: 0 }),
                cola: Mutex::default(),
                aviso: Condvar::new(),
                inicio: Instant::now(),
                cuentas: Default::default(),
            };
            (Arc::new(interno), reenvio)
        };
        let (x, y, z) = (interno.clone(), interno.clone(), interno.clone());
        std::thread::spawn(move || x.recibir(x.manija, false));
        std::thread::spawn(move || y.recibir(reenvio, true));
        std::thread::spawn(move || z.despachar());
        Ok(Motor(interno))
    }

    pub fn clientes(&self) -> u32 {
        self.0.clientes
    }

    /// (separados, descartados por velocidad, fallos al enviar)
    pub fn cuentas(&self) -> [u64; 3] {
        std::array::from_fn(|i| self.0.cuentas[i].load(Relaxed))
    }

    pub fn internet(&self, salida: Option<(u32, [u8; 4])>) {
        self.0.tablas.lock().unwrap().internet = salida;
    }

    pub fn limitador<T>(&self, f: impl FnOnce(&mut Limitador) -> T) -> T {
        f(&mut self.0.tablas.lock().unwrap().limitador)
    }
}
