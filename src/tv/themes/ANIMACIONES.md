# Animaciones del modo TV de miau-shell

Instrucciones para quien vaya a hacerlas, sea persona o agente. Con este archivo basta: no hace falta compilar ni conocer el código.

**Qué es.** miau-shell es el escritorio de una PC con Linux (Rust y GTK4). Su modo TV muestra los juegos a pantalla completa para usarlos con control desde el sillón, como Big Picture de Steam.

**Qué se entrega.** Una carpeta de tema con los WebP, un `tema.json` y, si hace falta, un `estilo.css`. El modo TV la toma tal cual.

**Lo más importante.** El modo TV no abre HTML ni ejecuta JavaScript: no lleva WebKit ni ningún otro navegador. Puedes *diseñar* en HTML, GSAP, canvas, Blender o After Effects, pero lo que se entrega son WebP animados con transparencia. Abajo hay una herramienta que convierte el HTML.

## Qué se puede animar

| Archivo | Cuándo se ve | Dura | Medida | Se repite |
| --- | --- | --- | --- | --- |
| `inicio.webp` | Al entrar, sobre el escritorio | 1.5 a 4 s | 1280×720, 60 fps | no |
| `juego.webp` | Al abrir un juego | 0.6 a 1.6 s | 1280×720, 60 fps | no |
| `regreso.webp` | Al cerrar el juego y volver. Si falta, solo cambia la pantalla | 0.5 a 1.4 s | 1280×720, 60 fps | no |
| `salida.webp` | Al salir, hacia el escritorio | 0.6 a 1.6 s | 1280×720, 60 fps | no |
| `cargando.webp` | Mientras abre el juego, bajo su imagen. Si falta, son tres puntos | 1 a 2 s | 640×240, 30 fps | sí |
| `elegido.webp` | Encima de la tarjeta elegida | 1 a 2 s | la de la tarjeta (ver abajo), 30 fps | sí |
| `fondo.webp` | Detrás de todo, si `tema.json` lo pide | 4 a 8 s | 960×540, 15 a 24 fps | sí |

Los nombres van así, en minúsculas. Puedes hacer solo algunos: lo que falte queda como de fábrica. También vale 1920×1080, pero pesa más del doble.

Lo demás se anima sin archivos, desde `tema.json` (cambio de pantalla, entrada de las tarjetas, velocidad) y `estilo.css` (botones y menús).

## Las que tapan la pantalla: inicio, juego, regreso y salida

Son un telón. Van encima de todo, y lo transparente deja ver lo de abajo. Cada una tiene tres partes:

1. **Entra.** El primer cuadro es transparente, o casi. Todavía se ve lo de antes.
2. **Tapa todo.** Al menos un cuadro con *todos* los píxeles opacos. En el primero de esos cuadros el modo TV cambia lo que hay debajo. Deja 3 cuadros o más.
3. **Se va.** Deja ver lo nuevo. El último cuadro es transparente del todo.

Errores que se notan:
- **Nunca tapa todo** (un borde suavizado o una esquina con 99 % de opacidad cuentan): el cambio ocurre de golpe al final.
- **Termina sin ser transparente:** la animación desaparece de un brinco.
- **Lo que tapa todo es una foto o un texto:** con otra forma de pantalla se recorta. Pon detrás un color liso que cubra de sobra.

Se escalan hasta llenar la pantalla y se recorta lo que sobre, centrado. Deja lo importante (logo, letras) en el 70 % del centro.

Cualquier botón se las salta, así que no pongas ahí nada que haya que leer. `juego.webp` se ve muchas veces al día: corta y sin repetir el logo de la entrada.

## Las que se repiten: cargando, elegido y fondo

- El último cuadro tiene que enlazar con el primero. Si dura `D`, todo lo que se mueva debe completar vueltas enteras en `D`. No repitas el primer cuadro al final.
- `cargando` y `elegido` necesitan transparencia. `fondo` no.
- Abiertas en memoria, las de menos de 72 MB se leen una sola vez; las mayores se leen sin parar y gastan procesador. Se calcula `ancho × alto × 4 × cuadros`. Ejemplos que caben: 640×240 con 60 cuadros (35 MB), 480×640 con 48 (56 MB).
- `fondo` a 960×540 rebasa ese límite a los 36 cuadros. Si es lento o difuso, hazlo de 640×360 (caben 80 cuadros): al ampliarlo no se nota.

**`elegido.webp`** se estira sobre la tarjeta elegida y sobresale por los cuatro lados lo que diga `motion.frame_out`: con `0.12`, el 12 % del *alto* de la tarjeta por lado. Casi todo debe ser transparente para no tapar la portada: brillos en la orilla, chispas, una luz que recorre el borde. La proporción del lienzo es la de la tarjeta más lo que sobresale:

| `shape` de la tarjeta | Proporción | Lienzo con `frame_out` 0.12 |
| --- | --- | --- |
| `portrait` | 2:3 | 440×600 |
| `square` | 1:1 | 480×480 |
| `wide` | 2.14:1 | 768×400 |

