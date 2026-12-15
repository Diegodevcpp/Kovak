use super::*;
use std::time::{Duration, Instant};

fn allocated_pages(kind: Kind) -> u64 {
    pools()[kind as usize]
        .heaps
        .iter()
        .flatten()
        .map(|heap| (heap.size - heap.free_bytes()) / STEP)
        .sum()
}

#[test]
#[ignore = "requires a physical AMD D3D12 adapter; run this test alone"]
fn amd_placed_buffers_copy_and_recycle_after_last_reference() -> windows::core::Result<()> {
    let device = crate::host::amd_test_device()?;
    // Initialize adapter sizing before recording the pool baselines.
    let _ = heap_size();
    let before_upload = allocated_pages(Kind::Upload);
    let before_back = allocated_pages(Kind::ReadBack);
    const WORDS: usize = 1024;
    const BYTES: u64 = (WORDS * size_of::<u32>()) as u64;
    // SAFETY: all D3D12 descriptors and output objects live through their
    // calls. Buffers, allocator, and command list stay alive until the fence
    // signals completion; mappings are used only before Unmap.
    unsafe {
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_COPY,
            ..Default::default()
        })?;
        let allocator: ID3D12CommandAllocator =
            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        for round in 0..64u64 {
            if round != 0 {
                allocator.Reset()?;
                list.Reset(&allocator, None)?;
            }
            let pages = 1 + round % 17;
            let upload = buffer(
                &device,
                Kind::Upload,
                crate::hostmem::Pool::Upload,
                pages * STEP,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                D3D12_RESOURCE_FLAG_NONE,
            )
            .expect("place an upload buffer through the production heap allocator");
            let readback = buffer(
                &device,
                Kind::ReadBack,
                crate::hostmem::Pool::ReadBack,
                pages * STEP,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_FLAG_NONE,
            )
            .expect("place a readback buffer through the production heap allocator");
            assert_eq!(allocated_pages(Kind::Upload), before_upload + pages);
            assert_eq!(allocated_pages(Kind::ReadBack), before_back + pages);
            let expected: Vec<u32> = (0..WORDS)
                .map(|i| (round as u32).wrapping_mul(0x9e37_79b9) ^ i as u32)
                .collect();
            let mut mapped = std::ptr::null_mut();
            upload.Map(0, Some(&D3D12_RANGE::default()), Some(&mut mapped))?;
            std::ptr::copy_nonoverlapping(expected.as_ptr(), mapped.cast::<u32>(), WORDS);
            upload.Unmap(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: BYTES as usize,
                }),
            );
            list.CopyBufferRegion(&readback, 0, &upload, 0, BYTES);
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            queue.Signal(&fence, round + 1)?;
            let start = Instant::now();
            while fence.GetCompletedValue() < round + 1 {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "placed-buffer copy fence timed out"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            device.GetDeviceRemovedReason()?;
            readback.Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: BYTES as usize,
                }),
                Some(&mut mapped),
            )?;
            assert_eq!(
                std::slice::from_raw_parts(mapped.cast::<u32>(), WORDS),
                expected
            );
            readback.Unmap(0, Some(&D3D12_RANGE::default()));
            let last_reference = upload.clone();
            drop(upload);
            assert_eq!(allocated_pages(Kind::Upload), before_upload + pages);
            drop(last_reference);
            drop(readback);
            assert_eq!(allocated_pages(Kind::Upload), before_upload);
            assert_eq!(allocated_pages(Kind::ReadBack), before_back);
        }
    }
    eprintln!(
        "64 placed-buffer GPU copies verified; pages returned only after the last COM reference"
    );
    Ok(())
}
