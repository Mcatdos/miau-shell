# MiauShell (Prototipo en Rust + Liquid Glass)

Prototipo de escritorio/shell para Wayland (compatible con **KWin** y **Hyprland**) escrito en **Rust** con `gtk4` + `gtk4-layer-shell`, portando el motor de **Cristal Líquido** de **MiauLauncher 0.7.2** (`liquid_glass.agsl`, `LiquidGlass.kt`, `Glass.kt`, `LiquidPreview.kt` y `LiquidGlassActivity.kt`).

## Qué incluye
- **Barra de tareas flotante (`gtk4-layer-shell`)** con refracción real de Cristal Líquido sobre tu fondo de pantalla actual (detecta el wallpaper de KDE Plasma o Hyprland automáticamente).
- **Lanzador de aplicaciones** que lee tus `.desktop` instalados (`/usr/share/applications`, `~/.local/share/applications`, Flatpak) con búsqueda instantánea que ordena por parecido (nombre en español o inglés, siglas, tipo de app y palabras clave; perdona acentos y erratas), lanzamiento independiente (`setsid`) y fijado/desfijado en la barra con clic derecho. Cambia de tamaño arrastrando cualquier borde o esquina, y las flechas eligen una app sin salir del buscador.
- **Cajón de apps:** el buscador arriba, las categorías a la izquierda con cuántas apps tiene cada una, y las apps en partes con nombre: las que más usas y luego de la A a la Z. Al buscar, los resultados salen separados en aplicaciones, ajustes y archivos, y `Enter` abre el primero.
- **Sin cortes al cambiar de salida:** quitar un cable del mezclador, borrar un canal o desconectar unos audífonos no pausa lo que suena: sigue en la salida que quede. Para que los videos y la música se pausen al desconectar algo, como hace PipeWire de fábrica: Ajustes → Sonido.
- **Vistas y orden del cajón:** iconos muy grandes, grandes, medianos o pequeños, lista y detalles (con categoría, fecha y tamaño; un clic en la columna ordena, otro la voltea). `Ctrl` + rueda cambia de vista. Se ordena por nombre, fecha de modificación, tamaño en disco, las más usadas o categoría. El tamaño es el de verdad: el del paquete de pacman, la carpeta del Flatpak o del juego de Steam, o el del AppImage. Abre con la tecla `Win` sin perder ningún toque, por rápido que sea.
- **Mezclador** (panel de Sonido → Mezclador, o `panel 'mixer'`), como el MixLine de Logitech, sin programas aparte: un tablero donde arrastras cables de cada app a las salidas que quieras, y de los micrófonos y las apps a quien los escucha.
  - Cada app tiene debajo su menú de salidas, y cada cable su volumen; el grosor lo muestra. Se quita soltando su punta en el aire, y tocándolo sale su menú.
  - Cada app recuerda sus cables: vuelve a ellos al abrirse, y también cuando un dispositivo se conecta otra vez. Punteado: sigue a la salida que esté en uso.
  - "Nuevo canal" junta varias apps para mandarlas a donde quieras, y "Nuevo micrófono" junta micrófonos y apps en uno solo que ven Discord y las demás.
  - Se hace con módulos de PipeWire: sigue funcionando aunque cierres la shell, y sin nada sonando no gasta. Se guarda en `~/.config/miau-shell/mezclador.json`.
- **Qué se escucha al grabar** (Ajustes → Captura y grabación): todo, solo algunas apps, todo menos algunas, o lo de una salida; con uno o varios micrófonos, juntos o cada uno en su pista. También se puede grabar solo el audio (Herramientas → Grabar → Audio).
- **Ajustes:** una ventana con lo del equipo (red, Bluetooth, sonido, pantallas, energía, avisos, impresoras) y lo de la shell, con secciones y buscador (`Ctrl+F`), donde todo se aplica al momento.
  - *Apariencia:* temas con una vista de cada uno sobre tu fondo, modo claro u oscuro, colores (también tomados del fondo), opacidad y redondeo.
  - *Cristal:* una barra, un panel y una lupa que se arrastra, a la vista mientras cambias la forma y el material. Estilos propios, y cuál usa cada parte de la shell. Dos motores.
  - *Barra de tareas:* sus partes se arrastran entre la barra, la pestañita ▴ y ocultas; cada una con su tamaño y opciones.
  - *Avisos:* no molestar, silencio a ciertas horas y qué apps pueden interrumpir.
  - *Todo lo de KDE:* sus páginas, también en el buscador.
