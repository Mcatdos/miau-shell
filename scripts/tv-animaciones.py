#!/usr/bin/env python3
"""Dibuja las animaciones del modo TV: WebP con transparencia en src/tv/clips/.

    python scripts/tv-animaciones.py [inicio] [juego] [salida]

Necesita pycairo, numpy y ffmpeg. Lo transparente deja ver lo que hay debajo, y el modo TV cambia de
pantalla en el primer cuadro que lo tapa todo; por eso cada una tiene que taparlo todo alguna vez.
"""
import math
import subprocess
import sys
from pathlib import Path

import cairo
import numpy as np

W, H, FPS = 1280, 720, 60
OUT = Path(__file__).resolve().parent.parent / "src/tv/clips"
NIGHT, BLUE, PINK, WHITE = (0.055, 0.078, 0.106), (0.10, 0.62, 1.0), (1.0, 0.47, 0.69), (1, 1, 1)
FAR = math.hypot(W, H) / 2 + 12


def ease(t):
    t = min(max(t, 0), 1)
    return t * t * (3 - 2 * t)


def out(t):
    return 1 - (1 - min(max(t, 0), 1)) ** 4


def into(t):
    return min(max(t, 0), 1) ** 3


def spring(t):
    """De 0 a 1, pasándose un poco."""
    return 0 if t <= 0 else 1 - math.exp(-7.5 * t) * math.cos(11 * t)


def between(t, a, b):
    return min(max((t - a) / (b - a), 0), 1)


def head(c, s):
    """Cabeza de gato de radio 1, con las orejas."""
    c.save()
    c.scale(s, s)
    c.new_path()
    c.move_to(-0.93, 0.05)
    c.curve_to(-0.98, -0.35, -1.0, -0.78, -0.90, -1.02)
    c.curve_to(-0.86, -1.13, -0.76, -1.13, -0.68, -1.06)
    c.curve_to(-0.54, -0.94, -0.42, -0.82, -0.32, -0.70)
    c.curve_to(-0.12, -0.76, 0.12, -0.76, 0.32, -0.70)
    c.curve_to(0.42, -0.82, 0.54, -0.94, 0.68, -1.06)
    c.curve_to(0.76, -1.13, 0.86, -1.13, 0.90, -1.02)
    c.curve_to(1.0, -0.78, 0.98, -0.35, 0.93, 0.05)
    c.curve_to(0.92, 0.58, 0.52, 0.86, 0, 0.86)
    c.curve_to(-0.52, 0.86, -0.92, 0.58, -0.93, 0.05)
    c.close_path()
    c.restore()


def tint(c, s):
    g = cairo.LinearGradient(-s, -s, s, s)
    g.add_color_stop_rgb(0, *BLUE)
    g.add_color_stop_rgb(1, *PINK)
    return g


def face(c, s, open_eyes, whiskers):
    c.set_line_cap(cairo.LINE_CAP_ROUND)
    c.set_line_join(cairo.LINE_JOIN_ROUND)
    c.set_source_rgb(*NIGHT)
    for side in (-1, 1):
        c.save()
        c.translate(side * 0.40 * s, 0.02 * s)
        c.scale(0.105 * s, max(0.17 * open_eyes, 0.018) * s)
        c.arc(0, 0, 1, 0, 2 * math.pi)
        c.restore()
        c.fill()
    c.move_to(-0.075 * s, 0.27 * s)
    c.line_to(0.075 * s, 0.27 * s)
    c.line_to(0, 0.35 * s)
    c.close_path()
    c.fill()
    c.set_line_width(0.045 * s)
    c.arc(-0.10 * s, 0.37 * s, 0.10 * s, 0.05 * math.pi, 0.85 * math.pi)
    c.stroke()
    c.arc(0.10 * s, 0.37 * s, 0.10 * s, 0.15 * math.pi, 0.95 * math.pi)
    c.stroke()
    if whiskers > 0:
        c.set_source_rgba(1, 1, 1, 0.9)
        c.set_line_width(0.04 * s)
        for side in (-1, 1):
            for tilt in (-0.10, 0.10):
                c.move_to(side * 1.06 * s, (0.24 + tilt) * s)
                c.line_to(side * (1.06 + 0.42 * whiskers) * s, (0.24 + tilt * 2.2) * s)
                c.stroke()


def fill_all(c, color=NIGHT):
    c.set_source_rgb(*color)
    c.paint()


def glow(c, radius, color, strength):
    g = cairo.RadialGradient(0, 0, 0, 0, 0, radius)
    g.add_color_stop_rgba(0, *color, strength)
    g.add_color_stop_rgba(1, *color, 0)
    c.set_source(g)
    c.arc(0, 0, radius, 0, 2 * math.pi)
    c.fill()


def cat_hole(c, s, edge):
    """Quita de lo dibujado una cabeza de gato, con el borde de colores."""
    if s <= 0.5:
        return
    if edge > 0:
        head(c, s)
        c.set_source(tint(c, s))
        c.set_line_width(edge)
        c.set_line_join(cairo.LINE_JOIN_ROUND)
        c.stroke()
    head(c, s)
    c.set_operator(cairo.OPERATOR_CLEAR)
    c.fill()
    c.set_operator(cairo.OPERATOR_OVER)


