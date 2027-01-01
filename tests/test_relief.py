"""End-to-end tests for the 3D relief renderer (crates/relief).

`just test-e2e` builds crates/relief/pkg. The tests run on Chromium's software
WebGL (no GPU in CI). `start()` itself refuses a software renderer (it would
run at a few frames per second on a full page), so the pages here drop that
one context attribute; the refusal and the 2D fallback have their own tests.
"""

import os
import socket
import subprocess
import time

import pytest
from playwright.sync_api import Page

from conftest import REPO_ROOT

RELIEF_PORT = int(os.environ.get("E2E_RELIEF_PORT", "8767"))
# crates/ is served, not crates/relief/: the demo page falls back to ../embed/pkg.
RELIEF_URL = f"http://localhost:{RELIEF_PORT}/relief"

# Let start() take the software renderer.
ALLOW_SOFTWARE = """
const get = HTMLCanvasElement.prototype.getContext;
HTMLCanvasElement.prototype.getContext = function (type, attributes) {
    return get.call(this, type, type === 'webgl2' ? {} : attributes);
};
"""

# No WebGL2 at all.
NO_WEBGL2 = """
const get = HTMLCanvasElement.prototype.getContext;
HTMLCanvasElement.prototype.getContext = function (type, attributes) {
    return type === 'webgl2' ? null : get.call(this, type, attributes);
};
"""

# `shot(sync)`: the canvas's pixels. A WebGL canvas can only be read in the
# task that drew it: in the next animation frame, after the renderer's own
# callback, or at once (`sync`) after a call that draws.
# `differing(pixels, rgba)`: how many pixels are not `rgba`, and their box.
API_PAGE = """<!doctype html><html><body style="margin:0">
<canvas id="c" style="width:400px;height:300px;display:block"></canvas>
<script>
window.__rafRuns = 0;
const raf = window.requestAnimationFrame.bind(window);
window.requestAnimationFrame = (cb) => raf((t) => { window.__rafRuns++; cb(t); });
window.shot = async (sync) => {
    if (!sync) await new Promise((resolve) => requestAnimationFrame(resolve));
    const c = document.getElementById('c');
    window.__copy ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    const ctx = window.__copy;
    ctx.canvas.width = c.width; ctx.canvas.height = c.height;
    ctx.clearRect(0, 0, c.width, c.height);
    ctx.drawImage(c, 0, 0);
    return ctx.getImageData(0, 0, c.width, c.height);
};
window.differing = (pixels, rgba) => {
    const d = pixels.data;
    let count = 0, left = 1e9, top = 1e9, right = -1, bottom = -1;
    for (let i = 0; i < d.length; i += 4) {
        if ([0, 1, 2, 3].every((k) => Math.abs(d[i + k] - rgba[k]) <= 3)) continue;
        const x = (i / 4) % pixels.width, y = Math.floor(i / 4 / pixels.width);
        count++;
        left = Math.min(left, x); right = Math.max(right, x);
        top = Math.min(top, y); bottom = Math.max(bottom, y);
    }
    return { count, left, top, right, bottom };
};
</script>
<script type="module">
import init, * as R from "./pkg/langton_relief.js";
await init();
window.R = R;
</script></body></html>"""

# Fast, no fade, no ramp-up. The default background is #1E1E1E.
FAST = "speedupFrames: 0, finalSpeed: 20, alphaRetention: 255"
BACKGROUND = "[30, 30, 30, 255]"