Con `"view": "row"` la tarjeta elegida siempre se abre a `wide`, aunque `shape` diga otra cosa. Inicio y biblioteca usan el mismo archivo: si sus tarjetas tienen formas distintas, usa algo que aguante estirarse.

## Lo que se mueve sin archivos

En `tema.json`:

```json
"motion": {
  "pages": "slide",
  "pages_ms": 240,
  "panel_ms": 170,
  "cards": "rise",
  "cards_ms": 320,
  "speed": 1.0,
  "frame_out": 0.12
}
```

- `pages`: cambio de pantalla. `fade`, `slide` (de lado), `rise` (desde abajo) o `none`.
- `cards`: cómo aparecen las tarjetas al abrir una pantalla, en ola desde la elegida. `none`, `fade`, `rise` o `zoom`.
- `speed`: velocidad al moverse entre juegos. 1 es la normal; entre 0.25 y 4.
- Los tiempos son milisegundos, con 1500 como máximo. Arriba de 350 se siente lento con un control.

En `estilo.css` se usa **CSS de GTK4**, que no es el de un navegador:

- Sí hay: `@keyframes`, `animation`, `transition`, `transform`, `opacity`, `filter`, `box-shadow`, degradados, `calc()` y variables.
- No hay: `position`, `display`, `width` y `height` (usa `min-width` y `min-height`), `::before`, `clip-path`, `mix-blend-mode` ni direcciones de internet. No uses `backdrop-filter`: depende de la versión y cuesta mucho.
- Medidas: `calc(12 * var(--u))`. `--u` es un píxel de una pantalla de 800 de alto.
- Colores: `var(--ground)`, `--ground2`, `--panel`, `--text`, `--muted`, `--accent`, `--on-accent`, `--focus`, `--play`.
- Piezas: `.head` barra, `.clock` reloj, `.foot` ayudas, `.side` menú de lado, `.choice` opción y `.choice.at` la elegida, `.play` y `.play.at` botón de jugar, `.opening` pantalla de «Abriendo…», `.loading` caja de `cargando.webp`, `.dot` cada punto de fábrica, `.toast` aviso.

```css
.play.at { animation: latido 1.4s ease-in-out infinite; }
@keyframes latido { 50% { box-shadow: 0 0 calc(34 * var(--u)) var(--play); } }
```

Una animación `infinite` mantiene la pantalla dibujándose: úsala solo en lo elegido (`.at`), no en piezas que siempre están a la vista.

## Un tema completo

```
mi-tema/
  tema.json
  estilo.css        (si hace falta)
  inicio.webp  juego.webp  regreso.webp  salida.webp
  cargando.webp  elegido.webp  fondo.webp
```

`tema.json` con todo lo que suele cambiar. Lo que no pongas queda como de fábrica:

```json
{
  "name": "Mi tema",
  "author": "Quien lo hizo",
  "about": "Una frase",
  "colors": { "ground": "#0E141B", "ground2": "#1B2838", "panel": "#23262E", "text": "#FFFFFF", "muted": "#8B929A", "accent": "#1A9FFF", "on_accent": "#FFFFFF", "focus": "#FFFFFF", "play": "#59BF40" },
  "home": { "view": "row", "shape": "portrait", "size": 310, "gap": 16, "radius": 4, "grow": 0.0, "ring": 3, "glow": 26 },
  "library": { "view": "wall", "shape": "portrait", "size": 262, "gap": 22, "radius": 4, "grow": 0.07, "ring": 3, "glow": 24 },
  "background": { "kind": "image", "file": "fondo.webp", "shade": 0.35 },
  "motion": { "pages": "fade", "cards": "rise" },
  "bar": "top"
}
```

`view` puede ser `row` (filas), `cross` (cruceta), `wall` (pared) o `wheel` (rueda). `background.kind`, además de `image`: `hero` (imagen del juego), `blur` (la misma, difuminada), `plain`, `waves` o `grid`. Si `elegido.webp` ya dibuja el borde, pon `"ring": 0, "glow": 0`.

Las animaciones deben usar los colores del tema. Los que vienen de fábrica:

| Tema | Carácter | Fondo | Acento | Borde |
| --- | --- | --- | --- | --- |
| Vapor | como Big Picture | `#0E141B` `#1B2838` | `#1A9FFF` | `#FFFFFF` |
| Cruceta | olas de seda, tranquilo | `#1B0A2E` `#A02A6B` | `#FF79B0` | `#FFFFFF` |
| Canales | claro y redondito | `#F4F6F8` `#DCE3EA` | `#34B6E4` | `#34B6E4` |
| Arcade | neón y tele vieja | `#07020F` `#3A0A5E` | `#FF2BD6` | `#00F0FF` |

La marca de miau-shell es una cabeza de gato con degradado de `#1A9EFF` a `#FF78B0` sobre `#0E141B`, y la palabra «miau» en Comfortaa negrita. No uses logos, sonidos ni animaciones de Steam, PlayStation, Xbox o Nintendo: el parecido está en el ritmo, no en copiar la marca.

