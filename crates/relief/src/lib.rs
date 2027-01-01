//! 3D relief renderer (proof of concept): the Langton's ant grid of the slim
//! embed seen at a slight angle, where a cell rises a little each time an ant
//! visits it.
//!
//! A separate entry (its own WASM), so the slim embed does not grow: a host
//! loads it on demand. Same simulation (`langton::Game`, `engine`), same
//! options and same handle as `crates/embed`; only the drawing differs. The
//! simulation's draw calls are taken from the `canvas` queue
//! ([`Canvas::drain`]) instead of being painted in 2D: each one is a visit.
//!
//! WebGL2 through `web-sys`, no 3D library: one instanced draw call of three
//! quads per cell (top, front, the side facing the middle of the canvas), the
//! geometry built in the vertex shader from `gl_VertexID`.
//!
//! [`start`] returns `null` when the canvas cannot give a WebGL2 context, or
//! only a software-rendered one; the canvas is then untouched and the host
//! can start the 2D embed on it.

use std::{cell::RefCell, rc::Rc};

use canvas::{Canvas, Color, NamedColor};
use debug_ui::{Param, StepCounter};
use engine::{RenderConfig, Simulation, SimulationRunner, SpeedConfig};
use langton::{Game, GameConfig};
use wasm_bindgen::prelude::*;
use web_sys::{
    HtmlCanvasElement, ResizeObserver, WebGl2RenderingContext as Gl, WebGlUniformLocation,
};

// Same hand-written helpers as `crates/embed` (see there), with the relief's
// extra options (`tilt`, `perspective`, `relief`) and colours (`shade`, `light`):
// - `seed` ends with one "redraw if paused" instead of a redraw per cell;
// - `context` asks for WebGL2 but not a software renderer's (a few frames per
//   second on a full page): `null` then, as without WebGL2;
// - `scratch` is a detached 1x1 2D canvas: the `canvas` crate needs a 2D
//   context, here it only receives the simulation's clears;
// - `dpr` is the backing-store scale (slanted edges want the real pixels).
#[wasm_bindgen(
    inline_js = "const K='ants cellSize cellBorder alphaRetention startX startY finalSpeed speedupFrames easeInPower initialSteps tilt perspective relief'.split(' ');export function opt(o,i){const v=o==null?void 0:o[K[i]];return v==null?NaN:+v}let q;const N='background cellOff border shade light antSaturation antLightness'.split(' ');export function col(o,i){const c=o==null?void 0:o.colors,v=c==null?void 0:c[N[i]];if(i>4)return v==null?NaN:+v;if(typeof v!='string'||!CSS.supports('color',v))return NaN;q??=document.createElement('canvas').getContext('2d',{willReadFrequently:true});q.clearRect(0,0,1,1);q.fillStyle=v;q.fillRect(0,0,1,1);const d=q.getImageData(0,0,1,1).data;return d[0]*16777216+(d[1]<<16|d[2]<<8|d[3])}export function handle(f){return{pause(){f(0)},resume(){f(1)},destroy(){f(2)},spawnAnt(x,y){f(3,x,y)},antCount(){return f(4)},setMaxAnts(n){f(5,n)},setColors(c){c={colors:c};f(6,col(c,0),col(c,1),col(c,2),col(c,3),col(c,4),col(c,5),col(c,6))},seed(b,w,h,x,y){for(let i=0;i<b.length&&i<w*h;i++)b[i]&&f(7,x+i%w,y+(i/w|0));f(10)},gridSize(){return{cols:f(8),rows:f(9)}}}}export function context(c){return c.getContext('webgl2',{failIfMajorPerformanceCaveat:true,powerPreference:'low-power'})}export function scratch(){const c=document.createElement('canvas');c.width=c.height=1;return c}export function dpr(){return Math.min(devicePixelRatio||1,2)}"
)]
extern "C" {
    fn opt(options: &JsValue, index: u32) -> f64;
    fn handle(op: &JsValue) -> JsValue;
    fn col(options: &JsValue, index: u32) -> f64;
    fn context(canvas: &HtmlCanvasElement) -> Option<Gl>;
    fn scratch() -> HtmlCanvasElement;
    fn dpr() -> f64;
}

/// `colors`: background, cellOff, border, shade, light, antSaturation,
/// antLightness (NaN = default, or unchanged in `setColors`).
type Colors = [f64; 7];

