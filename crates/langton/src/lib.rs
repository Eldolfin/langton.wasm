use std::{cell::RefCell, rc::Rc};

use canvas::{Canvas, Color};
use debug_ui::{DebugColor, DebugUI, Param};
use engine::Simulation;
use engine_macros::SimulationConfig;
#[derive(SimulationConfig)]
pub struct GameConfig {
    #[param(
        section = "Canvas",
        name = "start x",
        default = "0.80",
        range = "0.0..=1.0",
        step = 0.01,
        needs_restart
    )]
    pub start_x_rel: Param<f32>,
    #[param(
        name = "start y",
        default = "0.75",
        range = "0.0..=1.0",
        step = 0.01,
        needs_restart
    )]
    pub start_y_rel: Param<f32>,
    #[param(
        section = "Ants",
        name = "number of ants",
        default = "2",
        range = "1..=1000",
        scale = "Logarithmic"
    )]
    pub num_ants: Param<usize>,
    #[param(
        name = "ant color saturation",
        default = "0.3",
        range = "0.0..=1.0",
        step = 0.01
    )]
    pub ant_color_saturation: Param<f32>,
    #[param(
        name = "ant color brightness",
        default = "0.7",
        range = "0.0..=1.0",
        step = 0.01
    )]
    pub ant_color_brightness: Param<f32>,
    #[param(
        section = "Visual",
        name = "cell size",
        default = "20",
        range = "1..=50"
    )]
    pub cell_size: Param<usize>,
    #[param(name = "cell border size", default = "1", range = "0..=5")]
    pub cell_border_size: Param<usize>,
    #[param(
        name = "common cell color",
        default = "DebugColor { r: 30, g: 30, b: 30 }",
        color
    )]
    pub common_cell_color: Param<DebugColor>,
    #[param(
        section = "Advanced",
        name = "seed",
        default = "0",
        range = "0..=4294967295",
        needs_restart
    )]
    pub seed: Param<u32>,
}

pub const LANGTON_PRESETS: &[(&str, &str)] = &[
    (
        "Many small ants",
        "alpha_retention=235&cell_size=5&final_speed=0.5&number_of_ants=400&speedup_frames=0&start_x=0.5&start_y=0.5",
    ),
    (
        "3 trailing ants",
        "alpha_retention=255&final_speed=30&number_of_ants=3&speedup_frames=300&start_x=0.5&start_y=0.5&cell_size=4",
    ),
    (
        "Angry ant",
        "alpha_retention=220&final_speed=200&number_of_ants=1&speedup_frames=0",
    ),
    (
        "Flies",
        "alpha_retention=0&ant_color_brightness=0.3&ant_color_saturation=0&cell_border_size=0&cell_size=6&final_speed=1&number_of_ants=500&speedup_frames=120&start_x=0.5&start_y=0.5&common_cell_color=%23000000",
    ),
    (
        "Chaos",
        "alpha_retention=255&final_speed=40&number_of_ants=300&speedup_frames=600&start_x=0.5&start_y=0.5",
    ),
    (
        "Small grid",
        "alpha_retention=254&ant_color_brightness=0.65&ant_color_saturation=1&cell_border_size=0&cell_size=5&final_speed=25&number_of_ants=4&speedup_frames=1200&start_x=0.5&start_y=0.5&common_cell_color=%23E3E3E3",
    ),
    (
        "1px grid",
        "alpha_retention=255&ant_color_brightness=0&ant_color_saturation=0.5&cell_border_size=0&cell_size=1&final_speed=5000&number_of_ants=1&speedup_frames=0&common_cell_color=%23FFFFFF",
    ),
    (
        "Github",
        "alpha_retention=255&cell_border_size=0&cell_size=4&common_cell_color=%230D1117&debug=&final_speed=90&number_of_ants=3&speedup_frames=1222&start_x=0.5&start_y=0.5",
    ),
];

#[derive(Debug, Clone, Copy, Default)]
enum Direction {
    #[default]
    North,
    Est,
    South,
    West,
}

impl Direction {
    fn left(self) -> Self {
        match self {
            Direction::North => Direction::West,
            Direction::Est => Self::North,
            Direction::South => Self::Est,
            Direction::West => Self::South,
        }
    }