## Hacerlas con HTML

La herramienta es un solo archivo:

```bash
curl -LO https://raw.githubusercontent.com/Mcatdos/miau-shell/main/scripts/tv-animacion.py
```

Necesita Python 3, Pillow y un navegador de la familia de Chromium. Si no lo encuentra solo, se le dice con `NAVEGADOR=/ruta/al/navegador`.

La página se dibuja cuadro por cuadro, así que no puede depender del reloj. Dile qué mostrar de una de estas formas:

- `window.dibujar = (t) => { … }`, con `t` en segundos, y `window.duracion`. Sirve para canvas, SVG y three.js.
- `window.linea = gsap.timeline()`. La herramienta la pausa y la mueve; la duración sale de ella.
- Solo `@keyframes` de CSS o `element.animate()`. La herramienta las pausa y las mueve.

Nada de `Math.random()` sin semilla, `Date.now()`, `setTimeout` ni vídeo. El fondo de la página debe quedarse transparente. Si cargas algo, deja en `window.listo` una promesa que termine cuando esté.

Ejemplo completo y probado, `juego.html`. Una cortina inclinada que entra, tapa y se va:

```html
<!doctype html>
<meta charset="utf-8">
<style>html, body { margin: 0; background: transparent } canvas { display: block }</style>
<canvas id="c" width="1280" height="720"></canvas>
<script>
const W = 1280, H = 720, LEAN = 190, c = document.getElementById('c').getContext('2d');
const between = (t, a, b) => Math.min(Math.max((t - a) / (b - a), 0), 1);
const ease = t => t * t * (3 - 2 * t);
const place = p => -LEAN + (W + 2 * LEAN) * ease(p);
window.duracion = 1.0;
window.dibujar = t => {
  c.clearRect(0, 0, W, H);
  ['#FF78B0', '#1A9EFF', '#0E141B'].forEach((color, k) => {
    const front = place(between(t, 0.05 * k, 0.05 * k + 0.34));
    const back = place(between(t, 0.52 + 0.05 * (2 - k), 0.86 + 0.05 * (2 - k)));
    if (front <= back) return;
    c.fillStyle = color;
    c.beginPath();
    c.moveTo(back + LEAN / 2, 0);
    c.lineTo(front + LEAN / 2, 0);
    c.lineTo(front - LEAN / 2, H);
    c.lineTo(back - LEAN / 2, H);
    c.fill();
  });
};
</script>
```

```bash
python3 tv-animacion.py hacer juego.html juego.webp
python3 tv-animacion.py hacer cargando.html cargando.webp --ancho 640 --alto 240 --fps 30
python3 tv-animacion.py revisar *.webp
python3 tv-animacion.py hoja juego.webp juego.png
```

`revisar` dice si cada archivo sirve para su nombre, y en qué momento tapa todo. Lo que marque `MAL` hay que corregirlo. `hoja` pone doce momentos en una imagen, con cuadritos donde es transparente: **mírala siempre**, porque `revisar` no sabe si se ve bien.

Si no usas HTML, saca los cuadros en PNG con transparencia a una carpeta (`0001.png`, `0002.png`…):

```bash
python3 tv-animacion.py hacer cuadros/ inicio.webp --fps 60
```

Usa esta herramienta y no `ffmpeg` para el WebP: ffmpeg se salta los cambios suaves entre cuadros y deja manchas cuadradas en brillos y degradados.

## Que se sienta bien

- Una sola idea por animación. Lo que se ve a tres metros son formas grandes y silueta, no detalle.
- Nada entra a velocidad constante: sal rápido y frena al llegar. Lo que se va, arranca despacio y acelera.
- Escalona: que las piezas entren con 30 a 60 ms de diferencia, no todas juntas.
- `inicio` puede lucirse. `juego`, `regreso` y `salida` comparten idea con él, pero van al grano. `regreso` queda bien como `juego` al revés.
- Sin destellos de pantalla completa: nada que parpadee más de tres veces por segundo.

## Probarlo en la PC

- **Sin instalar un tema:** pon los `.webp` en `~/.config/miau-shell/tv/`. Valen para todos los temas y les ganan a los suyos.
- **Como tema:** copia la carpeta a `~/.config/miau-shell/tv/temas/` y elígela en Configuración → Temas.
- Con el modo TV abierto, al guardar un `inicio`, `juego`, `regreso` o `salida` se reproduce solo. En Configuración → Ver las animaciones salen todas seguidas.
- Para compartirlo, comprime la carpeta en zip con la extensión `.miautema`:

```bash
zip -r mi-tema.miautema mi-tema
miau-shell tv --instalar mi-tema.miautema
```

## Antes de entregar

- [ ] `revisar` no marca ningún `MAL`.
- [ ] Miraste la `hoja` de cada una.
- [ ] Las que se repiten no dan brinco al volver a empezar.
- [ ] Los colores son los del tema.
- [ ] Van los `.webp`, el `tema.json`, el `.miautema` y también los HTML, para poder cambiarlos después.
