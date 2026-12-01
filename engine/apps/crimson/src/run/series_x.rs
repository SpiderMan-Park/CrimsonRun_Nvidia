use anyhow::Result;
use crimson_loader::callhook::patch_bytes;

/// Mandy e4973b5: 2560×1440 output, with the game's temporal upscaler
/// choosing the scene resolution down to 1080p. The mode table, scanout
/// allocation and settings viewport must agree on the output dimensions.
pub(super) unsafe fn dynamic_resolution(image: usize) -> Result<()> {
    const MODE_ROW: usize = 0x615c100;
    const SCANOUT: usize = 0x247ad4a;
    const SETTINGS: usize = 0x58048d4;
    const MINIMUM: usize = 0x28f1e7e;
    // rel32 from the next instruction to the new mode-table row.
    const VIEWPORT_DISP: [u8; 4] = ((MODE_ROW - (SETTINGS + 8)) as i32).to_le_bytes();
    const MIN_SCALE: [u8; 4] = 0.75f32.to_le_bytes();
    let viewport = [
        0xc5,
        0xfb,
        0x10,
        0x0d,
        VIEWPORT_DISP[0],
        VIEWPORT_DISP[1],
        VIEWPORT_DISP[2],
        VIEWPORT_DISP[3],
    ];
    let changes: [(usize, &[u8], &[u8]); 4] = [
        (
            MODE_ROW,
            &[0x00, 0x0f, 0, 0, 0x70, 0x08, 0, 0],
            &[0, 0x0a, 0, 0, 0xa0, 0x05, 0, 0],
        ),
        (SCANOUT, &[0xb9, 0, 0, 0, 0x04], &[0xb9, 0, 0, 0xe0, 0x01]),
        (
            SETTINGS,
            &[0xc5, 0xfb, 0x10, 0x0d, 0x10, 0xf0, 0x13, 0x05],
            &viewport,
        ),
        (MINIMUM, &[0xab, 0xaa, 0x2a, 0x3f], &MIN_SCALE),
    ];
    for &(at, expected, _) in &changes {
        // SAFETY: the caller checked the title image and these are within it.
        if unsafe { std::slice::from_raw_parts((image + at) as *const u8, expected.len()) }
            != expected
        {
            eprintln!(
                "Series X dynamic resolution unavailable for this mapped title. Using its stock output modes."
            );
            return Ok(());
        }
    }
    for (index, &(at, expected, updated)) in changes.iter().enumerate() {
        // SAFETY: the bytes were preflighted and no title code is running.
        if let Err(error) = unsafe { patch_bytes(image + at, expected, updated) } {
            for &(done, before, after) in changes[..index].iter().rev() {
                // SAFETY: these are exactly the bytes changed above.
                unsafe { patch_bytes(image + done, after, before) }?;
            }
            eprintln!(
                "Series X dynamic resolution unavailable: {error:#}. Using its stock output modes."
            );
            return Ok(());
        }
    }
    println!("Series X | dynamic scene resolution 1080p–1440p | output 2560×1440");
    Ok(())
}
