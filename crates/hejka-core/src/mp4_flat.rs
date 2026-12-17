//! Nagranie MP4 „w kawałkach” (fragmented MP4 – zapis `MediaRecorder` w WebView) → zwykły MP4
//! z pełnym spisem próbek i długością w nagłówku. Taki plik nagrywa klient GG i tylko taki jego
//! odtwarzacz czyta (inaczej wiadomość głosowa ma 0:00). Odczyt i zapis pudełek – `mp4-atom`.
//!
//! Granica danych: plik z okna rozmowy, do [`crate::media::MAX_CHAT_MEDIA`]; obsługiwana jedna
//! ścieżka. Inny albo uszkodzony plik – `None` (wysyła się bez zmian).

use std::io::Cursor;

use mp4_atom::{Atom, Buf, Decode, DecodeAtom, Header, Moof};

/// Najwięcej próbek (10 min AAC 48 kHz to ok. 28 tys.).
const MAX_SAMPLES: usize = 200_000;

/// Indeks częstotliwości próbkowania AAC.
fn freq_index(rate: u32) -> Option<mp4::SampleFreqIndex> {
    let i: u8 = match rate {
        96000 => 0,
        88200 => 1,
        64000 => 2,
        48000 => 3,
        44100 => 4,
        32000 => 5,
        24000 => 6,
        22050 => 7,
        16000 => 8,
        12000 => 9,
        11025 => 10,
        8000 => 11,
        _ => return None,
    };
    mp4::SampleFreqIndex::try_from(i).ok()
}

/// Zwykły MP4 z nagrania AAC w kawałkach; plik bez kawałków, inny kodek albo nie-MP4 – `None`.
///
/// Nagłówek czyta `mp4` (znosi brak opisu SL w `esds`, jak w zapisie WebView), kawałki –
/// `mp4-atom`; zapis – `mp4`.
pub fn flatten(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > crate::media::MAX_CHAT_MEDIA || data.len() < 8 || &data[4..8] != b"ftyp" {
        return None;
    }
    let head = mp4::Mp4Reader::read_header(Cursor::new(data), data.len() as u64).ok()?;
    let trex = head.moov.mvex.as_ref()?.trex.clone();
    if head.moov.traks.len() != 1 {
        return None;
    }
    let trak = &head.moov.traks[0];
    let mp4a = trak.mdia.minf.stbl.stsd.mp4a.as_ref()?;
    let timescale = trak.mdia.mdhd.timescale;
    let rate = mp4a.samplerate.value() as u32;
    let profile = mp4a
        .esds
        .as_ref()
        .and_then(|e| {
            mp4::AudioObjectType::try_from(e.es_desc.dec_config.dec_specific.profile).ok()
        })
        .unwrap_or(mp4::AudioObjectType::AacLowComplexity);
    let cfg = mp4::AacConfig {
        bitrate: 64000,
        profile,
        freq_index: freq_index(rate)?,
        chan_conf: mp4::ChannelConfig::try_from(u8::try_from(mp4a.channelcount).ok()?).ok()?,
    };
    let mut out = mp4::Mp4Writer::write_start(
        Cursor::new(Vec::new()),
        &mp4::Mp4Config {
            major_brand: "M4A ".parse().ok()?,
            minor_version: 0,
            compatible_brands: ["M4A ", "isom", "mp42"]
                .iter()
                .filter_map(|b| b.parse().ok())
                .collect(),
            timescale: 1000,
        },
    )
    .ok()?;
    out.add_track(&mp4::TrackConfig {
        track_type: mp4::TrackType::Audio,
        timescale,
        language: "und".into(),
        media_conf: mp4::MediaConfig::AacConfig(cfg),
    })
    .ok()?;
    let mut buf: &[u8] = data;
    let (mut count, mut time) = (0usize, 0u64);
    while buf.remaining() > 0 {
        let start = (data.len() - buf.remaining()) as u64;
        // Tylko kawałki – reszty (nagłówek z `esds` bez opisu SL) `mp4-atom` nie czyta.
        let header = Header::decode(&mut buf).ok()?;
        let body = header.size.unwrap_or(buf.remaining());
        if body > buf.remaining() {
            return None;
        }
        if header.kind != Moof::KIND {
            buf.advance(body);
            continue;
        }
        let mut inner = buf.slice(body);
        let moof = Moof::decode_atom(&header, &mut inner).ok()?;
        buf.advance(body);
        for traf in &moof.traf {
            let ex = trex.track_id == traf.tfhd.track_id;
            let base = traf.tfhd.base_data_offset.unwrap_or(start);
            let dur = traf
                .tfhd
                .default_sample_duration
                .or(ex.then_some(trex.default_sample_duration))?;
            let size = traf
                .tfhd
                .default_sample_size
                .or(ex.then_some(trex.default_sample_size))?;
            for trun in &traf.trun {
                let mut pos = base.checked_add_signed(i64::from(trun.data_offset.unwrap_or(0)))?;
                for e in trun.samples.iter() {
                    let (s, d) = (e.size.unwrap_or(size), e.duration.unwrap_or(dur));
                    let from = usize::try_from(pos).ok()?;
                    let bytes = data.get(from..from.checked_add(s as usize)?)?;
                    count += 1;
                    if count > MAX_SAMPLES {
                        return None;
                    }
                    let sample = mp4::Mp4Sample {
                        start_time: time,
                        duration: d,
                        rendering_offset: 0,
                        is_sync: true,
                        bytes: mp4::Bytes::copy_from_slice(bytes),
                    };
                    out.write_sample(1, &sample).ok()?;
                    time += u64::from(d);
                    pos += u64::from(s);
                }
            }
        }
    }
    if count == 0 {
        return None;
    }
    out.write_end().ok()?;
    Some(out.into_writer().into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_recording_becomes_plain() {
        let src = include_bytes!("testdata/voice-fragmented.m4a");
        let out = flatten(src).expect("przepisane");
        let r = mp4::Mp4Reader::read_header(Cursor::new(&out), out.len() as u64).unwrap();
        assert!(r.moov.mvex.is_none());
        let t = r.tracks().values().next().unwrap();
        assert!(t.sample_count() > 40);
        // Sekunda dźwięku (z dokładnością do ramek AAC).
        let secs = t.duration().as_secs_f64();
        assert!((0.9..1.2).contains(&secs), "{secs}");
        // Zwykły plik zostaje bez zmian, śmieci – też.
        assert!(flatten(&out).is_none());
        assert!(flatten(b"\0\0\0\x08ftypxxxx").is_none());
        assert!(flatten(b"OggS").is_none());
    }
}
