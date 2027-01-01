"""End-to-end tests for worker rendering (crates/embed/worker).

`start()` of start-worker.js has the contract of the main-thread `start()`, but
draws asynchronously: pixels are polled. The `mode` tests run in the worker, on
the main thread through the fallback, and with the plain main-thread entry.
"""

import pytest
from playwright.sync_api import Page, expect

from test_embed import (  # noqa: F401 (embed_server is a fixture)
    API_PAGE,
    COLOURED,
    HASH,
    PIXEL,
    embed_server,
    hash_,
    load_embed,
)

WORKER_PAGE = API_PAGE.replace(
    'import init, * as L from "./pkg/langton_embed.js";\nawait init();',
    'import * as L from "./pkg/start-worker.js";',
)
assert WORKER_PAGE != API_PAGE

NO_OFFSCREEN = "delete HTMLCanvasElement.prototype.transferControlToOffscreen"
STILL = "{ ants: 0, cellSize: 10, cellBorder: 0, speedupFrames: 0, finalSpeed: 0, alphaRetention: 255 }"
FAST = "{ speedupFrames: 0, finalSpeed: 20, alphaRetention: 255 }"
BG = [30, 30, 30, 255]


def load(page: Page, base: str, mode: str = "worker") -> None:
    if mode == "fallback":
        page.add_init_script(NO_OFFSCREEN)
    body = API_PAGE if mode == "main" else WORKER_PAGE
    page.route(f"{base}/worker-test.html", lambda r: r.fulfill(body=body, content_type="text/html"))
    page.goto(f"{base}/worker-test.html")
    page.wait_for_function("() => window.L !== undefined", timeout=10_000)


def wait_pixel(page: Page, x: int, y: int, rgba: list, same: bool = True) -> None:
    op = "===" if same else "!=="
    page.wait_for_function(
        f"([x, y, want]) => ({PIXEL})(['c', x, y]).join() {op} want",
        arg=[x, y, ",".join(map(str, rgba))],
        timeout=10_000,
    )


def wait_change(page: Page, before: int) -> None:
    page.wait_for_function(f"(h) => ({HASH})('c') !== h", arg=before, timeout=10_000)


modes = pytest.mark.parametrize("mode", ["worker", "fallback", "main"])


@modes
def test_same_contract_in_every_mode(page: Page, embed_server, mode):  # noqa: F811
    """Calls made right after start() count at once and are all applied."""
    load(page, embed_server, mode)
    page.evaluate(f"window.h = L.start(c, {STILL})")
    assert page.evaluate("h.gridSize()") == {"cols": 40, "rows": 30}
    counts = page.evaluate(
        """() => {
            const n = [h.antCount()];
            const step = (f) => { f(); n.push(h.antCount()); };
            step(() => h.spawnAnt(10, 10));
            step(() => h.spawnAnt(399, 299));
            for (const [x, y] of [[-1, 10], [10, 300], [400, 10], [NaN, 1]]) step(() => h.spawnAnt(x, y));
            step(() => h.setMaxAnts(1));
            step(() => h.spawnAnt(20, 20));
            step(() => h.setMaxAnts(0));
            step(() => h.spawnAnt(20, 20));
            return n;
        }"""
    )
    assert counts == [0, 1, 2, 2, 2, 2, 2, 1, 1, 0, 0]
    page.evaluate("h.seed(new Uint8Array([1, 0, 0, 1]), 2, 2, 5, 5)")
    wait_pixel(page, 55, 55, BG, same=False)
    wait_pixel(page, 65, 65, BG, same=False)
    assert page.evaluate(PIXEL, ["c", 65, 55]) == BG
    page.evaluate("h.setColors({ background: 'rgb(0 16 32)', cellOff: 'nonsense', border: 42 })")
    wait_pixel(page, 3, 3, [0, 16, 32, 255])
    # Resize: followed, cells and ants kept, the new area has the background.
    page.evaluate("c.style.width = '600px'; c.style.height = '450px'")
    page.wait_for_function("() => c.width === 600 && c.height === 450", timeout=10_000)
    wait_pixel(page, 590, 440, [0, 16, 32, 255])
    wait_pixel(page, 55, 55, [0, 16, 32, 255], same=False)
    assert page.evaluate("h.gridSize()") == {"cols": 60, "rows": 45}
    page.evaluate("h.destroy(); h.spawnAnt(1, 1); h.pause(); h.setColors({}); h.destroy()")
    assert page.evaluate("[h.antCount(), h.gridSize().cols]") == [0, 0]
    assert page.evaluate("__history") == []


@modes
def test_initial_steps_and_options(page: Page, embed_server, mode):  # noqa: F811
    load(page, embed_server, mode)
    page.evaluate(
        "window.h = L.start(c, { ants: 3, cellSize: '4', cellBorder: 0, initialSteps: 20000, startX: 0.5,"
        " startY: 0.5, finalSpeed: 0, alphaRetention: 255, colors: { background: '#0a141e' } })"
    )
    page.wait_for_function(f"() => ({COLOURED})('c').length > 4000", timeout=10_000)
    assert page.evaluate("h.antCount()") == 3
    assert page.evaluate(PIXEL, ["c", 1, 1]) == [10, 20, 30, 255]
    page.evaluate("h.destroy()")


