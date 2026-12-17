#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "blitz")]
unsafe extern "C" {
    fn clear(bg: i32);
    fn set_cell(x: i32, y: i32, ch: i32, fg: i32, bg: i32);
    fn set_text(x: i32, y: i32, ptr: *const u8, len: i32, fg: i32, bg: i32);
}

const BG: i32 = 0;
const FG: i32 = 1;
const MUTED: i32 = 2;
const GREEN: i32 = 4;
const RED: i32 = 5;
const YELLOW: i32 = 6;

const KEY_UP: i32 = 1;
const KEY_DOWN: i32 = 2;
const KEY_LEFT: i32 = 3;
const KEY_RIGHT: i32 = 4;
const KEY_ENTER: i32 = 5;
const KEY_SPACE: i32 = 6;

const MAX_SNAKE: usize = 1024;
/// Two columns make one roughly square board cell.
const CELL_W: i32 = 2;
/// The largest board: Blitz caps a surface at 512 columns by 256 rows, less the border.
const MAX_W: i32 = 255;
const MAX_H: i32 = 254;
const MAX_CELLS: usize = (MAX_W * MAX_H) as usize;

static mut TAKEN: [bool; MAX_CELLS] = [false; MAX_CELLS];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Pos {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    fn opposite(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Up, Self::Down)
                | (Self::Down, Self::Up)
                | (Self::Left, Self::Right)
                | (Self::Right, Self::Left)
        )
    }
}

struct Game {
    board_w: i32,
    board_h: i32,
    body: [Pos; MAX_SNAKE],
    len: usize,
    dir: Dir,
    next_dir: Dir,
    food: Pos,
    score: u32,
    best: u32,
    started: bool,
    paused: bool,
    game_over: bool,
    rng: u64,
}

