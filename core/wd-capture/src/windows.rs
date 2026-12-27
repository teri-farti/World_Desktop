use super::*;
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    dxgi_duplication_api::{DxgiDuplicationApi, DxgiDuplicationFormat},
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::*,
    window::Window,
};
#[derive(Default)]
struct Latest {
    frame: Mutex<Option<(Instant, Instant, Pixels)>>,
    ready: Condvar,
}
impl Latest {
    fn take(&self) -> io::Result<(Instant, Instant, Pixels)> {
        let f = self.frame.lock().map_err(err)?;
        let (mut f, _) = self
            .ready
            .wait_timeout_while(f, Duration::from_secs(2), |slot| slot.is_none())
            .map_err(err)?;
        f.take().ok_or_else(|| io::ErrorKind::TimedOut.into())
    }
}
type Tx = Arc<Latest>;
struct Handler(Tx);
fn err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}
impl GraphicsCaptureApiHandler for Handler {
    type Flags = Tx;
    type Error = io::Error;
    fn new(ctx: Context<Tx>) -> io::Result<Self> {
        Ok(Self(ctx.flags))
    }
    fn on_frame_arrived(
        &mut self,
        frame: &mut windows_capture::frame::Frame,
        _: InternalCaptureControl,
    ) -> io::Result<()> {
        let start = Instant::now();
        let (width, height) = (frame.width(), frame.height());
        let mut scratch = Vec::new();
        let bgra = frame
            .buffer()
            .map_err(err)?
            .as_nopadding_buffer(&mut scratch)
            .to_vec();
        let ready = Instant::now();
        *self.0.frame.lock().map_err(err)? = Some((
            start,
            ready,
            Pixels {
                width,
                height,
                bgra,
            },
        ));
        self.0.ready.notify_one();
        Ok(())
    }
}
enum Source {
    Private(Box<dyn Fn() -> io::Result<Pixels> + Send>),
    Window(CaptureControl<Handler, io::Error>, Tx, Window, u32),
    Screen(Box<DxgiDuplicationApi>),
}
#[derive(Default)]
pub struct Desktop {
    source: Option<Source>,
    sequence: u64,
}
impl Desktop {
    /// Use the workspace's verified window provider. Never fall back to a monitor.
    pub fn attach(&mut self, provider: impl Fn() -> io::Result<Pixels> + Send + 'static) {
        self.stop();
        self.source = Some(Source::Private(Box::new(provider)));
    }
}
impl Capture for Desktop {
    type Error = io::Error;
    type Surface = Pixels;
    fn start(&mut self, target: Target) -> io::Result<()> {
        self.stop();
        self.source = Some(match target {
            Target::Window(id) | Target::Game(id) => {
                let window = Window::from_raw_hwnd(id as _);
                let pid = window.process_id().map_err(err)?;
                if !window.is_valid() || pid == 0 {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                let rx = Arc::new(Latest::default());
                let tx = rx.clone();
                let settings = Settings::new(
                    window,
                    CursorCaptureSettings::Default,
                    DrawBorderSettings::Default,
                    SecondaryWindowSettings::Exclude,
                    MinimumUpdateIntervalSettings::Default,
                    DirtyRegionSettings::Default,
                    ColorFormat::Bgra8,
                    tx,
                );
                Source::Window(
                    Handler::start_free_threaded(settings).map_err(err)?,
                    rx,
                    window,
                    pid,
                )
            }
            Target::Physical(id) | Target::VirtualDisplay(id) => {
                let monitor = Monitor::from_raw_hmonitor(id as _);
                Source::Screen(Box::new(
                    DxgiDuplicationApi::new_options(monitor, &[DxgiDuplicationFormat::Bgra8])
                        .map_err(err)?,
                ))
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        });
        Ok(())
    }
    fn next_frame(&mut self) -> io::Result<Frame<Pixels>> {
        let (start, ready, surface) =
            match self.source.as_mut().ok_or(io::ErrorKind::NotConnected)? {
                Source::Private(read) => {
                    let start = Instant::now();
                    let pixels = read()?;
                    (start, Instant::now(), pixels)
                }
                Source::Window(_, rx, window, pid) => {
                    if !window.is_valid() || window.process_id().map_err(err)? != *pid {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    let frame = rx.take()?;
                    if !window.is_valid() || window.process_id().map_err(err)? != *pid {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    frame
                }
                Source::Screen(dxgi) => {
                    let start = Instant::now();
                    let mut frame = dxgi.acquire_next_frame(1000).map_err(err)?;
                    let width = frame.width();
                    let height = frame.height();
                    let mut scratch = Vec::new();
                    let bgra = frame
                        .buffer()
                        .map_err(err)?
                        .as_nopadding_buffer(&mut scratch)
                        .to_vec();
                    (
                        start,
                        Instant::now(),
                        Pixels {
                            width,
                            height,
                            bgra,
                        },
                    )
                }
            };
        if !surface.valid() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.sequence += 1;
        Ok(Frame {
            sequence: self.sequence,
            start,
            ready,
            surface,
        })
    }
    fn stop(&mut self) {
        if let Some(Source::Window(handle, ..)) = self.source.take() {
            let _ = handle.stop();
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.stop()
    }
}
pub fn windows() -> io::Result<Vec<(u64, String)>> {
    Ok(Window::enumerate()
        .map_err(err)?
        .into_iter()
        .filter(|w| w.is_valid())
        .filter_map(|w| Some((w.as_raw_hwnd() as u64, w.title().ok()?)))
        .collect())
}
pub fn monitors() -> io::Result<Vec<(u64, String)>> {
    Ok(Monitor::enumerate()
        .map_err(err)?
        .into_iter()
        .map(|m| {
            (
                m.as_raw_hmonitor() as u64,
                m.device_name().unwrap_or_default(),
            )
        })
        .collect())
}
