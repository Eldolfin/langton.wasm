//! Slim embed build: only Langton's ant, `canvas` and `engine`.
//!
//! No animation registry, no picker, no other animations. The interactive
//! debug panel is only compiled in with the `debug` cargo feature.
//!
//! Two entry points:
//! - [`start`]: host-controlled API. Draws on a canvas the host passes in and
//!   returns a [`Handle`]. Reads no URL, writes no history, styles nothing.
//! - [`start_langton_ant`]: legacy full-page background. Creates its own
//!   canvas and styles its parent. In the slim build it runs on the same code
//!   as `start()` (one copy of the hot loop in the WASM); with `debug` it keeps
//!   the URL-parameter driven debug panel.
//!
//! The animation loops are driven by `requestAnimationFrame` closures rather
//! than an `async` export: this keeps `wasm-bindgen-futures` (promise/microtask
//! glue) out of the JS glue.

use std::{cell::RefCell, rc::Rc};

use canvas::{Canvas, Color};
#[cfg(feature = "debug")]
use debug_ui::{DebugColor, DebugUI, ParamParam, RestartMode};
use debug_ui::{Param, StepCounter};
use engine::{RenderConfig, Simulation, SimulationRunner, SpeedConfig};
use langton::{Game, GameConfig};
use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, ResizeObserver};

// Hand-written JS instead of wasm-bindgen's generated bindings, to keep the
// glue small (see the PR for #123 for the numbers):
// - `opt` reads `options[K[i]]` as a number, NaN when absent: one numeric
//   import instead of a getter (or a JS->WASM string) per option;
// - `handle` builds the handle as a plain object over one Rust closure taking
//   an opcode (`OP_*`), instead of a `#[wasm_bindgen]` class (~800 B of glue);
// - `col` reads `options.colors[N[i]]`: a CSS colour string is normalised by a
//   2D canvas (`fillStyle` parses every syntax the browser knows, `CSS.supports`
//   rejects what it would silently ignore) and packed as `r<<24|g<<16|b<<8|a`
//   in one f64; the numbers (saturation, lightness) pass as they are; NaN when
//   absent or invalid. No colour parser in the WASM.
#[wasm_bindgen(
    inline_js = "const K='ants cellSize cellBorder alphaRetention startX startY finalSpeed speedupFrames easeInPower initialSteps'.split(' ');export function opt(o,i){const v=o==null?void 0:o[K[i]];return v==null?NaN:+v}let q;const N='background cellOff border antSaturation antLightness'.split(' ');export function col(o,i){const c=o==null?void 0:o.colors,v=c==null?void 0:c[N[i]];if(i>2)return v==null?NaN:+v;if(typeof v!='string'||!CSS.supports('color',v))return NaN;q??=document.createElement('canvas').getContext('2d',{willReadFrequently:true});q.clearRect(0,0,1,1);q.fillStyle=v;q.fillRect(0,0,1,1);const d=q.getImageData(0,0,1,1).data;return d[0]*16777216+(d[1]<<16|d[2]<<8|d[3])}export function handle(f){return{pause(){f(0)},resume(){f(1)},destroy(){f(2)},spawnAnt(x,y){f(3,x,y)},antCount(){return f(4)},setMaxAnts(n){f(5,n)},setColors(c){c={colors:c};f(6,col(c,0),col(c,1),col(c,2),col(c,3),col(c,4))},seed(b,w,h,x,y){for(let i=0;i<b.length&&i<w*h;i++)b[i]&&f(7,x+i%w,y+(i/w|0))},gridSize(){return{cols:f(8),rows:f(9)}}}}"
)]
extern "C" {
    fn opt(options: &JsValue, index: u32) -> f64;
    fn handle(op: &JsValue) -> JsValue;
    fn col(options: &JsValue, index: u32) -> f64;
}

