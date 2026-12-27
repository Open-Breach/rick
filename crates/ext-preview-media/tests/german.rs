//! What a user who chose German reads of a file's codec. The language
//! belongs to the whole process, so this is a test program of its own with
//! one test.

use ext::i18n;
use ext_preview_media::fixtures::sample_wav;
use ext_preview_media::{Kind, probe};

#[test]
fn the_codec_of_a_wav_is_worded_in_german() {
    i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    i18n::add_bundled("de", include_str!("../locales/de.ftl"));
    i18n::set_language(Some("de"));
    let mut wav = sample_wav(0.1, 8000, 440.0);
    let mut codec = |tag: u8| {
        // The format's tag, right after the head of the `fmt ` chunk.
        wav[20] = tag;
        probe::read(Kind::Wav, &wav, wav.len() as u64).audio_codec
    };
    assert_eq!(codec(1).as_deref(), Some("PCM, 16 Bit"));
    assert_eq!(codec(3).as_deref(), Some("PCM, 16 Bit, Gleitkomma"));
    assert_eq!(codec(0x31).as_deref(), Some("WAVE-Format 0x31"));
}