- **Lo que faltaba de Plasma:** buscar archivos en el cajón, los últimos archivos de cada app en su clic derecho, `Alt+Tab` con tu tema, menús de las apps en la barra, papelera en el escritorio, actividades (`Win+Q`), moverse por las ventanas con `Win+Ctrl+Re Pág/Av Pág`, y bloquear, suspender, hibernar o cambiar de usuario desde el cajón.
- **Administrador de tareas** (`Win+Esc`, `Ctrl+Mayús+Esc`, clic derecho en la barra o `miau-shell tareas`): Miaunitor, en lugar del Monitor del sistema de KDE. Es un proceso aparte: cerrado no gasta nada.
  - *Procesos:* las aplicaciones y los servicios con lo que gasta cada uno de procesador, memoria, gráficos, disco y red; se abren para ver sus procesos, y dice para qué sirve cada uno. Finalizar, forzar, pausar y cambiar su prioridad; avisa antes si es algo de lo que depende tu sesión.
  - *Rendimiento:* procesador, memoria, gráficos, discos, red, temperaturas y batería, con su último minuto.
  - *Detalles* y *Servicios:* todos los procesos, y los servicios de systemd con su registro.
  - Sigue tu tema y el modo claro u oscuro. Quien abra el de KDE abre este; se devuelve en Ajustes → Plasma y atajos.
- **Actualizaciones** (Ajustes → miau-shell): avisa de las versiones nuevas y las instala desde su repositorio con un clic, comprobando la descarga; la anterior queda al lado como `miau-shell.anterior`. También dice cuántos programas del sistema hay por actualizar.
- **Lo que antes ponía Plasma:** aviso en pantalla de volumen, brillo, panel táctil y perfil de energía; notificaciones con botones, respuesta escrita e imágenes; panel de memorias USB, tarjetas y discos externos (abrir y expulsar, también cifrados); calendario al pulsar el reloj.
- **Iconos en el escritorio** con los archivos de tu carpeta Escritorio, cada uno exactamente donde lo sueltes. Selecciona varios con un rectángulo y se mueven juntos, con la misma física que las ventanas de la shell: a otro lugar, a una carpeta o a Dolphin. Clic derecho en varios: meterlos en una carpeta nueva, mover, alinear, duplicar, comprimir… Usan la letra de Preferencias del sistema y el icono que le pongas a cada carpeta en Dolphin. Con `Ctrl` presionado mientras los arrastras salen unos puntitos que los acomodan; la rueda del ratón o `Alt` cambian el patrón (cuadrícula, compacta, ladrillos, círculos o fina) y el último queda como predeterminado. En Ajustes se puede pedir que salgan siempre.
- **Pestañita ▴** en la barra con la red, el sonido, Bluetooth, la batería, los avisos y las apps en segundo plano; muestra cuántos avisos hay sin leer. En Ajustes → secciones se puede volver a poner cada cosa en la barra.
- **Tareas y servicios:** progreso de copias y descargas con pausa y cancelar, contadores sobre los iconos de la barra, acciones propias de cada app con clic derecho, KDE Connect, VPN, luz nocturna y aviso de micrófono o cámara en uso.
- **Extras:** calculadora en el buscador del cajón (`16% de 350`, `√144`, `80 x 3`), clima de tu ciudad en el calendario o como widget (Open-Meteo; no se consulta nada hasta que eliges una), fondos que cambian solos, disposición de pantallas con vuelta automática si algo sale mal, escritorios virtuales y barra que se oculta o deja que la tapen.
- **Capturas propias** con `Win+Shift+S`: la pantalla se congela, arrastras y queda copiada y guardada en Imágenes → Capturas de pantalla. También ventana, pantalla, todo, texto y QR. El aviso tiene Copiar, Editar (en Fotos), Carpeta y Borrar, y se queda en el panel de notificaciones. El atajo se le quita a Spectacle una sola vez (conserva Impr Pant) y se puede devolver en Ajustes.
- **Fotos** (`miau-shell fotos [archivo o carpeta]`): visor, galería y editor propios, con el acomodo de Fotos de Windows 11 y los colores de tu tema. Es un proceso aparte: al cerrar la ventana no queda nada en memoria.
  - *Visor:* zoom con la rueda, minimapa, tira de imágenes, presentación, comparar hasta 6 a la vez, animaciones y videos, histograma y datos de la cámara, estrellas, etiquetas y comentarios (los mismos que ve Dolphin), copiar el texto de la imagen, imprimir, compartir con KDE Connect y poner como fondo. Girar un JPEG no pierde calidad.
  - *Rápido:* la imagen empieza a leerse antes de que haya ventana, con los decodificadores del sistema (libjpeg-turbo, libwebp, libheif, librsvg, `djxl`) si están; una foto grande se abre al tamaño de la pantalla y completa al acercarla. Las animaciones van a su velocidad exacta, se pueden pausar (`K`) y no gastan nada con la ventana minimizada.
  - *Conversor* (`Ctrl+Mayús+S`, el menú de Dolphin o `miau-shell fotos --convertir archivos`): muchos archivos a la vez a 24 formatos (JPEG, PNG, WebP, AVIF, HEIC, JPEG XL, GIF, MP4, WebM, TIFF, BMP, ICO, ICNS, PDF, JPEG 2000, PSD, TGA, DDS, EXR, HDR, QOI, PPM, PCX, XPM), con calidad, tamaño y cuadros por segundo; lo animado sigue animado. Los originales no se tocan. Usa `ffmpeg` para lo que se mueve e `imagemagick` para los formatos menos comunes.
  - *Galería:* por fecha, recientes, favoritas, etiquetas, carpetas y papelera; búsqueda, filtros, varias a la vez, importar de cámaras y tarjetas.
  - *Editor:* recortar, enderezar y girar; luz, color y detalle; 15 filtros; quitar objetos y ojos rojos; ampliar; y dibujar encima (flechas, formas, texto, números, marcador, pixelar y difuminar). Todo se puede deshacer y el archivo no se toca hasta guardar. El botón Editar de las capturas lo abre con la flecha en la mano.
  - *Formatos:* PNG, JPEG, GIF, WebP, AVIF, HEIC, JPEG XL, TIFF, SVG, PSD, Krita, OpenRaster, RAW de cámara (la vista que traen dentro) y, con `imagemagick`, casi cualquier otro.
