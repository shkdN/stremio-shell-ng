use crate::stremio_app::constants::{WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH};
use native_windows_derive::NwgPartial;
use native_windows_gui as nwg;
use std::{
    cell::RefCell,
    f32::consts::{FRAC_1_SQRT_2, PI, TAU},
    mem, ptr,
    rc::Rc,
    time::Instant,
};
use winapi::{
    shared::windef::{HGDIOBJ, HWND, RECT},
    um::{
        wingdi::{
            CreateSolidBrush, DeleteObject, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER,
            BI_RGB, DIB_RGB_COLORS, RGB,
        },
        winuser::{
            BeginPaint, EndPaint, FillRect, GetClientRect, GetDpiForWindow, InvalidateRect,
            KillTimer, SetTimer, PAINTSTRUCT, WM_ERASEBKGND, WM_PAINT, WM_TIMER,
        },
    },
};

const HANDLER_ID: usize = 0x10010;
const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 15;
/// The waiting animation moves slowly, so it is drawn less often.
const IDLE_FRAME_MS: u32 = 33;

const BG: [f32; 3] = [27., 17., 38.];
const LOGO_TOP: [f32; 3] = [132., 96., 250.];
const LOGO_BOTTOM: [f32; 3] = [22., 88., 226.];
/// Distance from the logo centre to a corner of the diamond at 100% scaling, in pixels.
const LOGO_SIZE: f32 = 118.;
/// Corner radius of the diamond, in logo units (1.0 = centre to corner).
const CORNER: f32 = 0.17;
/// Half of the animated square, in logo units. Every effect fades out before its border.
const REGION: f32 = 2.6;
const PLAY: [[f32; 2]; 3] = [[-0.2, -0.31], [0.33, 0.], [-0.2, 0.31]];
const RAYS: usize = 1024;
/// Radius lookup buckets per logo unit.
const RING_STEPS: f32 = 128.;

// Timeline, in seconds.
const GATHER: (f32, f32) = (0., 0.85);
const TRACE: (f32, f32) = (0.55, 1.15);
const FILL: (f32, f32) = (1.05, 1.6);
const POP: (f32, f32) = (1.5, 1.95);
const IDLE: f32 = 1.8;

#[derive(Default, NwgPartial)]
pub struct SplashImage {
    #[nwg_layout(margin: [0, 0, 0, 0], spacing: 0, min_size: [WINDOW_MIN_WIDTH as u32, WINDOW_MIN_HEIGHT as u32])]
    grid: nwg::GridLayout,
    #[nwg_control(background_color: Some(Self::BG_COLOR))]
    #[nwg_layout_item(layout: grid, col: 0, row: 0)]
    splash: nwg::ImageFrame,
    animation: Rc<RefCell<Animation>>,
    paint_handler: RefCell<Option<nwg::RawEventHandler>>,
}

impl SplashImage {
    const BG_COLOR: [u8; 3] = [27, 17, 38];

    /// Paints the animated splash instead of the static control and starts the animation.
    pub fn start(&self) {
        let animation = self.animation.clone();
        let handler = nwg::bind_raw_event_handler(
            &self.splash.handle,
            HANDLER_ID,
            move |hwnd, msg, w, _l| match msg {
                WM_ERASEBKGND => Some(1),
                WM_TIMER if w == TIMER_ID => {
                    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                    Some(0)
                }
                WM_PAINT => {
                    if let Ok(mut animation) = animation.try_borrow_mut() {
                        animation.paint(hwnd);
                    }
                    Some(0)
                }
                _ => None,
            },
        );
        *self.paint_handler.borrow_mut() = handler.ok();
        if self.visible() {
            self.set_timer(true);
        }
    }
    pub fn visible(&self) -> bool {
        self.splash.visible()
    }
    pub fn hide(&self) {
        self.set_timer(false);
        self.splash.set_visible(false);
        // Free the frame buffers while the splash isn't shown.
        *self.animation.borrow_mut() = Animation::default();
    }
    pub fn show(&self) {
        *self.animation.borrow_mut() = Animation::default();
        self.splash.set_visible(true);
        self.set_timer(true);
    }
    fn set_timer(&self, enabled: bool) {
        if self.paint_handler.borrow().is_none() {
            return;
        }
        if let Some(hwnd) = self.splash.handle.hwnd() {
            unsafe {
                if enabled {
                    SetTimer(hwnd, TIMER_ID, FRAME_MS, None);
                } else {
                    KillTimer(hwnd, TIMER_ID);
                }
            }
        }
    }
}

