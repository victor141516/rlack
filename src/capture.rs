//! Pictures of a camera or of the screen, taken in each system's own way and left in an
//! [`Outlet`] for whoever shows them to the others in a huddle.

pub mod camera;
pub mod screen;

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::Result;
use egui::ColorImage;
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

/// Pictures a second.
pub const RATE: u32 = 15;

/// A picture, four bytes to a pixel: blue, green, red and one unused.
#[derive(Default)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

/// Where captured pictures wait to be shown. Only the last: whoever is slow
/// skips some.
#[derive(Clone, Default)]
pub struct Outlet(Arc<(Mutex<Flow>, Condvar)>);

#[derive(Default)]
struct Flow {
    fresh: Option<Picture>,
    /// The memory of one shown already, for another.
    spare: Vec<u8>,
    over: Option<Result<(), String>>,
}

pub enum Next {
    Picture(Picture),
    /// None came in time.
    Same,
    /// No more will come: what was captured is gone, or it failed.
    Over(Result<(), String>),
}

impl Outlet {
    /// Leaves a picture of `width` pixels by as many rows as `data` has, each
    /// `stride` bytes long; `upside_down` when the last row comes first.
    pub fn put(&self, width: usize, stride: usize, data: &[u8], upside_down: bool) {
        let height = data.len().checked_div(stride).unwrap_or(0);
        if width == 0 || height == 0 || stride < width * 4 {
            return;
        }
        let mut bgra = std::mem::take(&mut self.0.0.lock().expect("outlet").spare);
        bgra.clear();
        bgra.reserve(width * height * 4);
        let mut row = |row: &[u8]| bgra.extend_from_slice(&row[..width * 4]);
        if upside_down {
            data.chunks_exact(stride).rev().for_each(&mut row);
        } else {
            data.chunks_exact(stride).for_each(&mut row);
        }
        let mut flow = self.0.0.lock().expect("outlet");
        if let Some(missed) = flow.fresh.replace(Picture { width, height, bgra }) {
            flow.spare = missed.bgra;
        }
        self.0.1.notify_one();
    }

    pub fn finish(&self, how: Result<(), String>) {
        self.0.0.lock().expect("outlet").over = Some(how);
        self.0.1.notify_one();
    }

    /// The next picture, waiting for it at most this long.
    pub fn next(&self, wait: Duration) -> Next {
        let flow = self.0.0.lock().expect("outlet");
        let nothing = |flow: &mut Flow| flow.fresh.is_none() && flow.over.is_none();
        let (mut flow, _) = self.0.1.wait_timeout_while(flow, wait, nothing).expect("outlet");
        match (flow.fresh.take(), &flow.over) {
            (Some(picture), _) => Next::Picture(picture),
            (None, Some(how)) => Next::Over(how.clone()),
            (None, None) => Next::Same,
        }
    }

    /// Gives a picture's memory back.
    pub fn reuse(&self, picture: Picture) {
        self.0.0.lock().expect("outlet").spare = picture.bgra;
    }
}

/// A size as large as `largest` allows, keeping its shape and never larger
/// than it is. Even, as the encoder needs.
fn shrink((width, height): (usize, usize), largest: (usize, usize)) -> (usize, usize) {
    let scale = (largest.0 as f64 / width as f64).min(largest.1 as f64 / height as f64).min(1.0);
    let side = |side: usize| ((side as f64 * scale / 2.0).round() as usize * 2).max(2);
    (side(width), side(height))
}

/// Makes pictures smaller.
#[derive(Default)]
pub struct Scaler {
    resizer: Resizer,
    small: Vec<u8>,
}

impl Scaler {
    /// The picture's pixels no larger than `largest`, and their size.
    pub fn scale<'a>(
        &'a mut self,
        picture: &'a Picture,
        largest: (usize, usize),
    ) -> Result<(&'a [u8], (usize, usize))> {
        let size = shrink((picture.width, picture.height), largest);
        if size == (picture.width, picture.height) {
            return Ok((&picture.bgra, size));
        }
        let from = ImageRef::new(picture.width as u32, picture.height as u32, &picture.bgra, PixelType::U8x4)?;
        self.small.resize(size.0 * size.1 * 4, 0);
        let mut to = Image::from_slice_u8(size.0 as u32, size.1 as u32, &mut self.small, PixelType::U8x4)?;
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(false);
        self.resizer.resize(&from, &mut to, &options)?;
        Ok((&self.small, size))
    }
}

/// The same pixels as the interface takes them.
pub fn image(bgra: &[u8], size: (usize, usize)) -> ColorImage {
    let pixel = |[blue, green, red, _]: &[u8; 4]| egui::Color32::from_rgb(*red, *green, *blue);
    ColorImage::new([size.0, size.1], bgra.as_chunks().0.iter().map(pixel).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_millis(1);

    #[test]
    fn sizes_shrink_keeping_their_shape() {
        assert_eq!(shrink((3840, 2160), (1920, 1200)), (1920, 1080));
        assert_eq!(shrink((2880, 1800), (1920, 1200)), (1920, 1200));
        assert_eq!(shrink((1080, 1920), (1920, 1200)), (676, 1200), "upright");
        assert_eq!(shrink((641, 479), (960, 540)), (642, 480), "small enough, and even");
        assert_eq!(shrink((1, 1), (960, 540)), (2, 2));
    }

    #[test]
    fn pictures_lose_their_padding_and_stand_up() {
        let outlet = Outlet::default();
        // Two rows of one pixel, with four bytes more each.
        let data = [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 0, 0, 0, 0];
        outlet.put(1, 8, &data, false);
        let Next::Picture(picture) = outlet.next(SOON) else { panic!("no picture") };
        assert_eq!((picture.width, picture.height), (1, 2));
        assert_eq!(picture.bgra, [1, 2, 3, 4, 5, 6, 7, 8]);
        outlet.reuse(picture);
        outlet.put(1, 8, &data, true);
        assert!(matches!(outlet.next(SOON), Next::Picture(picture) if picture.bgra == [5, 6, 7, 8, 1, 2, 3, 4]));
        // Rows shorter than they should be.
        outlet.put(4, 8, &data, false);
        assert!(matches!(outlet.next(SOON), Next::Same));
    }

    #[test]
    fn only_the_last_picture_waits() {
        let outlet = Outlet::default();
        outlet.put(1, 4, &[1; 4], false);
        outlet.put(1, 4, &[2; 4], false);
        outlet.finish(Err("gone".to_owned()));
        assert!(matches!(outlet.next(SOON), Next::Picture(picture) if picture.bgra == [2; 4]));
        assert!(matches!(outlet.next(SOON), Next::Over(Err(why)) if why == "gone"));
        assert!(matches!(outlet.next(SOON), Next::Over(_)), "and stays over");
    }
}
