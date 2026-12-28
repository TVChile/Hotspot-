//! Pasa el trafico reenviado de los clientes por el limitador usando WinDivert.

use crate::limitador::{Decision, Limitador};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    ffi::c_void,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{s, Error, Result, HSTRING, PCSTR},
    Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW},
};

const CAPA_REENVIO: i32 = 1;
const PAQUETE_MAX: usize = 40 + 0xFFFF;
const FILTRO: PCSTR = s!("ip and ((ip.SrcAddr >= 192.168.137.0 and ip.SrcAddr <= 192.168.137.255) or (ip.DstAddr >= 192.168.137.0 and ip.DstAddr <= 192.168.137.255))");

/// WINDIVERT_ADDRESS: 80 bytes que se devuelven tal cual al reinyectar.
#[repr(C, align(8))]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Direccion([u64; 10]);

type FnOpen = unsafe extern "C" fn(PCSTR, i32, i16, u64) -> isize;
type FnRecv = unsafe extern "C" fn(isize, *mut c_void, u32, *mut u32, *mut Direccion) -> i32;
type FnSend = unsafe extern "C" fn(isize, *const c_void, u32, *mut u32, *const Direccion) -> i32;

/// (instante de salida, orden de llegada, paquete, direccion)
type Pendiente = (u64, u64, Box<[u8]>, Direccion);

struct Interno {
    manija: isize,
    enviar: FnSend,
    limitador: Mutex<Limitador>,
    cola: Mutex<BinaryHeap<Reverse<Pendiente>>>,
    aviso: Condvar,
    inicio: Instant,
    vivo: AtomicBool,
}

impl Interno {
    fn ahora(&self) -> u64 {
        self.inicio.elapsed().as_micros() as u64
    }

    fn soltar(&self, paquete: &[u8], dir: &Direccion) {
        // Un fallo aqui equivale a un paquete perdido; TCP lo repite.
        unsafe { (self.enviar)(self.manija, paquete.as_ptr().cast(), paquete.len() as u32, std::ptr::null_mut(), dir) };
    }

    fn recibir(&self, recv: FnRecv) {
        let mut buf = vec![0u8; PAQUETE_MAX];
        let mut dir = Direccion([0; 10]);
        let mut orden = 0u64;
        loop {
            let mut n = 0u32;
            let ok = unsafe { recv(self.manija, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, &mut dir) };
            if ok == 0 {
                self.vivo.store(false, Ordering::Relaxed);
                return;
            }
            let paquete = &buf[..n as usize];
            let ahora = self.ahora();
            let decision = self.limitador.lock().unwrap().decidir(ahora, paquete);
            match decision {
                Decision::Descartar => {}
                Decision::Ajeno => self.soltar(paquete, &dir),
                Decision::Enviar(salida) => {
                    let mut cola = self.cola.lock().unwrap();
                    if salida <= ahora && cola.is_empty() {
                        self.soltar(paquete, &dir);
                    } else {
                        orden += 1;
                        cola.push(Reverse((salida, orden, paquete.into(), dir)));
                        self.aviso.notify_one();
                    }
                }
            }
        }
    }

    fn despachar(&self) {
        let mut cola = self.cola.lock().unwrap();
        loop {
            let ahora = self.ahora();
            let espera = match cola.peek() {
                None => None,
                Some(Reverse(p)) if p.0 > ahora => Some(p.0 - ahora),
                Some(_) => {
                    let Reverse(p) = cola.pop().unwrap();
                    self.soltar(&p.2, &p.3);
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

/// Filtro en marcha. Vive hasta que termina el proceso.
pub struct Filtro(Arc<Interno>);

impl Filtro {
    pub fn abrir(carpeta: &Path, limitador: Limitador) -> Result<Filtro> {
        let (manija, recv, enviar) = unsafe {
            let dll = LoadLibraryW(&HSTRING::from(carpeta.join("WinDivert.dll").as_os_str()))?;
            let abrir: FnOpen = std::mem::transmute(GetProcAddress(dll, s!("WinDivertOpen")).ok_or_else(Error::from_thread)?);
            let recv: FnRecv = std::mem::transmute(GetProcAddress(dll, s!("WinDivertRecv")).ok_or_else(Error::from_thread)?);
            let enviar: FnSend = std::mem::transmute(GetProcAddress(dll, s!("WinDivertSend")).ok_or_else(Error::from_thread)?);
            (abrir(FILTRO, CAPA_REENVIO, 0, 0), recv, enviar)
        };
        if manija == -1 {
            return Err(Error::from_thread());
        }
        let interno = Arc::new(Interno {
            manija,
            enviar,
            limitador: Mutex::new(limitador),
            cola: Mutex::new(BinaryHeap::new()),
            aviso: Condvar::new(),
            inicio: Instant::now(),
            vivo: AtomicBool::new(true),
        });
        let (a, b) = (interno.clone(), interno.clone());
        std::thread::spawn(move || a.recibir(recv));
        std::thread::spawn(move || b.despachar());
        Ok(Filtro(interno))
    }

    pub fn vivo(&self) -> bool {
        self.0.vivo.load(Ordering::Relaxed)
    }

    pub fn con<T>(&self, f: impl FnOnce(&mut Limitador) -> T) -> T {
        f(&mut self.0.limitador.lock().unwrap())
    }
}