impl Game {
    const fn new() -> Self {
        Self {
            board_w: 20,
            board_h: 12,
            body: [Pos { x: 0, y: 0 }; MAX_SNAKE],
            len: 0,
            dir: Dir::Right,
            next_dir: Dir::Right,
            food: Pos { x: 10, y: 8 },
            score: 0,
            best: 0,
            started: false,
            paused: false,
            game_over: false,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        if x == 0 {
            x = 0x517C_C1B7_2722_0A95;
        }
        self.rng = x;
        x
    }

    fn fit_board(&mut self, cols: i32, rows: i32) {
        self.board_w = ((cols - 2) / CELL_W).clamp(5, MAX_W);
        self.board_h = (rows - 2).clamp(3, MAX_H);
    }

    /// Refits the board and keeps a running game when the snake still fits.
    fn resize(&mut self, cols: i32, rows: i32) {
        self.fit_board(cols, rows);
        if !self.started {
            self.reset();
            return;
        }
        let (mut dx, mut dy) = (0, 0);
        for seg in &self.body[..self.len] {
            dx = dx.min(self.board_w - 1 - seg.x);
            dy = dy.min(self.board_h - 1 - seg.y);
        }
        let mut fits = true;
        for seg in &mut self.body[..self.len] {
            seg.x += dx;
            seg.y += dy;
            fits &= seg.x >= 0 && seg.y >= 0;
        }
        if !fits {
            self.reset();
            return;
        }
        if self.food.x >= self.board_w || self.food.y >= self.board_h || self.occupies(self.food) {
            self.spawn_food();
        }
        self.paused = !self.game_over;
    }

    /// Centers a new snake, which waits for the first direction key.
    fn reset(&mut self) {
        let head = (self.board_w / 2).max(3);
        let y = self.board_h / 2;
        self.len = 4;
        for (i, seg) in self.body[..4].iter_mut().enumerate() {
            *seg = Pos {
                x: head - i as i32,
                y,
            };
        }
        self.dir = Dir::Right;
        self.next_dir = Dir::Right;
        self.score = 0;
        self.started = false;
        self.paused = false;
        self.game_over = false;
        self.spawn_food();
    }

    fn occupies(&self, pos: Pos) -> bool {
        self.body[..self.len].contains(&pos)
    }

    /// Picks a free cell in one pass, so a crowded board stays within the host's fuel limit.
    fn spawn_food(&mut self) {
        let total = (self.board_w * self.board_h) as usize;
        // SAFETY: WebAssembly execution is single-threaded and `spawn_food` is non-reentrant.
        let taken = unsafe { &mut *core::ptr::addr_of_mut!(TAKEN) };
        taken[..total].fill(false);
        for seg in &self.body[..self.len] {
            taken[(seg.y * self.board_w + seg.x) as usize] = true;
        }
        let free = total - self.len.min(total);
        if free == 0 {
            self.game_over = true;
            return;
        }
        let mut skip = (self.next_rand() % free as u64) as usize;
        for (i, &occupied) in taken[..total].iter().enumerate() {
            if occupied {
                continue;
            }
            if skip == 0 {
                self.food = Pos {
                    x: i as i32 % self.board_w,
                    y: i as i32 / self.board_w,
                };
                return;
            }
            skip -= 1;
        }
    }

    fn step(&mut self) {
        if !self.started || self.paused || self.game_over {
            return;
        }
        self.dir = self.next_dir;
        let head = self.body[0];
        let next = match self.dir {
            Dir::Up => Pos {
                x: head.x,
                y: head.y - 1,
            },
            Dir::Down => Pos {
                x: head.x,
                y: head.y + 1,
            },
            Dir::Left => Pos {
                x: head.x - 1,
                y: head.y,
            },
            Dir::Right => Pos {
                x: head.x + 1,
                y: head.y,
            },
        };
        if next.x < 0 || next.y < 0 || next.x >= self.board_w || next.y >= self.board_h {
            self.game_over = true;
            return;
        }
        let ate = next == self.food;
        let check_len = if ate { self.len } else { self.len - 1 };
        let mut i = 0;
        while i < check_len {
            if self.body[i] == next {
                self.game_over = true;
                return;
            }
            i += 1;
        }
        if ate && self.len < MAX_SNAKE {
            self.len += 1;
        }
        let mut j = self.len - 1;
        while j > 0 {
            self.body[j] = self.body[j - 1];
            j -= 1;
        }
        self.body[0] = next;
        if ate {
            self.score += 1;
            if self.score > self.best {
                self.best = self.score;
            }
            self.spawn_food();
        }
    }

    fn handle_key(&mut self, code: i32) {
        let want = match code {
            KEY_UP | 119 => Some(Dir::Up),       // Up / 'w'
            KEY_DOWN | 115 => Some(Dir::Down),   // Down / 's'
            KEY_LEFT | 97 => Some(Dir::Left),    // Left / 'a'
            KEY_RIGHT | 100 => Some(Dir::Right), // Right / 'd'
            _ => None,
        };
        if let Some(dir) = want {
            // Steering must not dismiss the result by accident.
            if self.game_over {
                return;
            }
            if !self.started {
                self.started = true;
                if self.dir.opposite(dir) {
                    self.body[..self.len].reverse();
                    self.dir = dir;
                }
            }
            if !self.dir.opposite(dir) {
                self.next_dir = dir;
            }
            self.paused = false;
            return;
        }
        match code {
            KEY_SPACE | 112 => {
                // Space / 'p'
                if self.game_over {
                    self.reset();
                } else if !self.started {
                    self.started = true;
                } else {
                    self.paused = !self.paused;
                }
            }
            KEY_ENTER | 114 => {
                // Enter / 'r'
                self.reset();
            }
            _ => {}
        }
    }

    /// Plain ASCII on the terminal background. The border runs along the window's edges.
    fn draw(&self) {
        unsafe { clear(BG) };

        let (right, bottom) = (self.board_w * CELL_W + 1, self.board_h + 1);
        let wall = if self.game_over { RED } else { MUTED };
        for x in 1..right {
            put(x, 0, b'-', wall);
            put(x, bottom, b'-', wall);
        }
        for y in 1..bottom {
            put(0, y, b'|', wall);
            put(right, y, b'|', wall);
        }
        for (x, y) in [(0, 0), (right, 0), (0, bottom), (right, bottom)] {
            put(x, y, b'+', wall);
        }
        let mut score_buf = [0u8; 34];
        let score_len = format_scores(&mut score_buf, self.score, self.best);
        draw_str(2, 0, &score_buf[..score_len], FG);

        self.put_cell(self.food, b'*', RED);
        for (i, &seg) in self.body[..self.len].iter().enumerate().rev() {
            let ch = if i == 0 { b'@' } else { b'o' };
            let color = if i == 0 && self.game_over { RED } else { GREEN };
            self.put_cell(seg, ch, color);
        }

        let message: Option<(&[u8], i32)> = if self.game_over {
            Some((b" Game over. Press Enter to play again. ", RED))
        } else if self.paused {
            Some((b" Paused. Press Space to resume. ", YELLOW))
        } else if !self.started {
            Some((b" Steer with the arrow keys or WASD. Space pauses. ", FG))
        } else {
            None
        };
        if let Some((text, color)) = message {
            let x = (right + 1 - text.len() as i32) / 2;
            // Above the center row, where a new snake waits.
            let y = (self.board_h / 2 - 2).max(1);
            draw_str(x.max(1), y, text, color);
        }
    }

    fn put_cell(&self, pos: Pos, ch: u8, fg: i32) {
        put(1 + pos.x * CELL_W, 1 + pos.y, ch, fg);
    }
}

fn put(x: i32, y: i32, ch: u8, fg: i32) {
    unsafe { set_cell(x, y, i32::from(ch), fg, BG) };
}

fn draw_str(x: i32, y: i32, bytes: &[u8], fg: i32) {
    unsafe { set_text(x, y, bytes.as_ptr(), bytes.len() as i32, fg, BG) };
}

fn format_scores(buf: &mut [u8; 34], score: u32, best: u32) -> usize {
    let mut i = 0;
    for &b in b" Score " {
        buf[i] = b;
        i += 1;
    }
    i += write_u32(&mut buf[i..], score);
    for &b in b"  Best " {
        buf[i] = b;
        i += 1;
    }
    i += write_u32(&mut buf[i..], best);
    buf[i] = b' ';
    i + 1
}

fn write_u32(out: &mut [u8], mut n: u32) -> usize {
    let mut digits = [0u8; 10];
    let mut len = 0;
    if n == 0 {
        out[0] = b'0';
        return 1;
    }
    while n > 0 {
        digits[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
    }
    let mut i = 0;
    while i < len {
        out[i] = digits[len - 1 - i];
        i += 1;
    }
    len
}

static mut GAME: Game = Game::new();

#[unsafe(no_mangle)]
pub extern "C" fn blitz_init(cols: i32, rows: i32, seed: i64) {
    unsafe {
        let game = &mut *core::ptr::addr_of_mut!(GAME);
        if seed != 0 {
            game.rng = seed as u64;
        }
        game.fit_board(cols, rows);
        game.reset();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_resize(cols: i32, rows: i32) {
    unsafe {
        let game = &mut *core::ptr::addr_of_mut!(GAME);
        game.resize(cols, rows);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_key(code: i32) {
    unsafe {
        (&mut *core::ptr::addr_of_mut!(GAME)).handle_key(code);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_tick(_elapsed_ms: i32) {
    unsafe {
        (&mut *core::ptr::addr_of_mut!(GAME)).step();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn blitz_render() {
    unsafe {
        (&*core::ptr::addr_of!(GAME)).draw();
    }
}
