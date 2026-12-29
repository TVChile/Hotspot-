# El Paso

Red Wi-Fi para que los clientes hagan transferencias sin abusar del Internet del negocio.
Funciona en Windows 10 con una tarjeta Wi-Fi que admita "Red hospedada"
(`netsh wlan show drivers`) y el PC conectado a Internet, mejor por cable.

- **Instalar:** abre `ElPaso.exe` y pulsa *Instalar*. Arranca solo al iniciar sesión.
- **Ajustes, registro o desinstalar:** vuelve a abrir `ElPaso.exe`.

Valores de fábrica: red `El Paso clave 12345678`, 1 Mbps por dispositivo, 4 Mbps entre
todos, 100 MB por dispositivo (después, 128 kbps) y expulsión de todos cada 4 horas.
Windows no permite emitir una red sin clave, por eso va a la vista en el nombre.

## Cómo está hecho

El programa enciende la red hospedada de Windows y hace él mismo de router (DHCP y NAT)
con [WinDivert](https://github.com/basil00/WinDivert). No usa la Conexión compartida a
Internet porque WinDivert no ve ese tráfico y no se podría limitar. Los clientes no
pueden entrar al PC ni a la red interna, y sin el programa en marcha no tienen Internet.

Compilar: `cargo build --release --target x86_64-pc-windows-gnu`.
WinDivert se distribuye bajo LGPLv3 o GPLv2 (`vendor/windivert/LICENSE`).