- **Modo TV** (`miau-shell tv`, en el cajón de apps o Herramientas → Modo TV): tus juegos en grande para jugar desde el sillón, con el acomodo de Big Picture de Steam. Se maneja con cualquier control, con el teclado (flechas, `Enter`, `Esc`, `Tab` para el menú) o con el ratón, y es un proceso aparte: mientras juegas no dibuja, no escucha el control y suelta sus imágenes.
  - *Juegos:* los que tienes en Steam con sus portadas, horas y última sesión, lo que agregaste a Steam y las apps de juegos del sistema. Recientes, favoritos, los que más juegas y biblioteca completa. Steam no tiene que estar abierto.
  - *Sin salirte del sillón:* al abrir un juego, las ventanas de Steam se quedan detrás y la barra de tareas se quita, también para los juegos sin borde; al cerrarlo vuelve el modo TV. Si Steam necesita algo, `X` lo muestra. Si cambias a otro programa, la barra regresa.
  - *Animaciones:* de entrada, al abrir un juego, al volver de él y de salida; mientras carga; sobre la tarjeta elegida; y al cambiar de pantalla. Son WebP con transparencia y unas líneas en el tema, sin navegador de por medio: miau-shell no usa WebKit. Pon las tuyas en `~/.config/miau-shell/tv/` y se reproducen al guardarlas. `scripts/tv-animacion.py` las convierte desde HTML y las revisa. Las de fábrica las dibuja `scripts/tv-animaciones.py`.
  - *Temas:* cambian el acomodo, las tarjetas, el fondo, la barra, la letra y las animaciones, no solo los colores. Vienen Vapor, Cruceta, Canales y Arcade. Se instalan desde Configuración → Temas, soltando el `.miautema` en la ventana o con `miau-shell tv --instalar archivo.miautema`; ahí mismo se hace uno propio a partir de otro, y los cambios se ven al guardar. [Aquí están las instrucciones completas](src/tv/themes/TEMAS.md), de temas y animaciones, hechas para dárselas a cualquier persona o agente.
- **Modo juego:** cuando un juego llena la pantalla (Steam, Proton, Minecraft, Lutris, Heroic, emuladores…), las apps que no estás usando se pausan, las demás solo usan el procesador que sobra y se comprime su memoria. Al salir del juego o cambiar de ventana todo sigue donde estaba, al instante y aunque la shell se cierre a medias. No hace falta contraseña.
  - *No se tocan* las de chat y llamadas, música, grabación, 3D y edición, las terminales, ni lo que esté sonando, trabajando (un render, una compilación) o a la vista en otra pantalla. Los navegadores y las descargas solo se frenan.
  - En Ajustes → Modo juego se apaga, se elige app por app y se ve qué hizo la última vez. `miau-shell juego` dice qué haría en este momento, sin hacerlo.
