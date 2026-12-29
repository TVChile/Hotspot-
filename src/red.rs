//! Red hospedada de Windows (la misma de `netsh wlan start hostednetwork`) y consultas
//! sobre las interfaces del PC.

use crate::dhcp::PUERTA;
use std::ffi::c_void;
use windows::{
    core::{Error, Result, GUID, HRESULT},
    Win32::{
        Foundation::{E_FAIL, HANDLE},
        NetworkManagement::{IpHelper::*, Ndis::NET_LUID_LH, WiFi::*},
    },
};

fn comprobar(codigo: u32) -> Result<()> {
    match codigo {
        0 => Ok(()),
        c => Err(HRESULT::from_components(1, 7, c).into()),
    }
}

/// Red encendida "en uso" por este proceso: si el programa se cierra, Windows la apaga
/// y nunca queda abierta sin limites.
pub struct Red(HANDLE);

pub struct Estado {
    pub activa: bool,
    pub conectados: u32,
    adaptador: GUID,
}

impl Estado {
    /// Indice de la interfaz virtual donde estan los clientes.
    pub fn interfaz(&self) -> Result<u32> {
        let (mut luid, mut indice) = (NET_LUID_LH::default(), 0);
        unsafe {
            comprobar(ConvertInterfaceGuidToLuid(&self.adaptador, &mut luid).0)?;
            comprobar(ConvertInterfaceLuidToIndex(&luid, &mut indice).0)?;
        }
        Ok(indice)
    }
}

impl Red {
    pub fn abrir() -> Result<Red> {
        let (mut version, mut h) = (0, HANDLE::default());
        comprobar(unsafe { WlanOpenHandle(2, None, &mut version, &mut h) })?;
        Ok(Red(h))
    }

    pub fn encender(&self, nombre: &str, clave: &str) -> Result<()> {
        let mut ajustes = WLAN_HOSTED_NETWORK_CONNECTION_SETTINGS::default();
        ajustes.hostedNetworkSSID.uSSIDLength = nombre.len() as u32;
        ajustes.hostedNetworkSSID.ucSSID[..nombre.len()].copy_from_slice(nombre.as_bytes());
        ajustes.dwMaxNumberOfPeers = 100;
        let permitir = windows::core::BOOL(1);
        let clave: Vec<u8> = clave.bytes().chain([0]).collect();
        unsafe {
            // Si quedo encendida a mano con netsh, se retoma con nuestros ajustes.
            WlanHostedNetworkForceStop(self.0, None, None);
            comprobar(WlanHostedNetworkSetProperty(
                self.0,
                wlan_hosted_network_opcode_enable,
                size_of_val(&permitir) as u32,
                (&raw const permitir).cast::<c_void>(),
                None,
                None,
            ))?;
            comprobar(WlanHostedNetworkSetProperty(
                self.0,
                wlan_hosted_network_opcode_connection_settings,
                size_of_val(&ajustes) as u32,
                (&raw const ajustes).cast::<c_void>(),
                None,
                None,
            ))?;
            comprobar(WlanHostedNetworkSetSecondaryKey(self.0, &clave, true, true, None, None))?;
            comprobar(WlanHostedNetworkStartUsing(self.0, None, None))
        }
    }

    pub fn apagar(&self) {
        unsafe {
            WlanHostedNetworkStopUsing(self.0, None, None);
            WlanHostedNetworkForceStop(self.0, None, None);
        }
    }

    pub fn estado(&self) -> Result<Estado> {
        let mut p = std::ptr::null_mut();
        unsafe {
            comprobar(WlanHostedNetworkQueryStatus(self.0, &mut p, None))?;
            let s = &*p;
            let e = Estado {
                activa: s.HostedNetworkState == wlan_hosted_network_active,
                conectados: s.dwNumberOfPeers,
                adaptador: s.IPDeviceID,
            };
            WlanFreeMemory(p.cast());
            Ok(e)
        }
    }
}

fn direcciones() -> Vec<(u32, [u8; 4])> {
    let mut tam = 0;
    unsafe {
        GetIpAddrTable(None, &mut tam, false);
        let mut buf = vec![0u32; tam as usize / 4 + 64];
        tam = buf.len() as u32 * 4;
        let tabla = buf.as_mut_ptr().cast::<MIB_IPADDRTABLE>();
        if GetIpAddrTable(Some(tabla), &mut tam, false) != 0 {
            return Vec::new();
        }
        let filas = std::slice::from_raw_parts((&raw const (*tabla).table).cast::<MIB_IPADDRROW_XP>(), (*tabla).dwNumEntries as usize);
        filas.iter().map(|f| (f.dwIndex, f.dwAddr.to_ne_bytes())).collect()
    }
}

/// Interfaz y direccion con que el PC sale a Internet, o None si no hay salida.
pub fn salida_a_internet() -> Option<(u32, [u8; 4])> {
    let mut indice = 0;
    if unsafe { GetBestInterface(u32::from_ne_bytes([8, 8, 8, 8]), &mut indice) } != 0 {
        return None;
    }
    direcciones().into_iter().find(|(i, ip)| *i == indice && *ip != [0; 4])
}

/// Pone 192.168.137.1 en la interfaz de los clientes y hace que Windows acepte sus paquetes.
pub fn preparar(interfaz: u32) -> Result<()> {
    let lista = || direcciones().contains(&(interfaz, PUERTA));
    let [a, b, c, d] = PUERTA;
    if !lista() {
        netsh(&format!("interface ipv4 set address name={interfaz} source=static address={a}.{b}.{c}.{d} mask=255.255.255.0 store=active"));
    }
    netsh(&format!("interface ipv4 set interface {interfaz} forwarding=enabled store=active"));
    for _ in 0..20 {
        if lista() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err(Error::new(E_FAIL, "el adaptador de la red no tomo su direccion"))
}

fn netsh(argumentos: &str) {
    let _ = crate::instalador::sistema("netsh.exe").args(argumentos.split(' ')).output();
}