/// `start()` options; the ones shared with the slim embed have its defaults.
struct Options {
    ants: usize,
    cell_size: usize,
    cell_border: usize,
    alpha_retention: u8,
    start_x: f64,
    start_y: f64,
    final_speed: f64,
    speedup_frames: usize,
    ease_in_power: f64,
    initial_steps: u64,
    /// Camera tilt from the top-down view, in degrees
    tilt: f64,
    /// Camera distance in CSS px (like CSS `perspective`, at least the
    /// canvas's height); 0 = no perspective
    perspective: f64,
    /// Height of a cell visited 40 times or more, in cells
    relief: f64,
    colors: Colors,
}

impl Options {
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
            start_x: get(4, 0.8, 0.0, 1.0),
            start_y: get(5, 0.75, 0.0, 1.0),
            final_speed: get(6, 0.2, 0.0, 1e6),
            speedup_frames: get(7, 1300.0, 0.0, 1e9) as usize,
            ease_in_power: get(8, 2.5, 0.0, 100.0),
            initial_steps: get(9, 0.0, 0.0, 1e9) as u64,
            tilt: get(10, 30.0, 0.0, 75.0),
            perspective: get(11, 1600.0, 0.0, 1e6),
            relief: get(12, 3.0, 0.0, 8.0),
            colors: std::array::from_fn(|i| col(options, i as u32)),
        }
    }
}

/// The fixed camera: the grid lies flat, its top row along the canvas's top
/// edge at `cellSize` px per cell, and is tilted away from the viewer around
/// that edge. With perspective the rows nearer the bottom are closer, hence
/// larger.
#[derive(Clone, Copy)]
struct Camera {
    sin: f64,
    cos: f64,
    /// 0 = orthographic
    perspective: f64,
    relief: f64,
}

/// Grid and projection of a [`Camera`] for one canvas size.
///
/// Ground coordinates in cells: `x` from the canvas's left edge, `v` from its
/// top edge towards the viewer, `z` up. Per cell of depth the scale grows by
/// `q`; `d = v * sin + z * cos` is how much closer a point is than the top
/// edge, `k = 1 - q * d` its perspective divisor.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    /// CSS px
    width: f64,
    height: f64,
    cell: f64,
    sin: f64,
    cos: f64,
    q: f64,
    relief: f64,
    cols: usize,
    rows: usize,
}

impl View {
    fn new(camera: Camera, width: i32, height: i32, cell_size: usize) -> Self {
        let (width, height) = (width.max(1) as f64, height.max(1) as f64);
        let cell = cell_size as f64;
        let Camera {
            sin, cos, relief, ..
        } = camera;
        // Never closer than the canvas is tall: the bottom rows stay in front
        // of the camera whatever the tilt.
        let q = if camera.perspective > 0.0 {
            cell / camera.perspective.max(height)
        } else {
            0.0
        };
        // Rows down to the bottom edge, plus the ones below it whose raised
        // cells still show.
        let below = height / cell;
        let mut rows = (below / (cos + q * sin * below) + relief * sin / cos).ceil() + 1.0;
        // Keep every cell in front of the camera (`k` at least 0.1); only a
        // canvas a few cells tall loses rows to this.
        if q * sin > 0.0 {
            rows = rows.min(((0.9 / q - relief * cos) / sin).floor());
        }
        Self {
            width,
            height,
            cell,
            sin,
            cos,
            q,
            relief,
            cols: (width / cell).ceil() as usize,
            rows: rows.max(1.0) as usize,
        }
    }

    /// Cell of the ground under a point in CSS px from the canvas's top-left
    /// corner (it may be outside the grid); `None` above or left of it.
    fn cell_at(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        let y = y / self.cell;
        let v = y / (self.cos + self.q * self.sin * y);
        let half = self.width / 2.0;
        let x = ((x - half) * (1.0 - self.q * self.sin * v) + half) / self.cell;
        // `>= 0` also rejects NaN; `as` saturates.
        (x >= 0.0 && v >= 0.0).then_some((x as usize, v as usize))
    }