#[derive(Default)]
struct Animation {
    started: Option<Instant>,
    slowed: bool,
    layer: Option<Layer>,
    frame: Vec<u32>,
}

impl Animation {
    fn paint(&mut self, hwnd: HWND) {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let stale = match &self.layer {
            Some(layer) => layer.dpi != dpi,
            None => true,
        };
        if stale {
            self.layer = Some(Layer::new(dpi));
        }
        let time = self
            .started
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_secs_f32();
        let layer = self.layer.as_mut().expect("splash layer");
        layer.render(time, &mut self.frame);
        if !self.slowed && time > IDLE + 1. {
            self.slowed = true;
            unsafe { SetTimer(hwnd, TIMER_ID, IDLE_FRAME_MS, None) };
        }

        let side = layer.side as i32;
        unsafe {
            let mut paint: PAINTSTRUCT = mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut paint);
            let mut client: RECT = mem::zeroed();
            GetClientRect(hwnd, &mut client);
            let x = (client.right - side) / 2;
            let y = (client.bottom - side) / 2;

            // Plain background around the animated square.
            let brush = CreateSolidBrush(RGB(BG[0] as u8, BG[1] as u8, BG[2] as u8));
            let around = [
                rect(0, 0, client.right, y),
                rect(0, y + side, client.right, client.bottom),
                rect(0, y, x, y + side),
                rect(x + side, y, client.right, y + side),
            ];
            for area in around.iter() {
                FillRect(hdc, area, brush);
            }
            DeleteObject(brush as HGDIOBJ);

            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = side;
            info.bmiHeader.biHeight = -side;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            SetDIBitsToDevice(
                hdc,
                x,
                y,
                side as u32,
                side as u32,
                0,
                0,
                0,
                side as u32,
                self.frame.as_ptr() as *const _,
                &info,
                DIB_RGB_COLORS,
            );
            EndPaint(hwnd, &paint);
        }
    }
}

/// Values for one pixel of the animated square that don't change between frames.
#[derive(Clone, Copy, Default)]
struct Pixel {
    /// Gradient colour of the logo at this pixel.
    logo: [u8; 3],
    /// How much of the pixel the diamond covers.
    cover: u8,
    /// How much of the pixel the play button covers.
    play: u8,
    /// Backdrop light, glow and light-ray strength around the logo.
    lift: u8,
    glow: u8,
    ray: u8,
    /// Distance to the diamond outline in 1/8 pixels, saturating.
    outline: u8,
    /// Position along the outline, 0 at the top corner and 255 at the bottom one.
    along: u8,
    /// Index into the light-ray table.
    angle: u16,
    /// Distance from the centre, in 1/RING_STEPS logo units.
    radius: u16,
    /// Position across the logo for the light sweep, in 1/8192 logo units.
    diagonal: i16,
}

struct Particle {
    from: (f32, f32),
    to: (f32, f32),
    delay: f32,
    size: f32,
    swirl: f32,
}

struct Spark {
    x: f32,
    offset: f32,
    speed: f32,
    phase: f32,
    size: f32,
    drift: f32,
}

struct Layer {
    dpi: u32,
    side: usize,
    length: f32,
    scale: f32,
    pixels: Vec<Pixel>,
    particles: Vec<Particle>,
    sparks: Vec<Spark>,
    rays: Vec<f32>,
    ring: Vec<f32>,
    surface: Vec<f32>,
    color: Vec<[f32; 3]>,
}

