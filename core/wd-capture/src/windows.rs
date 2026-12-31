use super::*;
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    dxgi_duplication_api::{DxgiDuplicationApi, DxgiDuplicationFormat, Error as DxgiError},
    graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl},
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
    fn take(&self, timeout: Duration) -> io::Result<(Instant, Instant, Pixels)> {
        let f = self.frame.lock().map_err(err)?;
        let (mut f, _) = self
            .ready
            .wait_timeout_while(f, timeout, |slot| slot.is_none())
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
    Monitor(CaptureControl<Handler, io::Error>, Tx),
}
#[derive(Default)]
pub struct Desktop {
    source: Option<Source>,
    sequence: u64,
    previous: Option<Pixels>,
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
                match DxgiDuplicationApi::new_options(monitor, &[DxgiDuplicationFormat::Bgra8]) {
                    Ok(dxgi) => Source::Screen(Box::new(dxgi)),
                    Err(_) => {
                        // Hybrid GPUs can put the requested display on another adapter.
                        // WGC must use exactly the same HMONITOR, never the default display.
                        let rx = Arc::new(Latest::default());
                        let settings = Settings::new(
                            monitor,
                            if GraphicsCaptureApi::is_cursor_settings_supported().unwrap_or(false) {
                                CursorCaptureSettings::WithoutCursor
                            } else {
                                CursorCaptureSettings::Default
                            },
                            DrawBorderSettings::Default,
                            SecondaryWindowSettings::Exclude,
                            MinimumUpdateIntervalSettings::Default,
                            DirtyRegionSettings::Default,
                            ColorFormat::Bgra8,
                            rx.clone(),
                        );
                        Source::Monitor(Handler::start_free_threaded(settings).map_err(err)?, rx)
                    }
                }
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        });
        Ok(())
    }
    fn next_frame(&mut self) -> io::Result<Frame<Pixels>> {
        let timeout = if self.previous.is_some() {
            // The host paces capture. Poll for the newest desktop instead
            // of waiting another refresh interval for an unchanged screen.
            Duration::ZERO
        } else {
            Duration::from_secs(2)
        };
        let (start, ready, surface) =
            match self.source.as_mut().ok_or(io::ErrorKind::NotConnected)? {
                Source::Private(read) => {
                    let start = Instant::now();
                    let pixels = read()?;
                    (start, Instant::now(), pixels)
                }
                Source::Monitor(handle, rx) => {
                    let result = rx.take(timeout);
                    if handle.is_finished() {
                        return Err(io::ErrorKind::NotConnected.into());
                    }
                    desktop_frame(&mut self.previous, result)?
                }
                Source::Window(handle, rx, window, pid) => {
                    if !window.is_valid() || window.process_id().map_err(err)? != *pid {
                        return Err(io::Error::other(
                            "Окно закрыто или сменило владельца. Выберите его заново.",
                        ));
                    }
                    let frame = rx.take(timeout);
                    if handle.is_finished()
                        || !window.is_valid()
                        || window.process_id().map_err(err)? != *pid
                    {
                        return Err(io::Error::other(
                            "Windows остановила захват. Откройте окно и подключитесь заново.",
                        ));
                    }
                    desktop_frame(&mut self.previous, frame)?
                }
                Source::Screen(dxgi) => {
                    let start = Instant::now();
                    let update = (|| {
                        let mut frame = dxgi
                            .acquire_next_frame(timeout.as_millis() as u32)
                            .map_err(|error| match error {
                                DxgiError::Timeout => io::ErrorKind::TimedOut.into(),
                                other => err(other),
                            })?;
                        let width = frame.width();
                        let height = frame.height();
                        let mut scratch = Vec::new();
                        let bgra = frame
                            .buffer()
                            .map_err(err)?
                            .as_nopadding_buffer(&mut scratch)
                            .to_vec();
                        Ok((
                            start,
                            Instant::now(),
                            Pixels {
                                width,
                                height,
                                bgra,
                            },
                        ))
                    })();
                    desktop_frame(&mut self.previous, update)?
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
        self.previous = None;
        if let Some(Source::Window(handle, ..) | Source::Monitor(handle, _)) = self.source.take() {
            let _ = handle.stop();
        }
    }
}
// Both APIs may skip unchanged frames. Continue servicing input on an idle
// desktop. Only an explicit timeout may reuse the last image of this source.
fn desktop_frame(
    previous: &mut Option<Pixels>,
    update: io::Result<(Instant, Instant, Pixels)>,
) -> io::Result<(Instant, Instant, Pixels)> {
    match update {
        Ok((start, ready, image)) if image.valid() => {
            // Reuse the idle-frame cache at the current resolution. A 1440p
            // stream would otherwise allocate a second 14 MiB buffer per frame.
            if let Some(last) = previous
                .as_mut()
                .filter(|last| (last.width, last.height) == (image.width, image.height))
            {
                last.bgra.copy_from_slice(&image.bgra);
            } else {
                *previous = Some(image.clone());
            }
            Ok((start, ready, image))
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            let start = Instant::now();
            let still = previous.clone().ok_or(e)?;
            Ok((start, Instant::now(), still))
        }
        other => {
            *previous = None;
            other.and_then(|_| Err(io::ErrorKind::InvalidData.into()))
        }
    }
}

#[test]
fn unchanged_desktop_survives_timeout_but_never_reuses_a_revoked_frame() {
    let mut capture = Desktop::default();
    let idle = || Err(io::ErrorKind::TimedOut.into());
    let pixels = Pixels {
        width: 1,
        height: 1,
        bgra: vec![1, 2, 3, 255],
    };
    assert!(desktop_frame(&mut capture.previous, idle()).is_err());
    let now = Instant::now();
    desktop_frame(&mut capture.previous, Ok((now, now, pixels.clone()))).unwrap();
    let storage = capture.previous.as_ref().unwrap().bgra.as_ptr();
    let mut changed = pixels.clone();
    changed.bgra[1] = 9;
    desktop_frame(&mut capture.previous, Ok((now, now, changed.clone()))).unwrap();
    assert_eq!(storage, capture.previous.as_ref().unwrap().bgra.as_ptr());
    assert_eq!(
        desktop_frame(&mut capture.previous, idle()).unwrap().2.bgra,
        changed.bgra
    );
    assert!(desktop_frame(
        &mut capture.previous,
        Err(io::ErrorKind::PermissionDenied.into())
    )
    .is_err());
    assert!(desktop_frame(&mut capture.previous, idle()).is_err());
    capture.previous = Some(pixels);
    capture.stop();
    assert!(capture.previous.is_none());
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
