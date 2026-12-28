//! Instalacion, desinstalacion y la ventana que aparece al abrir el .exe.

use crate::{config::PLANTILLA, limitador::RED, red, registro::carpeta};
use std::{
    fs, io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    thread::sleep,
    time::Duration,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT},
        System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
        UI::{
            Controls::*,
            WindowsAndMessaging::IDCANCEL,
        },
    },
};

const TAREA: &str = "ElPaso";
const REGLA: &str = "ElPaso - proteger este PC";
const SIN_VENTANA: u32 = 0x0800_0000;

static DLL: &[u8] = include_bytes!("../vendor/windivert/WinDivert.dll");
static SYS: &[u8] = include_bytes!("../vendor/windivert/WinDivert64.sys");
static LICENCIA: &[u8] = include_bytes!("../vendor/windivert/LICENSE");

fn sistema(programa: &str) -> Command {
    let raiz = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = Command::new(PathBuf::from(raiz).join("System32").join(programa));
    c.creation_flags(SIN_VENTANA);
    c
}

fn correr(c: &mut Command) -> io::Result<()> {
    let s = c.output()?;
    if s.status.success() {
        return Ok(());
    }
    let detalle = String::from_utf8_lossy(&s.stderr).trim().to_string();
    Err(io::Error::other(format!("{:?}: {detalle}", c.get_program())))
}

fn detener() {
    let _ = correr(sistema("schtasks.exe").args(["/End", "/TN", TAREA]));
    let _ = correr(sistema("sc.exe").args(["stop", "WinDivert"]));
    sleep(Duration::from_secs(1));
}

/// Escribe reintentando: tras detener el programa Windows tarda en soltar los archivos.
fn escribir(nombre: &str, datos: &[u8]) -> io::Result<()> {
    let ruta = carpeta().join(nombre);
    if fs::read(&ruta).is_ok_and(|a| a == datos) {
        return Ok(());
    }
    let mut r = fs::write(&ruta, datos);
    for _ in 0..10 {
        if r.is_ok() {
            break;
        }
        sleep(Duration::from_millis(500));
        r = fs::write(&ruta, datos);
    }
    r
}

fn xml(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn tarea() -> String {
    let var = |v: &str| std::env::var(v).unwrap_or_default();
    let usuario = xml(&format!(r"{}\{}", var("USERDOMAIN"), var("USERNAME")));
    let exe = xml(&carpeta().join("ElPaso.exe").to_string_lossy());
    // Arranca al iniciar sesion y se revisa cada minuto por si se hubiera cerrado.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><Repetition><Interval>PT1M</Interval></Repetition><Enabled>true</Enabled><UserId>{usuario}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{usuario}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--servicio</Arguments></Exec></Actions>
</Task>"#
    )
}

fn borrar_reglas() {
    let _ = correr(sistema("netsh.exe").args(["advfirewall", "firewall", "delete", "rule", &format!("name={REGLA}")]));
}

pub fn instalar() -> io::Result<()> {
    detener();
    fs::create_dir_all(carpeta())?;
    escribir("ElPaso.exe", &fs::read(std::env::current_exe()?)?)?;
    escribir("WinDivert.dll", DLL)?;
    escribir("WinDivert64.sys", SYS)?;
    escribir("WinDivert-LICENSE.txt", LICENCIA)?;
    let config = carpeta().join("config.ini");
    if !config.exists() {
        fs::write(&config, PLANTILLA.replace('\n', "\r\n"))?;
    }

    // Los clientes no pueden entrar a este PC: solo DNS y DHCP, que necesitan para navegar.
    borrar_reglas();
    let clientes = format!("remoteip={}.{}.{}.0/24", RED[0], RED[1], RED[2]);
    for (protocolo, puertos) in [("TCP", "0-52,54-65535"), ("UDP", "0-52,54-66,68-65535")] {
        correr(sistema("netsh.exe").args([
            "advfirewall", "firewall", "add", "rule",
            &format!("name={REGLA}"), "dir=in", "action=block",
            &format!("protocol={protocolo}"), &format!("localport={puertos}"), &clientes,
        ]))?;
    }

    let archivo = carpeta().join("tarea.xml");
    let utf16: Vec<u8> = "\u{feff}".encode_utf16().chain(tarea().encode_utf16()).flat_map(u16::to_le_bytes).collect();
    fs::write(&archivo, utf16)?;
    let r = correr(sistema("schtasks.exe").args(["/Create", "/F", "/TN", TAREA, "/XML"]).arg(&archivo));
    let _ = fs::remove_file(&archivo);
    r?;
    correr(sistema("schtasks.exe").args(["/Run", "/TN", TAREA]))
}

