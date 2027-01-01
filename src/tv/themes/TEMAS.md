# Temas para el modo TV de miau-shell

Instrucciones para quien vaya a hacer un tema, sea persona o agente. Con este archivo basta: no hace falta compilar ni conocer el código. Primero va el tema; las animaciones, que son opcionales, van al final.

**Qué es.** miau-shell es el escritorio de una PC con Linux (Rust y GTK4). Su modo TV muestra los juegos a pantalla completa para usarlos con control desde el sillón, como Big Picture de Steam.

**Qué es un tema.** Una carpeta que cambia el acomodo de los juegos, la forma de las tarjetas, el fondo, la barra, la letra, los colores y los movimientos. Un buen tema parece otra consola, no la misma con otros colores.

```
mi-tema/
  tema.json         obligatorio: acomodo, colores, fondo y movimientos
  estilo.css        opcional: aspecto de barras, menús y botones
  fondo.webp …      opcional: imágenes y animaciones
```

**Lo que no es.** No es una página web. No hay HTML ni JavaScript, y el CSS es el de GTK, que se parece pero no es igual. Un tema no puede agregar pantallas ni botones, ni cambiar los textos.

## Cómo trabajar

1. Escoge una idea que se explique en una frase («cartel impreso en papel y tinta») y decide con ella el acomodo, las formas, el fondo y la letra. Los colores al final.
2. Escribe `tema.json`. Con eso solo ya funciona.
3. Ponlo en la PC, míralo en todas las pantallas y corrige (ver «Probarlo»).
4. Agrega `estilo.css` para lo que `tema.json` no alcance.
5. Si el tema lo pide, haz las animaciones.

## tema.json

Lo que no pongas queda como de fábrica. Este es completo:

```json
{
  "name": "Cartel",
  "author": "miau-shell",
  "about": "Papel, tinta y sombras duras, como un cartel impreso",
  "font": "DejaVu Sans Condensed",
  "colors": { "ground": "#F4EBDC", "ground2": "#EAD9BE", "panel": "#FFF9EE", "text": "#1B1714", "muted": "#64584E", "accent": "#C4301C", "on_accent": "#FFF9EE", "focus": "#C4301C", "play": "#C4301C" },
  "home": { "view": "row", "shape": "square", "size": 300, "gap": 26, "radius": 0, "ring": 7, "glow": 0, "dim": 0.12 },
  "library": { "view": "wall", "shape": "portrait", "size": 270, "gap": 34, "radius": 0, "grow": 0.05, "ring": 7, "glow": 0 },
  "background": { "kind": "plain" },
  "motion": { "pages": "slide", "pages_ms": 210, "cards": "rise", "cards_ms": 280, "speed": 1.2 },
  "bar": "top"
}
```

Las medidas son para una pantalla de 800 de alto y crecen solas. En una tele de 16:9, el ancho equivale a 1422.

Dos errores que no avisan:
- **Una clave mal escrita se ignora.** Si algo no cambia, revisa el nombre.
- **Un valor inválido o una coma de más quita el tema entero**, y se ve Vapor en su lugar. Los colores van siempre como `"#RRGGBB"`, sin transparencia ni nombres.

### Acomodo: `home` (inicio) y `library` (biblioteca)

`view` es lo que más cambia el carácter del tema:

| `view` | Cómo se ve | `size` recomendado |
| --- | --- | --- |
| `row` | Filas, una bajo otra. La tarjeta elegida se abre a lo ancho, con su nombre y horas debajo | 260 a 340 |
| `wall` | Pared que se desliza. Los grupos van arriba, como pestañas | 140 a 280 |
| `cross` | Grupos de lado a lado con iconos y juegos de arriba a abajo, con el nombre al lado | 80 a 120 |
| `wheel` | Rueda de títulos a la izquierda y una sola imagen grande a la derecha | 300 a 420 |