    fn right(self) -> Self {
        match self {
            Direction::North => Direction::Est,
            Direction::Est => Direction::South,
            Direction::South => Direction::West,
            Direction::West => Direction::North,
        }
    }
}

pub struct Game {
    ants: Vec<Ant>,
    board: Vec<Option<usize>>,
    config: Rc<RefCell<GameConfig>>,
    width: usize,
    height: usize,
    /// `num_ants` value the ant list was last balanced to: the list is only
    /// rebalanced when the parameter changes, so `spawn_ant` ants survive.
    balanced_num_ants: Option<usize>,
    max_ants: usize,
    /// Ants created so far (hue of spawned ants)
    created_ants: usize,
    /// Hue of every ant id (`board` cells keep the id of the ant that set them),
    /// to recolour the cells when the palette changes.
    hues: Vec<f32>,
    /// Runtime palette (`set_colors`); `None` = what `config` says.
    background: Option<Color>,
    cell_off: Option<Color>,
    /// (saturation, lightness) of the ants
    ant_style: Option<(f32, f32)>,
}

struct Ant {
    x: usize,
    y: usize,
    direction: Direction,
    id: usize,
    color: Color,
}

impl Game {
    pub fn new(config: Rc<RefCell<GameConfig>>, width: usize, height: usize) -> Self {
        Self {
            ants: vec![],
            board: vec![None; width * height],
            config,
            width,
            height,
            balanced_num_ants: None,
            max_ants: usize::MAX,
            created_ants: 0,
            hues: vec![],
            background: None,
            cell_off: None,
            ant_style: None,
        }
    }

    pub fn preview(width: usize, height: usize) -> Self {
        let mut debug_ui = DebugUI::headless();
        let config = GameConfig::new(&mut debug_ui);
        Self {
            ants: vec![],
            board: vec![None; width * height],
            config: Rc::new(RefCell::new(config)),
            width,
            height,
            balanced_num_ants: None,
            max_ants: usize::MAX,
            created_ants: 0,
            hues: vec![],
            background: None,
            cell_off: None,
            ant_style: None,
        }
    }

    /// Match the ant count to the `num_ants` parameter (capped by
    /// `max_ants`) when that parameter changed since the last call.
    pub fn balance_ants(&mut self, canvas: &Canvas) {
        let param = self.config.borrow().num_ants.get();
        if self.balanced_num_ants == Some(param) {
            return;
        }
        self.balanced_num_ants = Some(param);
        let num_ants = param.min(self.max_ants);
        match num_ants.cmp(&self.ants.len()) {
            std::cmp::Ordering::Less => self.ants.truncate(num_ants),
            std::cmp::Ordering::Greater => {
                for i in self.ants.len()..num_ants {
                    self.add_ant(i, canvas);
                }
            }
            std::cmp::Ordering::Equal => (),
        }
    }

    fn add_ant(&mut self, id: usize, canvas: &Canvas) {
        let config = self.config.borrow();
        let num_ants = config.num_ants.get();
        let seed = config.seed.get();
        let seed_offset = (seed as f32 * 137.508) % 360.0;
        let hue = if num_ants > 0 {
            (id as f32 * 360.0 / num_ants as f32 + seed_offset) % 360.0
        } else {
            0.0
        };
        let color = self.ant_color(hue, &config);
        remember_hue(&mut self.hues, id, hue);
        let width = canvas.width();
        let screen_height = canvas.screen_height();
        let ant = Ant {
            x: ((width - 1) as f32 * config.start_x_rel.get()) as usize,
            y: ((screen_height - 1) as f32 * config.start_y_rel.get()) as usize,
            direction: Direction::default(),
            id,
            color,
        };
        self.ants.push(ant);
        self.created_ants += 1;
    }