/// `start()` options; defaults are the ones of `start_langton_ant()`.
struct Options {
    ants: usize,
    cell_size: usize,
    cell_border: usize,
    alpha_retention: u8,
    start_x: f32,
    start_y: f32,
    final_speed: f64,
    speedup_frames: usize,
    ease_in_power: f64,
    initial_steps: u64,
    /// `colors`: background, cellOff, border, antSaturation, antLightness
    /// (NaN = default).
    colors: [f64; 5],
}

impl Options {
    /// Read from a JS object. Missing, `null` or non-numeric fields get the
    /// default, numbers are clamped to a sane range.
    fn read(options: &JsValue) -> Self {
        let get = |index: u32, default: f64, min: f64, max: f64| {
            let v = opt(options, index);
            // Not `f64::clamp`: its assert formats floats (~12KB of WASM).
            if v.is_nan() {
                default
            } else {
                v.max(min).min(max)
            }
        };
        Self {
            ants: get(0, 2.0, 0.0, 1e5) as usize,
            cell_size: get(1, 20.0, 1.0, 255.0) as usize,
            cell_border: get(2, 1.0, 0.0, 127.0) as usize,
            alpha_retention: get(3, 251.0, 0.0, 255.0) as u8,
            start_x: get(4, 0.8, 0.0, 1.0) as f32,
            start_y: get(5, 0.75, 0.0, 1.0) as f32,
            final_speed: get(6, 0.2, 0.0, 1e6),
            speedup_frames: get(7, 1300.0, 0.0, 1e9) as usize,
            ease_in_power: get(8, 2.5, 0.0, 100.0),
            initial_steps: get(9, 0.0, 0.0, 1e9) as u64,
            colors: std::array::from_fn(|i| col(options, i as u32)),
        }
    }
}

/// Start the animation on a host-provided `canvas` and return its handle:
/// `{ pause(), resume(), destroy(), spawnAnt(x, y), antCount(), setMaxAnts(n),
/// setColors(colors), seed(bits, width, height, cellX, cellY), gridSize() }`.
///
/// `options` is an optional object; every field is optional and defaults to
/// what `start_langton_ant()` uses. See the README for the full contract.
#[wasm_bindgen]
pub fn start(canvas: HtmlCanvasElement, options: JsValue) -> JsValue {
    #[cfg(feature = "debug")]
    console_error_panic_hook::set_once();
    let shared = start_with(canvas, Options::read(&options));
    // Owned by the JS handle (freed when it is garbage collected). After
    // `destroy()` the instance is gone and every operation is a no-op.
    let op = Closure::<Op>::new(move |op, a, b, c, d, e| {
        let mut slot = shared.borrow_mut();
        let Some(instance) = slot.as_mut() else {
            return 0.0;
        };
        match op {
            OP_PAUSE => instance.pause(),
            OP_RESUME => instance.resume(),
            OP_DESTROY => {
                let instance = slot.take();
                drop(slot);
                instance.unwrap_throw().destroy();
            }
            OP_SPAWN_ANT => instance.spawn_ant(a, b),
            OP_ANT_COUNT => return instance.runner.sim().ant_count() as f64,
            // `as` saturates: negative and NaN give 0.
            OP_SET_MAX_ANTS => instance.runner.sim_mut().set_max_ants(a as usize),
            OP_SET_COLORS => instance.set_colors([a, b, c, d, e]),
            OP_SEED => {
                // `!(>= 0)` also rejects NaN; `as` saturates.
                if a >= 0.0
                    && b >= 0.0
                    && let Some(color) = instance.runner.sim_mut().seed(a as usize, b as usize)
                {
                    instance.canvas.fill_rect(a as usize, b as usize, color);
                    // Paused: no frame will draw it.
                    if instance.raf.is_none() {
                        instance.canvas.flush();
                    }
                }
            }
            OP_COLS => return instance.runner.sim().grid_size().0 as f64,
            OP_ROWS => return instance.runner.sim().grid_size().1 as f64,
            _ => {}
        }
        0.0
    });
    handle(&op.into_js_value())
}