| Clave | Qué es | De fábrica |
| --- | --- | --- |
| `shape` | `portrait` (2:3, la portada), `wide` (2.14:1) o `square` | `portrait` |
| `size` | Alto de la tarjeta | 300 |
| `gap` | Espacio entre tarjetas | 16 |
| `radius` | Esquinas redondas. Con `square` y la mitad de `size` salen círculos, menos en `cross`, que agranda la elegida | 6 |
| `grow` | Cuánto crece la elegida: 0.06 es 6 % | 0.04 |
| `ring`, `glow` | Grosor del borde de la elegida y tamaño de su brillo, los dos con el color `focus` | 3, 22 |
| `dim` | Cuánto se oscurecen las demás, de 0 a 1 | 0 |
| `names` | En `wall`, nombre bajo cada tarjeta. Las otras ya lo muestran | `false` |

- En `row`, la elegida siempre se abre a `wide`, aunque `shape` diga otra cosa. Usa `grow` 0.
- `portrait` enseña la portada con su título. `wide` y `square` usan el arte ancho con el logo encima; `square` lo recorta por los lados.
- Columnas de `wall`: caben `(1326 + gap) ÷ (ancho + gap)`, sin decimales. El ancho es `size` × 0.67 (`portrait`), × 2.14 (`wide`) o × 1 (`square`). Busca de 4 a 8.
- Inicio y biblioteca pueden ser distintos. La biblioteca puede tener cientos de juegos: `wall` es lo más cómodo ahí.
- Hay juegos sin imagen: salen con su icono y su nombre sobre un color propio, que no se puede cambiar.

### Colores: `colors`

| Clave | Dónde sale |
| --- | --- |
| `ground`, `ground2` | Degradado del fondo, de arriba a abajo. `ground` es también la letra de la opción elegida, de los avisos y de los botones A, B, X, Y |
| `panel` | Menús de los lados |
| `text`, `muted` | Letra principal y secundaria. `text` pinta también los iconos, los avisos y los círculos de A, B, X, Y |
| `accent` | Raya del grupo en `wall`, franja y título del grupo en `wheel`, líneas del fondo `grid` y puntos de carga |
| `on_accent` | Letra sobre `accent`. Solo la usa tu `estilo.css` |
| `focus` | Borde y brillo de la tarjeta elegida, fondo de la opción elegida en los menús, y su nombre en `wheel` |
| `play` | Botón de jugar, que lleva letra blanca |

Tiene que leerse a tres metros. Busca un contraste de 4.5 o más en `text` y `muted` sobre `ground`, `ground2` y `panel`, y en `ground` sobre `focus` y sobre `text`. Para el blanco sobre `play`, que es letra grande, procura 3.

**Si el tema es claro**, las barras de fábrica llevan una sombra negra que lo ensucia. Cámbiala en `estilo.css` (`.head`, `.foot`), como en el ejemplo de abajo.

### Fondo: `background`

| `kind` | Qué es |
| --- | --- |
| `hero` | La imagen del juego elegido |
| `blur` | La misma, muy difuminada |
| `plain` | Solo el degradado de `ground` a `ground2` |
| `waves` | Olas de seda blancas y lentas. Necesita un fondo oscuro |
| `grid` | Red de neón hacia el horizonte, con `accent` y `focus` |
| `image` | El archivo que diga `file`: PNG, JPG, o WebP o GIF animado. Llena la pantalla y se recorta lo que sobre |

- `shade`, de 0 a 1: cuánto lo cubre `ground` para que se lea lo de encima. Vale en `hero`, `blur` e `image`. Prueba entre 0.35 y 0.6.
- `scanlines`, de 0 a 1: rayas de tele vieja, en cualquiera. Más de 0.25 molesta.
- Con `hero` y `blur` el color del fondo cambia con cada juego: la letra debe aguantar sobre cualquier imagen.

### Barra, letra y movimientos

- `bar`: `top`; `bottom`, con un reloj grande al centro; o `none`, sin título, hora ni batería. Las ayudas de los botones siempre están abajo.
- `font`: el nombre de una letra instalada (`fc-list : family` las enseña). El tema no puede traer la suya, y si falta sale otra. Para dar opciones: `window.tv { font-family: "Oswald", "DejaVu Sans Condensed", sans-serif; }` en `estilo.css`.