def test_worker_lifecycle_off_the_main_thread(page: Page, embed_server):  # noqa: F811
    load(page, embed_server)
    page.evaluate("window.__mutations = []")
    page.evaluate(f"window.h = L.start(c, {FAST})")
    page.wait_for_function("() => c.width === 400", timeout=10_000)
    first = hash_(page)
    wait_change(page, first)
    assert len(page.workers) == 1
    # `wait_for_function` polls with requestAnimationFrame: count without it.
    runs = page.evaluate("__rafRuns")
    page.wait_for_timeout(300)
    assert page.evaluate("__rafRuns") == runs, "frames ran on the main thread"

    page.evaluate("h.pause(); h.pause()")
    page.wait_for_timeout(300)  # the frames in flight
    paused = hash_(page)
    page.wait_for_timeout(400)
    assert hash_(page) == paused, "pixels changed while paused"
    page.evaluate("h.resume(); h.resume()")
    wait_change(page, paused)

    page.evaluate("h.destroy()")
    page.wait_for_timeout(200)
    assert page.workers == [], "worker still alive after destroy()"
    destroyed = hash_(page)
    page.wait_for_timeout(300)
    assert hash_(page) == destroyed
    with pytest.raises(Exception, match="already handed to a worker"):
        page.evaluate("L.start(c)")
    assert page.evaluate("__mutations") == []


def test_worker_destroy_before_it_is_ready(page: Page, embed_server):  # noqa: F811
    """The canvas was never handed over, so it can be used again."""
    load(page, embed_server)
    page.evaluate("L.start(c).destroy()")
    page.wait_for_timeout(500)
    assert page.workers == []
    page.evaluate(f"window.h = L.start(c, {FAST})")
    page.wait_for_function("() => c.width === 400", timeout=10_000)
    page.evaluate("h.destroy()")


@pytest.mark.parametrize("cause", ["worker_reports_no", "canvas_has_context"])
def test_worker_falls_back(page: Page, embed_server, cause):  # noqa: F811
    load(page, embed_server)
    if cause == "worker_reports_no":
        page.route("**/worker.js", lambda r: r.fulfill(body="postMessage(false)", content_type="text/javascript"))
    else:
        page.evaluate("c.getContext('2d')")
    page.evaluate(f"window.h = L.start(c, {FAST}); h.spawnAnt(50, 50)")
    page.wait_for_function("() => __rafRuns > 2", timeout=10_000)
    wait_change(page, hash_(page))
    assert page.evaluate("h.antCount()") == 3
    assert page.workers == []
    page.evaluate("h.destroy()")


# --- debug panel ---------------------------------------------------------------


def steps(page: Page) -> int:
    return int(page.locator(".DebugUI-step-counter").inner_text().split()[1])


@pytest.mark.parametrize("mode", ["worker", "fallback"])
def test_debug_panel_controls_the_animation(page: Page, embed_server, mode):  # noqa: F811
    if mode == "fallback":
        page.add_init_script(NO_OFFSCREEN)
    load_embed(
        page,
        embed_server,
        "?debug&speedup_frames=0&final_speed=50&alpha_retention=255&common_cell_color=%23102030&cell_size=10",
    )
    expect(page.locator(".DebugUI-root-box")).to_be_visible()
    page.evaluate("document.querySelector('canvas').id = 'c'; document.body.style.margin = 0")
    wait_pixel(page, 3, 3, [16, 32, 48, 255])
    assert len(page.workers) == (1 if mode == "worker" else 0)
    page.wait_for_function(
        "() => +document.querySelector('.DebugUI-step-counter').textContent.split(' ')[1] > 1000", timeout=10_000
    )

    def value(name: str):
        row = page.locator(".DebugUI-param-container", has_text=name)
        return row.locator("input[type=number]")

    # A live parameter: the animation stops, without restarting.
    value("final speed").fill("0")
    value("final speed").press("Enter")
    page.wait_for_timeout(400)
    frozen = steps(page)
    assert frozen > 1000
    page.wait_for_timeout(300)
    assert steps(page) == frozen
    still = hash_(page)
    page.get_by_text("Clear canvas").dispatch_event("click")
    wait_change(page, still)
    assert page.evaluate(COLOURED.replace("(d[i] === d[i + 1]", "(d[i] === 16 && d[i + 1] === 32 || d[i] === d[i + 1]"), "c") == []
    # A parameter that restarts.
    value("start x").fill("0.2")
    value("start x").press("Enter")
    page.wait_for_function("() => document.querySelector('.DebugUI-step-counter').textContent === 'Steps: 0'")
    value("final speed").fill("50")
    value("final speed").press("Enter")
    page.wait_for_function(
        "() => +document.querySelector('.DebugUI-step-counter').textContent.split(' ')[1] > 100", timeout=10_000
    )
    assert "final_speed=50" in page.url and "start_x=0.2" in page.url


def test_debug_panel_full_restart_resizes(page: Page, embed_server):  # noqa: F811
    """Fullscreen makes a `Full` restart: the transferred canvas is kept and resized."""
    load_embed(page, embed_server, "?debug&speedup_frames=0&final_speed=50")
    page.wait_for_function("() => document.querySelector('canvas').width === innerWidth")
    page.set_viewport_size({"width": 900, "height": 500})
    page.evaluate("Element.prototype.requestFullscreen = async () => {}")
    page.locator(".DebugUI-title-line button").first.dispatch_event("click")
    page.wait_for_function("() => document.querySelector('canvas').width === 900", timeout=10_000)
    assert page.locator("canvas").count() == 1
