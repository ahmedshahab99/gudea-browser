//! Pixel-row padding and a tiny std-only future executor.
//!
//! WebGPU requires each row of a texture upload to be a multiple of 256
//! bytes. The engine's rasterizer produces tightly packed RGBA rows, so we
//! pad them here before `queue.write_texture`.
//!
//! `block_on` drives wgpu's async adapter/device requests without pulling in
//! an executor dependency — a `std::thread` park/unpark waker is sufficient
//! because those futures complete on wgpu's own threads.

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;

/// WebGPU's required row alignment for `write_texture`, in bytes.
pub const ROW_ALIGNMENT: usize = 256;

/// Number of bytes in one padded row of `width` RGBA pixels.
pub fn padded_row_bytes(width: usize, alignment: usize) -> usize {
    assert!(alignment > 0 && alignment.is_power_of_two());
    let tight = width.saturating_mul(4);
    tight.div_ceil(alignment).saturating_mul(alignment)
}

/// Copies tightly packed RGBA rows into a buffer whose rows are padded to
/// `alignment`. Returns an empty vector when `height == 0`.
///
/// # Panics
///
/// Panics if `rgba` is shorter than `width * height * 4`.
pub fn pad_rows(rgba: &[u8], width: usize, height: usize, alignment: usize) -> Vec<u8> {
    let row_bytes = padded_row_bytes(width, alignment);
    let tight = width.saturating_mul(4);
    assert!(
        rgba.len() >= tight.saturating_mul(height),
        "RGBA buffer too small for {width}x{height}"
    );
    let mut out = vec![0u8; row_bytes.saturating_mul(height)];
    for y in 0..height {
        let src = &rgba[y * tight..y * tight + tight];
        let dst = &mut out[y * row_bytes..y * row_bytes + tight];
        dst.copy_from_slice(src);
    }
    out
}

/// Blocks the current thread until `future` is ready, using a
/// `thread::park`/`unpark` waker (std-only).
pub fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWaker(thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_padding_is_256_aligned() {
        assert_eq!(padded_row_bytes(1, 256), 256);
        assert_eq!(padded_row_bytes(64, 256), 256);
        assert_eq!(padded_row_bytes(65, 256), 512);
        assert_eq!(padded_row_bytes(0, 256), 0);
    }

    #[test]
    fn pad_rows_keeps_every_pixel_and_zeroes_padding() {
        let width = 3usize;
        let height = 2usize;
        let rgba: Vec<u8> = (0..width * height * 4).map(|i| i as u8).collect();
        let padded = pad_rows(&rgba, width, height, ROW_ALIGNMENT);
        assert_eq!(padded.len(), 256 * height);
        for y in 0..height {
            let tight = width * 4;
            assert_eq!(
                &padded[y * 256..y * 256 + tight],
                &rgba[y * tight..(y + 1) * tight]
            );
            assert!(padded[y * 256 + tight..(y + 1) * 256]
                .iter()
                .all(|byte| *byte == 0));
        }
    }

    #[test]
    fn block_on_returns_ready_futures() {
        assert_eq!(block_on(std::future::ready(7)), 7);
        assert_eq!(
            block_on(async {
                let x = 20;
                x + 22
            }),
            42
        );
    }
}
