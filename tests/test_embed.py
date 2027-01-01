"""End-to-end tests for the slim embed build (crates/embed).

`just test-e2e` builds crates/embed/pkg (slim) and crates/embed/pkg-debug
(with the debug panel); crates/embed/index.html loads the latter on `?debug`.
"""

import socket
import subprocess
import time

import pytest
from playwright.sync_api import Page, expect

from conftest import REPO_ROOT

EMBED_PORT = 8766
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


def test_embed_draws(page: Page, embed_server):
    """Slim build: ants eventually paint cells (default speed ramp-up is slow)."""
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
        timeout=20_000,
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