    /// The `u` uniform of the shaders, but for the colours (`u[3..6]`, `u[7]`).
    fn uniforms(&self, frame: u32, alpha_retention: u8, border: f64) -> [f32; 32] {
        // Largest `d`, and what `d / k` is there: the depth range.
        let nearest = self.rows as f64 * self.sin + self.relief * self.cos + 1.0;
        let depth = nearest / (1.0 - self.q * nearest).max(0.05);
        // The 2D renderer fades by `alphaRetention / 255` per frame in 8 bits,
        // which stalls when a step rounds to nothing: same floor here.
        let fade = 255.0 - alpha_retention as f64;
        let floor = if fade > 0.5 { 0.5 / fade } else { 1.0 };
        let mut u = [0.0; 32];
        for (slot, v) in [
            self.width / 2.0 / self.cell,
            2.0 * self.cell / self.width,
            2.0 * self.cell / self.height,
            self.q,
            self.sin,
            self.cos,
            1.8 / depth,
            self.cols as f64,
            frame as f64,
            // `pow(0, 0)` is undefined in GLSL
            (alpha_retention as f64 / 255.0).max(1e-3),
            floor,
            // the shader divides by it
            self.relief.max(1e-3),
        ]
        .into_iter()
        .enumerate()
        {
            u[slot] = v as f32;
        }
        u[24] = (border / self.cell) as f32;
        u
    }
}

/// Bytes per cell in the instance buffer, read by the vertex shader as two
/// `uint`: visits (7 bits) | "background coloured" (bit 7) | r | g | b, then
/// the frame of the last visit.
const CELL: usize = 8;
const VISITS: u8 = 127;
const AS_BACKGROUND: u8 = 128;

// Quads of a cell: 0 top, 1 front (towards the viewer), 2 the side facing the
// middle of the canvas (the only one a camera above the middle column sees).
// Heights: `relief * t * (2 - t)` after `n` visits, `t = min(n, 40) / 40`
// (clamped, eased out), reached over 30 frames from the height before the
// visit. Colour: the cell's, fading to the background as
// the 2D renderer does (`u[2].y` per frame, down to `u[2].z`).
// `p`: position in the quad, weight of the shade, height as a share of `relief`.
const VERTEX_SHADER: &str = "#version 300 es
layout(location=0) in uvec2 a;
uniform vec4 u[8];
out vec4 c;
out vec4 p;
void main(){
float n=float(a.x&127u);
if(n<1.){gl_Position=vec4(0);return;}
int f=gl_VertexID/6,i=gl_VertexID%6,m=int(u[1].w);
vec2 e=vec2(i==1||i==2||i==4,i>1&&i!=3);
float g=u[2].x-float(a.y),t=1.-clamp(g/30.,0.,1.);
vec2 s=min(vec2(n,n-1.),40.)/40.;s*=2.-s;
float h=u[2].w*mix(s.x,s.y,t*t*t);
float x=float(gl_InstanceID%m)-u[0].x,y=float(gl_InstanceID/m),r=step(x+.5,0.);
vec3 w=f<1?vec3(x+e.x,y+e.y,h):f<2?vec3(x+e.x,y+1.,h*e.y):vec3(x+r,y+e.x,h*e.y);
float d=w.y*u[1].x+w.z*u[1].y,k=1.-u[0].w*d;
gl_Position=vec4(u[0].y*w.x,k-u[0].z*(w.y*u[1].y-w.z*u[1].x),.9*k-u[1].z*d,k);
c=mix(u[3],vec4(vec3(a.x>>8&255u,a.x>>16&255u,a.x>>24)/255.,1),(a.x&128u)>0u?0.:max(u[2].z,pow(u[2].y,g)));
p=vec4(e,f<1?0.:f<2?1.:.35+.5*r,w.z/u[2].w);
}";

// Every face takes the light colour with its height (the light comes from
// above, a little from the top left). Top: plus the cell's border line. Front
// and side: plus the shade colour, a little more towards the ground.
const FRAGMENT_SHADER: &str = "#version 300 es
precision highp float;
uniform vec4 u[8];
in vec4 c;
in vec4 p;
out vec4 o;
void main(){
vec2 d=min(p.xy,1.-p.xy);
float e=min(d.x,d.y),w=fwidth(e);
o=mix(c,vec4(u[7].rgb,1),u[7].a*p.w);
o=p.z>0.?mix(o,vec4(u[5].rgb,1),u[5].a*p.z*(1.2-.4*p.y)):mix(o,vec4(u[4].rgb,1),u[4].a*(1.-smoothstep(u[6].x-w,u[6].x+w,e)));
}";