// The `handle` closure: an opcode and up to 5 numbers (`setColors` needs 5).
type Op = dyn FnMut(u32, f64, f64, f64, f64, f64) -> f64;

// Opcodes of the `handle` closure, in the order of the JS snippet above.
const OP_PAUSE: u32 = 0;
const OP_RESUME: u32 = 1;
const OP_DESTROY: u32 = 2;
const OP_SPAWN_ANT: u32 = 3;
const OP_ANT_COUNT: u32 = 4;
const OP_SET_MAX_ANTS: u32 = 5;
const OP_SET_COLORS: u32 = 6;
const OP_SEED: u32 = 7;
const OP_COLS: u32 = 8;
const OP_ROWS: u32 = 9;

/// Unpack a colour of `col()` (`r<<24|g<<16|b<<8|a`); NaN (absent) is `None`.
fn unpack_color(v: f64) -> Option<Color> {
    (!v.is_nan()).then(|| {
        let n = v as u32;
        let (r, g, b, a) = ((n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, n as u8);
        if a == 255 {
            Color::Rgb { r, g, b }
        } else {
            Color::Rgba { r, g, b, a }
        }
    })
}

/// Apply `colors` (background, cellOff, border, antSaturation, antLightness;
/// NaN = unchanged) to the simulation and the canvas. Cells are not redrawn.
fn apply_colors(game: &mut Game, surface: &mut Canvas, colors: [f64; 5]) {
    // `max`/`min`, not `f64::clamp` (see `Options::read`); NaN -> None before.
    #[allow(clippy::manual_clamp)]
    let unit = |v: f64| (!v.is_nan()).then(|| v.max(0.0).min(1.0) as f32);
    game.set_colors(
        unpack_color(colors[0]),
        unpack_color(colors[1]),
        (unit(colors[3]), unit(colors[4])),
    );
    if let Some(border) = unpack_color(colors[2]) {
        surface.set_border_color(Some(border));
    }
}

fn start_with(canvas: HtmlCanvasElement, options: Options) -> Shared {
    let config = GameConfig {
        num_ants: Param::fixed(options.ants),
        cell_size: Param::fixed(options.cell_size),
        cell_border_size: Param::fixed(options.cell_border),
        start_x_rel: Param::fixed(options.start_x),
        start_y_rel: Param::fixed(options.start_y),
        ..GameConfig::with_defaults()
    };
    let speed_config = SpeedConfig {
        final_steps_per_frame: Param::fixed(options.final_speed),
        speedup_frames: Param::fixed(options.speedup_frames),
        speed_ease_in_power: Param::fixed(options.ease_in_power),
    };
    let render_config = RenderConfig {
        alpha_retention_factor: Param::fixed(options.alpha_retention),
    };

    let mut surface = Canvas::new_with_element(
        canvas.clone(),
        Rc::new(RefCell::new(config.cell_border_size.clone())),
        Rc::new(RefCell::new(config.cell_size.clone())),
    );
    surface.keep_element_on_drop();
    surface.resize(
        canvas.client_width() as usize,
        canvas.client_height() as usize,
    );

    let mut game = Game::new(
        Rc::new(RefCell::new(config)),
        surface.width(),
        surface.height(),
    );
    apply_colors(&mut game, &mut surface, options.colors);
    game.set_max_ants(options.ants.max(DEFAULT_MAX_ANTS));
    game.balance_ants(&surface);
    let mut runner = SimulationRunner::new(
        game,
        speed_config,
        render_config,
        Rc::new(RefCell::new(false)),
        Rc::new(RefCell::new(StepCounter::disabled())),
    )
    .without_parent_background();
    runner.start(&mut surface);
    for i in 0..options.initial_steps {
        runner.sim_mut().step(&mut surface);
        // Bound the draw queue on long fast starts.
        if i % 4096 == 4095 {
            surface.flush();
        }
    }
    surface.flush();

    let shared: Shared = Rc::new(RefCell::new(None));
    // The frame callback holds a strong reference: a running animation stays
    // alive even if the host drops its handle. `destroy()` breaks the cycle.
    let strong = shared.clone();
    let on_frame = Closure::new(move || {
        if let Some(instance) = strong.borrow_mut().as_mut() {
            instance.frame();
        }
    });
    let weak = Rc::downgrade(&shared);
    let on_resize: Callback = Closure::new(move || {
        if let Some(shared) = weak.upgrade()
            && let Some(instance) = shared.borrow_mut().as_mut()
        {
            instance.resize();
        }
    });
    let observer = ResizeObserver::new(on_resize.as_ref().unchecked_ref()).unwrap_throw();
    observer.observe(&canvas);
    let mut instance = Instance {
        element: canvas,
        cell_size: options.cell_size,
        canvas: surface,
        runner,
        raf: None,
        on_frame,
        observer,
        _on_resize: on_resize,
    };
    instance.resume();
    *shared.borrow_mut() = Some(instance);
    shared
}

/// Default `setMaxAnts` cap (raised to `ants` if that is larger).
const DEFAULT_MAX_ANTS: usize = 1000;

type Callback = Closure<dyn FnMut()>;
type Shared = Rc<RefCell<Option<Instance>>>;

// Global functions rather than `Window` methods: no `window` lookup and no
// try/catch wrapper in the glue (neither throws for a function argument).
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = requestAnimationFrame)]
    fn request_animation_frame_js(callback: &JsValue) -> i32;
    #[wasm_bindgen(js_name = cancelAnimationFrame)]
    fn cancel_animation_frame(id: i32);
}