def _port_open(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.settimeout(0.1)
        return s.connect_ex(("localhost", port)) == 0


@pytest.fixture(scope="session")
def relief_server():
    """Serve crates/ (same xdist-friendly reuse logic as http_server)."""
    for _ in range(10):
        if _port_open(RELIEF_PORT):
            yield RELIEF_URL
            return
        time.sleep(0.05)
    proc = subprocess.Popen(
        ["python3", "-m", "http.server", str(RELIEF_PORT), "--directory", str(REPO_ROOT / "crates")],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    for _ in range(20):
        if _port_open(RELIEF_PORT):
            break
        time.sleep(0.1)
    else:
        proc.kill()
        raise RuntimeError("HTTP server did not start in time")
    yield RELIEF_URL


def _open(browser, init_script: str):
    # A small page: software WebGL is slow on a large one.
    ctx = browser.new_context(viewport={"width": 640, "height": 480})
    pg = ctx.new_page()
    pg._problems = []
    # Reading a software-rendered canvas back logs a driver performance note.
    pg.on(
        "console",
        lambda m: "GPU stall due to ReadPixels" in m.text or pg._problems.append(f"[{m.type}] {m.text}"),
    )
    pg.on("pageerror", lambda e: pg._problems.append(str(e)))
    pg.add_init_script(init_script)
    return ctx, pg


@pytest.fixture
def relief(browser, relief_server):
    """Page with the relief module loaded as `R` and a 400x300 canvas `c`."""
    ctx, pg = _open(browser, ALLOW_SOFTWARE)
    pg.route(f"{relief_server}/api-test.html", lambda route: route.fulfill(body=API_PAGE, content_type="text/html"))
    pg.goto(f"{relief_server}/api-test.html")
    pg.wait_for_function("() => window.R !== undefined", timeout=10_000)
    if not pg.evaluate("!!document.createElement('canvas').getContext('webgl2')"):
        ctx.close()
        pytest.skip("this Chromium has no WebGL2, not even in software")
    yield pg
    ctx.close()
    assert not pg._problems, "Console messages:\n" + "\n".join(pg._problems)


def drawn(page: Page, sync: bool = False, background: str = BACKGROUND) -> dict:
    """Pixels that are not the background."""
    return page.evaluate(f"async () => differing(await shot({str(sync).lower()}), {background})")


def test_relief_draws_the_grid_in_webgl(relief: Page):
    """start() takes a WebGL2 context, sizes the canvas, and the cells the
    ants visit show up; the grid has the 2D embed's columns."""
    relief.evaluate(f"window.h = R.start(c, {{ {FAST}, initialSteps: 500 }})")
    assert relief.evaluate("h !== null && c.getContext('2d') === null && !!c.getContext('webgl2')")
    assert relief.evaluate("[c.width, c.height]") == [400, 300]
    assert relief.evaluate("h.antCount()") == 2
    size = relief.evaluate("h.gridSize()")
    # 400 / 20 columns; the rows of the tilted grid, a few of them below the canvas.
    assert size["cols"] == 20 and 15 <= size["rows"] <= 24, size
    first = drawn(relief)
    assert first["count"] > 500, first
    relief.wait_for_timeout(300)
    assert drawn(relief)["count"] != first["count"], "not drawing while running"
    # Nothing but the canvas's size attributes was touched.
    assert relief.evaluate("c.getAttribute('style')") == "width:400px;height:300px;display:block"
    assert relief.evaluate("document.body.children.length") == 3


def test_relief_handle_lifecycle(relief: Page):
    """Same handle as the 2D embed: pause, resume, ants, destroy."""
    relief.evaluate(f"window.h = R.start(c, {{ {FAST} }})")
    relief.evaluate("h.spawnAnt(50, 50); h.spawnAnt(200, 150); h.spawnAnt(390, 290)")
    assert relief.evaluate("h.antCount()") == 5
    relief.evaluate("h.setMaxAnts(3)")
    assert relief.evaluate("h.antCount()") == 3
    relief.evaluate("h.spawnAnt(-5, 10); h.spawnAnt(10, NaN); h.spawnAnt(4000, 10); h.spawnAnt(10, 4000)")
    assert relief.evaluate("h.antCount()") == 3, "points outside the canvas are ignored"

    relief.evaluate("h.pause(); h.pause()")
    runs = relief.evaluate("__rafRuns")
    relief.wait_for_timeout(300)
    assert relief.evaluate("__rafRuns") == runs, "frames ran while paused"
    relief.evaluate("h.resume(); h.resume()")
    relief.wait_for_timeout(300)
    assert relief.evaluate("__rafRuns") > runs, "no frames after resume"

    relief.evaluate("h.destroy()")
    runs = relief.evaluate("__rafRuns")
    relief.wait_for_timeout(300)
    assert relief.evaluate("__rafRuns") == runs, "rAF callbacks after destroy"
    relief.evaluate("h.pause(); h.resume(); h.spawnAnt(10, 10); h.setMaxAnts(3); h.setColors({}); h.destroy()")
    assert relief.evaluate("[h.antCount(), h.gridSize().cols, h.gridSize().rows]") == [0, 0, 0]
    assert relief.evaluate("c.isConnected && [c.width, c.height]") == [400, 300]


def test_relief_spawn_lands_under_the_pointer(relief: Page):
    """spawnAnt() takes CSS px of the canvas: with the tilt and the
    perspective the cell under a point is not the 2D one (7 columns away at
    the bottom right of this canvas)."""
    relief.evaluate("c.style.width = '1200px'; c.style.height = '800px'")
    relief.evaluate(f"window.h = R.start(c, {{ {FAST}, ants: 0, finalSpeed: 1 }})")
    relief.evaluate("h.spawnAnt(1150, 760)")
    relief.wait_for_timeout(150)
    relief.evaluate("h.pause()")
    box = relief.evaluate(f"async () => {{ h.setColors({{}}); return differing(await shot(true), {BACKGROUND}); }}")
    assert box["count"] > 0, "the ant drew nothing"
    # A few steps around the point: within 4 cells (26px each down there).
    assert 1150 - 110 < box["left"] and box["right"] < 1150 + 110, box
    assert 760 - 110 < box["top"] and box["bottom"] < 760 + 110, box


def test_relief_colors_and_seed_while_paused(relief: Page):
    """setColors() and seed() redraw at once on a paused animation; a
    transparent background leaves the canvas clear."""
    relief.evaluate(f"window.h = R.start(c, {{ {FAST}, ants: 0 }})")
    relief.evaluate("h.pause()")
    red = "[255, 0, 0, 255]"
    relief.evaluate("h.setColors({ background: '#ff0000' })")
    empty = relief.evaluate(f"async () => {{ h.setColors({{}}); return differing(await shot(true), {red}); }}")
    assert empty["count"] == 0, empty

    # A 3x2 block of cells, top-left corner at cell (4, 2): 60x40 px there, raised a little.
    seeded = relief.evaluate(
        "async () => { h.seed(new Uint8Array([1, 1, 1, 1, 1, 1]), 3, 2, 4, 2);"
        f" return differing(await shot(true), {red}); }}"
    )
    assert seeded["count"] > 1500, seeded
    assert 74 <= seeded["left"] <= 82 and 135 <= seeded["right"] <= 143, seeded
    assert 25 <= seeded["top"] <= 40 and 65 <= seeded["bottom"] <= 80, seeded
    assert relief.evaluate("h.antCount()") == 0
    # Out of the grid, and a cell that is already on: ignored.
    relief.evaluate("h.seed(new Uint8Array([1]), 1, 1, -1, 0); h.seed(new Uint8Array([1]), 1, 1, 4, 2)")

    # Invalid colours keep the palette; a translucent background shows the page.
    relief.evaluate("h.setColors({ background: 'nonsense', light: 42 }); h.setColors(null); h.setColors()")
    same = relief.evaluate(f"async () => {{ h.setColors({{}}); return differing(await shot(true), {red}); }}")
    assert same == seeded
    clear = relief.evaluate(
        "async () => { h.setColors({ background: 'transparent', antLightness: 0.5 });"
        " return differing(await shot(true), [0, 0, 0, 0]); }"
    )
    assert abs(clear["count"] - seeded["count"]) < 200, (clear, seeded)


def test_relief_resize_keeps_state(relief: Page):
    """The canvas follows its CSS size (ResizeObserver) without a restart."""
    relief.evaluate(f"window.h = R.start(c, {{ {FAST}, initialSteps: 300, startX: 0.2, startY: 0.2 }})")
    relief.evaluate("h.pause()")
    before = relief.evaluate(f"async () => {{ h.setColors({{}}); return differing(await shot(true), {BACKGROUND}); }}")
    relief.evaluate("c.style.width = '620px'; c.style.height = '410px'")
    relief.wait_for_function("() => c.width === 620 && c.height === 410", timeout=5_000)
    size = relief.evaluate("h.gridSize()")
    assert size["cols"] == 31 and size["rows"] > 20, size
    after = relief.evaluate(f"async () => {{ h.setColors({{}}); return differing(await shot(true), {BACKGROUND}); }}")
    # Anchored at the top: the cells of the first rows stay where they were.
    assert after["count"] > 0 and abs(after["top"] - before["top"]) <= 2, (before, after)
    assert relief.evaluate("h.antCount()") == 2


def test_relief_refuses_a_software_renderer(browser, relief_server):
    """Unpatched page on software WebGL: start() returns null and leaves the
    canvas alone."""
    ctx, pg = _open(browser, "")
    pg.route(f"{relief_server}/api-test.html", lambda route: route.fulfill(body=API_PAGE, content_type="text/html"))
    pg.goto(f"{relief_server}/api-test.html")
    pg.wait_for_function("() => window.R !== undefined", timeout=10_000)
    renderer = pg.evaluate(
        "(() => { const gl = document.createElement('canvas').getContext('webgl2');"
        " const info = gl && gl.getExtension('WEBGL_debug_renderer_info');"
        " return gl ? String(gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER)) : ''; })()"
    )
    if renderer and "SwiftShader" not in renderer and "llvmpipe" not in renderer:
        ctx.close()
        pytest.skip(f"hardware WebGL here: {renderer}")
    assert pg.evaluate("R.start(c, {})") is None
    assert pg.evaluate("[c.width, c.height]") == [300, 150]
    assert pg.evaluate("!!c.getContext('2d')"), "the canvas is still free for a 2D context"
    ctx.close()
    assert not pg._problems, "Console messages:\n" + "\n".join(pg._problems)


def test_relief_falls_back_without_webgl2(browser, relief_server):
    """No WebGL2: start() returns null, and the demo page's host pattern
    starts the 2D embed on the same canvas."""
    ctx, pg = _open(browser, NO_WEBGL2)
    pg.goto(f"{relief_server}/?bare&initialSteps=500")
    pg.wait_for_function("() => window.ants !== undefined", timeout=10_000)
    assert pg.evaluate("document.querySelector('#renderer').textContent") == "2D fallback"
    assert pg.evaluate("ants.antCount()") == 2
    canvas = "document.querySelector('#background')"
    assert pg.evaluate(f"!!{canvas}.getContext('2d')")
    # The 2D embed drew the 500 initial steps (light page: #f6f5f1).
    drawn_2d = pg.evaluate(
        f"(() => {{ const c = {canvas}; const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;"
        " let n = 0; for (let i = 0; i < d.length; i += 4) n += d[i] !== 246 || d[i + 1] !== 245 || d[i + 2] !== 241;"
        " return n; })()"
    )
    assert drawn_2d > 1000, drawn_2d
    ctx.close()
    assert not pg._problems, "Console messages:\n" + "\n".join(pg._problems)


def test_relief_demo_page(browser, relief_server):
    """The demo page runs the relief and switches theme."""
    ctx, pg = _open(browser, ALLOW_SOFTWARE)
    pg.goto(f"{relief_server}/?theme=dark")
    pg.wait_for_function("() => window.ants !== undefined", timeout=10_000)
    if not pg.evaluate("!!document.createElement('canvas').getContext('webgl2')"):
        ctx.close()
        pytest.skip("this Chromium has no WebGL2, not even in software")
    assert pg.evaluate("document.querySelector('#renderer').textContent") == "WebGL2 relief"
    pg.click("#theme")
    assert pg.evaluate("document.body.className") == "light"
    pg.click("#pause")
    assert pg.evaluate("ants.antCount()") == 2
    ctx.close()
    assert not pg._problems, "Console messages:\n" + "\n".join(pg._problems)


def test_relief_demo_css_alternative(browser, relief_server):
    """`?css`: the demo page runs the 2D embed on a canvas tilted with CSS
    (no relief module), and a click still lands on the canvas."""
    ctx, pg = _open(browser, "")
    requests = []
    pg.on("request", lambda r: requests.append(r.url))
    pg.goto(f"{relief_server}/?css&initialSteps=500")
    pg.wait_for_function("() => window.ants !== undefined", timeout=10_000)
    assert pg.evaluate("document.querySelector('#renderer').textContent") == "2D embed tilted with CSS"
    assert not any("langton_relief" in url for url in requests), requests
    canvas = "document.querySelector('#background')"
    assert "matrix3d" in pg.evaluate(f"getComputedStyle({canvas}).transform")
    assert pg.evaluate(f"!!{canvas}.getContext('2d')")
    pg.mouse.click(pg.evaluate("innerWidth") * 0.7, pg.evaluate("innerHeight") * 0.8)
    assert pg.evaluate("ants.antCount()") == 3
    ctx.close()
    assert not pg._problems, "Console messages:\n" + "\n".join(pg._problems)


def test_relief_glue_has_no_location_or_history():
    """Like the slim embed, the relief glue never references location or history."""
    glue = (REPO_ROOT / "crates" / "relief" / "pkg" / "langton_relief.js").read_text()
    for word in ("location", "history", "pushState", "replaceState"):
        assert word not in glue, word