/// Compile the shaders and set up the instance attribute on a fresh context.
/// `None` when the program does not link.
fn setup(gl: &Gl) -> Option<WebGlUniformLocation> {
    let program = gl.create_program()?;
    for (kind, source) in [
        (Gl::VERTEX_SHADER, VERTEX_SHADER),
        (Gl::FRAGMENT_SHADER, FRAGMENT_SHADER),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(&shader, source);
        gl.compile_shader(&shader);
        gl.attach_shader(&program, &shader);
    }
    gl.link_program(&program);
    gl.use_program(Some(&program));
    let uniforms = gl.get_uniform_location(&program, "u")?;
    gl.bind_buffer(Gl::ARRAY_BUFFER, gl.create_buffer().as_ref());
    gl.enable_vertex_attrib_array(0);
    gl.vertex_attrib_i_pointer_with_i32(0, 2, Gl::UNSIGNED_INT, 0, 0);
    gl.vertex_attrib_divisor(0, 1);
    gl.enable(Gl::DEPTH_TEST);
    Some(uniforms)
}

/// Start the relief animation on a host-provided `canvas` and return its
/// handle (the one of the slim embed's `start()`), or `null` when the canvas
/// has no hardware WebGL2 context to give (then nothing was touched).
///
/// `options` are the slim embed's, plus `tilt`, `perspective`, `relief` and
/// `colors.shade`. See the README.
#[wasm_bindgen]
pub fn start(canvas: HtmlCanvasElement, options: JsValue) -> JsValue {
    let Some(gl) = context(&canvas) else {
        return JsValue::NULL;
    };
    let Some(uniforms) = setup(&gl) else {
        return JsValue::NULL;
    };
    let shared = start_with(canvas, gl, uniforms, Options::read(&options));
    // Owned by the JS handle (freed when it is garbage collected). After
    // `destroy()` the instance is gone and every operation is a no-op.
    let op = Closure::<Op>::new(move |op, a, b, c, d, e, f, g| {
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
            OP_SPAWN_ANT => {
                if let Some((x, y)) = instance.view.cell_at(a, b) {
                    instance.runner.sim_mut().spawn_ant(x, y);
                }
            }
            OP_ANT_COUNT => return instance.runner.sim().ant_count() as f64,
            // `as` saturates: negative and NaN give 0.
            OP_SET_MAX_ANTS => instance.runner.sim_mut().set_max_ants(a as usize),
            OP_SET_COLORS => instance.set_colors([a, b, c, d, e, f, g]),
            OP_SEED => {
                // `!(>= 0)` also rejects NaN; `as` saturates.
                if a >= 0.0
                    && b >= 0.0
                    && let Some(color) = instance.runner.sim_mut().seed(a as usize, b as usize)
                {
                    instance.queue.fill_rect(a as usize, b as usize, color);
                }
            }
            OP_COLS => return instance.view.cols as f64,
            OP_ROWS => return instance.view.rows as f64,
            OP_REDRAW => {
                // Paused: no frame will draw what changed.
                if instance.raf.is_none() {
                    instance.draw();
                }
            }
            _ => {}
        }
        0.0
    });
    handle(&op.into_js_value())
}

// The `handle` closure: an opcode and up to 7 numbers (`setColors` needs 7).
type Op = dyn FnMut(u32, f64, f64, f64, f64, f64, f64, f64) -> f64;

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
const OP_REDRAW: u32 = 10;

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

fn components(color: Color) -> [u8; 4] {
    match color {
        Color::Rgb { r, g, b } => [r, g, b, 255],
        Color::Rgba { r, g, b, a } => [r, g, b, a],
        Color::Named(NamedColor::White) => [255; 4],
        Color::Named(NamedColor::Black) => [0, 0, 0, 255],
    }
}

/// Is this colour nearer to white than to black?
fn is_light(color: Color) -> bool {
    let [r, g, b, _] = components(color);
    r as u32 * 3 + g as u32 * 6 + b as u32 > 1275
}

/// `colors.shade` and `colors.light` when the host gives none: (what the
/// faces turned away from the light take, what a cell takes as it rises).
/// Raised paper on a light page, faint plateaus on a dark one. A translucent
/// background says nothing about the page: the border colour does (light
/// lines are for a dark page), else the page is taken as dark.
fn default_lighting(background: Color, border: Option<Color>) -> (Color, Color) {
    let light = if components(background)[3] > 127 {
        is_light(background)
    } else {
        border.is_some_and(|border| !is_light(border))
    };
    let (shade, light) = if light { (46, 204) } else { (96, 26) };
    (
        Color::Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: shade,
        },
        Color::Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: light,
        },
    )
}

/// Give a cell of the instance buffer its colour. A translucent colour and
/// the background's own are drawn as the background, whatever it becomes.
fn paint(cell: &mut [u8], color: Color, background: Color) {
    let [r, g, b, a] = components(color);
    cell[0] &= VISITS;
    if a < 255 || color == background {
        cell[0] |= AS_BACKGROUND;
    }
    cell[1..4].copy_from_slice(&[r, g, b]);
}