impl Layer {
    fn new(dpi: u32) -> Self {
        let scale = dpi as f32 / 96.;
        let length = LOGO_SIZE * scale;
        let side = (REGION * length).ceil() as usize * 2;
        let mut pixels = vec![Pixel::default(); side * side];
        for (index, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = position(index, side, length);
            let distance = diamond(x, y);
            let radius = (x * x + y * y).sqrt();
            let edge = edge(radius);
            let gradient = unit((y + 0.95) / 1.9);
            for (i, value) in pixel.logo.iter_mut().enumerate() {
                *value = mix(LOGO_TOP[i], LOGO_BOTTOM[i], gradient) as u8;
            }
            pixel.cover = to_byte(0.5 - distance * length);
            pixel.play = to_byte(0.5 - (triangle(x, y) - 0.045) * length);
            pixel.lift = to_byte((-(radius * radius) / 2.4).exp() * edge);
            if distance > 0. {
                pixel.glow = to_byte((-distance / 0.3).exp() * edge);
                pixel.ray = to_byte(
                    (-(radius - 0.9) / 0.9).exp().min(1.) * edge * smoothstep(0., 0.25, distance),
                );
            }
            pixel.outline = (distance.abs() * length * 8.).min(255.) as u8;
            let angle = x.atan2(-y);
            pixel.along = (angle.abs() / PI * 255.) as u8;
            pixel.angle = (((angle + PI) / TAU * RAYS as f32) as usize % RAYS) as u16;
            pixel.radius = (radius * RING_STEPS) as u16;
            pixel.diagonal = ((x - y) * FRAC_1_SQRT_2 * 8192.) as i16;
        }

        let mut random = Random(7);
        let particles = (0..140)
            .map(|_| {
                let to = outline_point(random.next());
                let angle = random.next() * TAU;
                let distance = 1.7 + random.next() * 0.9;
                Particle {
                    from: (angle.cos() * distance, angle.sin() * distance),
                    to,
                    delay: random.next() * 0.3,
                    size: 0.8 + random.next() * 1.2,
                    swirl: (random.next() - 0.5) * 2.2,
                }
            })
            .collect();
        let sparks = (0..46)
            .map(|_| Spark {
                x: (random.next() - 0.5) * 3.6,
                offset: random.next(),
                speed: 0.05 + random.next() * 0.08,
                phase: random.next() * TAU,
                size: 0.6 + random.next() * 1.3,
                drift: (random.next() - 0.5) * 0.25,
            })
            .collect();

        Layer {
            dpi,
            side,
            length,
            scale,
            pixels,
            particles,
            sparks,
            rays: vec![0.; RAYS],
            ring: vec![0.; (REGION * 1.5 * RING_STEPS) as usize],
            surface: vec![0.; side],
            color: Vec::new(),
        }
    }