    /// Add an ant heading north at cell (`x`, `y`). At `max_ants`, the oldest
    /// ant is removed first. Returns false (no ant) when the cell is outside
    /// the grid or `max_ants` is 0.
    pub fn spawn_ant(&mut self, x: usize, y: usize) -> bool {
        if x >= self.width || y >= self.height || self.max_ants == 0 {
            return false;
        }
        if self.ants.len() >= self.max_ants {
            self.ants.remove(0);
        }
        let config = self.config.borrow();
        // Golden-angle hue steps: consecutive spawns get well separated colours.
        let hue = (self.created_ants as f32 * 137.508 + config.seed.get() as f32 * 137.508) % 360.0;
        let color = self.ant_color(hue, &config);
        drop(config);
        remember_hue(&mut self.hues, self.created_ants, hue);
        self.ants.push(Ant {
            x,
            y,
            direction: Direction::default(),
            id: self.created_ants,
            color,
        });
        self.created_ants += 1;
        true
    }

    fn ant_color(&self, hue: f32, config: &GameConfig) -> Color {
        let (saturation, lightness) = self.ant_style.unwrap_or_else(|| {
            (
                config.ant_color_saturation.get(),
                config.ant_color_brightness.get(),
            )
        });
        hue_to_rgb(hue, saturation, lightness)
    }

    /// Change the palette; `None` keeps the current value. The ants get their
    /// new colour; nothing else of the simulation changes. Call
    /// [`Game::repaint`] afterwards to redraw the cells.
    pub fn set_colors(
        &mut self,
        background: Option<Color>,
        cell_off: Option<Color>,
        ant_style: (Option<f32>, Option<f32>),
    ) {
        self.background = background.or(self.background);
        self.cell_off = cell_off.or(self.cell_off);
        if ant_style != (None, None) {
            let config = self.config.borrow();
            let (s, l) = self.ant_style.unwrap_or_else(|| {
                (
                    config.ant_color_saturation.get(),
                    config.ant_color_brightness.get(),
                )
            });
            self.ant_style = Some((ant_style.0.unwrap_or(s), ant_style.1.unwrap_or(l)));
        }
        let config = self.config.borrow();
        for i in 0..self.ants.len() {
            let hue = self.hues.get(self.ants[i].id).copied().unwrap_or(0.0);
            self.ants[i].color = self.ant_color(hue, &config);
        }
    }

    /// Clear `canvas` to the background and redraw every cell an ant has set,
    /// in the current palette (the fade of the old pixels is not kept).
    pub fn repaint(&self, canvas: &mut Canvas) {
        canvas.clear(self.bg_color());
        let config = self.config.borrow();
        for (i, cell) in self.board.iter().enumerate() {
            if let Some(id) = cell {
                let hue = self.hues.get(*id).copied().unwrap_or(0.0);
                let color = self.ant_color(hue, &config);
                canvas.fill_rect(i / self.height, i % self.height, color);
            }
        }
    }

    pub fn ant_count(&self) -> usize {
        self.ants.len()
    }

    /// Grid size in cells: (columns, rows).
    pub fn grid_size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Turn cell (`x`, `y`) on, as if an ant had just flipped it. Returns the
    /// colour to draw, or `None` when the cell is outside the grid or already on.
    pub fn seed(&mut self, x: usize, y: usize) -> Option<Color> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = x * self.height + y;
        if self.board[index].is_some() {
            return None;
        }
        // Not an ant's id: no ant owns a seeded cell (hue 0 in `repaint` too).
        self.board[index] = Some(usize::MAX);
        let config = self.config.borrow();
        Some(self.ant_color(0.0, &config))
    }

    /// Cap the number of ants; the oldest ones are removed if there are more.
    pub fn set_max_ants(&mut self, max_ants: usize) {
        self.max_ants = max_ants;
        let excess = self.ants.len().saturating_sub(max_ants);
        self.ants.drain(..excess);
    }
}

impl Simulation for Game {
    fn step(&mut self, canvas: &mut Canvas) {
        self.balance_ants(canvas);
        let config = self.config.borrow();
        // (height, width) — indices are swapped when passing to board/move APIs
        let canvas_size = (self.height, self.width);
        assert!(canvas_size.0 > 0, "Can't draw on a canvas of height 0 !");
        assert!(canvas_size.1 > 0, "Can't draw on a canvas of width 0 !");
        for ant in &mut self.ants {
            let current_cell_state = self.board[ant.x * canvas_size.0 + ant.y];
            let new_cell_color = match current_cell_state {
                None => {
                    ant.direction = ant.direction.right();
                    self.board[ant.x * canvas_size.0 + ant.y] = Some(ant.id);
                    ant.color
                }
                Some(_) => {
                    ant.direction = ant.direction.left();
                    self.board[ant.x * canvas_size.0 + ant.y] = None;
                    self.cell_off.unwrap_or_else(|| config_color(&config))
                }
            };
            canvas.fill_rect(ant.x, ant.y, new_cell_color);
            ant.move_forward(canvas_size.1, canvas_size.0);
        }
    }

