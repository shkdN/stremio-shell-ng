use crate::stremio_app::constants::{WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH};
use libmpv2::{
    events::{Event as MpvEvent, PropertyData},
    mpv_end_file_reason, Format, Mpv,
};
use native_windows_derive::NwgPartial;
use native_windows_gui as nwg;
use std::{
    cell::{Cell, RefCell},
    env,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use winapi::{
    ctypes::c_void,
    shared::minwindef::{BOOL, TRUE},
    um::winuser::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION},
};

/// The animation shared with the macOS app, installed next to the executable.
const ANIMATION_FILE: &str = "splash.mp4";
/// The animation's last frame, shown when Windows animations are turned off.
const STILL_FILE: &str = "splash.jpg";
/// Stop waiting for the animation after this long, in case the player gets stuck.
const ANIMATION_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Default, NwgPartial)]
pub struct SplashImage {
    #[nwg_resource]
    embed: nwg::EmbedResource,
    #[nwg_resource(size: Some((300,300)), source_embed: Some(&data.embed), source_embed_str: Some("SPLASHIMAGE"))]
    splash_image: nwg::Bitmap,
    #[nwg_layout(spacing: 0, min_size: [WINDOW_MIN_WIDTH as u32, WINDOW_MIN_HEIGHT as u32])]
    grid: nwg::GridLayout,
    #[nwg_control(background_color: Some(Self::BG_COLOR))]
    #[nwg_layout_item(layout: grid, col: 0, row: 0)]
    splash: nwg::ImageFrame,
    player: RefCell<Option<SplashPlayer>>,
    notice: Cell<Option<nwg::NoticeSender>>,
    /// The app is ready and only waits for the animation to end.
    reveal_pending: Cell<bool>,
}

impl SplashImage {
    /// Matches the animation's background, so nothing flashes before its first frame.
    const BG_COLOR: [u8; 3] = [0, 0, 0];

    /// Plays the startup animation, or shows its last frame when Windows animations are off.
    /// `notice` is called on the UI thread whenever the animation ends or fails.
    pub fn start(&self, notice: nwg::NoticeSender) {
        self.notice.set(Some(notice));
        self.play(if animations_enabled() {
            ANIMATION_FILE
        } else {
            STILL_FILE
        });
    }
    /// Hides the splash once the animation has played to the end.
    pub fn finish(&self) {
        if self.animating() {
            self.reveal_pending.set(true);
        } else {
            self.hide();
        }
    }
    /// Handles the notice given to `start`.
    pub fn on_player_notice(&self) {
        let Some(status) = self.player.borrow().as_ref().map(|p| p.status.clone()) else {
            return;
        };
        if status.failed.load(Ordering::Acquire) {
            self.stop();
            self.splash.set_bitmap(Some(&self.splash_image));
        }
        if self.reveal_pending.get() && !self.animating() {
            self.hide();
        }
    }
    pub fn visible(&self) -> bool {
        self.splash.visible()
    }
    pub fn hide(&self) {
        self.reveal_pending.set(false);
        self.splash.set_visible(false);
        self.stop();
    }
    pub fn show(&self) {
        self.splash.set_visible(true);
        if self.player.borrow().is_none() {
            self.play(STILL_FILE);
        }
    }
    fn animating(&self) -> bool {
        self.player.borrow().as_ref().is_some_and(|player| {
            player.animation
                && !player.status.ended.load(Ordering::Acquire)
                && !player.status.failed.load(Ordering::Acquire)
        })
    }
    fn play(&self, file: &str) {
        self.stop();
        self.splash.set_bitmap(None);
        let player = match (self.notice.get(), self.splash.handle.hwnd()) {
            (Some(notice), Some(hwnd)) => SplashPlayer::new(hwnd as i64, file, notice),
            _ => None,
        };
        if player.is_none() {
            self.splash.set_bitmap(Some(&self.splash_image));
        }
        *self.player.borrow_mut() = player;
    }
    fn stop(&self) {
        if let Some(player) = self.player.borrow_mut().take() {
            // The watcher thread sees the shutdown and frees the player off the UI thread.
            player.mpv.command("quit", &[]).ok();
        }
    }
}

#[derive(Default)]
struct PlayerStatus {
    ended: AtomicBool,
    failed: AtomicBool,
}

struct SplashPlayer {
    mpv: Arc<Mpv>,
    status: Arc<PlayerStatus>,
    animation: bool,
}

impl SplashPlayer {
    fn new(hwnd: i64, file: &str, notice: nwg::NoticeSender) -> Option<Self> {
        let path = asset_path(file)?;
        let mpv = Mpv::with_initializer(|init| {
            init.set_property("wid", hwnd)?;
            init.set_property("keep-open", "yes")?;
            init.set_property("image-display-duration", "inf")?;
            for (name, value) in [
                ("vo", "gpu"),
                ("gpu-context", "d3d11"),
                ("hwdec", "auto-safe"),
                // Fill the window: the edges are dark and the logo stays inside the minimum size.
                ("panscan", "1.0"),
                ("audio", "no"),
                ("media-controls", "no"),
                ("input-cursor", "no"),
                ("cursor-autohide", "no"),
                ("msg-level", "all=no"),
            ] {
                if let Err(error) = init.set_property(name, value) {
                    eprintln!("splash: cannot set {name}={value}: {error:?}");
                }
            }
            Ok(())
        })
        .map_err(|error| eprintln!("splash: cannot create player: {error:?}"))
        .ok()?;
        mpv.observe_property("eof-reached", Format::Flag, 0).ok()?;
        mpv.command("loadfile", &[path.to_str()?]).ok()?;

        let mpv = Arc::new(mpv);
        let status = Arc::new(PlayerStatus::default());
        watch(mpv.clone(), status.clone(), notice);
        Some(Self {
            mpv,
            status,
            animation: file == ANIMATION_FILE,
        })
    }
}

/// Reports when playback reaches the end or fails, until the player shuts down.
fn watch(mpv: Arc<Mpv>, status: Arc<PlayerStatus>, notice: nwg::NoticeSender) {
    thread::spawn(move || {
        let started = Instant::now();
        let end = |failed: bool| {
            if failed {
                status.failed.store(true, Ordering::Release);
            }
            if !status.ended.swap(true, Ordering::AcqRel) || failed {
                notice.notice();
            }
        };
        loop {
            match mpv.wait_event(0.25) {
                Some(Ok(MpvEvent::Shutdown)) => break,
                Some(Ok(MpvEvent::PropertyChange {
                    name: "eof-reached",
                    change: PropertyData::Flag(true),
                    ..
                })) => end(false),
                Some(Ok(MpvEvent::EndFile(reason))) if reason == mpv_end_file_reason::Error => {
                    end(true)
                }
                _ if started.elapsed() > ANIMATION_TIMEOUT => end(false),
                _ => {}
            }
        }
    });
}

fn asset_path(file: &str) -> Option<PathBuf> {
    let path = env::current_exe().ok()?.parent()?.join(file);
    path.is_file().then_some(path)
}

/// Whether Windows animations are on (Settings > Accessibility > Visual effects).
fn animations_enabled() -> bool {
    let mut enabled: BOOL = TRUE;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut enabled as *mut BOOL as *mut c_void,
            0,
        )
    };
    ok == 0 || enabled != 0
}
