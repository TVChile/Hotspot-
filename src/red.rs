//! Red hospedada de Windows (la misma de `netsh wlan start hostednetwork`) y consultas
//! sobre las interfaces del PC.

use crate::dhcp::PUERTA;
use std::ffi::c_void;
use windows::{
    core::{Error, Result, GUID, HRESULT},
    Win32::{
        Foundation::{E_FAIL, HANDLE},
        NetworkManagement::{
            IpHelper::*,
            Ndis::{IfOperStatusUp, NET_LUID_LH},
            WiFi::*,
        },
        Networking::WinSock::{IpDadStatePreferred, AF_INET},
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

/// Direcciones IPv4 de todas las interfaces, tambien las desconectadas.
fn direcciones() -> Vec<(u32, [u8; 4])> {
    let mut tabla = std::ptr::null_mut();
    unsafe {
        if GetUnicastIpAddressTable(AF_INET, &mut tabla).0 != 0 {
            return Vec::new();
        }
        let filas = std::slice::from_raw_parts((*tabla).Table.as_ptr(), (*tabla).NumEntries as usize);
        let lista = filas.iter().map(|f| (f.InterfaceIndex, f.Address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes())).collect();
        FreeMibTable(tabla.cast());
        lista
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

/// Nombre, estado y direcciones de cada interfaz, para el registro.
pub fn describir() -> String {
    let mut filas: Vec<String> = direcciones()
        .into_iter()
        .map(|(i, [a, b, c, d])| {
            let (nombre, conectada) = interfaz(i);
            format!("[{i}] {nombre}: {a}.{b}.{c}.{d}{}", if conectada { "" } else { " (desconectada)" })
        })
        .collect();
    filas.sort();
    filas.join("; ")
}

fn interfaz(indice: u32) -> (String, bool) {
    let mut fila = MIB_IF_ROW2 { InterfaceIndex: indice, ..Default::default() };
    if unsafe { GetIfEntry2(&mut fila) }.0 != 0 {
        return ("?".into(), false);
    }
    let fin = fila.Alias.iter().position(|&c| c == 0).unwrap_or(fila.Alias.len());
    (String::from_utf16_lossy(&fila.Alias[..fin]), fila.OperStatus == IfOperStatusUp)
}

fn puerta_en(indice: u32) -> MIB_UNICASTIPADDRESS_ROW {
    let mut fila = MIB_UNICASTIPADDRESS_ROW::default();
    unsafe { InitializeUnicastIpAddressEntry(&mut fila) };
    fila.InterfaceIndex = indice;
    fila.Address.Ipv4.sin_family = AF_INET;
    fila.Address.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(PUERTA);
    fila.OnLinkPrefixLength = 24;
    fila.DadState = IpDadStatePreferred;
    fila
}

/// Pone 192.168.137.1 en la interfaz de los clientes y hace que Windows acepte sus paquetes.
/// Se puede repetir: si ya esta todo bien no cambia nada.
pub fn preparar(indice: u32) -> Result<()> {
    let paso = |que: &str, codigo: u32| {
        comprobar(codigo).map_err(|e| Error::new(e.code(), format!("{que}: {} | {}", e.message(), describir())))
    };
    unsafe {
        let mut ajustes = MIB_IPINTERFACE_ROW { Family: AF_INET, InterfaceIndex: indice, ..Default::default() };
        paso("el adaptador Wi-Fi virtual no tiene IPv4", GetIpInterfaceEntry(&mut ajustes).0)?;
        if ajustes.ForwardingEnabled == 0 {
            ajustes.ForwardingEnabled = 1;
            ajustes.DadTransmits = 0; // la direccion vale al momento, sin buscar duplicados
            ajustes.SitePrefixLength = 0; // Windows lo exige en IPv4
            paso("no se pudo activar el reenvio", SetIpInterfaceEntry(&mut ajustes).0)?;
        }

        for (otra, ip) in direcciones() {
            if ip != PUERTA {
                continue;
            }
            if otra == indice {
                return Ok(());
            }
            // Resto de una zona Wi-Fi anterior: solo se quita si esa interfaz no esta en uso.
            let (nombre, conectada) = interfaz(otra);
            if conectada {
                return Err(Error::new(E_FAIL, format!("\"{nombre}\" ya usa la direccion 192.168.137.1; apaga la zona con cobertura inalambrica o la conexion compartida | {}", describir())));
            }
            let _ = DeleteUnicastIpAddressEntry(&puerta_en(otra));
        }
        paso("no se pudo poner la direccion 192.168.137.1", CreateUnicastIpAddressEntry(&puerta_en(indice)).0)
    }
}