- **Sonido que recuerda:** cada app vuelve a su salida cuando el dispositivo se conecta de nuevo, aunque se desconecte a cada rato, y también si la app se abrió mientras faltaba. "De respaldo" elige adónde van mientras tanto; lo mismo con los micrófonos. En la lista de cada app, "La principal" la hace seguir a la salida general. Se guarda en `~/.config/miau-shell/audio.json`.
- **Ajustes del sistema en el cajón de apps:** cada página de Preferencias del sistema (Bluetooth, pantalla, sonido, teclado, usuarios…) tiene su icono en la categoría Ajustes y sale al buscar, también por lo que uno la llama (`resolución`, `micrófono`, `vpn`, `mouse`). Se pueden fijar en la barra o poner en el escritorio como cualquier app. Para quitarlas: Ajustes → Cajón de apps.
- **Bluetooth:** buscar y vincular dispositivos desde su panel, con el código en pantalla cuando hace falta (teléfonos, teclados), conectar, desconectar, ver la batería y olvidar. Solo busca mientras el panel está abierto, dos minutos como máximo. Habla directamente con BlueZ.
- **Controles y teclados** (Herramientas → Controles y teclados, o el engrane de cada dispositivo en Bluetooth): cambia lo que hace cada botón de un teclado, un control de juegos o un control remoto de TV, por cable o Bluetooth, sin keyd, input-remapper ni nada parecido.
  - Presionas un botón del dispositivo y eliges: mover el mouse, clics, rueda, cualquier tecla o combinación, música y volumen, abrir una app o un panel de miau-shell, o nada. Trae acomodos listos: mouse con WASD (Q y E clics, F y R rueda), mouse con las palancas, control de TV…
  - Cada dispositivo tiene sus botones y se aplican solos al conectarlo. "Pausar o reanudar" lo devuelve a lo normal con un botón, y los controles de juegos se sueltan solos en pantalla completa.
  - Si keyd tenía el dispositivo, trae sus teclas y ofrece apagarlo. Necesita leer `/dev/input` y escribir en `/dev/uinput` (grupo `input`). Se guarda en `~/.config/miau-shell/controls.json`; sin botones configurados no hay nada corriendo.
