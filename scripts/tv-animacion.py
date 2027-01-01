#!/usr/bin/env python3
"""Convierte, revisa y enseña las animaciones del modo TV de miau-shell.

    tv-animacion.py hacer  escena.html inicio.webp [--fps 60] [--dur 2.8] [--ancho 1280] [--alto 720] [--calidad 100]
    tv-animacion.py revisar inicio.webp [juego.webp ...]
    tv-animacion.py hoja   inicio.webp hoja.png

`hacer` abre la página en un navegador sin ventana (Chromium, Chrome, Brave o Edge; con NAVEGADOR=ruta se elige otro),
la dibuja cuadro por cuadro y la guarda con transparencia. La página dice qué dibujar de una de estas formas:
  - window.dibujar = (t) => {...}   con t en segundos. Puede ser async. window.duracion dice cuánto dura.
  - window.linea = gsap.timeline()  y se mueve sola a cada instante.
  - Solo animaciones de CSS o de element.animate(): se pausan y se ponen en cada instante.
Si carga algo, window.listo puede ser una promesa: se espera a que termine.

En lugar de la página puede ser una carpeta con cuadros PNG, que se toman por orden de nombre.

Necesita Pillow.
"""
import argparse
import base64
import io
import itertools
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

BROWSERS = ["chromium", "chromium-browser", "google-chrome-stable", "google-chrome", "brave", "brave-browser", "microsoft-edge-stable"]
# Las que tapan la pantalla una vez, y las que se repiten
ONCE = {"inicio": (1.5, 4.0), "juego": (0.6, 1.6), "regreso": (0.5, 1.4), "salida": (0.6, 1.6)}
LOOPS = {"cargando", "elegido", "fondo"}
# Bytes de sus cuadros que el modo TV guarda para no volver a leerlos
KEEP = 72 << 20

READY = """(async () => {
  await document.fonts.ready;
  if (window.listo) await window.listo;
  if (window.linea) { linea.pause(); window.duracion ??= linea.totalDuration(); window.dibujar ??= t => { linea.totalTime(t); }; }
  if (!window.dibujar) {
    const all = document.getAnimations();
    all.forEach(a => a.pause());
    const ends = all.map(a => a.effect.getComputedTiming().endTime).filter(Number.isFinite);
    if (ends.length) window.duracion ??= Math.max(...ends) / 1000;
    window.dibujar = t => all.forEach(a => { a.currentTime = t * 1000; });
  }
  return window.duracion ?? 0;
})()"""


