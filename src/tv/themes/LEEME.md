# Temas del modo TV

Un tema es una carpeta con un `tema.json`. Lo que no pongas se queda como de fábrica, y al guardar se aplica al momento.

## tema.json
| Clave | Qué cambia |
| --- | --- |
| `name`, `author`, `about` | Nombre, quién lo hizo y una frase |
| `font` | Letra, si está instalada en el sistema |
| `colors` | `ground`, `ground2` (fondo), `panel` (menús), `text`, `muted`, `accent`, `on_accent`, `focus` (borde de lo elegido), `play` |
| `home`, `library` | Acomodo del inicio y de la biblioteca |
| `background.kind` | `hero` (imagen del juego), `blur` (difuminada), `plain`, `image` (con `file`; puede ser un WebP o GIF animado), `waves`, `grid` |
| `background.shade`, `background.scanlines` | Cuánto se oscurece y rayas de tele vieja, de 0 a 1 |
| `motion.pages`, `motion.pages_ms` | Cambio de pantalla: `fade`, `slide`, `rise` o `none`, y cuánto dura |
| `motion.cards`, `motion.cards_ms` | Cómo aparecen las tarjetas: `none`, `fade`, `rise` o `zoom`, y cuánto tarda cada una |
| `motion.panel_ms`, `motion.speed` | Lo que tardan los menús de los lados, y velocidad al moverse entre juegos (1 es la normal) |
| `motion.frame_out` | Cuánto sobresale `elegido.webp` de la tarjeta (0.12 es 12 % de su alto por lado) |
| `bar` | `top`, `bottom` (con reloj grande) o `none` |

`home` y `library` llevan `view` (`row` filas, `cross` cruceta, `wall` pared, `wheel` rueda), `shape` (`portrait`, `wide`, `square`), `size` (alto de la tarjeta), `gap`, `radius`, `grow`, `ring`, `glow`, `dim` y `names`. Las medidas son para una pantalla de 800 de alto y crecen solas.

## Otros archivos
- `estilo.css`: CSS de GTK para la barra (`.head`, `.clock`), las ayudas (`.foot`), los menús (`.side`), las opciones (`.choice`, `.choice.at` la elegida) y el botón de jugar (`.play`). Usa `calc(12 * var(--u))` para las medidas. Las imágenes deben estar en esta carpeta.
- `inicio.webp`, `juego.webp`, `regreso.webp`, `salida.webp`: animaciones al entrar, al abrir un juego, al volver de él y al salir. Lo transparente deja ver lo de abajo, y la pantalla cambia en el primer cuadro que lo tapa todo.
- `cargando.webp` (se repite mientras abre el juego) y `elegido.webp` (se repite sobre la tarjeta elegida).
- Cómo hacerlas, con medidas y una herramienta para convertirlas y revisarlas: `ANIMACIONES.md`.

## Compartirlo
Comprime la carpeta en zip y cámbiale la extensión a `.miautema`. Se instala desde Ajustes → Temas, soltándolo en la ventana o con `miau-shell tv --instalar archivo.miautema`.