/// Instance buffer of a `cols`x`rows` grid keeping the cells of the old one
/// that still exist (as `Game::on_canvas_resize` does for the board).
fn regrid(old: &[u8], old_cols: usize, cols: usize, rows: usize) -> Vec<u8> {
    let mut cells = vec![0; cols * rows * CELL];
    let kept = old_cols.min(cols) * CELL;
    if kept > 0 {
        for (new, old) in cells
            .chunks_exact_mut(cols * CELL)
            .zip(old.chunks_exact(old_cols * CELL))
        {
            new[..kept].copy_from_slice(&old[..kept]);
        }
    }
    cells
}

fn start_with(
    canvas: HtmlCanvasElement,
    gl: Gl,
    uniforms: WebGlUniformLocation,
    options: Options,
) -> Shared {
    let tilt = options.tilt * std::f64::consts::PI / 180.0;
    let camera = Camera {
        sin: sin(tilt),
        cos: cos(tilt),
        perspective: options.perspective,
        relief: options.relief,
    };
    let view = View::new(
        camera,
        canvas.client_width(),
        canvas.client_height(),
        options.cell_size,
    );
    // The initial ants start under the point (`startX`, `startY`) of the
    // canvas. `Game` takes fractions of the grid: aim at the cell's middle.
    let (x, y) = view
        .cell_at(options.start_x * view.width, options.start_y * view.height)
        .unwrap_or_default();
    let fraction = |cell: usize, last: usize| (cell.min(last) as f32 + 0.5) / last.max(1) as f32;
    let config = GameConfig {
        num_ants: Param::fixed(options.ants),
        start_x_rel: Param::fixed(fraction(x, view.cols - 1)),
        start_y_rel: Param::fixed(fraction(y, view.rows - 1)),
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

    // Only a queue of draw calls: nothing is ever flushed to its 2D context.
    let mut queue = Canvas::new_with_element(
        scratch(),
        Rc::new(RefCell::new(Param::fixed(0))),
        Rc::new(RefCell::new(Param::fixed(1))),
    );
    queue.keep_element_on_drop();
    queue.set_grid(view.cols, view.rows);

    let mut game = Game::new(Rc::new(RefCell::new(config)), view.cols, view.rows);
    game.set_max_ants(options.ants.max(DEFAULT_MAX_ANTS));
    game.balance_ants(&queue);
    let mut runner = SimulationRunner::new(
        game,
        speed_config,
        render_config,
        Rc::new(RefCell::new(false)),
        Rc::new(RefCell::new(StepCounter::disabled())),
    )
    .without_parent_background();
    runner.start(&mut queue);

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
        gl,
        uniforms,
        camera,
        // Replaced by the `resize()` below, which also sizes the canvas.
        view: View { cols: 0, ..view },
        cell_size: options.cell_size,
        cell_border: options.cell_border,
        alpha_retention: options.alpha_retention,
        queue,
        runner,
        cells: vec![],
        dirty: (usize::MAX, 0),
        frame: 0,
        cell_off: None,
        border: None,
        shade: None,
        light: None,
        raf: None,
        on_frame,
        observer,
        _on_resize: on_resize,
    };
    instance.apply_colors(options.colors);
    instance.resize();
    for i in 0..options.initial_steps {
        instance.runner.sim_mut().step(&mut instance.queue);
        // Bound the draw queue on long fast starts.
        if i % 4096 == 4095 {
            instance.visits();
        }
    }
    instance.draw();
    instance.resume();
    *shared.borrow_mut() = Some(instance);
    shared
}

/// Default `setMaxAnts` cap (raised to `ants` if that is larger).
const DEFAULT_MAX_ANTS: usize = 1000;

type Callback = Closure<dyn FnMut()>;
type Shared = Rc<RefCell<Option<Instance>>>;

// Global functions rather than `Window` methods, as in `crates/embed`.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = requestAnimationFrame)]
    fn request_animation_frame(callback: &JsValue) -> i32;
    #[wasm_bindgen(js_name = cancelAnimationFrame)]
    fn cancel_animation_frame(id: i32);
    // `Math.sin`/`Math.cos` rather than Rust's: no libm in the WASM.
    #[wasm_bindgen(js_namespace = Math)]
    fn sin(x: f64) -> f64;
    #[wasm_bindgen(js_namespace = Math)]
    fn cos(x: f64) -> f64;
}