fn request_animation_frame(callback: &Callback) -> i32 {
    request_animation_frame_js(callback.as_ref())
}

/// A running animation started by [`start`] (or `start_langton_ant`).
struct Instance {
    element: HtmlCanvasElement,
    /// CSS pixels per cell (backing store is 1:1 with CSS pixels)
    cell_size: usize,
    canvas: Canvas,
    runner: SimulationRunner<Game>,
    /// Pending `requestAnimationFrame` id; `None` while paused.
    raf: Option<i32>,
    on_frame: Callback,
    observer: ResizeObserver,
    _on_resize: Callback,
}

impl Instance {
    fn frame(&mut self) {
        self.raf = None;
        let runner = &mut self.runner;
        self.canvas.render_frame(|canvas| runner.frame(canvas));
        self.resume();
    }

    fn resume(&mut self) {
        if self.raf.is_none() {
            self.raf = Some(request_animation_frame(&self.on_frame));
        }
    }

    fn pause(&mut self) {
        if let Some(id) = self.raf.take() {
            cancel_animation_frame(id);
        }
    }

    /// Follow the canvas's CSS size (1 backing pixel per CSS pixel), keeping
    /// the grid and the pixels where they still fit.
    fn resize(&mut self) {
        let (width, height) = (self.element.client_width(), self.element.client_height());
        self.canvas.resize(width as usize, height as usize);
        let (width, height) = (self.canvas.width(), self.canvas.height());
        self.runner.sim_mut().on_canvas_resize(width, height);
        // Background behind the newly exposed area now rather than at the next
        // frame (matters while paused). Alpha 255 keeps every existing pixel.
        let bg = self.runner.sim().bg_color();
        self.canvas.fill_canvas(255, Some(bg));
    }

    /// New palette (NaN = keep): recolour the ants, clear the canvas (no haze
    /// of the old palette, also when it was opaque and the new one is not) and
    /// redraw the cells now, whether the loop runs or not.
    fn set_colors(&mut self, colors: [f64; 5]) {
        let game = self.runner.sim_mut();
        apply_colors(game, &mut self.canvas, colors);
        game.repaint(&mut self.canvas);
        self.canvas.flush();
    }

