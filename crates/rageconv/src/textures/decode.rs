//! Port of rageconv/textures/decode.py: pixel decoding for analysis (uint8 RGBA, shape (H, W, 4)).
//!
//! BCn decoding uses the `texture2ddecoder` crate, the Rust port of the same Texture2DDecoder library the Python
//! `texture2ddecoder` wheel wraps (verified identical on random blocks and the fixture textures:
//! tests/reader_textures.rs).
use super::formats::info;
use crate::value::NdArray;

/// Python exceptions of decode_rgba: NotImplementedError / RuntimeError (from_v catches both) or ValueError.
#[derive(Debug, Clone, PartialEq)]
pub enum DecodeError {
    NotImplemented(String),
    Runtime(String),
    Value(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::NotImplemented(s) | DecodeError::Runtime(s) | DecodeError::Value(s) => {
                f.write_str(s)
            }
        }
    }
}

type Decoder = fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>;

/// BGRA bytes of a whole padded image.
fn bgra(dec: Decoder, data: &[u8], pw: usize, ph: usize) -> Result<Vec<u8>, DecodeError> {
    let mut img = vec![0u32; pw * ph];
    dec(data, pw, ph, &mut img).map_err(|e| DecodeError::Value(e.to_string()))?;
    Ok(img.iter().flat_map(|p| p.to_le_bytes()).collect())
}

/// `decode_rgba(data, width, height, dxgi)` -> uint8 array (height, width, 4) in R,G,B,A order.
pub fn decode_rgba(
    data: &[u8],
    width: usize,
    height: usize,
    dxgi: i64,
) -> Result<NdArray, DecodeError> {
    let f = info(dxgi).map_err(DecodeError::Value)?;
    let (w, h) = (width, height);
    if f.compressed() {
        let pw = w.div_ceil(4) * 4;
        let ph = h.div_ceil(4) * 4;
        if dxgi == 74 || dxgi == 75 {
            // BC2 shares BC3's four-colour block but stores 16 explicit alpha nibbles.
            let nb = (ph / 4) * (pw / 4);
            if data.len() != nb * 16 {
                return Err(DecodeError::Value(format!(
                    "cannot reshape array of size {} into shape ({},{},16)",
                    data.len(),
                    ph / 4,
                    pw / 4
                )));
            }
            let mut rgba = decode_rgba(data, width, height, 77)?;
            for y in 0..h {
                for x in 0..w {
                    let blk = &data[((y / 4) * (pw / 4) + x / 4) * 16..];
                    let k = (y % 4) * 4 + (x % 4);
                    let b = blk[k / 2];
                    let nib = if k % 2 == 0 { b & 15 } else { b >> 4 };
                    rgba.data[(y * w + x) * 4 + 3] = nib.wrapping_mul(17);
                }
            }
            return Ok(rgba);
        }
        let dec: Decoder = match dxgi {
            // BC1 selector 3 is transparent in three-colour blocks. Ignoring
            // it makes cutout decals look opaque during shader selection.
            71 | 72 => texture2ddecoder::decode_bc1a,
            77 | 78 => texture2ddecoder::decode_bc3,
            80 => texture2ddecoder::decode_bc4,
            83 => texture2ddecoder::decode_bc5,
            98 | 99 => texture2ddecoder::decode_bc7,
            _ => {
                return Err(DecodeError::NotImplemented(format!(
                    "no analysis decoder for {}",
                    f.name
                )))
            }
        };
        let px = bgra(dec, data, pw, ph)?;
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let p = &px[(y * pw + x) * 4..(y * pw + x) * 4 + 4];
                if dxgi == 80 {
                    out.extend_from_slice(&[p[2], 0, 0, p[3]]);
                } else {
                    out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
                }
            }
        }
        return Ok(NdArray::from_u8(vec![h, w, 4], &out));
    }
    let need = |n: usize| -> Result<(), DecodeError> {
        if data.len() != n {
            Err(DecodeError::Value(format!(
                "cannot reshape array of size {} into shape ({h},{w}{})",
                data.len(),
                if n == w * h * 4 { ",4" } else { "" }
            )))
        } else {
            Ok(())
        }
    };
    match dxgi {
        28 | 29 => {
            need(w * h * 4)?;
            Ok(NdArray::from_u8(vec![h, w, 4], data))
        }
        87 | 91 => {
            need(w * h * 4)?;
            let out: Vec<u8> = data
                .chunks_exact(4)
                .flat_map(|p| [p[2], p[1], p[0], p[3]])
                .collect();
            Ok(NdArray::from_u8(vec![h, w, 4], &out))
        }
        61 | 65 => {
            need(w * h)?;
            let mut out = vec![0u8; w * h * 4];
            for (i, &v) in data.iter().enumerate() {
                if dxgi == 65 {
                    out[i * 4 + 3] = v;
                } else {
                    out[i * 4] = v;
                    out[i * 4 + 3] = 255;
                }
            }
            Ok(NdArray::from_u8(vec![h, w, 4], &out))
        }
        _ => Err(DecodeError::NotImplemented(format!(
            "no analysis decoder for {}",
            f.name
        ))),
    }
}

#[test]
fn bc1_transparency_depends_on_endpoint_order_and_selector() {
    for fmt in [71, 72] {
        let mut block = [0, 0, 255, 255, 0b11_10_01_00, 0, 0, 0];
        let alpha = |bytes: &[u8]| {
            let img = decode_rgba(bytes, 4, 4, fmt).unwrap();
            [3, 7, 11, 15].map(|i| img.data[i])
        };
        assert_eq!(alpha(&block), [255, 255, 255, 0]);
        block[..4].reverse();
        assert_eq!(alpha(&block), [255; 4]);
    }
}