| `motion` | Qué es | De fábrica |
| --- | --- | --- |
| `pages`, `pages_ms` | Cambio de pantalla: `fade`, `slide` (de lado), `rise` (desde abajo) o `none`, y lo que dura | `fade`, 190 |
| `cards`, `cards_ms` | Cómo aparecen las tarjetas, en ola desde la elegida: `none`, `fade`, `rise` o `zoom`, y lo que tarda cada una | `none`, 320 |
| `panel_ms` | Lo que tardan los menús de los lados | 170 |
| `speed` | Velocidad al moverse entre juegos, de 0.25 a 4 | 1 |
| `frame_out` | Cuánto sobresale `elegido.webp` de la tarjeta | 0.12 |

Los tiempos son milisegundos, con 1500 como máximo. Arriba de 350 se siente lento con un control.

## estilo.css

Cambia las barras, los menús, la pantalla de cada juego y los avisos. **Las tarjetas, sus nombres, las pestañas y el fondo no están aquí**: esos se dibujan con `tema.json`, y del CSS solo toman la letra (`font-family`, `font-weight`).

Estilo del ejemplo anterior:

```css
.head { background: none; border-bottom: calc(4 * var(--u)) solid var(--text); margin: 0 calc(48 * var(--u)); padding: 0; }
.where, .title, .wide-name { font-weight: 900; text-transform: uppercase; letter-spacing: calc(1 * var(--u)); }
.foot { background: var(--text); }
.hint-name { color: var(--ground); }
.foot .button { background: var(--accent); color: var(--on-accent); border-radius: 0; }
.side { border-right: calc(10 * var(--u)) solid var(--accent); }
.choice, .play { border-radius: 0; }
.choice.at { background: var(--accent); color: var(--on-accent); box-shadow: calc(6 * var(--u)) calc(6 * var(--u)) 0 var(--text); }
.play { border: calc(3 * var(--u)) solid var(--text); background: var(--panel); color: var(--text); }
.play.at { background: var(--accent); color: var(--on-accent); box-shadow: calc(6 * var(--u)) calc(6 * var(--u)) 0 var(--text); }
.toast { border-radius: 0; }
```

Medidas: `calc(12 * var(--u))`. `--u` es un píxel de una pantalla de 800 de alto; con `px` a secas se vería diminuto en una tele 4K. Colores: `var(--ground)`, `--ground2`, `--panel`, `--text`, `--muted`, `--accent`, `--on-accent`, `--focus`, `--play`.

### Piezas

| Dónde | Clases |
| --- | --- |
| Ventana | `window.tv`. Lleva además `.bar-top`, `.bar-bottom` o `.bar-none`, y sirve para todo: `.bar-bottom .head` |
| Barra | `.head`, `.where` (título de la pantalla), `.clock`, `.battery`, `.status-icon` |
| Ayudas de abajo | `.foot`, `.hint`, `.hint-name`, `.button` (el círculo; también `.a`, `.b`, `.x`, `.y`, y `.long` si es alargado) |
| Menús de los lados | `.side` (la misma para el izquierdo y el derecho), `.title`, `.shade` (lo que oscurece detrás) |
| Opciones | `.choices` (la lista), `.choice`, `.choice.at` (la elegida), `.choice-icon`, `.choice-name`, `.choice-about`, `.choice-detail` |
| Configuración y temas | `.page`, `.heading` (títulos de grupo), `.swatches` (muestras de color) |
| Pantalla de un juego | `.game`, `.banner` (imagen), `.banner-shade`, `.logo`, `.banner-name`, `.bar` (fila de botones), `.wide` (cada botón), `.wide-name`, `.wide-icon`, `.play`, `.play.at`, `.data`, `.fact`, `.fact-name`, `.fact-value` |
| «Abriendo…» | `.opening`, `.opening-banner`, `.loading`, `.dots`, `.dot` |
| Otras | `.toast` (aviso), `.nothing-icon` y `.about` (cuando no hay juegos) |