    fn spawn_ant(&mut self, x: f64, y: f64) {
        // CSS pixels -> backing pixels (they differ until the ResizeObserver
        // has run, or if the host sets the canvas size) -> cells.
        let cell = self.cell_size as f64;
        let scale = |css: i32, backing: u32| {
            if css > 0 {
                backing as f64 / css as f64 / cell
            } else {
                1.0 / cell
            }
        };
        let x = x * scale(self.element.client_width(), self.element.width());
        let y = y * scale(self.element.client_height(), self.element.height());
        // `!(>= 0)` also rejects NaN.
        if !(x >= 0.0 && y >= 0.0) {
            return;
        }
        self.runner.sim_mut().spawn_ant(x as usize, y as usize);
    }

    /// Stop the loop and the ResizeObserver; dropping `self` then frees the
    /// simulation and the callbacks, and leaves the canvas element as it is.
    fn destroy(mut self) {
        self.pause();
        self.observer.disconnect();
    }
}

/// Start the Langton's ant full-page background animation.
///
/// Creates the canvas (in a `#langtonrs-canvas-parent` prepended to `<body>`)
/// and returns immediately; the animation then runs on `requestAnimationFrame`.
#[cfg(not(feature = "debug"))]
#[wasm_bindgen]
pub fn start_langton_ant() {
    let canvas = Canvas::create_canvas().unwrap_throw();
    common::get_canvas_parent()
        .unwrap_throw()
        .style()
        .set_property("background-color", "#1E1E1E")
        .unwrap_throw();
    // Historically the start position is relative to the viewport, not to the
    // (page-long) canvas: convert, in cells, with a little slack for rounding.
    let mut options = Options::read(&JsValue::UNDEFINED);
    let cells = |px: f64| (px / options.cell_size as f64).ceil().max(1.0) - 1.0;
    let screen = common::window()
        .inner_height()
        .unwrap_throw()
        .as_f64()
        .unwrap_throw()
        .min(canvas.height() as f64);
    let full = cells(canvas.height() as f64);
    if full > 0.0 {
        options.start_y = ((cells(screen) * options.start_y as f64 + 1e-3) / full) as f32;
    }
    // Runs until the page is gone: nobody can destroy it.
    start_with(canvas, options);
}

/// Start the Langton's ant background animation, with the debug panel
/// (`?debug`) and URL parameters.
///
/// Creates the canvas (prepended to `<body>`) and returns immediately; the
/// animation then runs forever on `requestAnimationFrame`.
#[cfg(feature = "debug")]
#[wasm_bindgen]
pub fn start_langton_ant() {
    console_error_panic_hook::set_once();

    let embed = Rc::new(RefCell::new(Embed::new()));
    let callback: Rc<RefCell<Option<Callback>>> = Rc::new(RefCell::new(None));
    let next = callback.clone();
    *callback.borrow_mut() = Some(Closure::new(move || {
        embed.borrow_mut().frame();
        request_animation_frame(next.borrow().as_ref().unwrap_throw());
    }));
    request_animation_frame(callback.borrow().as_ref().unwrap_throw());
}

/// Everything the panel controls, shared with the running simulation.
#[cfg(feature = "debug")]
struct Params {
    config: Rc<RefCell<GameConfig>>,
    speed: SpeedConfig,
    alpha_retention: Param<u8>,
}

/// The values of [`Params`], to send them to another thread (see `values`).
#[cfg(feature = "debug")]
type ParamValues = [f64; 13];