def inicio(c, t):
    c.translate(W / 2, H / 2)
    # Una burbuja que crece sobre el escritorio hasta cubrirlo
    r = 26 * spring(t * 1.5) + (FAR + 40) * into(between(t, 0.18, 0.62))
    if t < 0.62:
        for k, color in enumerate((PINK, BLUE)):
            c.set_source_rgba(*color, 0.9)
            c.arc(0, 0, r + (34 - 17 * k) * between(t, 0.12, 0.45), 0, 2 * math.pi)
            c.fill()
        c.set_source_rgb(*NIGHT)
        c.arc(0, 0, r, 0, 2 * math.pi)
        c.fill()
    else:
        fill_all(c)
    # La cabeza se traza, se llena y mira
    leave = between(t, 2.28, 2.95)
    s = 112 * (1 - 0.16 * math.sin(math.pi * between(t, 2.08, 2.40)))
    if t > 0.5 and leave == 0:
        glow(c, 420, BLUE, 0.20 * ease(between(t, 0.7, 1.4)))
        c.save()
        c.translate(90, 60)
        glow(c, 380, PINK, 0.16 * ease(between(t, 0.8, 1.6)))
        c.restore()
        drawn = ease(between(t, 0.52, 1.15))
        pop = 1 + 0.10 * math.exp(-6 * max(t - 1.12, 0)) * math.sin(14 * max(t - 1.12, 0))
        filled = ease(between(t, 1.02, 1.22))
        c.save()
        c.translate(0, -26)
        head(c, s * pop)
        length = 7.2 * s
        c.set_dash([length * drawn, length * 2])
        c.set_line_cap(cairo.LINE_CAP_ROUND)
        c.set_line_width(7)
        c.set_source(tint(c, s))
        c.stroke()
        c.set_dash([])
        if filled > 0:
            head(c, s * pop)
            c.set_source_rgba(*WHITE, filled)
            c.fill()
            blink = 1 - math.sin(math.pi * between(t, 1.62, 1.80)) if 1.62 < t < 1.80 else 1
            c.push_group()
            face(c, s * pop, blink, out(between(t, 1.18, 1.5)))
            c.pop_group_to_source()
            c.paint_with_alpha(filled)
        c.restore()
        words(c, "miau", 46, 150, between(t, 1.25, 1.75))
    # Se vuelve una ventana con forma de gato
    if leave > 0:
        cat_hole(c, 95 + 1650 * into(leave) + 130 * leave, 10 + 26 * leave)


def words(c, text, size, y, t):
    if t <= 0:
        return
    c.select_font_face("Comfortaa", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
    c.set_font_size(size)
    gap = 5
    wide = [c.text_extents(ch).x_advance for ch in text]
    x = -(sum(wide) + gap * (len(text) - 1)) / 2
    for k, ch in enumerate(text):
        own = between(t, 0.12 * k, 0.12 * k + 0.6)
        c.set_source_rgba(*WHITE, ease(own))
        c.move_to(x, y + 26 * (1 - out(own)))
        c.show_text(ch)
        x += wide[k] + gap


def juego(c, t):
    """Tres franjas inclinadas que cruzan la pantalla."""
    lean = 190
    for k, color in enumerate((PINK, BLUE, NIGHT)):
        front = -lean + (W + 2 * lean) * ease(between(t, 0.05 * k, 0.05 * k + 0.36))
        back = -lean + (W + 2 * lean) * ease(between(t, 0.56 + 0.05 * (2 - k), 0.92 + 0.05 * (2 - k)))
        if front <= -lean or back >= W + lean:
            continue
        c.set_source_rgb(*color)
        c.move_to(back + lean / 2, 0)
        c.line_to(front + lean / 2, 0)
        c.line_to(front - lean / 2, H)
        c.line_to(back - lean / 2, H)
        c.close_path()
        c.fill()


def salida(c, t):
    c.translate(W / 2, H / 2)
    closing = between(t, 0, 0.45)
    if closing < 1:
        fill_all(c)
        cat_hole(c, 1780 * (1 - out(closing) ** 0.8), 36 * (1 - closing))
        return
    r = (FAR + 40) * (1 - ease(between(t, 0.55, 0.98)))
    if r <= FAR + 39:
        for k, color in enumerate((PINK, BLUE)):
            c.set_source_rgba(*color, 0.9)
            c.arc(0, 0, r + min(34 - 17 * k, r), 0, 2 * math.pi)
            c.fill()
        c.set_source_rgb(*NIGHT)
        c.arc(0, 0, r, 0, 2 * math.pi)
        c.fill()
    else:
        fill_all(c)


CLIPS = {"inicio": (inicio, 2.96), "juego": (juego, 1.04), "salida": (salida, 1.0)}


def pixels(draw, t):
    s = cairo.ImageSurface(cairo.FORMAT_ARGB32, W, H)
    draw(cairo.Context(s), t)
    s.flush()
    p = np.ndarray((H, W, 4), np.uint8, s.get_data()).astype(np.uint16)
    a = p[..., 3:4]
    rgb = np.where(a > 0, p[..., 2::-1] * 255 // np.maximum(a, 1), 0)
    return np.concatenate([np.minimum(rgb, 255), a], axis=2).astype(np.uint8)


def make(name):
    draw, lasts = CLIPS[name]
    to = OUT / f"{name}.webp"
    cmd = ["ffmpeg", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-",
           "-c:v", "libwebp_anim", "-pix_fmt", "yuva420p", "-quality", "82", "-compression_level", "5", "-loop", "1", str(to)]
    p = subprocess.Popen(cmd, stdin=subprocess.PIPE)
    count = round(lasts * FPS)
    for n in range(count):
        p.stdin.write(pixels(draw, n / FPS).tobytes())
    p.stdin.close()
    p.wait()
    print(f"{to.name}: {count} cuadros, {to.stat().st_size // 1024} KB")


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for name in sys.argv[1:] or CLIPS:
        make(name)