/// A running animation started by [`start`].
struct Instance {
    element: HtmlCanvasElement,
    gl: Gl,
    uniforms: WebGlUniformLocation,
    camera: Camera,
    view: View,
    cell_size: usize,
    cell_border: usize,
    alpha_retention: u8,
    /// Where the simulation queues its draw calls (one per visit)
    queue: Canvas,
    runner: SimulationRunner<Game>,
    /// Instance buffer: [`CELL`] bytes per cell, row by row
    cells: Vec<u8>,
    /// Range of cells changed since the last upload (`.0 >= .1`: none)
    dirty: (usize, usize),
    /// Frames drawn by the loop: the clock of the rise and of the fade
    frame: u32,
    /// `colors.cellOff` when the host set one; else it follows the background
    cell_off: Option<Color>,
    border: Option<Color>,
    shade: Option<Color>,
    light: Option<Color>,
    /// Pending `requestAnimationFrame` id; `None` while paused.
    raf: Option<i32>,
    on_frame: Callback,
    observer: ResizeObserver,
    _on_resize: Callback,
}

impl Instance {
    fn frame(&mut self) {
        self.raf = None;
        self.frame += 1;
        self.runner.frame(&mut self.queue);
        self.draw();
        self.resume();
    }

    fn resume(&mut self) {
        if self.raf.is_none() {
            self.raf = Some(request_animation_frame(self.on_frame.as_ref()));
        }
    }

    fn pause(&mut self) {
        if let Some(id) = self.raf.take() {
            cancel_animation_frame(id);
        }
    }

    fn cell(&mut self, index: usize) -> &mut [u8] {
        self.dirty = (self.dirty.0.min(index), self.dirty.1.max(index + 1));
        &mut self.cells[index * CELL..][..CELL]
    }

    /// Empty the simulation's queue into the cells: a draw call is a visit
    /// (one more step up, the new colour, the fade starts again), or only the
    /// cell's colour when `recolour` is set.
    fn absorb(&mut self, recolour: bool) {
        let (cols, rows) = (self.view.cols, self.view.rows);
        let background = self.runner.sim().bg_color();
        let frame = self.frame.to_le_bytes();
        let Self {
            queue,
            cells,
            dirty,
            ..
        } = self;
        queue.drain(|x, y, color| {
            if x < cols && y < rows {
                let index = y * cols + x;
                *dirty = (dirty.0.min(index), dirty.1.max(index + 1));
                let cell = &mut cells[index * CELL..][..CELL];
                if !recolour {
                    let visits = (cell[0] & VISITS) + 1;
                    cell[0] = cell[0] & AS_BACKGROUND | visits.min(VISITS);
                    cell[4..].copy_from_slice(&frame);
                }
                paint(cell, color, background);
            }
        });
    }

    fn visits(&mut self) {
        self.absorb(false);
    }

    /// Draw the grid as it is now.
    fn draw(&mut self) {
        self.visits();
        let gl = &self.gl;
        let (from, to) = self.dirty;
        if from < to {
            gl.buffer_sub_data_with_i32_and_u8_array(
                Gl::ARRAY_BUFFER,
                (from * CELL) as i32,
                &self.cells[from * CELL..to * CELL],
            );
            self.dirty = (usize::MAX, 0);
        }
        let background = self.runner.sim().bg_color();
        // No border when it would leave nothing of the cell, as in 2D.
        let border = if self.cell_size > 2 * self.cell_border {
            self.cell_border
        } else {
            0
        };
        let mut u = self
            .view
            .uniforms(self.frame, self.alpha_retention, border as f64);
        let rgba = |color: Color| components(color).map(|v| v as f32 / 255.0);
        // Premultiplied, like the canvas.
        let [r, g, b, a] = rgba(background);
        u[12..16].copy_from_slice(&[r * a, g * a, b * a, a]);
        if border > 0
            && let Some(color) = self.border
        {
            u[16..20].copy_from_slice(&rgba(color));
        }
        let (shade, light) = default_lighting(background, self.border);
        u[20..24].copy_from_slice(&rgba(self.shade.unwrap_or(shade)));
        u[28..].copy_from_slice(&rgba(self.light.unwrap_or(light)));
        gl.uniform4fv_with_f32_array(Some(&self.uniforms), &u);
        gl.clear_color(r * a, g * a, b * a, a);
        gl.clear(Gl::COLOR_BUFFER_BIT | Gl::DEPTH_BUFFER_BIT);
        gl.draw_arrays_instanced(
            Gl::TRIANGLES,
            0,
            18,
            (self.view.cols * self.view.rows) as i32,
        );
    }

