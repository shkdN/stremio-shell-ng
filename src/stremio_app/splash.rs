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

const BG: [f32; 3] = [27., 17., 38.];
const LOGO_TOP: [f32; 3] = [132., 96., 250.];
const LOGO_BOTTOM: [f32; 3] = [22., 88., 226.];
/// Distance from the logo centre to a corner of the diamond at 100% scaling, in pixels.
const LOGO_SIZE: f32 = 118.;
/// Corner radius of the diamond, in logo units (1.0 = centre to corner).
const CORNER: f32 = 0.17;
/// Gap between the logo and the orbit track, in logo units.
const TRACK_GAP: f32 = 0.2;
/// Half of the animated square, in logo units. Every effect fades out before its border.
const REGION: f32 = 2.2;
const PLAY: [[f32; 2]; 3] = [[-0.2, -0.31], [0.33, 0.], [-0.2, 0.31]];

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

/// Values for one pixel of the animated square that don't change between frames.
#[derive(Clone, Copy, Default)]
struct Pixel {
    logo: [u8; 3],
    logo_cover: u8,
    lift: u8,
    glow: u8,
    /// Distance to the orbit track in 1/8 pixels, saturating.
    track: u8,
    angle: u16,
    diagonal: i16,
}

struct Layer {
    dpi: u32,
    side: usize,
    pixels: Vec<Pixel>,
}

#[derive(Default)]
struct Animation {
    started: Option<Instant>,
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
        let layer = self.layer.as_ref().expect("splash layer");
        layer.render(time, dpi as f32 / 96., &mut self.frame);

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

impl Layer {
    fn new(dpi: u32) -> Self {
        let scale = dpi as f32 / 96.;
        let length = LOGO_SIZE * scale;
        let side = (REGION * length).ceil() as usize * 2;
        let mut pixels = vec![Pixel::default(); side * side];
        for (index, pixel) in pixels.iter_mut().enumerate() {
            let x = ((index % side) as f32 + 0.5 - side as f32 / 2.) / length;
            let y = ((index / side) as f32 + 0.5 - side as f32 / 2.) / length;
            let distance = diamond(x, y, 0.);
            let radius = (x * x + y * y).sqrt();
            let edge = 1. - smoothstep(1.35, 2.15, radius);

            let play = unit(0.5 - (triangle(x, y) - 0.045) * length);
            let gradient = unit((y + 0.95) / 1.9);
            for (channel, value) in pixel.logo.iter_mut().enumerate() {
                let color = mix(LOGO_TOP[channel], LOGO_BOTTOM[channel], gradient);
                *value = mix(color, 255., play) as u8;
            }
            pixel.logo_cover = to_byte(0.5 - distance * length);
            pixel.lift = to_byte((-(radius * radius) / 2.2).exp() * edge);
            if distance > 0. {
                pixel.glow = to_byte((-distance / 0.32).exp() * edge);
            }
            let track = diamond(x, y, TRACK_GAP).abs() * length;
            pixel.track = (track * 8.).min(255.) as u8;
            pixel.angle = ((y.atan2(x) + PI) / TAU * 65535.) as u16;
            pixel.diagonal = ((x - y) * FRAC_1_SQRT_2 * 8192.) as i16;
        }
        Layer { dpi, side, pixels }
    }

    fn render(&self, time: f32, scale: f32, frame: &mut Vec<u32>) {
        frame.resize(self.pixels.len(), 0);
        let intro = ease_out(time / 0.7);
        let pulse = 0.5 + 0.5 * ((time / 2.4) * TAU - PI / 2.).sin();
        let glow = intro * (0.28 + 0.22 * pulse);
        let lift = intro / 255.;
        // The comet starts at the top and laps the logo every 1.6s.
        let head = (PI / 2. + time * TAU / 1.6).rem_euclid(TAU);
        let tail = 2.4;
        let track_alpha = ease_out((time - 0.25) / 0.6);
        let track_width = 1.4 * scale;
        let bloom_width = 7. * scale;
        // A light sweeps across the logo for 0.9s every 3.2s.
        let shine = if time > 0.6 {
            ((time - 0.6) % 3.2) / 0.9
        } else {
            -1.
        };
        let shine_at = mix(-1.1, 1.1, shine);

        for (out, pixel) in frame.iter_mut().zip(self.pixels.iter()) {
            let lift = pixel.lift as f32 * lift;
            let glow = pixel.glow as f32 / 255. * glow;
            let mut r = BG[0] + 14. * lift + 118. * glow;
            let mut g = BG[1] + 9. * lift + 82. * glow;
            let mut b = BG[2] + 26. * lift + 245. * glow;

            let track = pixel.track as f32 / 8.;
            if track_alpha > 0. && track < 16. * scale {
                let angle = pixel.angle as f32 / 65535. * TAU;
                let delta = (head - angle).rem_euclid(TAU);
                let comet = if delta < tail {
                    (1. - delta / tail).powi(2)
                } else {
                    0.
                };
                let cover = unit(1. - (track - track_width) / scale);
                let alpha = cover * track_alpha * (0.1 + 0.9 * comet);
                let bright = comet * comet;
                r = mix(r, mix(96., 225., bright), alpha);
                g = mix(g, mix(110., 215., bright), alpha);
                b = mix(b, 255., alpha);
                let near = delta.min(TAU - delta);
                let bloom = track_alpha
                    * (-(near / 0.22).powi(2)).exp()
                    * (-(track / bloom_width).powi(2)).exp()
                    * 0.55;
                r += 150. * bloom;
                g += 140. * bloom;
                b += 255. * bloom;
            }

            if pixel.logo_cover > 0 {
                let mut logo = [
                    pixel.logo[0] as f32,
                    pixel.logo[1] as f32,
                    pixel.logo[2] as f32,
                ];
                if (0. ..=1.).contains(&shine) {
                    let diagonal = pixel.diagonal as f32 / 8192.;
                    let light = (-((diagonal - shine_at) / 0.16).powi(2)).exp() * 0.32;
                    for value in logo.iter_mut() {
                        *value = mix(*value, 255., light);
                    }
                }
                let alpha = pixel.logo_cover as f32 / 255. * intro;
                r = mix(r, logo[0], alpha);
                g = mix(g, logo[1], alpha);
                b = mix(b, logo[2], alpha);
            }

            *out = (channel(r) << 16) | (channel(g) << 8) | channel(b);
        }
    }
}

/// Signed distance to the rounded diamond, grown by `grow`, in logo units.
fn diamond(x: f32, y: f32, grow: f32) -> f32 {
    let a = ((x + y) * FRAC_1_SQRT_2).abs();
    let b = ((y - x) * FRAC_1_SQRT_2).abs();
    let half = FRAC_1_SQRT_2 - CORNER + grow;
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

fn to_byte(value: f32) -> u8 {
    (unit(value) * 255.) as u8
}

fn channel(value: f32) -> u32 {
    value.clamp(0., 255.) as u32
}
