//! Offscreen software renderer (no window): used for screenshots and tests.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(super) struct OffscreenQueue {
    jobs: VecDeque<Job>,
    quit: bool,
}

#[derive(Clone, Default)]
pub(super) struct OffscreenShared(Arc<(Mutex<OffscreenQueue>, Condvar)>);

pub(super) struct OffscreenProxy(OffscreenShared);

impl EventLoopProxy for OffscreenProxy {
    fn quit_event_loop(&self) -> std::result::Result<(), EventLoopError> {
        let (m, c) = &*self.0 .0;
        m.lock().unwrap().quit = true;
        c.notify_all();
        Ok(())
    }

    fn invoke_from_event_loop(&self, event: Job) -> std::result::Result<(), EventLoopError> {
        let (m, c) = &*self.0 .0;
        m.lock().unwrap().jobs.push_back(event);
        c.notify_all();
        Ok(())
    }
}

pub(super) struct OffscreenPlatform {
    window: Rc<MinimalSoftwareWindow>,
    shared: OffscreenShared,
    start: Instant,
}

/// Frozen animation clock in ms (`u64::MAX` = real time); see [`freeze_time`].
static FROZEN_MS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Stop the offscreen clock at `at` (screenshots and golden tests: every `animation-tick()` effect, such as the
/// voice waves, busy dots and weather drift, is drawn at the same phase on every run). `None`: real time again.
pub(super) fn freeze_time(at: Option<Duration>) {
    let ms = at.map_or(u64::MAX, |d| d.as_millis().min(u64::MAX as u128 - 1) as u64);
    FROZEN_MS.store(ms, Ordering::Relaxed);
}

thread_local! {
    /// `HOMEPOD_OFFSCREEN` app runs: draw every frame into this buffer (screenshots draw on demand instead).
    static FRAME_BUFFER: RefCell<Option<Vec<PremultipliedRgbaColor>>> = const { RefCell::new(None) };
}

/// Draw frames in the offscreen event loop, as a screen would (for `HOMEPOD_OFFSCREEN=1` start-up timing).
pub(super) fn enable_offscreen_frames(window: &MinimalSoftwareWindow) {
    let size = window.size();
    FRAME_BUFFER.with(|b| {
        *b.borrow_mut() = Some(vec![
            PremultipliedRgbaColor::default();
            size.width as usize * size.height as usize
        ])
    });
}

/// Draw a frame if the window needs one and frames are enabled; logs the first one.
fn draw_offscreen_frame(window: &MinimalSoftwareWindow) {
    FRAME_BUFFER.with(|b| {
        let mut b = b.borrow_mut();
        let Some(buf) = b.as_mut() else { return };
        let stride = window.size().width as usize;
        let drawn = window.draw_if_needed(|renderer| {
            renderer.render(buf, stride);
        });
        static FIRST: std::sync::Once = std::sync::Once::new();
        if drawn {
            FIRST.call_once(|| super::startup::mark("first frame"));
        }
    });
}

impl Platform for OffscreenPlatform {
    fn create_window_adapter(&self) -> std::result::Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        match FROZEN_MS.load(Ordering::Relaxed) {
            u64::MAX => self.start.elapsed(),
            ms => Duration::from_millis(ms),
        }
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(OffscreenProxy(self.shared.clone())))
    }

    fn run_event_loop(&self) -> std::result::Result<(), PlatformError> {
        let (m, c) = &*self.shared.0;
        loop {
            slint::platform::update_timers_and_animations();
            let jobs: Vec<Job> = {
                let mut q = m.lock().unwrap();
                if q.quit {
                    q.quit = false;
                    return Ok(());
                }
                q.jobs.drain(..).collect()
            };
            for j in jobs {
                j();
            }
            draw_offscreen_frame(&self.window);
            let q = m.lock().unwrap();
            if q.jobs.is_empty() && !q.quit {
                let _ = c.wait_timeout(q, Duration::from_millis(50)).unwrap();
            }
        }
    }
}

pub(super) static OFFSCREEN_INSTALLED: OnceLock<()> = OnceLock::new();
thread_local! {
    static OFFSCREEN_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// Give the offscreen window a physical size of `w`x`h` at the scale that makes it 400 logical px tall.
pub(super) fn set_offscreen_size(window: &MinimalSoftwareWindow, w: u32, h: u32) {
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
        scale_factor: pack::scale_for(h),
    });
    window.set_size(slint::PhysicalSize::new(w, h));
}

pub(super) fn ensure_offscreen_platform(w: u32, h: u32) -> Rc<MinimalSoftwareWindow> {
    if let Some(existing) = OFFSCREEN_WINDOW.with(|x| x.borrow().clone()) {
        set_offscreen_size(&existing, w, h);
        return existing;
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    set_offscreen_size(&window, w, h);
    OFFSCREEN_WINDOW.with(|x| *x.borrow_mut() = Some(window.clone()));
    if OFFSCREEN_INSTALLED.get().is_none() {
        let _ = slint::platform::set_platform(Box::new(OffscreenPlatform {
            window: window.clone(),
            shared: OffscreenShared::default(),
            start: Instant::now(),
        }));
        let _ = OFFSCREEN_INSTALLED.set(());
    }
    window
}

thread_local! {
    /// When set, `render_to_png` only renders screens whose file name is listed (the rest of the
    /// showcase still runs its state changes, which are cheap). Used by the golden screenshot test
    /// and by `HOMEPOD_SHOTS_ONLY=name1,name2` for quick looks at a few screens.
    static SHOT_FILTER: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Limit `render_to_png` to these file names (`None` = render everything).
pub(super) fn set_shot_filter(names: Option<Vec<String>>) {
    SHOT_FILTER.with(|f| *f.borrow_mut() = names);
}

fn shot_wanted(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    SHOT_FILTER.with(|f| {
        f.borrow()
            .as_ref()
            .is_none_or(|names| names.iter().any(|n| name.contains(n.as_str())))
    })
}

pub(super) fn render_to_png(window: &MinimalSoftwareWindow, path: &Path) -> Result<()> {
    if !shot_wanted(path) {
        return Ok(());
    }
    let size = window.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    // Move the animation clock to the platform time (frozen in screenshots), so `animation-tick()` is set.
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buf, w);
    });
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in buf {
        let a = p.alpha.max(1) as u32;
        let un = |c: u8| ((c as u32 * 255 + a / 2) / a).min(255) as u8;
        rgba.extend_from_slice(&[un(p.red), un(p.green), un(p.blue), 255]);
    }
    image::save_buffer(
        path,
        &rgba,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgba8,
    )
    .with_context(|| format!("save screenshot {}", path.display()))
}
