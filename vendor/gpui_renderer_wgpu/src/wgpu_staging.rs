//! Phlow addition, not part of the published gpui_renderer_wgpu 0.3.0.
//!
//! Reusable staging memory for large atlas uploads. `Queue::write_texture` allocates
//! fresh staging memory for every call, and the caller has to own the pixels until the
//! next frame. Here the pixels go straight into mapped staging memory when the image
//! is inserted, and a few of those buffers are mapped again once the GPU is done.
//!
//! Nothing in this file waits for the GPU. If no buffer is ready and there is no room for
//! another, the upload falls back to `Queue::write_texture`.

use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

/// Smaller uploads keep using `Queue::write_texture`.
pub(crate) const MIN_STAGED_BYTES: usize = 512 * 1024;

/// The most staging memory one pool may hold, whatever state its buffers are in. Uploads
/// that do not fit use `Queue::write_texture`.
pub(crate) const MAX_STAGING_BYTES: u64 = 8 * 1024 * 1024;

/// Buffers are rounded up to this, so that images of nearly the same size can
/// share them.
const CAPACITY_STEP: u64 = 256 * 1024;

const MAP_PENDING: u8 = 0;
const MAP_READY: u8 = 1;
const MAP_FAILED: u8 = 2;

/// Pixels in a mapped staging buffer, laid out for a buffer to texture copy.
pub(crate) struct StagedPixels {
    buffer: wgpu::Buffer,
    bytes_per_row: u32,
}

struct InFlight {
    buffer: wgpu::Buffer,
    // The map callback only holds this flag. If it held the buffer, the buffer would
    // own itself until the callback ran.
    map_state: Arc<AtomicU8>,
}

pub(crate) struct StagingPool {
    device: Arc<wgpu::Device>,
    budget: u64,
    /// All buffers made and not yet dropped, including those that hold pending pixels.
    total_bytes: u64,
    /// Mapped and ready to write, least recently used first.
    idle: VecDeque<wgpu::Buffer>,
    /// Submitted, and waiting to be mapped again.
    in_flight: Vec<InFlight>,
}

impl StagingPool {
    pub(crate) fn new(device: Arc<wgpu::Device>) -> Self {
        let budget = MAX_STAGING_BYTES.min(device.limits().max_buffer_size);
        Self {
            device,
            budget,
            total_bytes: 0,
            idle: VecDeque::new(),
            in_flight: Vec::new(),
        }
    }

    /// Copies tightly packed rows into staging memory. Returns `None` if that is not
    /// possible, in which case the caller should fall back to `Queue::write_texture`.
    pub(crate) fn stage(
        &mut self,
        bytes: &[u8],
        row_bytes: u32,
        rows: u32,
    ) -> Option<StagedPixels> {
        let row_len = row_bytes as usize;
        if row_len == 0 || rows == 0 || row_len.checked_mul(rows as usize) != Some(bytes.len()) {
            return None;
        }
        let bytes_per_row =
            row_bytes.checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)?;
        let size = u64::from(bytes_per_row) * u64::from(rows);
        let buffer = self.acquire(size)?;
        {
            let Ok(mut view) = buffer.get_mapped_range_mut(..size) else {
                // The device was lost or the allocation failed.
                self.total_bytes -= buffer.size();
                return None;
            };
            if bytes_per_row == row_bytes {
                view.copy_from_slice(bytes);
            } else {
                let stride = bytes_per_row as usize;
                for (index, row) in bytes.chunks_exact(row_len).enumerate() {
                    let start = index * stride;
                    view.slice(start..start + row_len).copy_from_slice(row);
                }
            }
        }
        Some(StagedPixels {
            buffer,
            bytes_per_row,
        })
    }

    /// Unmaps the pixels and records their copy. Pass the returned buffer to
    /// [`Self::recycle_submitted`] once `encoder` has been submitted.
    pub(crate) fn record_copy(
        encoder: &mut wgpu::CommandEncoder,
        pixels: StagedPixels,
        destination: wgpu::TexelCopyTextureInfo<'_>,
        size: wgpu::Extent3d,
    ) -> wgpu::Buffer {
        pixels.buffer.unmap();
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &pixels.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pixels.bytes_per_row),
                    rows_per_image: None,
                },
            },
            destination,
            size,
        );
        pixels.buffer
    }

    /// Takes back pixels that will not be uploaded. Their buffer is still mapped.
    pub(crate) fn recycle_unused(&mut self, pixels: StagedPixels) {
        self.idle.push_back(pixels.buffer);
    }

    /// Asks for a submitted buffer to be mapped again when the GPU has finished with it.
    pub(crate) fn recycle_submitted(&mut self, buffer: wgpu::Buffer) {
        let map_state = Arc::new(AtomicU8::new(MAP_PENDING));
        buffer.map_async(wgpu::MapMode::Write, .., {
            let map_state = Arc::clone(&map_state);
            move |result| {
                let state = if result.is_ok() {
                    MAP_READY
                } else {
                    MAP_FAILED
                };
                map_state.store(state, Ordering::Release);
            }
        });
        self.in_flight.push(InFlight { buffer, map_state });
    }

    fn acquire(&mut self, size: u64) -> Option<wgpu::Buffer> {
        self.collect_mapped();
        if let Some(buffer) = self.take_idle(size) {
            return Some(buffer);
        }
        // Submitting also runs map callbacks, but after a pause the last ones may not
        // have run yet. This poll does not block.
        if self
            .in_flight
            .iter()
            .any(|entry| entry.buffer.size() >= size)
        {
            self.device.poll(wgpu::PollType::Poll).ok();
            self.collect_mapped();
            if let Some(buffer) = self.take_idle(size) {
                return Some(buffer);
            }
        }

        // Every idle buffer is too small here. Drop them, oldest first, if a larger one
        // can take their place. wgpu clears new mapped memory, so a buffer that is used
        // once costs more than `Queue::write_texture`. Only make one that can be kept.
        let capacity = size.next_multiple_of(CAPACITY_STEP);
        let idle_bytes: u64 = self.idle.iter().map(|buffer| buffer.size()).sum();
        if capacity > self.budget || self.total_bytes - idle_bytes + capacity > self.budget {
            return None;
        }
        while self.total_bytes + capacity > self.budget {
            self.total_bytes -= self.idle.pop_front()?.size();
        }
        self.total_bytes += capacity;
        Some(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atlas_staging"),
            size: capacity,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        }))
    }

    fn take_idle(&mut self, size: u64) -> Option<wgpu::Buffer> {
        let (index, _) = self
            .idle
            .iter()
            .enumerate()
            .filter(|(_, buffer)| buffer.size() >= size)
            .min_by_key(|(_, buffer)| buffer.size())?;
        self.idle.remove(index)
    }

    fn collect_mapped(&mut self) {
        let Self {
            idle,
            in_flight,
            total_bytes,
            ..
        } = self;
        in_flight.retain(|entry| match entry.map_state.load(Ordering::Acquire) {
            MAP_PENDING => true,
            MAP_READY => {
                idle.push_back(entry.buffer.clone());
                false
            }
            _ => {
                *total_bytes -= entry.buffer.size();
                false
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// The buffers that are not holding pixels for an upload.
    #[cfg(test)]
    pub(crate) fn recycled_buffers(&self) -> Vec<wgpu::Buffer> {
        let in_flight = self.in_flight.iter().map(|entry| &entry.buffer);
        self.idle.iter().chain(in_flight).cloned().collect()
    }
}