    fn on_canvas_resize(&mut self, new_width: usize, new_height: usize) {
        if (new_width, new_height) == (self.width, self.height) {
            return;
        }
        // Keep the cells that still exist (board is column-major: x * height + y).
        let mut board = vec![None; new_width * new_height];
        let kept_height = self.height.min(new_height);
        for x in 0..self.width.min(new_width) {
            board[x * new_height..][..kept_height]
                .copy_from_slice(&self.board[x * self.height..][..kept_height]);
        }
        self.board = board;
        self.width = new_width;
        self.height = new_height;
        for ant in &mut self.ants {
            ant.x = ant.x.min(new_width.saturating_sub(1));
            ant.y = ant.y.min(new_height.saturating_sub(1));
        }
    }

    fn on_clear(&mut self, canvas: &mut Canvas) {
        canvas.clear(self.bg_color());
        self.board.fill(None);
    }

    fn bg_color(&self) -> Color {
        self.background
            .unwrap_or_else(|| config_color(&self.config.borrow()))
    }
}

fn remember_hue(hues: &mut Vec<f32>, id: usize, hue: f32) {
    if hues.len() <= id {
        hues.resize(id + 1, 0.0);
    }
    hues[id] = hue;
}

/// `common_cell_color` as a canvas colour
fn config_color(config: &GameConfig) -> Color {
    let c = config.common_cell_color.get();
    Color::Rgb {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

impl Ant {
    fn move_forward(&mut self, board_width: usize, board_height: usize) {
        match self.direction {
            Direction::North => {
                if self.y < board_height - 1 {
                    self.y += 1
                } else {
                    self.y = 0
                }
            }
            Direction::Est => {
                if self.x < board_width - 1 {
                    self.x += 1
                } else {
                    self.x = 0
                }
            }
            Direction::South => {
                if self.y > 0 {
                    self.y -= 1
                } else {
                    self.y = board_height - 1
                }
            }
            Direction::West => {
                if self.x > 0 {
                    self.x -= 1
                } else {
                    self.x = board_width - 1
                }
            }
        }
    }
}

fn hue_to_rgb(hue: f32, saturation: f32, lightness: f32) -> Color {
    let s = saturation;
    let l = lightness;

    let c = (1.0 - (2.0f32 * l - 1.0).abs()) * s;
    let h_prime = hue / 60.0;
    let x = c * (1.0 - (h_prime % 2.0 - 1.0).abs());
    let m = l - c / 2.0;

    let (r_temp, g_temp, b_temp) = if (0.0..1.0).contains(&h_prime) {
        (c, x, 0.0)
    } else if (1.0..2.0).contains(&h_prime) {
        (x, c, 0.0)
    } else if (2.0..3.0).contains(&h_prime) {
        (0.0, c, x)
    } else if (3.0..4.0).contains(&h_prime) {
        (0.0, x, c)
    } else if (4.0..5.0).contains(&h_prime) {
        (x, 0.0, c)
    } else if (5.0..=6.0).contains(&h_prime) {
        (c, 0.0, x)
    } else {
        (0.0, 0.0, 0.0)
    };

    let r = ((r_temp + m) * 255.0).round() as u8;
    let g = ((g_temp + m) * 255.0).round() as u8;
    let b = ((b_temp + m) * 255.0).round() as u8;

    Color::Rgb { r, g, b }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(width: usize, height: usize) -> Game {
        Game::new(
            Rc::new(RefCell::new(GameConfig::with_defaults())),
            width,
            height,
        )
    }

    #[test]
    fn spawn_ant_evicts_oldest_at_max() {
        let mut g = game(10, 10);
        g.set_max_ants(2);
        assert!(g.spawn_ant(1, 1));
        assert!(g.spawn_ant(2, 2));
        assert!(g.spawn_ant(3, 3));
        assert_eq!(g.ant_count(), 2);
        assert_eq!((g.ants[0].x, g.ants[1].x), (2, 3));
    }

    #[test]
    fn spawn_ant_outside_grid_or_at_zero_max_is_ignored() {
        let mut g = game(10, 5);
        assert!(!g.spawn_ant(10, 0));
        assert!(!g.spawn_ant(0, 5));
        g.set_max_ants(0);
        assert!(!g.spawn_ant(1, 1));
        assert_eq!(g.ant_count(), 0);
    }

    #[test]
    fn set_max_ants_removes_oldest() {
        let mut g = game(10, 10);
        for x in 0..5 {
            g.spawn_ant(x, 0);
        }
        g.set_max_ants(2);
        assert_eq!(g.ants.iter().map(|a| a.x).collect::<Vec<_>>(), [3, 4]);
    }

    #[test]
    fn resize_keeps_cells_that_still_exist() {
        // Column-major board: cell (x, y) is at x * height + y.
        let cell = |g: &Game, x: usize, y: usize| g.board[x * g.height + y];
        let mut g = game(4, 3);
        g.board[3 * 3 + 2] = Some(7); // (3, 2): outside the 2x5 grid
        g.board[3 + 1] = Some(5); // (1, 1)
        g.on_canvas_resize(2, 5);
        assert_eq!(g.board.len(), 10);
        assert_eq!(cell(&g, 1, 1), Some(5));
        assert_eq!(g.board.iter().flatten().count(), 1);
        g.on_canvas_resize(6, 6);
        assert_eq!(cell(&g, 1, 1), Some(5));
        assert_eq!(g.board.iter().flatten().count(), 1);
    }

    #[test]
    fn set_colors_recolours_ants_and_keeps_the_simulation() {
        let mut g = game(10, 10);
        g.spawn_ant(1, 1);
        g.spawn_ant(2, 2);
        let before = (
            g.ants.iter().map(|a| (a.x, a.y)).collect::<Vec<_>>(),
            g.board.clone(),
        );
        let old = g.ants[0].color;
        let bg = Color::Rgba {
            r: 1,
            g: 2,
            b: 3,
            a: 0,
        };
        g.set_colors(Some(bg), None, (None, Some(0.2)));
        assert_eq!(g.bg_color(), bg);
        assert_ne!(g.ants[0].color, old);
        assert_eq!(g.ants[0].color, hue_to_rgb(g.hues[g.ants[0].id], 0.3, 0.2));
        // `None` keeps the previous values.
        g.set_colors(None, None, (Some(0.9), None));
        assert_eq!(g.bg_color(), bg);
        assert_eq!(g.ants[1].color, hue_to_rgb(g.hues[g.ants[1].id], 0.9, 0.2));
        let after = (
            g.ants.iter().map(|a| (a.x, a.y)).collect::<Vec<_>>(),
            g.board.clone(),
        );
        assert_eq!(before, after);
    }

    #[test]
    fn seed_ignores_out_of_range_cells() {
        let mut g = game(4, 3);
        assert!(g.seed(0, 0).is_some());
        assert!(g.seed(3, 2).is_some());
        assert!(g.seed(4, 0).is_none(), "x == width");
        assert!(g.seed(0, 3).is_none(), "y == height");
        assert!(g.seed(usize::MAX, 0).is_none());
        assert!(g.seed(0, usize::MAX).is_none());
        assert_eq!(g.board.iter().flatten().count(), 2);
        assert_eq!(g.grid_size(), (4, 3));
    }

    #[test]
    fn seed_is_simulation_state() {
        let mut g = game(4, 3);
        assert!(g.seed(1, 2).is_some());
        assert!(g.seed(1, 2).is_none(), "already on: nothing to redraw");
        assert!(g.board[3 + 2].is_some());
        // Kept by a resize like any other cell.
        g.on_canvas_resize(6, 5);
        assert!(g.board[5 + 2].is_some());
    }
}