pub fn desinstalar() -> io::Result<()> {
    // Se quita la tarea antes que nada para que no lo vuelva a arrancar.
    detener();
    correr(sistema("schtasks.exe").args(["/Delete", "/F", "/TN", TAREA]))?;
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if let Ok(r) = red::Red::abrir() {
        r.apagar();
    }
    let _ = red::dejar_de_compartir();
    borrar_reglas();
    for f in ["ElPaso.exe", "WinDivert.dll", "WinDivert64.sys", "WinDivert-LICENSE.txt", "config.ini", "registro.txt", "registro-anterior.txt", ""] {
        let ruta = carpeta().join(f);
        let r = if f.is_empty() { fs::remove_dir(&ruta) } else { fs::remove_file(&ruta) };
        if r.is_err() && ruta.exists() {
            // En uso (por ejemplo este mismo .exe): Windows lo borra al reiniciar.
            let _ = unsafe { MoveFileExW(&HSTRING::from(ruta.as_os_str()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
        }
    }
    Ok(())
}

fn preguntar(titulo: &str, texto: &str, botones: &[&str]) -> usize {
    let (titulo, texto) = (HSTRING::from(titulo), HSTRING::from(texto));
    let textos: Vec<HSTRING> = botones.iter().map(|b| HSTRING::from(*b)).collect();
    let botones: Vec<TASKDIALOG_BUTTON> = textos
        .iter()
        .enumerate()
        .map(|(i, t)| TASKDIALOG_BUTTON { nButtonID: 100 + i as i32, pszButtonText: PCWSTR(t.as_ptr()) })
        .collect();
    let c = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_USE_COMMAND_LINKS | TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TDCBF_CLOSE_BUTTON,
        pszWindowTitle: w!("El Paso"),
        pszMainInstruction: PCWSTR(titulo.as_ptr()),
        pszContent: PCWSTR(texto.as_ptr()),
        cButtons: botones.len() as u32,
        pButtons: if botones.is_empty() { std::ptr::null() } else { botones.as_ptr() },
        ..Default::default()
    };
    let mut elegido = IDCANCEL.0;
    let _ = unsafe { TaskDialogIndirect(&c, Some(&mut elegido), None, None) };
    if elegido >= 100 { (elegido - 100) as usize } else { usize::MAX }
}

fn abrir(archivo: &str) {
    let _ = sistema("notepad.exe").arg(carpeta().join(archivo)).spawn();
}

fn informar(r: io::Result<()>, bien: &str) {
    match r {
        Ok(()) => preguntar("Listo", bien, &[]),
        Err(e) => preguntar("Algo no funcion\u{f3}", &e.to_string(), &[]),
    };
}

const INSTALADO: &str = "En menos de un minuto aparecer\u{e1} la red Wi-Fi para clientes. Se encender\u{e1} sola cada vez que inicies sesi\u{f3}n.\n\nPara cambiar ajustes, ver el registro o desinstalar, vuelve a abrir este programa.";

pub fn ventana() {
    if !carpeta().join("ElPaso.exe").exists() {
        if preguntar("Instalar El Paso", "Red Wi-Fi para que los clientes hagan transferencias, con velocidad limitada.", &["Instalar"]) == 0 {
            informar(instalar(), INSTALADO);
        }
        return;
    }
    match preguntar(
        "El Paso est\u{e1} instalado",
        "\u{bf}Qu\u{e9} quieres hacer?",
        &["Cambiar ajustes", "Ver registro", "Reinstalar o actualizar", "Desinstalar"],
    ) {
        0 => abrir("config.ini"),
        1 => abrir("registro.txt"),
        2 => informar(instalar(), INSTALADO),
        3 => informar(desinstalar(), "El Paso se desinstal\u{f3}."),
        _ => {}
    }
}
