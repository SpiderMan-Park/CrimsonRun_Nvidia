//! Pace DXGI presents on their own thread. Streamline presents use snapshots
//! recorded on the same graphics queue as the swap chain.

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::core::HRESULT;

use super::{Host, HostList, transition};
use crate::fg::{self, InputFence, PresentInputs};

struct Job {
    chain: IDXGISwapChain3,
    interval: Duration,
    hwnd: usize,
    generation: Option<PresentInputs>,
    snapshot: Option<usize>,
}

pub(super) struct Presented {
    pub(super) status: HRESULT,
    pub(super) snapshot: Option<usize>,
    pub(super) completion: Option<InputFence>,
}

#[derive(Default)]
struct Beat {
    previous: Option<(Instant, Duration)>,
}

impl Beat {
    fn deadline(&self, now: Instant, interval: Duration) -> Instant {
        self.previous
            .filter(|&(_, prior)| prior == interval)
            .and_then(|(last, _)| last.checked_add(interval))
            .map_or(now, |due| now.max(due))
    }

    fn wait(&self, interval: Duration) {
        let due = self.deadline(Instant::now(), interval);
        let remaining = due.saturating_duration_since(Instant::now());
        const SPIN: Duration = Duration::from_micros(350);
        if remaining > SPIN {
            thread::sleep(remaining - SPIN);
        }
        while Instant::now() < due {
            std::hint::spin_loop();
        }
    }
}

pub(super) struct PresentWorker {
    jobs: Option<SyncSender<Job>>,
    results: Receiver<Presented>,
    thread: Option<JoinHandle<()>>,
    pending: bool,
}