    /// Follow the canvas's CSS size: the backing store (`devicePixelRatio`,
    /// at most 2, backing pixels per CSS pixel) and the grid, whose cells are
    /// kept where they still exist. Redraws at once: a resized canvas is blank.
    fn resize(&mut self) {
        let (width, height) = (self.element.client_width(), self.element.client_height());
        let view = View::new(self.camera, width, height, self.cell_size);
        if view == self.view {
            return;
        }
        // The queued visits are in the old grid's cells.
        self.visits();
        let scale = dpr();
        let (width, height) = ((view.width * scale) as u32, (view.height * scale) as u32);
        if (width, height) != (self.element.width(), self.element.height()) {
            self.element.set_width(width);
            self.element.set_height(height);
            self.gl.viewport(0, 0, width as i32, height as i32);
        }
        if (view.cols, view.rows) != (self.view.cols, self.view.rows) {
            self.cells = regrid(&self.cells, self.view.cols, view.cols, view.rows);
            self.dirty = (usize::MAX, 0);
            self.gl
                .buffer_data_with_u8_array(Gl::ARRAY_BUFFER, &self.cells, Gl::DYNAMIC_DRAW);
            self.queue.set_grid(view.cols, view.rows);
            self.runner.sim_mut().on_canvas_resize(view.cols, view.rows);
        }
        self.view = view;
        self.draw();
    }

    /// `colors` (NaN = unchanged) to the simulation and the renderer. The
    /// cells keep the colours they were drawn with: see [`Self::set_colors`].
    fn apply_colors(&mut self, colors: Colors) {
        // `max`/`min`, not `f64::clamp` (see `Options::read`); NaN -> None before.
        #[allow(clippy::manual_clamp)]
        let unit = |v: f64| (!v.is_nan()).then(|| v.max(0.0).min(1.0) as f32);
        let background = unpack_color(colors[0]);
        self.cell_off = unpack_color(colors[1]).or(self.cell_off);
        self.border = unpack_color(colors[2]).or(self.border);
        self.shade = unpack_color(colors[3]).or(self.shade);
        self.light = unpack_color(colors[4]).or(self.light);
        let game = self.runner.sim_mut();
        // Without a `cellOff` of its own, a cell turned off is the background.
        let cell_off = self.cell_off.or(background);
        game.set_colors(background, cell_off, (unit(colors[5]), unit(colors[6])));
    }

    /// New palette (NaN = keep): recolour the ants and every visited cell at
    /// once, whether the loop runs or not. Heights and fades are kept.
    fn set_colors(&mut self, colors: Colors) {
        // Before the repaint below clears the queue.
        self.visits();
        self.apply_colors(colors);
        let background = self.runner.sim().bg_color();
        let cell_off = self.cell_off.unwrap_or(background);
        for index in 0..self.cells.len() / CELL {
            if self.cells[index * CELL] & VISITS > 0 {
                paint(self.cell(index), cell_off, background);
            }
        }
        // Queues the cells that are on, in their new colours.
        self.runner.sim().repaint(&mut self.queue);
        self.absorb(true);
        self.draw();
    }

