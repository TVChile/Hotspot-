//! Red hospedada de Windows (la misma de `netsh wlan start hostednetwork`) y
//! Conexion compartida a Internet para darle salida.

use std::ffi::c_void;
use windows::{
    core::{Error, Interface, Result, GUID, HRESULT},
    Win32::{
        Foundation::{E_FAIL, HANDLE},
        NetworkManagement::{
            IpHelper::{ConvertInterfaceIndexToLuid, ConvertInterfaceLuidToGuid, GetBestInterface},
            Ndis::NET_LUID_LH,
            WiFi::*,
            WindowsFirewall::*,
        },
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
            Ole::IEnumVARIANT,
            Variant::VARIANT,
        },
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

/// Adaptador por el que el PC sale a Internet, o None si no hay salida.
pub fn salida_a_internet() -> Option<GUID> {
    let (mut indice, mut luid, mut guid) = (0, NET_LUID_LH::default(), GUID::zeroed());
    unsafe {
        if GetBestInterface(u32::from_ne_bytes([8, 8, 8, 8]), &mut indice) != 0 {
            return None;
        }
        comprobar(ConvertInterfaceIndexToLuid(indice, &mut luid).0).ok()?;
        comprobar(ConvertInterfaceLuidToGuid(&luid, &mut guid).0).ok()?;
    }
    Some(guid)
}

fn conexiones() -> Result<Vec<(GUID, INetSharingConfiguration)>> {
    let mut lista = Vec::new();
    unsafe {
        let gestor: INetSharingManager = CoCreateInstance(&NetSharingManager, None, CLSCTX_ALL)?;
        let todas: IEnumVARIANT = gestor.EnumEveryConnection()?._NewEnum()?.cast()?;
        loop {
            let mut v = [VARIANT::default()];
            let mut n = 0;
            if todas.Next(&mut v, &mut n).is_err() || n == 0 {
                return Ok(lista);
            }
            let desconocido = windows::core::IUnknown::try_from(&v[0])?;
            let conexion: INetConnection = desconocido.cast()?;
            let Ok(p) = conexion.GetProperties() else { continue };
            let guid = (*p).guidId;
            CoTaskMemFree(Some((*p).pszwName.0 as *const c_void));
            CoTaskMemFree(Some((*p).pszwDeviceName.0 as *const c_void));
            CoTaskMemFree(Some(p as *const c_void));
            lista.push((guid, gestor.get_INetSharingConfigurationForINetConnection(&conexion)?));
        }
    }
}

pub fn dejar_de_compartir() -> Result<()> {
    for (_, c) in conexiones()? {
        unsafe {
            if c.SharingEnabled()?.as_bool() {
                c.DisableSharing()?;
            }
        }
    }
    Ok(())
}

/// Da salida a Internet a la red. Se rehace siempre desde cero porque Windows deja
/// la conexion compartida a medias tras un reinicio.
pub fn compartir(internet: GUID, estado: &Estado) -> Result<()> {
    dejar_de_compartir()?;
    let todas = conexiones()?;
    let buscar = |g: GUID, que: &str| {
        todas
            .iter()
            .find(|(guid, _)| *guid == g)
            .map(|(_, c)| c)
            .ok_or_else(|| Error::new(E_FAIL, format!("no aparece el adaptador {que}")))
    };
    unsafe {
        buscar(internet, "de Internet")?.EnableSharing(ICSSHARINGTYPE_PUBLIC)?;
        buscar(estado.adaptador, "de la red hospedada")?.EnableSharing(ICSSHARINGTYPE_PRIVATE)
    }
}