    fn render(&mut self, time: f32, frame: &mut Vec<u32>) {
        let (side, length, scale) = (self.side, self.length, self.scale);
        let trace = ease_in_out(phase(time, TRACE));
        let fill = ease_in_out(phase(time, FILL));
        let pop = phase(time, POP);
        let pop_scale = if pop > 0. { ease_out_back(pop) } else { 0. };
        let settled = fill >= 1. && pop >= 1.;
        let idle = ease_out(time - IDLE);
        let flash = (-((time - 1.17) / 0.09).powi(2)).exp() * 0.9
            + (-((time - POP.0 - 0.08) / 0.12).powi(2)).exp() * 0.7;
        let breathe = 0.5 + 0.5 * ((time - IDLE) / 2.6 * TAU).sin();
        let glow = unit(fill * 0.35 + idle * 0.12 * breathe + flash * 0.35);
        let lift = 0.25 + 0.75 * fill.max(idle);
        let shock = if pop > 0. {
            unit((time - POP.0) / 0.9)
        } else {
            0.
        };
        let shock_alpha = if pop > 0. {
            (1. - shock).powi(2) * 0.85
        } else {
            0.
        };
        let shock_radius = mix(0.75, REGION - 0.3, ease_out(shock));
        let level = mix(1.08, -1.08, fill);
        let shine = if time > 2.6 {
            ((time - 2.6) % 3.6) / 0.9
        } else {
            -1.
        };
        let shine_at = mix(-1.1, 1.1, shine);
        let outline_limit = (0.08 * length * 8.) as u8;

        let turn = time * 0.18;
        for (index, ray) in self.rays.iter_mut().enumerate() {
            let angle = index as f32 / RAYS as f32 * TAU - PI;
            *ray = idle
                * ((0.5 + 0.5 * (angle * 9. + turn).sin()).powi(8) * 0.33
                    + (0.5 + 0.5 * (angle * 5. - turn * 1.7).sin()).powi(10) * 0.2);
        }
        for (index, ring) in self.ring.iter_mut().enumerate() {
            let radius = index as f32 / RING_STEPS;
            *ring = (-((radius - shock_radius) / 0.045).powi(2)).exp() * shock_alpha;
        }
        for (column, surface) in self.surface.iter_mut().enumerate() {
            let x = (column as f32 + 0.5 - side as f32 / 2.) / length;
            *surface =
                level + 0.035 * (x * 11. + time * 9.).sin() + 0.02 * (x * 23. - time * 13.).sin();
        }

        self.color.resize(self.pixels.len(), [0.; 3]);
        for (index, (pixel, out)) in self.pixels.iter().zip(self.color.iter_mut()).enumerate() {
            let lift = pixel.lift as f32 / 255. * lift;
            let glow = pixel.glow as f32 / 255. * glow;
            let mut color = [
                BG[0] + 14. * lift + 118. * glow,
                BG[1] + 9. * lift + 82. * glow,
                BG[2] + 28. * lift + 245. * glow,
            ];
            if pixel.ray > 0 && idle > 0. {
                let ray = self.rays[pixel.angle as usize] * pixel.ray as f32 / 255.;
                add(&mut color, [80., 60., 190.], ray);
            }
            if shock_alpha > 0. {
                let ring = self.ring[(pixel.radius as usize).min(self.ring.len() - 1)];
                add(&mut color, [150., 140., 255.], ring);
            }
            if trace > 0. && pixel.outline < outline_limit {
                let distance = pixel.outline as f32 / 8.;
                let along = pixel.along as f32 / 255.;
                let drawn = unit((trace - along) * 40.);
                let line = unit(1. - (distance - scale) / scale)
                    * drawn
                    * unit(1. - fill * 0.85 + flash * 0.5);
                blend(&mut color, [200., 185., 255.], line);
                if trace < 1. {
                    let head = (-((along - trace) / 0.035).powi(2)).exp()
                        * (-(distance / length / 0.05).powi(2)).exp();
                    add(&mut color, [200., 190., 255.], head);
                }
            }
            if fill > 0. && pixel.cover > 0 {
                let mut logo = [
                    pixel.logo[0] as f32,
                    pixel.logo[1] as f32,
                    pixel.logo[2] as f32,
                ];
                let mut filled = pixel.cover as f32 / 255.;
                if !settled {
                    let (x, y) = position(index, side, length);
                    let surface = self.surface[index % side];
                    filled *= unit((y - surface) * length / 1.5 + 0.5);
                    if fill < 1. {
                        let crest = (-((y - surface) / 0.03).powi(2)).exp() * 0.8;
                        blend(&mut logo, [235., 225., 255.], crest);
                    }
                    if pop_scale > 0. && filled > 0. {
                        let distance = triangle(x / pop_scale, y / pop_scale) * pop_scale;
                        blend(
                            &mut logo,
                            [255.; 3],
                            unit(0.5 - (distance - 0.045) * length),
                        );
                    }
                } else {
                    blend(&mut logo, [255.; 3], pixel.play as f32 / 255.);
                }
                if (0. ..=1.).contains(&shine) {
                    let diagonal = pixel.diagonal as f32 / 8192.;
                    let light = (-((diagonal - shine_at) / 0.16).powi(2)).exp() * 0.3;
                    blend(&mut logo, [255.; 3], light);
                }
                blend(&mut color, logo, filled);
            }
            *out = color;
        }

        // Particles flying onto the outline.
        let particles = mem::take(&mut self.particles);
        for particle in particles.iter() {
            let progress = phase(
                time,
                (GATHER.0 + particle.delay, GATHER.1 + particle.delay * 0.4),
            );
            if progress <= 0. || (progress >= 1. && trace >= 1.) {
                continue;
            }
            let eased = ease_in_out(progress);
            let swirl = particle.swirl * (1. - eased);
            let x = mix(particle.from.0, particle.to.0, eased);
            let y = mix(particle.from.1, particle.to.1, eased);
            let (sin, cos) = swirl.sin_cos();
            let mut amount = (progress.min(1.) * PI).sin() * 0.9;
            if progress > 0.9 {
                amount += (1. - trace) * 0.6;
            }
            self.splat(
                (x * cos - y * sin, x * sin + y * cos),
                particle.size * 1.6 * scale,
                amount,
                [190., 170., 255.],
            );
        }
        self.particles = particles;
        // Sparkles drifting up while waiting.
        if idle > 0. {
            let sparks = mem::take(&mut self.sparks);
            for spark in sparks.iter() {
                let life = ((time - IDLE) * spark.speed + spark.offset) % 1.;
                let y = mix(1.6, -1.9, life);
                let x = spark.x + (time * 0.7 + spark.phase).sin() * spark.drift;
                if diamond(x, y).abs() < 0.05 {
                    continue;
                }
                let twinkle = 0.5 + 0.5 * (time * 3. + spark.phase).sin();
                let amount = idle * (life * PI).sin() * (0.25 + 0.55 * twinkle);
                let size = spark.size * 1.3 * scale;
                self.splat((x, y), size, amount, [170., 150., 255.]);
            }
            self.sparks = sparks;
        }

        frame.resize(self.color.len(), 0);
        for (out, color) in frame.iter_mut().zip(self.color.iter()) {
            *out = (channel(color[0]) << 16) | (channel(color[1]) << 8) | channel(color[2]);
        }
    }