    /// Stop the loop and the ResizeObserver; dropping `self` then frees the
    /// simulation and the callbacks, and leaves the canvas element as it is.
    fn destroy(mut self) {
        self.pause();
        self.observer.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(tilt: f64, perspective: f64, width: i32, height: i32) -> View {
        let tilt = tilt.to_radians();
        let camera = Camera {
            sin: tilt.sin(),
            cos: tilt.cos(),
            perspective,
            relief: 1.2,
        };
        View::new(camera, width, height, 20)
    }

    /// The vertex shader's projection, to CSS px from the top-left corner.
    fn project(view: &View, x: f64, v: f64, z: f64) -> (f64, f64) {
        let k = 1.0 - view.q * (v * view.sin + z * view.cos);
        (
            view.width / 2.0 + (x * view.cell - view.width / 2.0) / k,
            view.cell * (v * view.cos - z * view.sin) / k,
        )
    }

    #[test]
    fn flat_view_is_the_2d_grid() {
        let view = view(0.0, 0.0, 1440, 900);
        assert_eq!((view.cols, view.rows), (72, 46));
        assert_eq!(view.cell_at(0.0, 0.0), Some((0, 0)));
        assert_eq!(view.cell_at(1439.0, 899.0), Some((71, 44)));
        assert_eq!(view.cell_at(-1.0, 10.0), None);
        assert_eq!(view.cell_at(10.0, -1.0), None);
        assert_eq!(view.cell_at(f64::NAN, 10.0), None);
    }

    #[test]
    fn grid_covers_the_canvas() {
        for (tilt, perspective) in [(30.0, 1600.0), (30.0, 0.0), (60.0, 200.0), (75.0, 400.0)] {
            for (width, height) in [(390, 844), (1440, 900), (3000, 4000)] {
                let view = view(tilt, perspective, width, height);
                for (x, y) in [(0.0, 0.0), (width as f64 - 1.0, height as f64 - 1.0)] {
                    let (col, row) = view.cell_at(x, y).unwrap();
                    assert!(col < view.cols && row < view.rows, "{view:?} {x} {y}");
                }
                // Every cell stays in front of the camera.
                let nearest = view.rows as f64 * view.sin + view.relief * view.cos;
                assert!(view.q * nearest < 0.95, "{view:?}");
            }
        }
    }

    #[test]
    fn cell_at_inverts_the_projection() {
        let view = view(30.0, 1600.0, 1440, 900);
        for (col, row) in [(0, 0), (36, 20), (71, 37), (10, 30)] {
            let (x, y) = project(&view, col as f64 + 0.5, row as f64 + 0.5, 0.0);
            assert_eq!(view.cell_at(x, y), Some((col, row)));
        }
        // The top row is at the 2D scale, the rows below are closer.
        let (left, _) = project(&view, 0.0, 0.0, 0.0);
        let (right, _) = project(&view, 72.0, 0.0, 0.0);
        assert!((right - left - 1440.0).abs() < 1e-9);
        let (left, _) = project(&view, 35.0, 30.0, 0.0);
        let (right, _) = project(&view, 36.0, 30.0, 0.0);
        assert!(right - left > 20.0);
    }

    #[test]
    fn regrid_keeps_cells_that_still_exist() {
        // 3x2 grid, cell (x, y) marked with 10 * y + x + 1.
        let mut old = vec![0; 3 * 2 * CELL];
        for (i, cell) in old.chunks_exact_mut(CELL).enumerate() {
            cell[0] = (10 * (i / 3) + i % 3 + 1) as u8;
        }
        let mark = |cells: &[u8], cols: usize, x: usize, y: usize| cells[(y * cols + x) * CELL];
        let wider = regrid(&old, 3, 4, 3);
        assert_eq!(wider.len(), 4 * 3 * CELL);
        assert_eq!(mark(&wider, 4, 2, 1), 13);
        assert_eq!(mark(&wider, 4, 3, 1), 0);
        assert_eq!(mark(&wider, 4, 0, 2), 0);
        let narrower = regrid(&old, 3, 2, 1);
        assert_eq!(narrower.len(), 2 * CELL);
        assert_eq!(mark(&narrower, 2, 1, 0), 2);
        assert!(regrid(&[], 0, 2, 2).iter().all(|&b| b == 0));
    }

    #[test]
    fn paint_marks_background_coloured_cells() {
        let background = Color::Rgb { r: 1, g: 2, b: 3 };
        let mut cell = [5, 0, 0, 0, 9, 9, 9, 9];
        paint(&mut cell, Color::Rgb { r: 7, g: 8, b: 9 }, background);
        assert_eq!(cell, [5, 7, 8, 9, 9, 9, 9, 9]);
        paint(&mut cell, background, background);
        assert_eq!(cell[0], 5 | AS_BACKGROUND);
        let clear = Color::Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        };
        paint(&mut cell, Color::Rgb { r: 7, g: 8, b: 9 }, background);
        assert_eq!(cell[0], 5);
        paint(&mut cell, clear, background);
        assert_eq!(cell[0], 5 | AS_BACKGROUND);
    }

    #[test]
    fn default_lighting_follows_the_page() {
        let white = Color::Named(NamedColor::White);
        let black = Color::Named(NamedColor::Black);
        let clear = Color::Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        };
        // (shade, light) strengths: shadows on a light page, mostly.
        let strengths = |background, border| {
            let (shade, light) = default_lighting(background, border);
            (components(shade)[3], components(light)[3])
        };
        let (on_light, on_dark) = (strengths(white, None), strengths(black, None));
        assert!(on_light.0 < on_dark.0 && on_light.1 > on_dark.1);
        // Transparent background: the border tells the theme, dark by default.
        assert_eq!(strengths(clear, None), on_dark);
        assert_eq!(strengths(clear, Some(white)), on_dark);
        assert_eq!(strengths(clear, Some(black)), on_light);
    }
}
