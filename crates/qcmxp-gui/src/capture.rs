use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, Context};

#[derive(Debug, thiserror::Error)]
pub(crate) enum CaptureError {
    #[error("Timed out waiting for {0}")]
    Timeout(&'static str),
    #[error("The screenshot callback was dropped")]
    Disconnected,
    #[error("The viewport is too large to encode as PNG")]
    Dimensions,
    #[error("Could not save {path}: {source}")]
    Save {
        path: PathBuf,
        #[source]
        source: image::ImageError,
    },
}

pub(crate) struct Capture {
    path: Option<PathBuf>,
    exit_after: Option<u32>,
    deadline: Instant,
    settled: u32,
    frame: Option<u64>,
    pending: Option<Receiver<Result<(), CaptureError>>>,
}

impl Capture {
    pub(crate) fn new(path: Option<PathBuf>, exit_after: Option<u32>) -> Option<Self> {
        (path.is_some() || exit_after.is_some()).then_some(Self {
            path,
            exit_after,
            deadline: Instant::now() + Duration::from_secs(240),
            settled: 0,
            frame: None,
            pending: None,
        })
    }

    pub(crate) fn advance(&mut self, context: &Context, ready: bool) -> Result<bool, CaptureError> {
        if let Some(receiver) = &self.pending {
            match receiver.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    result?;
                }
                Err(TryRecvError::Disconnected) => return Err(CaptureError::Disconnected),
                Err(TryRecvError::Empty) => {}
            }
        }
        if Instant::now() >= self.deadline {
            return Err(CaptureError::Timeout(if self.pending.is_some() {
                "the screenshot callback"
            } else {
                "the selected view to finish"
            }));
        }
        if !ready {
            self.settled = 0;
            context.request_repaint_after(Duration::from_millis(40));
            return Ok(false);
        }
        let frame = context.cumulative_frame_nr();
        if self.frame != Some(frame) {
            self.frame = Some(frame);
            self.settled = self.settled.saturating_add(1);
        }
        if self.settled >= self.exit_after.unwrap_or(2).max(2) {
            if let Some(path) = self.path.take() {
                let (sender, receiver) = mpsc::sync_channel(1);
                self.pending = Some(receiver);
                let callback_context = context.clone();
                context.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                    egui::ScreenshotCallback::new(move |image| {
                        let _ = sender.try_send(save_png(&path, &image));
                        callback_context.request_repaint();
                    }),
                ));
            } else if self.pending.is_none() {
                if self.exit_after.is_some() {
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                return Ok(true);
            }
        }
        context.request_repaint_after(Duration::from_millis(16));
        Ok(false)
    }
}

fn save_png(path: &Path, screenshot: &ColorImage) -> Result<(), CaptureError> {
    let [width, height] = screenshot.resolution();
    let width = u32::try_from(width).map_err(|_| CaptureError::Dimensions)?;
    let height = u32::try_from(height).map_err(|_| CaptureError::Dimensions)?;
    let pixels = screenshot.as_raw();
    image::save_buffer_with_format(
        path,
        pixels,
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|source| CaptureError::Save {
        path: path.to_owned(),
        source,
    })
}
