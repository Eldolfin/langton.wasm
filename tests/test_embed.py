"""End-to-end tests for the slim embed build (crates/embed).

`just test-e2e` builds crates/embed/pkg (slim) and crates/embed/pkg-debug
(with the debug panel); crates/embed/index.html loads the latter on `?debug`.
"""

import os
import socket
import subprocess
import time

import pytest
from playwright.sync_api import Page, expect

from conftest import REPO_ROOT

EMBED_PORT = int(os.environ.get("E2E_EMBED_PORT", "8766"))
EMBED_URL = f"http://localhost:{EMBED_PORT}"

# Counts requestAnimationFrame calls so liveness can be checked even while the
# default 1300-frame speed ramp-up draws next to nothing.
COUNT_RAF = """
window.__rafCalls = 0;
const raf = window.requestAnimationFrame.bind(window);
window.requestAnimationFrame = (cb) => { window.__rafCalls++; return raf(cb); };
"""


def _port_open(port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.settimeout(0.1)
        return s.connect_ex(("localhost", port)) == 0


@pytest.fixture(scope="session")
def embed_server():
    """Serve crates/embed/ (same xdist-friendly reuse logic as http_server)."""
    for _ in range(10):
        if _port_open(EMBED_PORT):
            yield EMBED_URL
            return
        time.sleep(0.05)
    proc = subprocess.Popen(
        [
            "python3",
            "-m",
            "http.server",
            str(EMBED_PORT),
            "--directory",
            str(REPO_ROOT / "crates" / "embed"),
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    for _ in range(20):
        if _port_open(EMBED_PORT):
            break
        time.sleep(0.1)
    else:
        proc.kill()
        raise RuntimeError("HTTP server did not start in time")
    yield EMBED_URL


def load_embed(page: Page, base: str, params: str = "") -> None:
    page.add_init_script(COUNT_RAF)
    page.goto(f"{base}/{params}")
    page.wait_for_selector("canvas", timeout=10_000)
    page.wait_for_timeout(300)


def test_embed_starts(page: Page, embed_server):
    """Slim build: full-page canvas, background color set, frame loop alive."""
    load_embed(page, embed_server)
    assert page.locator("canvas").count() == 1
    size = page.evaluate(
        "(() => { const c = document.querySelector('canvas'); return [c.width, innerWidth, c.height > 0]; })()"
    )
    assert size[0] == size[1] and size[2], f"unexpected canvas size {size}"
    bg = page.evaluate(
        "getComputedStyle(document.getElementById('langtonrs-canvas-parent')).backgroundColor"
    )
    assert bg == "rgb(30, 30, 30)", bg
    before = page.evaluate("window.__rafCalls")
    page.wait_for_timeout(300)
    assert page.evaluate("window.__rafCalls") > before, "animation loop is not running"


@pytest.mark.timeout(90)
def test_embed_draws(page: Page, embed_server):
    """Slim build: ants eventually paint cells (default speed ramp-up is slow)."""
    # The ramp-up makes the first step at frame 338: small canvas (cheap frames)
    # and a long timeout, or runners below 17 fps fail whatever the code does.
    page.set_viewport_size({"width": 400, "height": 300})
    load_embed(page, embed_server)
    page.wait_for_function(
        """() => {
            const c = document.querySelector('canvas');
            // Read back through a copy so the page's own canvas is not flagged
            // by Chrome's "multiple readback" console warning.
            window.__copy ??= document.createElement('canvas')
                .getContext('2d', { willReadFrequently: true });
            const ctx = window.__copy;
            ctx.canvas.width = c.width;
            ctx.canvas.height = c.height;
            ctx.drawImage(c, 0, 0);
            const d = ctx.getImageData(0, 0, c.width, c.height).data;
            for (let i = 0; i < d.length; i += 4) {
                const [r, g, b] = [d[i], d[i + 1], d[i + 2]];
                if (d[i + 3] && !(r === g && g === b)) return true;  // a colored ant cell
            }
            return false;
        }""",
        timeout=60_000,
        polling=500,
    )


def test_embed_has_no_debug_ui(page: Page, embed_server):
    """The slim artifact has no debug panel and ignores URL params."""
    load_embed(page, embed_server, "?cell_size=3")
    assert page.locator(".DebugUI-root-box").count() == 0


def test_embed_debug_artifact(page: Page, embed_server):
    """`?debug` loads the debug-enabled artifact with the interactive panel."""
    load_embed(page, embed_server, "?debug&speedup_frames=0&final_speed=50")
    expect(page.locator(".DebugUI-root-box")).to_be_visible()
    counter = page.locator(".DebugUI-step-counter")
    first = counter.inner_text()
    page.wait_for_timeout(400)
    assert counter.inner_text() != first, "step counter is not advancing"


# --- start() / Handle API ----------------------------------------------------

# Host page for the API tests: one 400x300 CSS-px canvas inside a parent, the
# module exposed as `window.L`. Installed before any page script runs:
# - counts requestAnimationFrame *callbacks* that actually run;
# - makes history.pushState/replaceState throw and records calls;
# - records every DOM mutation outside the canvas's own attributes.
API_PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>api</title>
<style>html,body{margin:0} #c{display:block;width:400px;height:300px}</style></head>
<body><div id="parent"><canvas id="c"></canvas></div><canvas id="c2" style="width:200px;height:100px"></canvas>
<script>
window.__rafRuns = 0;
const raf = window.requestAnimationFrame.bind(window);
window.requestAnimationFrame = (cb) => raf((t) => { window.__rafRuns++; cb(t); });
window.__history = [];
for (const m of ['pushState', 'replaceState']) {
  history[m] = (...a) => { window.__history.push(m); throw new Error('history.' + m); };
}
window.__mutations = [];
new MutationObserver((records) => {
  for (const r of records) {
    const canvasAttr = r.type === 'attributes' && r.target.tagName === 'CANVAS'
      && (r.attributeName === 'width' || r.attributeName === 'height');
    if (!canvasAttr) window.__mutations.push(r.type + ':' + (r.target.id || r.target.tagName) + ':' + (r.attributeName || ''));
  }
}).observe(document.documentElement, { subtree: true, childList: true, attributes: true });
</script>
<script type="module">
import init, * as L from "./pkg/langton_embed.js";
await init();
window.L = L;
</script></body></html>"""

# Pixel hash of a canvas, read through a copy (no readback warning on it).
HASH = """(id) => {
    const c = document.getElementById(id);
    window.__copy ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    const ctx = window.__copy;
    ctx.canvas.width = c.width; ctx.canvas.height = c.height;
    ctx.drawImage(c, 0, 0);
    const d = ctx.getImageData(0, 0, c.width, c.height).data;
    let h = 0;
    for (let i = 0; i < d.length; i++) h = (h * 31 + d[i]) | 0;
    return h;
}"""

# RGBA of one backing-store pixel.
PIXEL = """([id, x, y]) => {
    const c = document.getElementById(id);
    window.__copy ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    const ctx = window.__copy;
    ctx.canvas.width = c.width; ctx.canvas.height = c.height;
    ctx.drawImage(c, 0, 0);
    return Array.from(ctx.getImageData(x, y, 1, 1).data);
}"""

# Fast, no fade, no ramp-up: every step is visible and nothing changes
# on screen without a step.
FAST = "{ speedupFrames: 0, finalSpeed: 20, alphaRetention: 255 }"


def load_api(page: Page, base: str) -> None:
    page.route(f"{base}/api-test.html", lambda route: route.fulfill(body=API_PAGE, content_type="text/html"))
    page.goto(f"{base}/api-test.html")
    page.wait_for_function("() => window.L !== undefined", timeout=10_000)


def hash_(page: Page, canvas_id: str = "c") -> int:
    return page.evaluate(HASH, canvas_id)


def test_api_lifecycle(page: Page, embed_server):
    """start, spawn 3 ants, pause (no pixel change over 500ms), resume, destroy
    (canvas untouched afterwards, no further rAF callbacks), no-op after destroy."""
    load_api(page, embed_server)
    page.evaluate("window.__mutations = []")  # only what start() and the handle do
    page.evaluate(f"window.h = L.start(document.getElementById('c'), {FAST})")
    assert page.evaluate("[c.width, c.height]") == [400, 300]
    assert page.evaluate("h.antCount()") == 2
    page.evaluate("h.spawnAnt(50, 50); h.spawnAnt(200, 150); h.spawnAnt(390, 290)")
    assert page.evaluate("h.antCount()") == 5

    page.wait_for_timeout(200)
    running = hash_(page)
    page.wait_for_timeout(200)
    assert hash_(page) != running, "not drawing while running"

    page.evaluate("h.pause()")
    page.evaluate("h.pause()")  # idempotent
    paused = hash_(page)
    runs = page.evaluate("__rafRuns")
    page.wait_for_timeout(500)
    assert hash_(page) == paused, "pixels changed while paused"
    assert page.evaluate("__rafRuns") == runs, "frames ran while paused"

    page.evaluate("h.resume(); h.resume()")  # idempotent: one loop, not two
    page.wait_for_timeout(300)
    assert hash_(page) != paused, "not drawing after resume"
    before = page.evaluate("__rafRuns")
    page.wait_for_timeout(500)
    # One loop: about 30 frames in 500ms at 60Hz; two loops would double it.
    assert page.evaluate("__rafRuns") - before < 50

    page.evaluate("h.destroy()")
    destroyed = hash_(page)
    runs = page.evaluate("__rafRuns")
    page.wait_for_timeout(500)
    assert page.evaluate("__rafRuns") == runs, "rAF callbacks after destroy"
    assert hash_(page) == destroyed, "canvas pixels changed after destroy"
    assert page.evaluate("document.getElementById('c')?.isConnected") is True
    assert page.evaluate("[c.width, c.height]") == [400, 300]
    # Every method is a safe no-op afterwards.
    page.evaluate("h.pause(); h.resume(); h.spawnAnt(10, 10); h.setMaxAnts(3); h.destroy()")
    assert page.evaluate("h.antCount()") == 0
    page.wait_for_timeout(200)
    assert page.evaluate("__rafRuns") == runs
    assert hash_(page) == destroyed

    # The embed never touched history nor any element but its canvas size.
    assert page.evaluate("__history") == []
    assert page.evaluate("__mutations") == []
    assert page.evaluate("document.getElementById('c').getAttribute('style')") is None


def test_api_no_location_or_history_in_glue():
    """The shipped slim glue never references location or history."""
    glue = (REPO_ROOT / "crates" / "embed" / "pkg" / "langton_embed.js").read_text()
    for word in ("location", "history", "pushState", "replaceState"):
        assert word not in glue, word


def test_api_max_ants(page: Page, embed_server):
    """`ants` is the initial count; spawning at the max evicts the oldest;
    setMaxAnts evicts down to the new max; spawns outside the canvas are ignored."""
    load_api(page, embed_server)
    page.evaluate(f"window.h = L.start(document.getElementById('c'), {{ ...{FAST}, ants: 3 }})")
    assert page.evaluate("h.antCount()") == 3
    page.evaluate("h.spawnAnt(-1, 10); h.spawnAnt(10, 400); h.spawnAnt(401, 10); h.spawnAnt(NaN, 1)")
    assert page.evaluate("h.antCount()") == 3
    page.evaluate("h.setMaxAnts(4)")
    page.evaluate("h.spawnAnt(10, 10); h.spawnAnt(20, 20); h.spawnAnt(30, 30)")
    assert page.evaluate("h.antCount()") == 4
    page.evaluate("h.setMaxAnts(1)")
    assert page.evaluate("h.antCount()") == 1
    page.evaluate("h.setMaxAnts(0); h.spawnAnt(10, 10)")
    assert page.evaluate("h.antCount()") == 0
    page.evaluate("h.destroy()")


def test_api_spawn_coordinates(browser, embed_server):
    """spawnAnt takes CSS pixels: with devicePixelRatio 2 and a canvas whose
    backing size was set by the host, the ant still lands under the point."""
    ctx = browser.new_context(device_scale_factor=2)
    page = ctx.new_page()
    errors = []
    page.on("console", lambda m: errors.append(m.text))
    page.on("pageerror", lambda e: errors.append(str(e)))
    try:
        load_api(page, embed_server)
        assert page.evaluate("devicePixelRatio") == 2
        page.evaluate(
            "c.width = 800; c.height = 600;"
            "window.h = L.start(c, { ants: 0, cellSize: 10, cellBorder: 0, speedupFrames: 0,"
            " finalSpeed: 1, alphaRetention: 255 })"
        )
        # Backing store follows the CSS size (1 backing px per CSS px).
        assert page.evaluate("[c.width, c.height]") == [400, 300]
        bg = page.evaluate(PIXEL, ["c", 215, 115])
        page.evaluate("h.spawnAnt(215, 115)")  # cell (21, 11)
        page.wait_for_function(
            f"() => {{ const p = ({PIXEL})(['c', 215, 115]); return p.join() !== '{','.join(map(str, bg))}'; }}",
            timeout=5_000,
        )
        # No other cell than the ant's first one may have changed yet... at
        # least the one it started on is painted, and the far corner is not.
        assert page.evaluate(PIXEL, ["c", 5, 5]) == bg
        page.evaluate("h.destroy()")
    finally:
        ctx.close()
    assert not errors, errors


def test_api_initial_steps(page: Page, embed_server):
    """initialSteps are run and drawn before start() returns."""
    load_api(page, embed_server)
    page.evaluate(
        "window.h = L.start(c, { ants: 1, cellSize: 4, cellBorder: 0, initialSteps: 20000,"
        " startX: 0.5, startY: 0.5, finalSpeed: 0, alphaRetention: 255 }); h.pause()"
    )
    colored = page.evaluate(
        """() => {
            const c = document.getElementById('c');
            window.__copy ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
            const ctx = window.__copy;
            ctx.canvas.width = c.width; ctx.canvas.height = c.height;
            ctx.drawImage(c, 0, 0);
            const d = ctx.getImageData(0, 0, c.width, c.height).data;
            let n = 0;
            for (let i = 0; i < d.length; i += 4) if (!(d[i] === d[i + 1] && d[i + 1] === d[i + 2])) n++;
            return n / 16;
        }"""
    )
    # Langton's highway starts after ~10k steps: hundreds of coloured cells.
    assert colored > 300, colored
    page.evaluate("h.destroy()")


def test_api_two_canvases(page: Page, embed_server):
    """Two start() calls on two canvases are independent."""
    load_api(page, embed_server)
    page.evaluate(
        f"window.h1 = L.start(c, {FAST}); window.h2 = L.start(document.getElementById('c2'), {FAST});"
        "h2.spawnAnt(100, 50)"
    )
    assert page.evaluate("[h1.antCount(), h2.antCount()]") == [2, 3]
    page.evaluate("h1.destroy()")
    one = hash_(page, "c")
    two = hash_(page, "c2")
    page.wait_for_timeout(400)
    assert hash_(page, "c") == one
    assert hash_(page, "c2") != two, "second animation stopped with the first"
    assert page.evaluate("h2.antCount()") == 3
    page.evaluate("h2.destroy()")


def test_api_resize_keeps_state(page: Page, embed_server):
    """A CSS resize follows without restarting: pixels and ants are kept."""
    load_api(page, embed_server)
    page.evaluate(
        "window.h = L.start(c, { ants: 1, cellSize: 10, cellBorder: 0, startX: 0.1, startY: 0.1,"
        " initialSteps: 500, finalSpeed: 0, alphaRetention: 255 }); h.spawnAnt(300, 200)"
    )
    page.wait_for_timeout(100)
    before = page.evaluate(
        "(() => { const x = document.createElement('canvas'); x.width = 400; x.height = 300;"
        " x.getContext('2d').drawImage(c, 0, 0); return x.toDataURL(); })()"
    )
    page.evaluate("c.style.width = '600px'; c.style.height = '450px'")
    page.wait_for_function("() => c.width === 600 && c.height === 450", timeout=5_000)
    page.wait_for_timeout(100)
    after = page.evaluate(
        "(() => { const x = document.createElement('canvas'); x.width = 400; x.height = 300;"
        " x.getContext('2d').drawImage(c, 0, 0); return x.toDataURL(); })()"
    )
    assert after == before, "pixels of the old area changed on resize"
    assert page.evaluate("h.antCount()") == 2
    # New area gets the background, not transparent pixels.
    assert page.evaluate(PIXEL, ["c", 590, 440]) == [30, 30, 30, 255]
    # Shrink below the ant at (30, 20): still running, nothing thrown.
    page.evaluate("c.style.width = '100px'; c.style.height = '100px'; h.setMaxAnts(5)")
    page.wait_for_function("() => c.width === 100", timeout=5_000)
    page.evaluate("h.resume()")
    page.wait_for_timeout(200)
    page.evaluate("h.destroy()")


# --- setColors / options.colors ------------------------------------------------

DARK = (
    "{ background: '#131210', cellOff: '#131210', border: 'rgba(255, 255, 255, 0.12)',"
    " antSaturation: 1, antLightness: 0.6 }"
)

# Coloured (non-grey) pixels of a canvas: the cells painted by ants.
COLOURED = """(id) => {
    const c = document.getElementById(id);
    window.__copy ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    const ctx = window.__copy;
    ctx.canvas.width = c.width; ctx.canvas.height = c.height;
    ctx.drawImage(c, 0, 0);
    const d = ctx.getImageData(0, 0, c.width, c.height).data;
    const out = [];
    for (let i = 0; i < d.length; i += 4) {
        if (d[i + 3] && !(d[i] === d[i + 1] && d[i + 1] === d[i + 2])) out.push(i / 4);
    }
    return out;
}"""


def test_colors_switch_mid_run(page: Page, embed_server):
    """A palette switch repaints at once, keeps the simulation running and the
    pixels follow the new palette (a light palette and a dark one, back and forth)."""
    load_api(page, embed_server)
    page.evaluate(f"window.h = L.start(c, {{ ...{FAST}, cellSize: 10, cellBorder: 0 }})")
    page.wait_for_timeout(300)
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [30, 30, 30, 255]
    before = hash_(page)

    page.evaluate(f"h.setColors({DARK})")
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [19, 18, 16, 255]
    switched = hash_(page)
    assert switched != before
    # The simulation goes on: the canvas keeps changing and keeps the new palette.
    seen = {switched}
    for _ in range(4):
        page.wait_for_timeout(150)
        seen.add(hash_(page))
    assert len(seen) >= 4, "simulation stopped after setColors"
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [19, 18, 16, 255]
    assert page.evaluate("h.antCount()") == 2

    page.evaluate("h.setColors({ background: '#f6f5f1', cellOff: '#f6f5f1' })")
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [246, 245, 241, 255]
    page.wait_for_timeout(200)
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [246, 245, 241, 255]
    page.evaluate("h.destroy()")


def test_colors_repaint_while_paused_and_keep_state(page: Page, embed_server):
    """setColors redraws while paused, and only the colours change: the painted
    cells are the same set, recoloured; the ants are untouched."""
    load_api(page, embed_server)
    page.evaluate(
        "window.h = L.start(c, { ants: 3, cellSize: 8, cellBorder: 0, initialSteps: 4000,"
        " finalSpeed: 0, alphaRetention: 255 }); h.pause()"
    )
    reference = page.evaluate(COLOURED, "c")
    assert reference, "nothing painted"
    page.evaluate("h.setColors({ background: '#101010', antSaturation: 0.9, antLightness: 0.4 })")
    after = page.evaluate(COLOURED, "c")
    # Same cells, new colours. (Cells an ant set and another one cleared again
    # are not painted by either, and the grey cells are not "coloured".)
    assert after and set(after) <= set(reference) and len(after) > 0.5 * len(reference)
    assert page.evaluate(PIXEL, ["c", 1, 1]) == [16, 16, 16, 255]
    assert page.evaluate("h.antCount()") == 3
    page.evaluate("h.destroy()")


def test_colors_transparent_background_and_no_haze(page: Page, embed_server):
    """`background: 'transparent'` lets the page through, also with a fade;
    after a palette switch no pixel keeps a blend of the old palette."""
    load_api(page, embed_server)
    page.evaluate(
        "window.h = L.start(c, { speedupFrames: 0, finalSpeed: 30, alphaRetention: 200, cellSize: 10,"
        " cellBorder: 0, colors: { background: '#ff0000', cellOff: '#ff0000' } })"
    )
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [255, 0, 0, 255]
    page.wait_for_timeout(200)
    page.evaluate("h.setColors({ background: 'transparent', cellOff: 'transparent', border: 'transparent' })")
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [0, 0, 0, 0]
    page.wait_for_timeout(400)
    # Far from the ants (start at 0.8, 0.75): still fully transparent, not pink.
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [0, 0, 0, 0]
    assert page.evaluate(PIXEL, ["c", 20, 290]) == [0, 0, 0, 0]
    # Back to an opaque palette: the fade converges on it, never on the old red.
    page.evaluate("h.setColors({ background: '#001020', cellOff: '#001020' })")
    page.wait_for_timeout(400)
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [0, 16, 32, 255]
    page.evaluate("h.destroy()")


def test_colors_options_and_invalid_values(page: Page, embed_server):
    """`options.colors` applies from the first frame; invalid or missing fields
    keep the current value; every CSS colour syntax works."""
    load_api(page, embed_server)
    page.evaluate(
        f"window.h = L.start(c, {{ ...{FAST}, colors: {{ background: 'rgb(10 20 30)', cellOff: 'nonsense' }} }})"
    )
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [10, 20, 30, 255]
    page.evaluate("h.setColors({ background: 42, cellOff: 'var(--x)' }); h.setColors(null); h.setColors()")
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [10, 20, 30, 255]
    page.evaluate("h.setColors({ background: 'hsl(120 100% 25%)' })")
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [0, 128, 0, 255]
    page.evaluate("h.destroy(); h.setColors({ background: 'red' })")  # no-op after destroy
    assert page.evaluate(PIXEL, ["c", 3, 3]) == [0, 128, 0, 255]


def test_api_seed_bitmap(page: Page, embed_server):
    """seed() draws a 3x3 block before any ant moves, ignores out-of-range
    cells, and a seeded cell is real state: an ant stepping on it flips it off."""
    load_api(page, embed_server)
    # cellSize 10 without border: cell (cx, cy) is the pixel square at (10cx, 10cy).
    page.evaluate(
        "window.h = L.start(c, { ants: 0, cellSize: 10, cellBorder: 0, finalSpeed: 0,"
        " speedupFrames: 0, alphaRetention: 255 })"
    )
    assert page.evaluate("h.gridSize()") == {"cols": 40, "rows": 30}
    bg = page.evaluate(PIXEL, ["c", 5, 5])
    # 3x3 block with a hole (zero bytes stay off) at (6, 6), plus cells that
    # fall outside the grid (negative, or past the last column) and a short array.
    page.evaluate("h.seed(new Uint8Array([1, 2, 255, 1, 0, 1, 1, 1, 1]), 3, 3, 5, 5)")
    page.evaluate("h.seed(new Uint8Array([1, 1, 1, 1]), 2, 2, -1, -1)")  # only (0, 0) is inside
    page.evaluate("h.seed(new Uint8Array([1, 1, 1, 1]), 2, 2, 39, 29)")  # only (39, 29) is inside
    page.evaluate("h.seed(new Uint8Array([1, 1]), 4, 4, 20, 20)")  # fewer bytes than width*height
    page.wait_for_timeout(200)  # a frame or two: nothing else may move (finalSpeed 0)
    px = lambda cx, cy: page.evaluate(PIXEL, ["c", cx * 10 + 5, cy * 10 + 5])
    on = px(5, 5)
    assert on != bg
    for cx in range(5, 8):
        for cy in range(5, 8):
            assert px(cx, cy) == (bg if (cx, cy) == (6, 6) else on), (cx, cy)
    assert px(0, 0) == on and px(39, 29) == on
    assert px(20, 20) == on and px(21, 20) == on and px(22, 20) == bg
    assert px(4, 4) == bg and px(8, 8) == bg and px(1, 1) == bg and px(38, 28) == bg
    # No error, and the same cell again is a no-op.
    page.evaluate("h.seed(new Uint8Array([1]), 1, 1, 5, 5)")

    # An ant on a seeded cell treats it as on: it turns the cell off.
    page.evaluate("h.destroy()")
    page.evaluate(
        "window.h = L.start(c, { ants: 0, cellSize: 10, cellBorder: 0, finalSpeed: 1,"
        " speedupFrames: 0, alphaRetention: 255 })"
    )
    page.evaluate("h.pause(); h.seed(new Uint8Array([1]), 1, 1, 10, 10); h.resume()")
    page.wait_for_timeout(100)
    assert page.evaluate(PIXEL, ["c", 105, 105]) != bg
    page.evaluate("h.spawnAnt(105, 105)")
    page.wait_for_function(
        f"() => ({PIXEL})(['c', 105, 105]).join() === '{','.join(map(str, bg))}'",
        timeout=5_000,
    )
    page.evaluate("h.destroy(); h.seed(new Uint8Array([1]), 1, 1, 1, 1)")  # no-op afterwards
    assert page.evaluate("h.gridSize()") == {"cols": 0, "rows": 0}