impl PresentWorker {
    pub(super) fn start() -> Option<Self> {
        let (jobs, input) = sync_channel::<Job>(1);
        let (output, results) = sync_channel(1);
        let thread = thread::Builder::new()
            .name("crimson-present".into())
            .spawn(move || {
                let mut beat = Beat::default();
                while let Ok(Job {
                    chain,
                    interval,
                    hwnd,
                    generation,
                    snapshot,
                }) = input.recv()
                {
                    let mut timeline = crate::timeline::span("present pacing");
                    let pacing = Instant::now();
                    beat.wait(interval);
                    crate::framelog::add(
                        crate::framelog::T::PresentPaceUs,
                        pacing.elapsed().as_micros() as u64,
                    );
                    timeline.next("host present");
                    if let Some(inputs) = &generation {
                        fg::present_start(inputs);
                    }
                    let at = Instant::now();
                    // SAFETY: the presenter waits for completion before using or
                    // resizing this chain. Its copy was already queued.
                    let status = unsafe { chain.Present(0, DXGI_PRESENT(0)) };
                    crate::framelog::add(
                        crate::framelog::T::DriverPresentUs,
                        at.elapsed().as_micros() as u64,
                    );
                    beat.previous = status.is_ok().then_some((at, interval));
                    let completion = generation.as_ref().and_then(|_| {
                        fg::present_end(HWND(hwnd as *mut _), status.0 == 0, snapshot.is_some())
                    });
                    timeline.end();
                    drop(chain);
                    if output
                        .send(Presented {
                            status,
                            snapshot,
                            completion,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            jobs: Some(jobs),
            results,
            thread: Some(thread),
            pending: false,
        })
    }

    pub(super) fn post(
        &mut self,
        chain: &IDXGISwapChain3,
        interval: Duration,
        hwnd: HWND,
        generation: Option<PresentInputs>,
        snapshot: Option<usize>,
    ) -> Result<(), Option<PresentInputs>> {
        debug_assert!(!self.pending);
        let Some(jobs) = &self.jobs else {
            return Err(generation);
        };
        let job = Job {
            chain: chain.clone(),
            interval,
            hwnd: hwnd.0 as usize,
            generation,
            snapshot,
        };
        jobs.send(job).map_err(|error| error.0.generation)?;
        self.pending = true;
        Ok(())
    }

    pub(super) fn finish(&mut self) -> Option<Presented> {
        if !std::mem::take(&mut self.pending) {
            return None;
        }
        let wait = crate::timeline::span("wait for host present");
        let result = self.results.recv().ok();
        wait.end();
        result
    }
}

struct Snapshot {
    texture: ID3D12Resource,
    description: D3D12_RESOURCE_DESC,
}

#[derive(Default)]
struct SnapshotSet {
    textures: [Option<Snapshot>; 3],
    completion: Option<InputFence>,
}

#[derive(Default)]
pub(super) struct Snapshots {
    sets: [SnapshotSet; 2],
    next: usize,
    retry_after: u64,
}

impl Snapshots {
    pub(super) fn finish(&mut self, slot: usize, completion: Option<InputFence>) {
        self.sets[slot].completion = completion;
    }

    pub(super) fn record(
        &mut self,
        host: &Host,
        list: &HostList,
        inputs: &mut [Option<fg::PresentTexture>; 3],
        frame: u64,
    ) -> Option<usize> {
        if frame < self.retry_after || inputs.iter().all(Option::is_none) {
            return None;
        }
        let slot = self.next;
        let set = &mut self.sets[slot];
        // NVIDIA reports this fence on the thread that performed Present.
        // Use the synchronous path for this frame instead of waiting for it.
        if set
            .completion
            .as_ref()
            .is_some_and(|fence| !fence.complete())
        {
            return None;
        }
        let copies = set.prepare(host, inputs);
        let Some(copies) = copies else {
            self.retry_after = frame.saturating_add(120);
            return None;
        };
        for (input, snapshot) in inputs.iter_mut().zip(copies) {
            let (Some(input), Some(snapshot)) = (input, snapshot) else {
                continue;
            };
            let state = D3D12_RESOURCE_STATES(input.state as i32);
            list.keep(&input.resource);
            list.keep(&snapshot);
            // SAFETY: this present's open list runs on the swap chain's graphics
            // queue. Its source state is restored and the snapshot stays COPY_DEST.
            unsafe {
                if state != D3D12_RESOURCE_STATE_COPY_SOURCE {
                    list.list.ResourceBarrier(&[transition(
                        &input.resource,
                        state,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )]);
                }
                list.list.CopyResource(&snapshot, &input.resource);
                if state != D3D12_RESOURCE_STATE_COPY_SOURCE {
                    list.list.ResourceBarrier(&[transition(
                        &input.resource,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        state,
                    )]);
                }
            }
            input.resource = snapshot;
            input.state = D3D12_RESOURCE_STATE_COPY_DEST.0 as u32;
        }
        set.completion = None;
        self.next ^= 1;
        Some(slot)
    }
}

impl SnapshotSet {
    fn prepare(
        &mut self,
        host: &Host,
        inputs: &[Option<fg::PresentTexture>; 3],
    ) -> Option<[Option<ID3D12Resource>; 3]> {
        let mut new = [None, None, None];
        let mut needed = 0u64;
        for (i, input) in inputs.iter().enumerate() {
            let Some(input) = input else { continue };
            // SAFETY: the frame owns this resource.
            let mut desc = unsafe { input.resource.GetDesc() };
            if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.SampleDesc.Count != 1 {
                return None;
            }
            desc.Alignment = 0;
            desc.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
            if self.textures[i]
                .as_ref()
                .is_some_and(|old| old.description == desc)
            {
                continue;
            }
            // SAFETY: query of a plain D3D12 description.
            let bytes = unsafe {
                host.device
                    .GetResourceAllocationInfo(0, &[desc])
                    .SizeInBytes
            };
            needed = needed.checked_add(bytes)?;
            new[i] = Some(desc);
        }
        if needed != 0 {
            let [budget, used, ..] = host.video_memory()?;
            if needed == u64::MAX || needed > budget.saturating_sub(used).saturating_sub(64 << 20) {
                return None;
            }
        }
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        // Only publish or use snapshots after all inputs can be copied.
        let mut prepared = [None, None, None];
        for (i, desc) in new.into_iter().enumerate() {
            let Some(desc) = desc else { continue };
            let mut texture = None;
            // SAFETY: validated 2D description and a local out pointer.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut texture,
                    )
                    .ok()?;
            }
            prepared[i] = Some(Snapshot {
                texture: texture?,
                description: desc,
            });
        }
        for (i, snapshot) in prepared.into_iter().enumerate() {
            if let Some(snapshot) = snapshot
                && let Some(old) = self.textures[i].replace(snapshot)
            {
                // The last input fence has already passed, if there was one.
                // Retire on the rendering queue as well.
                super::retire(old.texture);
            }
        }
        Some(std::array::from_fn(|i| {
            inputs[i]
                .as_ref()
                .and_then(|_| self.textures[i].as_ref().map(|copy| copy.texture.clone()))
        }))
    }
}

impl Drop for PresentWorker {
    fn drop(&mut self) {
        let _ = self.finish();
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Beat, Duration, Instant};