    /// Adds a soft dot of light centred on `at` (logo units).
    fn splat(&mut self, at: (f32, f32), size: f32, amount: f32, tint: [f32; 3]) {
        let side = self.side as f32;
        let cx = at.0 * self.length + side / 2.;
        let cy = at.1 * self.length + side / 2.;
        let reach = (size * 3.).ceil();
        let rows = (cy - reach).max(0.) as usize..((cy + reach).min(side - 1.) as usize + 1);
        for row in rows {
            let columns = (cx - reach).max(0.) as usize..((cx + reach).min(side - 1.) as usize + 1);
            for column in columns {
                let dx = column as f32 + 0.5 - cx;
                let dy = row as f32 + 0.5 - cy;
                let index = row * self.side + column;
                let radius = self.pixels[index].radius as f32 / RING_STEPS;
                let light = (-(dx * dx + dy * dy) / (size * size)).exp() * amount * edge(radius);
                add(&mut self.color[index], tint, light);
            }
        }
    }
}

/// Deterministic pseudo-random numbers, so the animation looks the same every time.
struct Random(u32);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 as f32 / 4_294_967_296.
    }
}

fn position(index: usize, side: usize, length: f32) -> (f32, f32) {
    let half = side as f32 / 2.;
    (
        ((index % side) as f32 + 0.5 - half) / length,
        ((index / side) as f32 + 0.5 - half) / length,
    )
}

/// A point on the diamond outline, `at` going 0..1 around it from the top corner.
fn outline_point(at: f32) -> (f32, f32) {
    let corners = [(0., -0.93), (0.93, 0.), (0., 0.93), (-0.93, 0.)];
    let step = (at * 4.) % 4.;
    let index = step as usize % 4;
    let (from, to) = (corners[index], corners[(index + 1) % 4]);
    let amount = step - index as f32;
    (mix(from.0, to.0, amount), mix(from.1, to.1, amount))
}

/// Fades effects out before the border of the animated square.
fn edge(radius: f32) -> f32 {
    1. - smoothstep(REGION - 0.75, REGION - 0.05, radius)
}

/// Signed distance to the rounded diamond, in logo units.
fn diamond(x: f32, y: f32) -> f32 {
    let a = ((x + y) * FRAC_1_SQRT_2).abs();
    let b = ((y - x) * FRAC_1_SQRT_2).abs();
    let half = FRAC_1_SQRT_2 - CORNER;
    let (qa, qb) = (a - half, b - half);
    (qa.max(0.).powi(2) + qb.max(0.).powi(2)).sqrt() + qa.max(qb).min(0.) - CORNER
}

/// Signed distance to the play triangle, in logo units.
fn triangle(x: f32, y: f32) -> f32 {
    let mut distance = f32::MAX;
    let mut inside = 0;
    for (i, &[x0, y0]) in PLAY.iter().enumerate() {
        let [x1, y1] = PLAY[(i + 1) % PLAY.len()];
        let (ex, ey) = (x1 - x0, y1 - y0);
        let (vx, vy) = (x - x0, y - y0);
        let t = unit((vx * ex + vy * ey) / (ex * ex + ey * ey));
        let (qx, qy) = (vx - ex * t, vy - ey * t);
        distance = distance.min(qx * qx + qy * qy);
        if vx * ey - vy * ex < 0. {
            inside += 1;
        }
    }
    if inside == PLAY.len() {
        -distance.sqrt()
    } else {
        distance.sqrt()
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn add(color: &mut [f32; 3], tint: [f32; 3], amount: f32) {
    for (value, tint) in color.iter_mut().zip(tint.iter()) {
        *value += tint * amount;
    }
}

fn blend(color: &mut [f32; 3], target: [f32; 3], amount: f32) {
    for (value, target) in color.iter_mut().zip(target.iter()) {
        *value = mix(*value, *target, amount);
    }
}

fn phase(time: f32, (from, to): (f32, f32)) -> f32 {
    unit((time - from) / (to - from))
}

fn unit(value: f32) -> f32 {
    value.clamp(0., 1.)
}

fn mix(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let t = unit((value - from) / (to - from));
    t * t * (3. - 2. * t)
}

fn ease_out(value: f32) -> f32 {
    1. - (1. - unit(value)).powi(3)
}

fn ease_in_out(value: f32) -> f32 {
    let t = unit(value);
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(3) / 2.
    }
}

fn ease_out_back(value: f32) -> f32 {
    let t = unit(value) - 1.;
    1. + 2.9 * t.powi(3) + 1.9 * t.powi(2)
}

fn to_byte(value: f32) -> u8 {
    (unit(value) * 255.) as u8
}

fn channel(value: f32) -> u32 {
    value.clamp(0., 255.) as u32
}
