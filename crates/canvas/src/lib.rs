use common::{get_canvas_parent, window};
use debug_ui::Param;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen_futures::JsFuture;
use web_sys::{console::warn_1, wasm_bindgen::prelude::*};
// `*_throw` instead of `unwrap`/`expect` on JS results: no `Debug` formatting of
// `JsValue`, which keeps `debugString` out of the JS glue of the slim embed build.

#[wasm_bindgen(inline_js = "
export function batch_fill_rects(ctx, data) {
    const len = data.length;
    let i = 0;
    while (i < len) {
        const x = data[i];
        const y = data[i + 1];
        const w = data[i + 2];
        const h = data[i + 3];
        const r = data[i + 4];
        const g = data[i + 5];
        const b = data[i + 6];
        const a = data[i + 7];
        // Translucent colours replace what is under them instead of blending.
        if (a < 255) ctx.clearRect(x, y, w, h);
        ctx.fillStyle = 'rgba(' + r + ',' + g + ',' + b + ',' + (a / 255) + ')';
        ctx.fillRect(x, y, w, h);
        i += 8;
    }
}
// Resize the backing store (which clears it) and draw the old pixels back.
// GPU-side copy through a scratch canvas: no getImageData readback.
export function resize_keeping_pixels(c, ctx, w, h) {
    const o = new OffscreenCanvas(c.width, c.height);
    o.getContext('2d').drawImage(c, 0, 0);
    c.width = w;
    c.height = h;
    ctx.drawImage(o, 0, 0);
}
")]
extern "C" {
    fn batch_fill_rects(ctx: &web_sys::CanvasRenderingContext2d, data: &js_sys::Uint16Array);
    #[wasm_bindgen(catch)]
    fn resize_keeping_pixels(
        canvas: &web_sys::HtmlCanvasElement,
        ctx: &web_sys::CanvasRenderingContext2d,
        width: u32,
        height: u32,
    ) -> Result<(), JsValue>;
}

