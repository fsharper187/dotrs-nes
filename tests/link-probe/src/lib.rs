#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod probe_nes;

use core::hint::black_box;
use dotrs_audio::{AudioOutputOptions, AudioOutputStream, OutputTarget};
use dotrs_nes_core::{APP_NAME, APP_VERSION, NesError};

#[used]
static LINK_ANCHOR: extern "C" fn(usize) -> usize =
    dotrs_audio_pal::dotrs_audio_cdylib_probe_anchor;

#[panic_handler]
fn probe_panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    let _ = black_box((APP_NAME, APP_VERSION, NesError::InvalidHeaderMagic));
    probe_nes::probe_core_modules();

    // Windows での WASAPI COM (ole32.dll) リンク到達を DCE 除去から保護する
    let hw_opts = black_box(
        AudioOutputOptions::new()
            .with_sample_rate(48_000)
            .with_channels(2)
            .with_buffer_frames(4_096)
            .with_target(OutputTarget::Hardware),
    );
    if let Ok(mut hw_stream) = AudioOutputStream::create(&hw_opts) {
        let silence = [0.0f32, 0.0f32];
        let _ = black_box(hw_stream.write_frames_f32(&silence));
        hw_stream.close();
    }

    let mem_opts = black_box(
        AudioOutputOptions::new()
            .with_sample_rate(48_000)
            .with_channels(2)
            .with_buffer_frames(4_096)
            .with_target(OutputTarget::Memory)
            .with_simulated_device_format(48_000, 2),
    );
    if let Ok(mut mem_stream) = AudioOutputStream::create(&mem_opts) {
        let frame = [0.25f32, -0.25f32];
        let _ = black_box(mem_stream.write_frames_f32(&frame));
        let _ = black_box(mem_stream.pump_device_frames(1));
        let _ = black_box(mem_stream.captured_device_samples().len());
        mem_stream.close();
    }

    let _ = black_box(LINK_ANCHOR(16));
    dotrs::runtime::exit_process(101)
}