#[cfg(feature = "debug")]
impl Params {
    /// Build the panel's sections; the values follow its sliders.
    fn from_panel(debug_ui: &mut DebugUI) -> Self {
        debug_ui.presets(langton::LANGTON_PRESETS);
        let config = Rc::new(RefCell::new(GameConfig::new(debug_ui)));

        // Same parameters and defaults as `start_langton` in crates/app.
        debug_ui.start_section("Animation Speed");
        let final_steps_per_frame = debug_ui.param(ParamParam {
            name: "final speed",
            default_value: 0.2,
            range: 0.00..=1_000_000.0,
            scale: debug_ui::Scale::Logarithmic,
            ..Default::default()
        });
        let speedup_frames = debug_ui.param(ParamParam {
            name: "speedup frames",
            default_value: 1300,
            range: 0..=1500,
            ..Default::default()
        });
        let speed_ease_in_power = debug_ui.param(ParamParam {
            name: "speed ease-in power",
            default_value: 2.5,
            range: 1.0..=10.0,
            step_size: 0.1,
            ..Default::default()
        });
        let alpha_retention = debug_ui.param(ParamParam {
            name: "alpha retention",
            default_value: 251,
            range: 0..=255,
            ..Default::default()
        });
        debug_ui.add_footer();
        Self {
            config,
            speed: SpeedConfig {
                final_steps_per_frame,
                speedup_frames,
                speed_ease_in_power,
            },
            alpha_retention,
        }
    }

    /// No panel: `set` changes the values.
    fn fixed(values: &ParamValues) -> Self {
        let params = Self {
            config: Rc::new(RefCell::new(GameConfig::with_defaults())),
            speed: SpeedConfig {
                final_steps_per_frame: Param::fixed(0.0),
                speedup_frames: Param::fixed(0),
                speed_ease_in_power: Param::fixed(0.0),
            },
            alpha_retention: Param::fixed(0),
        };
        params.set(values);
        params
    }

    /// Current values, in the order `set` reads them.
    fn values(&self) -> ParamValues {
        let c = self.config.borrow();
        let color = c.common_cell_color.get();
        [
            c.start_x_rel.get() as f64,
            c.start_y_rel.get() as f64,
            c.num_ants.get() as f64,
            c.ant_color_saturation.get() as f64,
            c.ant_color_brightness.get() as f64,
            c.cell_size.get() as f64,
            c.cell_border_size.get() as f64,
            u32::from_be_bytes([0, color.r, color.g, color.b]) as f64,
            c.seed.get() as f64,
            self.speed.final_steps_per_frame.get(),
            self.speed.speedup_frames.get() as f64,
            self.speed.speed_ease_in_power.get(),
            self.alpha_retention.get() as f64,
        ]
    }

    fn set(&self, v: &ParamValues) {
        let c = self.config.borrow();
        let [_, r, g, b] = (v[7] as u32).to_be_bytes();
        c.start_x_rel.set(v[0] as f32);
        c.start_y_rel.set(v[1] as f32);
        c.num_ants.set(v[2] as usize);
        c.ant_color_saturation.set(v[3] as f32);
        c.ant_color_brightness.set(v[4] as f32);
        c.cell_size.set(v[5] as usize);
        c.cell_border_size.set(v[6] as usize);
        c.common_cell_color.set(DebugColor { r, g, b });
        c.seed.set(v[8] as u32);
        self.speed.final_steps_per_frame.set(v[9]);
        self.speed.speedup_frames.set(v[10] as usize);
        self.speed.speed_ease_in_power.set(v[11]);
        self.alpha_retention.set(v[12] as u8);
    }

    fn canvas_params(&self) -> [Rc<RefCell<Param<usize>>>; 2] {
        let c = self.config.borrow();
        [&c.cell_border_size, &c.cell_size].map(|p| Rc::new(RefCell::new(p.clone())))
    }

