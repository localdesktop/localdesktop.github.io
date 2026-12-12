//! Minimal SPA POD binary serializer for PipeWire `EnumFormat` audio pods.
//!
//! All numeric constants below were verified directly against the `.data.rel.ro`
//! `spa_type_info` tables inside the bundled `assets/libs/arm64-v8a/libpipewire-0.3.so`
//! (PipeWire 1.4.9).

pub const SPA_TYPE_ID: u32 = 3;
pub const SPA_TYPE_INT: u32 = 4;
pub const SPA_TYPE_OBJECT: u32 = 15;
pub const SPA_TYPE_OBJECT_FORMAT: u32 = 0x40003;

pub const SPA_PARAM_ENUM_FORMAT: u32 = 3;
pub const SPA_DIRECTION_INPUT: u32 = 0;

pub const SPA_FORMAT_MEDIA_TYPE: u32 = 1;
pub const SPA_FORMAT_MEDIA_SUBTYPE: u32 = 2;
pub const SPA_FORMAT_AUDIO_FORMAT: u32 = 0x10001;
pub const SPA_FORMAT_AUDIO_RATE: u32 = 0x10003;
pub const SPA_FORMAT_AUDIO_CHANNELS: u32 = 0x10004;

pub const SPA_MEDIA_TYPE_AUDIO: u32 = 1;
pub const SPA_MEDIA_SUBTYPE_RAW: u32 = 1;
pub const SPA_AUDIO_FORMAT_S16_LE: u32 = 0x103;

/// Build an 8-byte-aligned `SPA_TYPE_OBJECT_Format` (`SPA_PARAM_EnumFormat`) POD
/// requesting interleaved signed 16-bit little-endian PCM at `rate` Hz and `channels`.
pub fn build_audio_enum_format_pod(rate: u32, channels: u32) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + 5 * 24);
    // spa_pod_object_body { type: u32, id: u32 }
    body.extend_from_slice(&SPA_TYPE_OBJECT_FORMAT.to_ne_bytes());
    body.extend_from_slice(&SPA_PARAM_ENUM_FORMAT.to_ne_bytes());

    push_prop_u32(&mut body, SPA_FORMAT_MEDIA_TYPE, SPA_TYPE_ID, SPA_MEDIA_TYPE_AUDIO);
    push_prop_u32(
        &mut body,
        SPA_FORMAT_MEDIA_SUBTYPE,
        SPA_TYPE_ID,
        SPA_MEDIA_SUBTYPE_RAW,
    );
    push_prop_u32(
        &mut body,
        SPA_FORMAT_AUDIO_FORMAT,
        SPA_TYPE_ID,
        SPA_AUDIO_FORMAT_S16_LE,
    );
    push_prop_u32(&mut body, SPA_FORMAT_AUDIO_RATE, SPA_TYPE_INT, rate);
    push_prop_u32(&mut body, SPA_FORMAT_AUDIO_CHANNELS, SPA_TYPE_INT, channels);

    let mut pod = Vec::with_capacity(8 + body.len());
    // spa_pod { size: u32, type: u32 }
    pod.extend_from_slice(&(body.len() as u32).to_ne_bytes());
    pod.extend_from_slice(&SPA_TYPE_OBJECT.to_ne_bytes());
    pod.extend_from_slice(&body);
    pod
}

fn push_prop_u32(out: &mut Vec<u8>, key: u32, value_type: u32, value: u32) {
    // struct spa_pod_prop { key: u32, flags: u32, value: spa_pod { size: u32, type: u32 } }
    // followed by 4-byte payload + 4-byte padding to maintain 8-byte SPA POD alignment.
    out.extend_from_slice(&key.to_ne_bytes());
    out.extend_from_slice(&0u32.to_ne_bytes()); // flags
    out.extend_from_slice(&4u32.to_ne_bytes()); // value.size
    out.extend_from_slice(&value_type.to_ne_bytes()); // value.type
    out.extend_from_slice(&value.to_ne_bytes()); // value payload
    out.extend_from_slice(&0u32.to_ne_bytes()); // 8-byte alignment padding
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_enum_format_pod_is_aligned_and_well_formed() {
        let pod = build_audio_enum_format_pod(48_000, 2);
        // Header (8) + object body header (8) + 5 properties * 24 bytes = 136 bytes.
        assert_eq!(pod.len(), 136);
        assert_eq!(pod.len() % 8, 0);

        let size = u32::from_ne_bytes(pod[0..4].try_into().unwrap());
        let ty = u32::from_ne_bytes(pod[4..8].try_into().unwrap());
        let obj_ty = u32::from_ne_bytes(pod[8..12].try_into().unwrap());
        let obj_id = u32::from_ne_bytes(pod[12..16].try_into().unwrap());

        assert_eq!(size, 128);
        assert_eq!(ty, SPA_TYPE_OBJECT);
        assert_eq!(obj_ty, SPA_TYPE_OBJECT_FORMAT);
        assert_eq!(obj_id, SPA_PARAM_ENUM_FORMAT);
    }
}
