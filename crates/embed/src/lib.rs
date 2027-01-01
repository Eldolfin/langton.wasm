//! Slim embed build: only Langton's ant, `canvas` and `engine`.
//!
//! No animation registry, no picker, no other animations. The interactive
//! debug panel is only compiled in with the `debug` cargo feature; without it
//! every parameter is fixed to its default value.
//!
//! The animation loop is driven by a `requestAnimationFrame` closure rather
//! than an `async` export: this keeps `wasm-bindgen-futures` (promise/microtask
//! glue) out of the JS glue.

use std::{cell::RefCell, rc::Rc};

use canvas::Canvas;
use debug_ui::{DebugUI, Param, ParamParam, RestartMode, StepCounter};
use engine::{RenderConfig, SimulationRunner, SpeedConfig};
use langton::{Game, GameConfig};
use wasm_bindgen::prelude::*;

/// Start the Langton's ant background animation.
///
/// Creates the canvas (prepended to `<body>`) and returns immediately; the
/// animation then runs forever on `requestAnimationFrame`.
#[wasm_bindgen]
pub fn start_langton_ant() {
    #[cfg(feature = "debug")]
    console_error_panic_hook::set_once();

    let embed = Rc::new(RefCell::new(Embed::new()));
    let callback: Rc<RefCell<Option<FrameCallback>>> = Rc::new(RefCell::new(None));
    let next = callback.clone();
    *callback.borrow_mut() = Some(Closure::new(move || {
        embed.borrow_mut().frame();
        request_animation_frame(next.borrow().as_ref().unwrap_throw());
    }));
    request_animation_frame(callback.borrow().as_ref().unwrap_throw());
}

type FrameCallback = Closure<dyn FnMut()>;

fn request_animation_frame(callback: &FrameCallback) {
    common::window()
        .request_animation_frame(callback.as_ref().unchecked_ref())
        .unwrap_throw();
}

struct Embed {
    debug_ui: DebugUI,
    config: Rc<RefCell<GameConfig>>,
    cell_size: Rc<RefCell<Param<usize>>>,
    cell_border_size: Rc<RefCell<Param<usize>>>,
    speed_config: SpeedConfig,
    alpha_retention_factor: Param<u8>,
    step_counter: Rc<RefCell<StepCounter>>,
    needs_clear: Rc<RefCell<bool>>,
    canvas: Option<Canvas>,
    runner: Option<SimulationRunner<Game>>,
}

impl Embed {
    fn new() -> Self {
        let mut debug_ui = DebugUI::new("Langton's ant parameters");
        debug_ui.presets(langton::LANGTON_PRESETS);
        let game_config = GameConfig::new(&mut debug_ui);
        let cell_size = Rc::new(RefCell::new(game_config.cell_size.clone()));
        let cell_border_size = Rc::new(RefCell::new(game_config.cell_border_size.clone()));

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
        let alpha_retention_factor = debug_ui.param(ParamParam {
            name: "alpha retention",
            default_value: 251,
            range: 0..=255,
            ..Default::default()
        });

        debug_ui.add_footer();

        let step_counter = Rc::new(RefCell::new(debug_ui.step_counter()));
        let needs_clear = debug_ui.needs_clear();
        let mut embed = Self {
            debug_ui,
            config: Rc::new(RefCell::new(game_config)),
            cell_size,
            cell_border_size,
            speed_config: SpeedConfig {
                final_steps_per_frame,
                speedup_frames,
                speed_ease_in_power,
            },
            alpha_retention_factor,
            step_counter,
            needs_clear,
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
            self.canvas = Some(Canvas::new(
                self.cell_border_size.clone(),
                self.cell_size.clone(),
            ));
        }
        let canvas = self.canvas.as_mut().unwrap_throw();
        self.step_counter.borrow_mut().reset();
        let game = Game::new(self.config.clone(), canvas.width(), canvas.height());
        let mut runner = SimulationRunner::new(
            game,
            SpeedConfig {
                final_steps_per_frame: self.speed_config.final_steps_per_frame.clone(),
                speedup_frames: self.speed_config.speedup_frames.clone(),
                speed_ease_in_power: self.speed_config.speed_ease_in_power.clone(),
            },
            RenderConfig {
                alpha_retention_factor: self.alpha_retention_factor.clone(),
            },
            self.needs_clear.clone(),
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
