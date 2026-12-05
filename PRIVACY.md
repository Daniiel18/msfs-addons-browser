# SimFleet Privacy Policy

*Last updated: 5 December 2026* · [Versión en español](#política-de-privacidad-de-simfleet)

SimFleet is a Windows desktop companion for Microsoft Flight Simulator 2020
and 2024, developed independently by Daniel Espinal. This policy explains
what SimFleet stores, what it sends and why.

## Stored on your PC

SimFleet works locally. Your logbook, flight tracks, landing videos,
maintenance, economy, settings and catalogue cache live in SimFleet's data
folder on your PC (a `data` folder next to the program, or
`%LOCALAPPDATA%\SimFleet\data`). Your sign-in session is kept encrypted with
Windows' DPAPI.

## Signing in with Google

SimFleet asks you to sign in with your Google account. It requests:

- **Your name, e-mail address and profile picture** (`openid`, `email`,
  `profile`), to identify your licence and show your pilot name.
- **Its own private folder in your Google Drive** (`drive.appdata`), to keep
  your SimFleet data in sync between your PCs. SimFleet can only see the file
  it creates there; it cannot see, open or change any other file in your
  Drive. You can delete that data at any time from Drive (Settings › Manage
  apps) or disconnect it in SimFleet.

SimFleet's use and transfer of information received from Google APIs adheres
to the [Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy),
including the Limited Use requirements. Google data is used only to provide
these features. It is never sold, used for advertising or shared with anyone
else.

## Sent to SimFleet's server

SimFleet uses a server (hosted on Supabase) for licences and support. It
stores:

- **Licence:** your Google name and e-mail, a salted identifier of each PC
  (derived from Windows' installation id, never the id itself), the PC's
  network name, and the app version, time and IP address of each activation
  and check.
- **Fleet summary:** app version, simulator, flight totals, a summary of each
  finished flight (route, aircraft, registration, times, distance, landing
  rate, score, passengers, fuel) and the list of installed add-ons.
- **Live status, while SimFleet is open:** which screen is open and, during a
  flight, the aircraft's position, altitude, speed, phase, squawk, route and
  a simplified track.
- **Errors:** short error messages the app records, so problems can be fixed.
- **Problem reports, only when you send one:** its text, app context, logs
  (optional) and images. The title, description and versions also become a
  public GitHub issue. User names, folders, e-mail addresses, keys and tokens
  are removed from logs before sending.

Only the developer can read this data, through a private administration
website. It is used to run licences, give support and improve SimFleet.

**Friends.** If you add friends in SimFleet (each of you accepts the other
with a friend code), those friends, and only they, see your pilot name and
photo, whether you are online, your current flight while you fly (route,
aircraft, registration, position, altitude, speed, phase and track) and a
summary of your latest finished flight (route, aircraft, date, duration,
distance, landing rate and grade), plus your Crew VS duels. Removing a
friend stops it at once.

## Other services

At your request SimFleet talks to other services: add-on catalogues and
download sites, SimBrief (with the user name you enter), OpenSky, METAR
sources, Discord (status on your own PC) and GitHub (updates). Each of these services has its own privacy policy.

## Keeping and deleting data

Data on your PC stays until you delete it or uninstall SimFleet. Server data
is kept while your licence is active. To have your server data deleted, or
for any question about this policy, open an issue at
<https://github.com/Daniiel18/SimFleet/issues> or contact the developer
through the support address shown on SimFleet's Google sign-in screen.

Changes to this policy are published in this file.

---

# Política de privacidad de SimFleet

*Última actualización: 5 de diciembre de 2026*

SimFleet es un acompañante de escritorio para Microsoft Flight Simulator
2020 y 2024, desarrollado de forma independiente por Daniel Espinal. Esta
política explica qué guarda SimFleet, qué envía y para qué.

## Lo que se guarda en tu PC

SimFleet funciona en local. Tu bitácora, trazas, vídeos de aterrizaje,
mantenimiento, economía, ajustes y caché del catálogo están en la carpeta de
datos de SimFleet en tu PC (una carpeta `data` junto al programa, o
`%LOCALAPPDATA%\SimFleet\data`). Tu sesión se guarda cifrada con DPAPI de
Windows.

## Inicio de sesión con Google

SimFleet te pide iniciar sesión con tu cuenta de Google y solicita:

- **Tu nombre, correo y foto de perfil** (`openid`, `email`, `profile`),
  para identificar tu licencia y mostrar tu nombre de piloto.
- **Su propia carpeta privada en tu Google Drive** (`drive.appdata`), para
  sincronizar tus datos de SimFleet entre tus PCs. SimFleet solo ve el
  archivo que crea ahí; no puede ver, abrir ni cambiar ningún otro archivo
  de tu Drive. Puedes borrar esos datos cuando quieras desde Drive
  (Configuración › Administrar aplicaciones) o desconectarlo en SimFleet.

El uso y la transferencia de información recibida de las API de Google se
ajustan a la [Política de datos de usuario de los servicios de API de
Google](https://developers.google.com/terms/api-services-user-data-policy),
incluidos los requisitos de uso limitado. Esos datos solo se usan para estas
funciones; nunca se venden, no se usan para publicidad ni se comparten con
nadie.

## Lo que se envía al servidor de SimFleet

SimFleet usa un servidor (alojado en Supabase) para licencias y soporte.
Guarda:

- **Licencia:** tu nombre y correo de Google, un identificador con sal de
  cada PC (derivado del id de instalación de Windows, nunca el id en sí), el
  nombre de red del PC y la versión, hora e IP de cada activación y
  comprobación.
- **Resumen de flota:** versión, simulador, totales de vuelo, un resumen de
  cada vuelo terminado (ruta, avión, matrícula, horas, distancia, tasa de
  aterrizaje, puntuación, pasajeros, combustible) y la lista de addons
  instalados.
- **Estado en vivo, mientras SimFleet está abierto:** qué pantalla tienes
  abierta y, durante un vuelo, posición, altitud, velocidad, fase, squawk,
  ruta y una traza simplificada.
- **Errores:** mensajes de error breves que registra la app, para poder
  corregirlos.
- **Reportes de problemas, solo cuando envías uno:** su texto, el contexto de
  la app, los registros (opcionales) y las imágenes. El título, la
  descripción y las versiones se publican además como issue de GitHub. De
  los registros se quitan nombres de usuario, carpetas, correos, claves y
  tokens antes de enviarlos.

Solo el desarrollador puede leer estos datos, desde una web de
administración privada. Se usan para gestionar licencias, dar soporte y
mejorar SimFleet.

**Amigos.** Si añades amigos en SimFleet (cada uno acepta al otro con un
código de amigo), esos amigos, y solo ellos, ven tu nombre de piloto y tu
foto, si estás conectado, tu vuelo actual mientras vuelas (ruta, avión,
matrícula, posición, altitud, velocidad, fase y traza) y un resumen de tu
último vuelo terminado (ruta, avión, fecha, duración, distancia, tasa de
aterrizaje y nota), además de tus duelos de Crew VS. Al quitar a un amigo
deja de verlo al instante.

## Otros servicios

Cuando lo pides, SimFleet se comunica con otros servicios: catálogos y sitios
de descarga de addons, SimBrief (con el usuario que indiques), OpenSky,
fuentes de METAR, Discord (estado en tu propio PC) y GitHub
(actualizaciones). Cada servicio tiene su propia política de privacidad.

## Conservación y borrado

Los datos de tu PC se quedan hasta que los borres o desinstales SimFleet. Los
datos del servidor se conservan mientras tu licencia esté activa. Para pedir
que se borren, o para cualquier duda sobre esta política, abre un issue en
<https://github.com/Daniiel18/SimFleet/issues> o escribe al correo de soporte
que aparece en la pantalla de inicio de sesión de Google de SimFleet.

Los cambios a esta política se publican en este archivo.