    fn runner(
        &self,
        canvas: &Canvas,
        needs_clear: Rc<RefCell<bool>>,
        step_counter: Rc<RefCell<StepCounter>>,
    ) -> SimulationRunner<Game> {
        SimulationRunner::new(
            Game::new(self.config.clone(), canvas.width(), canvas.height()),
            SpeedConfig {
                final_steps_per_frame: self.speed.final_steps_per_frame.clone(),
                speedup_frames: self.speed.speedup_frames.clone(),
                speed_ease_in_power: self.speed.speed_ease_in_power.clone(),
            },
            RenderConfig {
                alpha_retention_factor: self.alpha_retention.clone(),
            },
            needs_clear,
            step_counter,
        )
    }
}

/// Panel and simulation on the same thread.
#[cfg(feature = "debug")]
struct Embed {
    debug_ui: DebugUI,
    params: Params,
    step_counter: Rc<RefCell<StepCounter>>,
    canvas: Option<Canvas>,
    runner: Option<SimulationRunner<Game>>,
}

#[cfg(feature = "debug")]
impl Embed {
    fn new() -> Self {
        let mut debug_ui = DebugUI::new(PANEL_TITLE);
        let params = Params::from_panel(&mut debug_ui);
        let step_counter = Rc::new(RefCell::new(debug_ui.step_counter()));
        let mut embed = Self {
            debug_ui,
            params,
            step_counter,
            canvas: None,
            runner: None,
        };
        embed.restart(RestartMode::Full);
        embed
    }

    /// `Full` recreates the canvas (e.g. after a fullscreen switch), `Reload`
    /// only restarts the simulation on the existing canvas.
    fn restart(&mut self, mode: RestartMode) {
        if mode == RestartMode::Full || self.canvas.is_none() {
            // Drop (and remove) the old canvas before creating the new one.
            self.canvas = None;
            let [border, cell] = self.params.canvas_params();
            self.canvas = Some(Canvas::new(border, cell));
        }
        let canvas = self.canvas.as_mut().unwrap_throw();
        self.step_counter.borrow_mut().reset();
        let mut runner = self.params.runner(
            canvas,
            self.debug_ui.needs_clear(),
            self.step_counter.clone(),
        );
        runner.start(canvas);
        self.runner = Some(runner);
    }

    fn frame(&mut self) {
        if let (Some(canvas), Some(runner)) = (self.canvas.as_mut(), self.runner.as_mut()) {
            canvas.render_frame(|canvas| runner.frame(canvas));
        }
        if let Some(mode) = self.debug_ui.take_restart_mode() {
            self.restart(mode);
        }
    }
}

#[cfg(feature = "debug")]
const PANEL_TITLE: &str = "Langton's ant parameters";

// The worker as seen from the page (crates/embed/worker/debug.js).
#[cfg(feature = "debug")]
#[wasm_bindgen]
extern "C" {
    pub type PanelWorker;
    /// (Re)start the simulation; `canvas` is given once, the first time.
    #[wasm_bindgen(method)]
    fn start(
        this: &PanelWorker,
        canvas: Option<HtmlCanvasElement>,
        params: &[f64],
        width: u32,
        height: u32,
        screen_height: f64,
    );
    #[wasm_bindgen(method)]
    fn set(this: &PanelWorker, params: &[f64]);
    #[wasm_bindgen(method)]
    fn clear(this: &PanelWorker);
    /// Steps since the last (re)start, as last reported.
    #[wasm_bindgen(method)]
    fn steps(this: &PanelWorker) -> f64;
}