`.choice` es también la clase de los botones de un juego que no son Jugar. Para cambiar solo los menús usa `.choices .choice:not(.wide)`.

### Qué CSS hay

- **Sí:** `background` con degradados e imágenes de la carpeta (`url("papel.png")`), `border`, `border-image`, `border-radius`, `box-shadow`, `outline`, `text-shadow`, `text-transform`, `letter-spacing`, `opacity`, `transform`, `filter`, `transition`, `animation`, `@keyframes`, `calc()`, variables, `alpha(color, .5)`, `color-mix()`, `min-width`, `min-height`, `margin` y `padding`.
- **No:** `position`, `display`, `gap`, `width`, `height`, `::before`, `::after`, `clip-path`, `mix-blend-mode` ni `@font-face`. Lo que GTK no conoce se ignora y lo demás sigue funcionando.
- **Prohibido:** `@import`, la barra invertida `\` (ni en los comentarios), y direcciones de internet, rutas con `/` al inicio o `..` en `url()`. Con cualquiera de ellas el tema no se instala ni aparece en la lista.
- `backdrop-filter`: no lo uses, depende de la versión y cuesta mucho.
- Una animación `infinite` mantiene la pantalla dibujándose. Úsala solo en lo elegido (`.at`), no en piezas que siempre están a la vista:

```css
.play.at { animation: latido 1.4s ease-in-out infinite; }
@keyframes latido { 50% { box-shadow: 0 0 calc(34 * var(--u)) var(--play); } }
```

## Que sea un tema distinto

Los que ya existen, para no repetirlos:

| Tema | Acomodo | Fondo | Barra | Colores |
| --- | --- | --- | --- | --- |
| Vapor | filas, como Big Picture | `blur` | arriba | `#0E141B` `#1B2838`, acento `#1A9FFF` |
| Cruceta | cruceta, tranquilo | `waves` | arriba | `#1B0A2E` `#A02A6B`, acento `#FF79B0` |
| Canales | pared clara y redondita | `plain` | abajo | `#F4F6F8` `#DCE3EA`, acento `#34B6E4` |
| Arcade | rueda, neón y tele vieja | `grid`, rayas | arriba | `#07020F` `#3A0A5E`, acento `#FF2BD6` |

- Cambia al menos tres cosas grandes: `view`, `shape`, `background.kind`, `bar`, esquinas, letra.
- Una sola regla para las formas: o todo recto o todo redondo, en tarjetas, botones y menús.
- Lo elegido tiene que saltar a la vista desde el sillón, sin buscarlo. Si quitas `ring` y `glow`, compénsalo con `grow` y `dim`.
- Las portadas ya traen mucho color: que lo de alrededor sea tranquilo y use uno o dos acentos.
- No uses logos, nombres, sonidos ni imágenes de Steam, PlayStation, Xbox o Nintendo. Se puede parecer en el ritmo, no copiar la marca.
- Las imágenes que metas deben ser tuyas o libres de usar.

## Probarlo

```bash
miau-shell tv --instalar mi-tema/
```

Esto revisa la carpeta, la copia a `~/.config/miau-shell/tv/temas/`, en una carpeta con el `name` del tema, y deja el tema en uso, sin abrir nada en la pantalla. Si `tema.json` está mal, dice en qué línea y no cambia nada.

Después abre el modo TV (`miau-shell tv`) y sigue corrigiendo en la carpeta copiada: **cada vez que guardas se ve el cambio**. Al terminar, esa es la versión buena.

Si abres el modo TV desde una terminal, ahí aparece lo que GTK no entiende de `estilo.css`, como `Theme parser error`. Su número de línea cuenta también el estilo de fábrica, unas 70 líneas de más.