class Browser:
    """Un navegador sin ventana, con el que se habla por dos tuberías."""

    def __init__(self, size):
        program = os.environ.get("NAVEGADOR") or next(filter(None, map(shutil.which, BROWSERS)), None)
        if not program:
            sys.exit("No encontré Chromium, Chrome, Brave ni Edge. Di cuál usar con NAVEGADOR=/ruta/al/navegador")
        self.profile = tempfile.TemporaryDirectory(prefix="tv-animacion-", ignore_cleanup_errors=True)
        to_read, self.to = os.pipe()
        self.out, to_write = os.pipe()

        def wire():
            # Los quiere en el 3 y el 4. Primero lejos, para que uno no pise al otro
            a, b = os.dup(to_read), os.dup(to_write)
            high = [os.dup2(a, 60), os.dup2(b, 61)]
            os.dup2(high[0], 3)
            os.dup2(high[1], 4)

        args = [program, "--headless=new", "--remote-debugging-pipe", f"--user-data-dir={self.profile.name}", "--no-first-run",
                "--hide-scrollbars", "--force-color-profile=srgb", "--allow-file-access-from-files", f"--window-size={size[0]},{size[1]}"]
        if os.geteuid() == 0:
            args.append("--no-sandbox")
        self.process = subprocess.Popen(args, preexec_fn=wire, close_fds=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        os.close(to_read)
        os.close(to_write)
        self.number, self.session, self.rest = 0, None, b""
        target = self.ask("Target.createTarget", url="about:blank")["targetId"]
        self.session = self.ask("Target.attachToTarget", targetId=target, flatten=True)["sessionId"]

    def hear(self):
        while b"\0" not in self.rest:
            more = os.read(self.out, 1 << 20)
            if not more:
                sys.exit("El navegador se cerró antes de tiempo")
            self.rest += more
        one, self.rest = self.rest.split(b"\0", 1)
        return json.loads(one)

    def ask(self, method, **params):
        self.number += 1
        message = {"id": self.number, "method": method, "params": params}
        if self.session:
            message["sessionId"] = self.session
        os.write(self.to, json.dumps(message).encode() + b"\0")
        while True:
            said = self.hear()
            if said.get("method") == "Runtime.exceptionThrown":
                print("La página dio un error:", said["params"]["exceptionDetails"].get("exception", {}).get("description", "?"), file=sys.stderr)
            if said.get("id") == self.number:
                if "error" in said:
                    sys.exit(f"{method}: {said['error']['message']}")
                return said["result"]

    def run(self, code):
        said = self.ask("Runtime.evaluate", expression=code, awaitPromise=True, returnByValue=True)
        if "exceptionDetails" in said:
            sys.exit("Error en la página: " + said["exceptionDetails"].get("exception", {}).get("description", "?"))
        return said["result"].get("value")

    def close(self):
        self.process.terminate()
        self.process.wait()
        self.profile.cleanup()


def save(pictures, a):
    """Con calidad 100, sin pérdida. Con menos, cada cuadro entero: guardar solo lo que cambia deja restos en los brillos."""
    from PIL import Image
    pictures = (Image.open(p).convert("RGBA") for p in pictures)
    lasts = (round((n + 1) * 1000 / a.fps) - round(n * 1000 / a.fps) for n in itertools.count())
    first = next(pictures)
    how = {"lossless": True, "quality": 60, "method": 4} if a.calidad >= 100 else {"quality": a.calidad, "method": 4, "kmin": 0, "kmax": 1}
    first.save(a.salida, "WEBP", save_all=True, append_images=pictures, duration=list(itertools.islice(lasts, a.cuantos)), loop=0, **how)


def make(a):
    page = Path(a.entrada).resolve()
    if page.is_dir():
        pictures = sorted(page.glob("*.png"))
        if not pictures:
            sys.exit(f"No hay PNG en {page}")
        a.cuantos = len(pictures)
        save(iter(pictures), a)
        return check(a.salida)
    if not page.is_file():
        sys.exit(f"No existe {page}")
    b = Browser((a.ancho, a.alto))
    try:
        b.ask("Page.enable")
        b.ask("Runtime.enable")
        b.ask("Emulation.setDeviceMetricsOverride", width=a.ancho, height=a.alto, deviceScaleFactor=1, mobile=False)
        b.ask("Emulation.setDefaultBackgroundColorOverride", color={"r": 0, "g": 0, "b": 0, "a": 0})
        b.ask("Page.navigate", url=page.as_uri())
        limit = time.time() + 30
        while b.run("document.readyState + location.href").startswith("complete") is False or b.run("location.href") == "about:blank":
            if time.time() > limit:
                sys.exit("La página no terminó de cargar en 30 segundos")
            time.sleep(0.05)
        lasts = b.run(READY)
        lasts = a.dur or lasts
        if not lasts or lasts <= 0:
            sys.exit("No sé cuánto dura: pon window.duracion en la página o usa --dur")
        count = a.cuantos = max(round(lasts * a.fps), 1)

        def drawn():
            for n in range(count):
                # Lo de GSAP también tiene then, y no termina nunca estando en pausa
                # Dos cuadros del navegador: en el primero se dibuja y en el segundo ya está
                b.run(f"(async () => {{ const r = dibujar({n / a.fps}); if (r instanceof Promise) await r; await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))); }})()")
                yield io.BytesIO(base64.b64decode(b.ask("Page.captureScreenshot", format="png", optimizeForSpeed=True)["data"]))
                if sys.stderr.isatty():
                    print(f"\r{n + 1}/{count} cuadros", end="\n" if n + 1 == count else "", file=sys.stderr, flush=True)

        save(drawn(), a)
    finally:
        b.close()
    return check(a.salida)


def frames(file):
    """Cada cuadro con el segundo en que empieza y lo que dura."""
    from PIL import Image
    with Image.open(file) as i:
        at = 0
        for n in range(getattr(i, "n_frames", 1)):
            i.seek(n)
            i.load()
            lasts = i.info.get("duration", 0)
            yield i.convert("RGBA"), at / 1000, lasts
            at += lasts


def check(file):
    """Dice si sirve para lo que dice su nombre. Devuelve si está bien."""
    kind = Path(file).stem
    bad, notes = [], []
    covers, size, count, end, fast, alphas = None, None, 0, 0, 0, []
    started = time.time()
    for picture, at, lasts in frames(file):
        low, high = picture.getchannel("A").getextrema()
        alphas.append((low, high))
        if low == 255 and covers is None:
            covers = at
        size, count, end = picture.size, count + 1, at + lasts / 1000
        fast += lasts <= 10
    reading = time.time() - started
    weight = Path(file).stat().st_size
    print(f"{file}: {size[0]}x{size[1]}, {count} cuadros, {end:.2f} s, {weight / 1024:.0f} KB")
    if count < 2:
        bad.append("no tiene movimiento")
    if fast:
        bad.append(f"{fast} cuadros duran 10 ms o menos, y se verían a 100 ms cada uno: usa 60 fps o menos")
    if max(size) > 1920:
        notes.append("mide más de 1920: pesa más y no se ve mejor")
    if kind in ONCE:
        shortest, longest = ONCE[kind]
        if covers is None:
            bad.append("nunca tapa toda la pantalla: el cambio se vería de golpe al final")
        else:
            print(f"  tapa todo desde {covers:.2f} s: ahí cambia lo de abajo")
            if covers == 0:
                bad.append("empieza tapando todo: aparecería de golpe")
        if alphas[-1][1] > 0:
            bad.append("el último cuadro no es transparente: al terminar desaparecería de golpe")
        if not shortest <= end <= longest:
            notes.append(f"lo normal para {kind} es de {shortest} a {longest} s")
        if weight > 8 << 20:
            notes.append("pesa más de 8 MB: prueba con --calidad 90")
    elif kind in LOOPS:
        if kind != "fondo" and alphas and min(a[0] for a in alphas) == 255:
            bad.append("no tiene transparencia")
        kept = count * size[0] * size[1] * 4
        if kept > KEEP:
            notes.append(f"abierta ocupa {kept >> 20} MB y solo se guardan {KEEP >> 20}: se leerá una y otra vez gastando procesador; hazla más chica, corta o con menos cuadros")
        if kind == "elegido" and count / max(end, 0.01) > 31:
            notes.append("a más de 30 fps gasta el doble, y está siempre en pantalla")
    else:
        notes.append("ese nombre no lo usa el modo TV (inicio, juego, regreso, salida, cargando, elegido, fondo)")
    if count > 1 and reading / count > end / count:
        notes.append("leerla tarda más que verla: podría ir a tirones")
    for what in bad:
        print("  MAL:", what)
    for what in notes:
        print("  ojo:", what)
    if not bad:
        print("  bien")
    return not bad


def sheet(a):
    """Doce momentos sobre cuadritos, para ver también lo transparente."""
    from PIL import Image, ImageDraw
    all_of_them = list(frames(a.entrada))
    total = all_of_them[-1][1] + all_of_them[-1][2] / 1000
    w, h = all_of_them[0][0].size
    wide, high = 480, max(round(480 * h / w), 1)
    paper = Image.new("RGB", (wide * 4, (high + 22) * 3), "white")
    pen = ImageDraw.Draw(paper)
    for n in range(12):
        when = total * n / 11
        picture = [p for p, at, _ in all_of_them if at <= when + 1e-6][-1].resize((wide, high))
        x, y = n % 4 * wide, n // 4 * (high + 22)
        for cx in range(0, wide, 16):
            for cy in range(0, high, 16):
                if (cx + cy) // 16 % 2:
                    pen.rectangle((x + cx, y + cy, x + cx + 15, min(y + cy + 15, y + high - 1)), fill="#CCCCCC")
        paper.paste(picture, (x, y), picture)
        pen.text((x + 6, y + high + 5), f"{when:.2f} s", fill="black")
    paper.save(a.salida)
    print(a.salida)
    return True


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(dest="what", required=True)
    m = s.add_parser("hacer", help="de HTML, o de una carpeta de PNG, a WebP con transparencia")
    m.add_argument("entrada")
    m.add_argument("salida")
    for name, kind, usual in [("--fps", int, 60), ("--dur", float, 0), ("--ancho", int, 1280), ("--alto", int, 720), ("--calidad", int, 100)]:
        m.add_argument(name, type=kind, default=usual)
    r = s.add_parser("revisar", help="dice si sirven")
    r.add_argument("archivos", nargs="+")
    h = s.add_parser("hoja", help="doce momentos en una imagen")
    h.add_argument("entrada")
    h.add_argument("salida")
    a = p.parse_args()
    good = make(a) if a.what == "hacer" else sheet(a) if a.what == "hoja" else all([check(f) for f in a.archivos])
    sys.exit(0 if good else 1)


if __name__ == "__main__":
    main()