/// Same page as [`start_langton_ant`], with the animation in `worker`: only the
/// panel runs here, and sends what changed once per frame.
#[cfg(feature = "debug")]
#[wasm_bindgen]
pub fn start_panel(worker: PanelWorker) {
    console_error_panic_hook::set_once();

    let mut debug_ui = DebugUI::new(PANEL_TITLE);
    let params = Params::from_panel(&mut debug_ui);
    let mut step_counter = debug_ui.step_counter();
    let needs_clear = debug_ui.needs_clear();

    let element = Canvas::create_canvas().unwrap_throw();
    let mut size = (element.width(), element.height());
    let mut sent = params.values();
    let start = move |worker: &PanelWorker, canvas, values: &ParamValues, size: (u32, u32)| {
        let screen = common::window().inner_height().unwrap_throw();
        worker.start(
            canvas,
            values,
            size.0,
            size.1,
            screen.as_f64().unwrap_throw(),
        );
        show_background(values);
    };
    start(&worker, Some(element.clone()), &sent, size);

    let callback: Rc<RefCell<Option<Callback>>> = Rc::new(RefCell::new(None));
    let next = callback.clone();
    *callback.borrow_mut() = Some(Closure::new(move || {
        let values = params.values();
        if let Some(mode) = debug_ui.take_restart_mode() {
            if mode == RestartMode::Full {
                // A transferred canvas is resized by the worker, not recreated.
                // Measure the page without it.
                element.set_hidden(true);
                size = Canvas::page_size();
                element.set_hidden(false);
            }
            step_counter.reset();
            start(&worker, None, &values, size);
        } else if values != sent {
            worker.set(&values);
        }
        sent = values;
        if needs_clear.replace(false) {
            worker.clear();
            show_background(&values);
        }
        let steps = worker.steps() as u64;
        if steps < step_counter.get_count() {
            step_counter.reset();
        }
        if steps > step_counter.get_count() {
            step_counter.add_steps(steps - step_counter.get_count());
        }
        request_animation_frame(next.borrow().as_ref().unwrap_throw());
    }));
    request_animation_frame(callback.borrow().as_ref().unwrap_throw());
}

/// The page behind the canvas gets the background colour on (re)start and clear.
#[cfg(feature = "debug")]
fn show_background(values: &ParamValues) {
    let [_, r, g, b] = (values[7] as u32).to_be_bytes();
    common::get_canvas_parent()
        .unwrap_throw()
        .style()
        .set_property("background-color", &Color::Rgb { r, g, b }.to_css_color())
        .unwrap_throw();
}

/// Worker side of [`start_panel`]: the simulation on a transferred canvas.
#[cfg(feature = "debug")]
#[wasm_bindgen]
pub struct PanelSim {
    params: Params,
    needs_clear: Rc<RefCell<bool>>,
    step_counter: Rc<RefCell<StepCounter>>,
    canvas: Canvas,
    runner: SimulationRunner<Game>,
}

#[cfg(feature = "debug")]
#[wasm_bindgen]
impl PanelSim {
    /// `canvas` is an `OffscreenCanvas`: the glue only duck-types it.
    #[wasm_bindgen(constructor)]
    pub fn new(
        canvas: HtmlCanvasElement,
        params: &[f64],
        width: u32,
        height: u32,
        screen_height: f64,
    ) -> Self {
        console_error_panic_hook::set_once();
        let params = Params::fixed(params.try_into().unwrap_throw());
        canvas.set_width(width);
        canvas.set_height(height);
        let [border, cell] = params.canvas_params();
        let mut canvas = Canvas::new_with_element(canvas, border, cell);
        canvas.keep_element_on_drop();
        canvas.set_screen_height(screen_height as usize);
        let needs_clear = Rc::new(RefCell::new(false));
        let step_counter = Rc::new(RefCell::new(StepCounter::disabled()));
        let mut runner = params
            .runner(&canvas, needs_clear.clone(), step_counter.clone())
            .without_parent_background();
        runner.start(&mut canvas);
        Self {
            params,
            needs_clear,
            step_counter,
            canvas,
            runner,
        }
    }

    pub fn set(&self, params: &[f64]) {
        self.params.set(params.try_into().unwrap_throw());
    }

    pub fn clear(&self) {
        self.needs_clear.replace(true);
    }

    /// Run and draw one frame; returns the steps done since the start.
    pub fn frame(&mut self) -> f64 {
        let runner = &mut self.runner;
        self.canvas.render_frame(|canvas| runner.frame(canvas));
        self.step_counter.borrow().get_count() as f64
    }
}