Un agente que trabaje en esa misma PC debe pedir permiso antes de abrir el modo TV, porque ocupa toda la pantalla. Si no puede tomar capturas, que pida fotos de cada pantalla: sin verlo no se puede dar por bueno.

Con el teclado: flechas para moverse, `Enter` es A, `Esc` es B, `X` juega, `Y` marca favorito, `Q` y `E` cambian de grupo, `Tab` abre el menú y `C` el acceso rápido.

Mira todas las pantallas: inicio, biblioteca, un juego con imagen y otro sin ella, menú, acceso rápido, configuración, temas y un aviso (marca un favorito con `Y`).

## Compartirlo

```bash
zip -r mi-tema.miautema mi-tema
miau-shell tv --instalar mi-tema.miautema
```

También se instala desde Configuración → Temas, o soltándolo en la ventana. Instalar otra vez uno con el mismo `name` reemplaza al anterior. Máximo 300 MB, y conviene no pasar de 20.

# Animaciones

Todo esto es opcional: lo que falte queda como de fábrica. Se hacen en HTML, GSAP, canvas, Blender, After Effects o lo que quieras, pero **lo que se entrega son WebP animados con transparencia**, junto a `tema.json`. El modo TV no abre HTML ni lleva navegador; abajo hay una herramienta que lo convierte.

## Qué se puede animar

| Archivo | Cuándo se ve | Dura | Medida | Se repite |
| --- | --- | --- | --- | --- |
| `inicio.webp` | Al entrar, sobre el escritorio | 1.5 a 4 s | 1280×720, 60 fps | no |
| `juego.webp` | Al abrir un juego | 0.6 a 1.6 s | 1280×720, 60 fps | no |
| `regreso.webp` | Al cerrar el juego y volver. Si falta, solo cambia la pantalla | 0.5 a 1.4 s | 1280×720, 60 fps | no |
| `salida.webp` | Al salir, hacia el escritorio | 0.6 a 1.6 s | 1280×720, 60 fps | no |
| `cargando.webp` | Mientras abre el juego, bajo su imagen. Si falta, son tres puntos | 1 a 2 s | 640×240, 30 fps | sí |
| `elegido.webp` | Encima de la tarjeta elegida | 1 a 2 s | la de la tarjeta (ver abajo), 30 fps | sí |
| `fondo.webp` | Detrás de todo, con `"background": { "kind": "image", "file": "fondo.webp" }` | 4 a 8 s | 960×540, 15 a 24 fps | sí |

Los nombres van así, en minúsculas. Puedes hacer solo algunos: lo que falte queda como de fábrica. También vale 1920×1080, pero pesa más del doble.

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

Si `elegido.webp` ya dibuja el borde, pon `"ring": 0, "glow": 0`.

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

Se guardan sin pérdida, para que los brillos y degradados salgan limpios. Si lleva fotos o texturas y pesa demasiado, `--calidad 90` la hace mucho más ligera; no bajes de ahí, porque en una tele los degradados oscuros salen con bloques y manchas que se arrastran.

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

## Probar las animaciones

- Con el modo TV abierto y el tema en uso, al guardar un `inicio`, `juego`, `regreso` o `salida` se reproduce solo. En Configuración → Ver las animaciones salen todas seguidas.
- Las que estén en `~/.config/miau-shell/tv/` valen para todos los temas y **les ganan a las del tema**. Si las tuyas no salen, mira ahí.

# Antes de entregar

- [ ] `--instalar` lo acepta, y cada clave de `tema.json` existe en esta guía.
- [ ] Viste todas las pantallas, y lo elegido se distingue de lejos en cada una.
- [ ] Todo se lee, también sobre imágenes claras y oscuras si el fondo es `hero` o `blur`.
- [ ] La terminal no dice `Theme parser error`.
- [ ] Si hay animaciones: `revisar` no marca ningún `MAL`, viste la `hoja` de cada una y las que se repiten no dan brinco.
- [ ] Entregas la carpeta, el `.miautema` y los originales de las animaciones (HTML o cuadros), para poder cambiarlos después.