    #[test]
    fn a_late_frame_reanchors_the_beat_without_catch_up() {
        let first = Instant::now();
        let period = Duration::from_micros(33_333);
        let mut beat = Beat {
            previous: Some((first, period)),
        };
        assert_eq!(beat.deadline(first + period / 2, period), first + period);
        let late = first + period * 3;
        assert_eq!(beat.deadline(late, period), late);
        beat.previous = Some((late, period));
        assert_eq!(beat.deadline(late + period / 2, period), late + period);
        assert_eq!(
            beat.deadline(late + period / 4, period / 2),
            late + period / 4
        );
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn two_present_jobs_keep_depth_motion_and_color_from_their_own_frame() {
        use super::*;
        use std::mem::ManuallyDrop;
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
        };
        use windows::core::Interface;

        let host = super::super::host().expect("D3D12 adapter");
        let format = DXGI_FORMAT_R8G8B8A8_UNORM;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 4,
            Height: 4,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let sources: [ID3D12Resource; 3] = std::array::from_fn(|_| {
            let mut texture = None;
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut texture,
                    )
                    .expect("source texture");
            }
            texture.unwrap()
        });
        let mut snapshots = Snapshots::default();
        let mut histories: Vec<[ID3D12Resource; 3]> = Vec::new();
        for frame in 0..2 {
            let list = host.new_list().expect("copy list");
            for (i, source) in sources.iter().enumerate() {
                let (upload, bytes) = host.upload_buffer(1024).expect("texture upload");
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: ManuallyDrop::new(Some(source.clone())),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        SubresourceIndex: 0,
                    },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: ManuallyDrop::new(Some(upload.clone())),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: format,
                                Width: 4,
                                Height: 4,
                                Depth: 1,
                                RowPitch: 256,
                            },
                        },
                    },
                };
                // SAFETY: four rows with 256-byte pitch and a live upload buffer.
                unsafe {
                    bytes.write_bytes((16 + frame as usize * 8 + i) as u8, 1024);
                    list.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                }
                // The locations above intentionally borrow their COM references.
                drop(ManuallyDrop::into_inner(to.pResource));
                drop(ManuallyDrop::into_inner(from.pResource));
                list.keep(&upload);
            }
            let mut inputs = sources.each_ref().map(|source| {
                Some(fg::PresentTexture {
                    resource: source.clone(),
                    state: D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                    extent: crate::streamline::Extent {
                        top: 0,
                        left: 0,
                        width: 4,
                        height: 4,
                    },
                })
            });
            assert_eq!(
                snapshots.record(host, &list, &mut inputs, frame),
                Some(frame as usize)
            );
            list.close();
            host.execute_sync_internal(&list);
            histories.push(inputs.map(|input| input.unwrap().resource));
        }
        let list = host.new_list().expect("readback list");
        let mut buffers = Vec::new();
        for (frame, textures) in histories.iter().enumerate() {
            for (i, texture) in textures.iter().enumerate() {
                assert_ne!(texture.as_raw(), sources[i].as_raw());
                unsafe {
                    list.list.ResourceBarrier(&[transition(
                        texture,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )])
                };
                let (buffer, footprint) =
                    crate::capture::read_back(&host.device, &list.list, texture)
                        .expect("snapshot readback");
                buffers.push((
                    buffer,
                    footprint.Offset as usize,
                    (16 + frame * 8 + i) as u8,
                ));
            }
        }
        list.close();
        host.execute_sync_internal(&list);
        for (buffer, offset, expected) in buffers {
            let mut data = std::ptr::null_mut();
            unsafe {
                buffer.Map(0, None, Some(&mut data)).expect("map");
                assert_eq!(data.cast::<u8>().add(offset).read(), expected);
                buffer.Unmap(0, None);
            }
        }
    }
}