pub struct Canvas {
    element: web_sys::HtmlCanvasElement,
    context: web_sys::CanvasRenderingContext2d,
    /// render calls queue
    queue: Vec<DrawCall>,
    /// flat 1D dedup buffer indexed by `x * height + y`, reused each frame
    dedup_vec: Vec<Option<Color>>,
    /// indices into dedup_vec written this frame; cleared after each optimise_queue
    dedup_dirty: Vec<usize>,
    last_frame: Vec<Vec<Option<Color>>>,
    /// in pixels
    cell_size: Rc<RefCell<debug_ui::Param<usize>>>,
    /// in pixels
    cell_border_size: Rc<RefCell<debug_ui::Param<usize>>>,
    /// in cells
    width: usize,
    /// in cells
    height: usize,
    /// in cells
    screen_height: usize,
    /// in pixels
    base_screen_height: usize,
    /// in pixels
    canvas_width: usize,
    /// in pixels
    canvas_height: usize,
    last_cell_size: usize,
    /// Persistent buffer for flush, reused across frames to avoid per-frame allocation
    flush_buf: Vec<u16>,
    /// Remove the element from the DOM on drop (false for host-owned canvases)
    remove_on_drop: bool,
    /// Colour of the cell borders; `None` = the inverse of the cell's colour
    border_color: Option<Color>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        if self.remove_on_drop {
            self.element.remove();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NamedColor {
    White,
    Black,
    // TODO: the rest
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Color {
    Rgb { r: u8, g: u8, b: u8 },
    Rgba { r: u8, g: u8, b: u8, a: u8 },
    Named(NamedColor),
}
impl Color {
    // Hand-rolled instead of `format!`: keeps `core::fmt` integer/float
    // formatting out of the slim WASM build (see crates/embed).
    pub fn to_css_color(self) -> String {
        let mut s = String::with_capacity(24);
        match self {
            Color::Rgb { r, g, b } => {
                s.push('#');
                for c in [r, g, b] {
                    push_hex_u8(&mut s, c);
                }
            }
            Color::Rgba { r, g, b, a } => {
                s.push_str("rgba(");
                for c in [r, g, b] {
                    push_dec(&mut s, c as u32);
                    s.push_str(", ");
                }
                push_alpha(&mut s, a);
                s.push(')');
            }
            Color::Named(NamedColor::White) => s.push_str("white"),
            Color::Named(NamedColor::Black) => s.push_str("black"),
        }
        s
    }

    fn invert(self) -> Self {
        match self {
            Color::Rgb { r, g, b } => Color::Rgb {
                r: 255 - r,
                g: 255 - g,
                b: 255 - b,
            },
            Color::Rgba { r, g, b, a } => Color::Rgba {
                r: 255 - r,
                g: 255 - g,
                b: 255 - b,
                a, // Preserve alpha
            },
            Color::Named(NamedColor::White) => Color::Named(NamedColor::Black),
            Color::Named(NamedColor::Black) => Color::Named(NamedColor::White),
        }
    }
}

fn push_hex_u8(s: &mut String, v: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    s.push(HEX[(v >> 4) as usize] as char);
    s.push(HEX[(v & 0xF) as usize] as char);
}

fn push_dec(s: &mut String, v: u32) {
    if v >= 10 {
        push_dec(s, v / 10);
    }
    s.push((b'0' + (v % 10) as u8) as char);
}

/// `a / 255` as a CSS number with up to 6 decimals (enough for the browser to
/// recover the exact 8-bit alpha), trailing zeros trimmed.
fn push_alpha(s: &mut String, a: u8) {
    match a {
        0 => s.push('0'),
        255 => s.push('1'),
        _ => {
            let mut frac = (a as u32 * 1_000_000 + 127) / 255;
            let mut digits = 6;
            while frac.is_multiple_of(10) {
                frac /= 10;
                digits -= 1;
            }
            s.push_str("0.");
            let mut div = 10u32.pow(digits - 1);
            while div > 0 {
                s.push((b'0' + (frac / div % 10) as u8) as char);
                div /= 10;
            }
        }
    }
}

fn color_components(color: Color) -> (u8, u8, u8, u8) {
    match color {
        Color::Rgb { r, g, b } => (r, g, b, 255),
        Color::Rgba { r, g, b, a } => (r, g, b, a),
        Color::Named(NamedColor::White) => (255, 255, 255, 255),
        Color::Named(NamedColor::Black) => (0, 0, 0, 255),
    }
}

/// queued rectangle draw call
#[derive(Clone)]
struct DrawCall {
    x: usize,
    y: usize,
    color: Color,
}

impl Canvas {
    pub fn new(
        cell_border_size: Rc<RefCell<Param<usize>>>,
        cell_size: Rc<RefCell<Param<usize>>>,
    ) -> Self {
        let Some(canvas) = Self::create_canvas() else {
            panic!("Failed to get canvas!")
        };
        let Some(context) = Self::get_context(&canvas) else {
            panic!("Failed to get context 2d out of canvas!")
        };

        let base_screen_height = window()
            .inner_height()
            .unwrap_throw()
            .as_f64()
            .unwrap_throw() as usize;
        let base_screen_height = std::cmp::min(canvas.height() as usize, base_screen_height);

        Self {
            element: canvas.clone(),
            context,
            cell_size,
            canvas_width: canvas.width() as usize,
            canvas_height: canvas.height() as usize,
            base_screen_height,
            queue: vec![],
            dedup_vec: vec![],
            dedup_dirty: vec![],
            last_frame: vec![],
            cell_border_size,
            width: 0,
            height: 0,
            screen_height: 0,
            last_cell_size: 0,
            flush_buf: vec![],
            remove_on_drop: true,
            border_color: None,
        }
    }

    pub fn new_with_element(
        element: web_sys::HtmlCanvasElement,
        cell_border_size: Rc<RefCell<Param<usize>>>,
        cell_size: Rc<RefCell<Param<usize>>>,
    ) -> Self {
        let context = Self::get_context(&element).expect_throw("Failed to get context 2d");
        let base_screen_height = element.height() as usize;

        Self {
            canvas_width: element.width() as usize,
            canvas_height: element.height() as usize,
            element,
            context,
            cell_size,
            base_screen_height,
            queue: vec![],
            dedup_vec: vec![],
            dedup_dirty: vec![],
            last_frame: vec![],
            cell_border_size,
            width: 0,
            height: 0,
            screen_height: 0,
            last_cell_size: 0,
            flush_buf: vec![],
            remove_on_drop: true,
            border_color: None,
        }
    }

    /// Leave the element (and its pixels) in place when this `Canvas` is dropped.
    pub fn keep_element_on_drop(&mut self) {
        self.remove_on_drop = false;
    }

    /// Height in pixels of the visible part of a canvas taller than the screen
    /// (`screen_height()`), when this `Canvas` cannot ask the window (worker).
    pub fn set_screen_height(&mut self, pixels: usize) {
        self.base_screen_height = pixels.min(self.canvas_height);
    }

    /// Fixed colour for the cell borders (`None`: inverse of each cell's colour).
    /// Takes effect on the cells drawn from now on.
    pub fn set_border_color(&mut self, color: Option<Color>) {
        self.border_color = color;
    }

    /// Set the backing store to `width`x`height` pixels (at least 1x1) and
    /// recompute the grid. Pixels already drawn are kept where they still fit;
    /// the rest of the canvas is transparent until the next frame.
    pub fn resize(&mut self, width: usize, height: usize) {
        let (width, height) = (width.max(1), height.max(1));
        if self.last_cell_size != 0 && (width, height) == (self.canvas_width, self.canvas_height) {
            return;
        }
        if (width, height)
            != (
                self.element.width() as usize,
                self.element.height() as usize,
            )
        {
            // Changing the size clears the canvas: keep the pixels if there
            // are any. Without OffscreenCanvas (Safari < 16.4) they are lost.
            if self.last_cell_size == 0
                || resize_keeping_pixels(&self.element, &self.context, width as u32, height as u32)
                    .is_err()
            {
                self.element.set_width(width as u32);
                self.element.set_height(height as u32);
            }
        }
        self.canvas_width = width;
        self.canvas_height = height;
        self.base_screen_height = height;
        self.calculate_size();
    }

    pub fn fill_rect(&mut self, x: usize, y: usize, color: Color) {
        self.queue.push(DrawCall { x, y, color });
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn screen_height(&self) -> usize {
        self.screen_height
    }

    fn calculate_size(&mut self) {
        let cell_size = self.cell_size.borrow().get();
        self.last_cell_size = cell_size;
        self.width = (self.canvas_width as f64 / cell_size as f64).ceil() as usize;
        self.height = (self.canvas_height as f64 / cell_size as f64).ceil() as usize;
        self.screen_height = (self.base_screen_height as f64 / cell_size as f64).ceil() as usize;
        self.last_frame = vec![vec![None; self.height]; self.width];
        self.dedup_vec = vec![None; self.width * self.height];
        // Discard any queued draw calls that used the old cell dimensions.
        // Keeping stale coordinates could cause out-of-bounds access in flush().
        self.queue.clear();
    }

    fn calculate_size_if_needed(&mut self) {
        if self.cell_size.borrow().get() != self.last_cell_size {
            self.calculate_size();
            assert!(self.width > 0);
            assert!(self.height > 0);
        }
    }

    /// animation: function that renders a single frame and returns true if it is done
    pub async fn play_animation(&mut self, mut animation: impl FnMut(&mut Canvas) -> bool) {
        loop {
            // Wait for next animation frame
            let promise = web_sys::js_sys::Promise::new(&mut |resolve, _| {
                window()
                    .request_animation_frame(&resolve)
                    .expect_throw("should register `requestAnimationFrame` OK");
            });
            JsFuture::from(promise).await.unwrap_throw();

            if self.render_frame(&mut animation) {
                break;
            }
        }
    }

    /// Render one frame synchronously: resize if needed, run `frame`, flush.
    /// For callers that drive `requestAnimationFrame` themselves.
    pub fn render_frame<R>(&mut self, frame: impl FnOnce(&mut Canvas) -> R) -> R {
        self.calculate_size_if_needed();
        let ret = frame(self);
        self.flush();
        ret
    }

    pub fn clear(&mut self, color: Color) {
        // Transparent first: a translucent `color` must not blend with old pixels.
        self.context.clear_rect(
            0.0,
            0.0,
            self.canvas_width as f64,
            self.canvas_height as f64,
        );
        self.context.set_fill_style_str(&color.to_css_color());
        self.context.fill_rect(
            0.0,
            0.0,
            self.canvas_width as f64,
            self.canvas_height as f64,
        );
        // Reset last_frame so subsequent draws won't be skipped by dedup
        for col in &mut self.last_frame {
            for cell in col.iter_mut() {
                *cell = None;
            }
        }
        self.queue.clear();
    }

    pub fn fill_canvas(&mut self, retention_factor: u8, bg_color: Option<Color>) {
        // 1. Nothing else changes globalCompositeOperation on our canvas, so it is
        //    "source-over" (the default) here and gets reset to it in step 6. Not
        //    reading it back avoids a JS->WASM string copy per frame.

        // 2. Set globalCompositeOperation to "destination-in".
        let _ = self
            .context
            .set_global_composite_operation("destination-in");

        // 3. Construct the color for fading. This will make existing content fade to transparent black.
        let fade_color = Color::Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: retention_factor,
        };

        // 4. Set fill style and draw the rectangle.
        self.context.set_fill_style_str(&fade_color.to_css_color());
        self.context.fill_rect(
            0.0,
            0.0,
            self.canvas_width as f64,
            self.canvas_height as f64,
        );

        // 5. Optionally draw the background behind.
        if let Some(bg_color) = bg_color {
            let _ = self
                .context
                .set_global_composite_operation("destination-over");
            self.context.set_fill_style_str(&bg_color.to_css_color());
            self.context.fill_rect(
                0.0,
                0.0,
                self.canvas_width as f64,
                self.canvas_height as f64,
            );
        }

        // 6. Restore the default globalCompositeOperation.
        let _ = self.context.set_global_composite_operation("source-over");
    }

    fn optimise_queue(&mut self) {
        // 1. remove dupplicate draw calls to the same cell on the same frame
        for draw in &self.queue {
            if draw.x >= self.width || draw.y >= self.height {
                continue;
            }
            let idx = draw.x * self.height + draw.y;
            if self.dedup_vec[idx].is_none() {
                self.dedup_dirty.push(idx);
            }
            self.dedup_vec[idx] = Some(draw.color);
        }
        self.queue.clear();
        for &idx in &self.dedup_dirty {
            let color = self.dedup_vec[idx].take().unwrap();
            self.queue.push(DrawCall {
                x: idx / self.height,
                y: idx % self.height,
                color,
            });
        }
        self.dedup_dirty.clear();

        // 2. remove calls for unchanged cells since last frame, and drop any
        // out-of-bounds calls that may arise when cell_size changes mid-frame.
        self.queue.retain(|draw| {
            draw.x < self.last_frame.len()
                && draw.y < self.last_frame.get(draw.x).map_or(0, |col| col.len())
                && Some(draw.color) != self.last_frame[draw.x][draw.y]
        });
        // 3. order calls by color to avoid changing the pen color each call
        self.queue.sort_unstable_by_key(|draw| draw.color);
    }

    pub fn flush(&mut self) {
        self.optimise_queue();
        if self.queue.is_empty() {
            return;
        }

        let cell_size = self.cell_size.borrow().get();
        let border_size = self.cell_border_size.borrow().get();
        let border_size = if cell_size <= 2 * border_size {
            0
        } else {
            border_size
        };
        if border_size == 0 {
            let buf = &mut self.flush_buf;
            buf.clear();
            buf.reserve(self.queue.len() * 8);

            for draw_call in &self.queue {
                let DrawCall { x, y, color } = draw_call;
                let cs = cell_size as u8;
                let ix = (*x * cell_size) as u16;
                let iy = (*y * cell_size) as u16;
                let (r, g, b, a) = color_components(*color);
                buf.extend_from_slice(&[
                    ix, iy, cs as u16, cs as u16, r as u16, g as u16, b as u16, a as u16,
                ]);
                self.last_frame[*x][*y] = Some(*color);
            }

            let js_array = js_sys::Uint16Array::from(buf.as_slice());
            batch_fill_rects(&self.context, &js_array);
        } else {
            let buf = &mut self.flush_buf;
            buf.clear();
            buf.reserve(self.queue.len() * 2 * 8);

            for draw_call in &self.queue {
                let DrawCall { x, y, color } = draw_call;
                let cs = cell_size as u8;
                let ix = (*x * cell_size) as u16;
                let iy = (*y * cell_size) as u16;

                let inv = self.border_color.unwrap_or_else(|| color.invert());
                let (r, g, b, a) = color_components(inv);
                buf.extend_from_slice(&[
                    ix, iy, cs as u16, cs as u16, r as u16, g as u16, b as u16, a as u16,
                ]);

                let (r, g, b, a) = color_components(*color);
                let bs = border_size as u8;
                let inner_size = (cs - 2 * bs) as u16;
                buf.extend_from_slice(&[
                    ix + border_size as u16,
                    iy + border_size as u16,
                    inner_size,
                    inner_size,
                    r as u16,
                    g as u16,
                    b as u16,
                    a as u16,
                ]);
                self.last_frame[*x][*y] = Some(*color);
            }

            let js_array = js_sys::Uint16Array::from(buf.as_slice());
            batch_fill_rects(&self.context, &js_array);
        }
    }

    /// Full-page background canvas used by `start_langton_ant`: injects the
    /// stylesheet, creates `#langtonrs-canvas-parent` and the canvas in it,
    /// sized to the window width and the body's scroll height.
    pub fn create_canvas() -> Option<web_sys::HtmlCanvasElement> {
        let document = window().document()?;
        let parent_el = get_canvas_parent()?;
        // FIXME: style is appended multiple times
        let style = document.create_element("style").unwrap_throw();
        style.set_text_content(Some(include_str!("./style.css")));
        document
            .head()
            .unwrap_throw()
            .append_child(&style)
            .unwrap_throw();
        let canvas = document
            .create_element("canvas")
            .unwrap_throw()
            // `createElement("canvas")` always returns an HTMLCanvasElement;
            // skipping the `instanceof` check saves JS glue.
            .unchecked_into::<web_sys::HtmlCanvasElement>();
        canvas.set_id(common::HTML_ID_CANVAS);
        parent_el.prepend_with_node_1(&canvas).unwrap_throw();
        let (width, height) = Self::page_size();
        canvas.set_width(width);
        canvas.set_height(height);
        Some(canvas)
    }

    /// Size in pixels of a full-page canvas: window width, body scroll height.
    pub fn page_size() -> (u32, u32) {
        let body = window().document().unwrap_throw().body().unwrap_throw();
        let scroll_height = body.scroll_height() as u32;
        let height = if scroll_height > 0 {
            scroll_height
        } else {
            warn_1(
            &"[LANGTON][CANVAS] body.scroll_height is 0, make sure to fully initialize the page before calling start_langton_ant otherwise the canvas might get cut off at the bottom".into()
        );
            window()
                .inner_height()
                .unwrap_throw()
                .as_f64()
                .unwrap_throw() as u32
        };
        let width = window()
            .inner_width()
            .unwrap_throw()
            .as_f64()
            .unwrap_throw() as u32;
        (width, height)
    }

    fn get_context(
        canvas: &web_sys::HtmlCanvasElement,
    ) -> Option<web_sys::CanvasRenderingContext2d> {
        canvas
            .get_context("2d")
            .ok()?
            // a "2d" context is always a CanvasRenderingContext2D
            .map(JsCast::unchecked_into::<web_sys::CanvasRenderingContext2d>)
    }

    /// Set the grid to `width`x`height` cells whatever the element's size, for
    /// a caller that renders the cells itself (see [`Canvas::drain`]). Such a
    /// canvas must not be flushed or resized.
    pub fn set_grid(&mut self, width: usize, height: usize) {
        self.last_cell_size = self.cell_size.borrow().get();
        self.width = width;
        self.height = height;
        self.screen_height = height;
        self.queue.clear();
    }

    /// Hand the queued draw calls (cell x, cell y, colour), in the order they
    /// were made, to `draw` instead of drawing them, and empty the queue.
    pub fn drain(&mut self, mut draw: impl FnMut(usize, usize, Color)) {
        for call in self.queue.drain(..) {
            draw(call.x, call.y, call.color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Color, NamedColor};
    use rstest::rstest;

    #[rstest]
    #[case(Color::Named(NamedColor::Black), "black")]
    #[case(Color::Named(NamedColor::White), "white")]
    #[case(Color::Rgb{r: 255, g: 255, b: 255}, "#FFFFFF")]
    #[case(Color::Rgb{r: 1, g: 2, b: 3}, "#010203")]
    #[case(Color::Rgb{r: 0, g: 0, b: 0}, "#000000")]
    #[case(Color::Rgba{r: 1, g: 2, b: 3, a: 255}, "rgba(1, 2, 3, 1)")]
    #[case(Color::Rgb{r: 0xAB, g: 0x0C, b: 0xD9}, "#AB0CD9")]
    #[case(Color::Rgba{r: 0, g: 10, b: 255, a: 0}, "rgba(0, 10, 255, 0)")]
    #[case(Color::Rgba{r: 0, g: 0, b: 0, a: 51}, "rgba(0, 0, 0, 0.2)")]
    #[case(Color::Rgba{r: 0, g: 0, b: 0, a: 1}, "rgba(0, 0, 0, 0.003922)")]
    #[case(Color::Rgba{r: 0, g: 0, b: 0, a: 251}, "rgba(0, 0, 0, 0.984314)")]
    pub fn test_color_to_css_string(#[case] color: Color, #[case] expected_str: &str) {
        assert_eq!(color.to_css_color(), expected_str);
    }

    #[rstest]
    #[case(Color::Rgb { r: 0, g: 0, b: 0 }, Color::Rgb { r: 255, g: 255, b: 255 })]
    #[case(Color::Rgb { r: 255, g: 255, b: 255 }, Color::Rgb { r: 0, g: 0, b: 0 })]
    #[case(Color::Rgb { r: 10, g: 20, b: 30 }, Color::Rgb { r: 245, g: 235, b: 225 })]
    #[case(Color::Rgba { r: 0, g: 0, b: 0, a: 100 }, Color::Rgba { r: 255, g: 255, b: 255, a: 100 })]
    #[case(Color::Rgba { r: 255, g: 255, b: 255, a: 50 }, Color::Rgba { r: 0, g: 0, b: 0, a: 50 })]
    #[case(Color::Rgba { r: 10, g: 20, b: 30, a: 0 }, Color::Rgba { r: 245, g: 235, b: 225, a: 0 })]
    #[case(Color::Named(NamedColor::White), Color::Named(NamedColor::Black))]
    #[case(Color::Named(NamedColor::Black), Color::Named(NamedColor::White))]
    fn test_color_invert(#[case] original: Color, #[case] expected_inverted: Color) {
        assert_eq!(original.invert(), expected_inverted);
    }
}