- **Reloj** (clic en la hora → Reloj, o en el cajón de apps): alarmas con días, nombre, sonido y posponer; hora en otras ciudades; varios temporizadores a la vez; y cronómetro con vueltas. Todo sigue aunque cierres el panel o se reinicie la shell. Una alarma suena por todas las salidas conectadas, quita el silencio y sube el volumen lo necesario, y al apagarla deja todo como estaba. El equipo debe estar encendido y sin suspender. Desde fuera: `gapplication action dev.obed.MiauShell alarm "'5:45 Despertar'"`.
- **Grabación de pantalla** con `Win+R` (región), `Win+Alt+R` (pantalla) y `Win+Ctrl+R` (ventana); el mismo atajo termina. Tiempo en la barra (clic: terminar, clic derecho: pausar), sonido, micrófono y puntero a elegir, y **repetición** que guarda los últimos segundos con `Win+Alt+G`. Graba [GPU Screen Recorder](https://git.dec05eba.com/gpu-screen-recorder/about/) (`gpu-screen-recorder`), con la tarjeta gráfica y sin pasar los cuadros por la RAM; sin él, los botones abren Spectacle. Los videos van a Vídeos → Grabaciones de pantalla.
- **Herramientas:** capturas con espera de 5 s, copiar un color, copiar texto de la pantalla (`tesseract` con `tesseract-data-spa`), leer códigos QR (`zbar`), emojis, "No dormirse" y tus propios plugins.
- **Compilación en la nube (GitHub Actions)** usando `container: archlinux:latest` para generar binarios compatibles con CachyOS/Arch Linux sin gastar RAM ni disco local.

## Instalar
1. Baja **[miau-instalador](https://github.com/Mcatdos/miau-shell/releases/latest/download/miau-instalador)** (menos de 1 MB, no necesita nada instalado).
2. Ábrelo con doble clic. Dolphin pregunta si lo haces ejecutable: dile que sí. (O en la terminal: `chmod +x miau-instalador && ./miau-instalador`.)
3. Elige qué reemplaza de KDE y dale a **Instalar**. Pide tu contraseña una vez.

Es para KDE Plasma con Wayland en Arch, CachyOS y los que se basan en ellos. Él solo:
- baja la última versión y comprueba que llegó completa;
- instala con pacman lo que falte;
- compila el efecto de cristal para tu KWin;
- pone miau-shell como tu escritorio, en ese momento y en cada sesión, y apaga el de Plasma **sin desinstalarlo**;
- pone Fotos en lugar de Gwenview, el `Alt + Tab` con tu tema, y las capturas y grabaciones en lugar de Spectacle, y el administrador de tareas en lugar del Monitor del sistema. Los menús de las apps en la barra también se pueden elegir.

Al abrirlo otra vez, actualiza, repara o **quita miau-shell y devuelve todo lo de KDE**: el escritorio, los atajos, `Alt + Tab` y las imágenes. Tu configuración se queda en `~/.config/miau-shell`.

Lo mismo en una línea, y sin ventana con `bash -s -- --sustituir`, `--probar` (solo instala) o `--quitar`:
```bash
curl -fsSL https://raw.githubusercontent.com/Mcatdos/miau-shell/main/install.sh | bash
```
El escritorio de Plasma también se quita y se devuelve en Ajustes → miau-shell. El código del instalador está en [`instalador/`](instalador).

## Compilar en GitHub Actions y descargar
1. Sube este repositorio a GitHub (`git push -u origin main`).
2. GitHub Actions compilará automáticamente el binario en `archlinux:latest` y subirá el artefacto `miau-shell-linux-x86_64`.
3. Descarga el artefacto desde la pestaña **Actions** en GitHub (o con `./scripts/download-build.sh`) y ejecútalo:
   ```bash
   ./miau-shell
   ```
   (Puedes probarlo encima de tu sesión actual de Plasma o Hyprland sin cerrar sesión.)

## Refracción por GPU en KWin (opcional)
El efecto nativo de KWin se compila contra tu versión exacta de KWin:
```bash
./kwin-miau-glass/build-and-install.sh
```
Cada versión se instala con un nombre propio (`miau_liquid_glass_<hash>`), así que reemplaza a la anterior al momento, sin cerrar sesión.

Compila con tu usuario y pide la contraseña (`pkexec`) solo para instalar. También deja un *hook* de pacman que lo recompila cuando KWin se actualiza, usando una copia del código propiedad de root en `/usr/share/miau-shell/kwin-miau-glass`. Si lo instalaste con la versión 0.23.0 o anterior, vuelve a ejecutarlo una vez: el *hook* antiguo ejecutaba como root un script de tu carpeta personal.

## Plugins
Cada archivo `.json` de `~/.config/miau-shell/plugins/` es un botón en el panel Herramientas y, si quieres, en la barra. Se aplican al guardar. Herramientas → Carpeta de plugins la crea con un ejemplo e instrucciones.
```json
{
  "name": "Espacio libre",
  "icon": "drive-harddisk",
  "text": "df -h --output=avail /home | tail -1",
  "every": 300,
  "run": "filelight",
  "bar": true,
  "menu": [{ "name": "Abrir mi carpeta", "icon": "folder", "run": "dolphin ~" }]
}
```
`run` es lo que hace un clic, `text` un comando cuya primera línea se muestra junto al icono cada `every` segundos, y `menu` las opciones del clic derecho.

## Atajos para los paneles
Cada panel se puede abrir desde fuera, por ejemplo con un atajo personalizado en Preferencias del sistema:
```bash
gapplication action dev.obed.MiauShell panel "'audio'"
```
Valores: `settings:sound` (o `network`, `bluetooth`, `screens`, `power`, `notices`, `printers`, `look`, `glass`, `bar`, `drawer`, `desktop`, `capture`, `plasma`, `shell`, `kde`), `record-sound`, `mixer`, `launcher`, `audio`, `network`, `power`, `bluetooth`, `notifications`, `disks`, `phone`, `calendar`, `clock`, `screens`, `tools`, `capture`, `record`, `record-screen`, `record-window`, `record-pause`, `replay`, `clipboard`, `tv`, `controls` y `settings`.

Los atajos que eran de Plasma (`Meta+1`…`Meta+9` para las apps de la barra, `Meta+V`, `Ctrl+F12` para ver el escritorio) funcionan igual y se cambian en Preferencias del sistema → Atajos de teclado → plasmashell.
