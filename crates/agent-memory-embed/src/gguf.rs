//! The weights of a GGUF file, read when they are needed: a matrix straight into the form it is multiplied in, and
//! the token table row by row. Several threads may read at once: each says where, and none moves a common cursor.

use std::fs::File;
use std::io::BufReader;
use std::os::unix::fs::FileExt;
use std::path::Path;

use candle_core::quantized::ggml_file::qtensor_from_ggml;
use candle_core::quantized::{gguf_file, GgmlDType, QTensor};
use candle_core::{bail, Device, Error, Result, Tensor};

use crate::granite::short::PackedWeight;

/// Weights in a block of Q8_0, which starts with their common scale as a half-precision number.
const BLOCK: usize = 32;
const BLOCK_BYTES: usize = 2 + BLOCK;

pub(crate) struct Gguf {
    file: File,
    pub(crate) content: gguf_file::Content,
}

impl Gguf {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let content = gguf_file::Content::read(&mut BufReader::new(&file))?;
        Ok(Self { file, content })
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.content.tensor_infos.contains_key(name)
    }

    pub(crate) fn tensor(&self, name: &str) -> Result<QTensor> {
        let Some(info) = self.content.tensor_infos.get(name) else {
            bail!("no tensor {name}");
        };
        let (kind, mut raw) = (info.ggml_dtype, vec![]);
        let bytes = info.shape.elem_count() / kind.block_size() * kind.type_size();
        self.read(self.content.tensor_data_offset + info.offset, bytes, &mut raw)?;
        qtensor_from_ggml(kind, &raw, info.shape.dims().to_vec(), &Device::Cpu)
    }

    pub(crate) fn floats(&self, name: &str) -> Result<Tensor> {
        self.tensor(name)?.dequantize(&Device::Cpu)
    }

    /// Fills `raw` with `bytes` of the file from `start` on.
    fn read(&self, start: u64, bytes: usize, raw: &mut Vec<u8>) -> Result<()> {
        let size = self.file.metadata()?.len();
        if start.saturating_add(bytes as u64) > size {
            bail!("{bytes} bytes from {start} in a file of {size}");
        }
        raw.resize(bytes, 0);
        Ok(self.file.read_exact_at(raw, start)?)
    }

    /// Where a matrix of Q8_0 begins, and its rows and columns. `None` for any other tensor.
    fn blocks(&self, name: &str) -> Option<(u64, usize, usize)> {
        let info = self.content.tensor_infos.get(name)?;
        let (rows, columns) = info.shape.dims2().ok()?;
        let fits = info.ggml_dtype == GgmlDType::Q8_0 && columns % BLOCK == 0;
        fits.then_some((self.content.tensor_data_offset + info.offset, rows, columns))
    }

    /// The matrix for our integer kernel, where that runs. `raw` is room to work in.
    pub(crate) fn packed(&self, name: &str, raw: &mut Vec<u8>) -> Result<Option<PackedWeight>> {
        let Some((start, outputs, depth)) = self.blocks(name).filter(|b| PackedWeight::fits_integers(b.1)) else {
            return Ok(None);
        };
        let row_bytes = depth / BLOCK * BLOCK_BYTES;
        self.read(start, outputs * row_bytes, raw)?;
        let weight = PackedWeight::int8(outputs, depth, |o, row| floats(&raw[o * row_bytes..(o + 1) * row_bytes], row));
        Ok(Some(weight))
    }

    /// The rows `ids` of a matrix of Q8_0, `[ids, columns]`. `None` for any other tensor.
    pub(crate) fn rows(&self, name: &str, ids: &[u32]) -> Result<Option<Tensor>> {
        let Some((start, rows, columns)) = self.blocks(name) else {
            return Ok(None);
        };
        let mut raw = vec![0u8; columns / BLOCK * BLOCK_BYTES];
        let mut out = vec![0.0f32; ids.len() * columns];
        for (&id, row) in ids.iter().zip(out.chunks_exact_mut(columns)) {
            if id as usize >= rows {
                bail!("row {id} of {name}, which has {rows}");
            }
            let at = start + u64::from(id) * raw.len() as u64;
            self.file.read_exact_at(&mut raw, at).map_err(Error::from)?;
            floats(&raw, row);
        }
        Tensor::from_vec(out, (ids.len(), columns), &Device::Cpu).map(Some)
    }
}

/// The weights in `blocks` of Q8_0.
fn floats(blocks: &[u8], row: &mut [f32]) {
    for (block, out) in blocks.as_chunks::<BLOCK_BYTES>().0.iter().zip(row.as_chunks_mut::<BLOCK>().0) {
        let (scale, weights) = block.split_at(2);
        let scale = half(u16::from_le_bytes([scale[0], scale[1]]));
        for (o, w) in out.iter_mut().zip(weights) {
            *o = f32::from(*w as i8) * scale;
        }
    }
}

/// A half-precision number as f32, which holds each of them exactly.
fn half(bits: u16) -> f32 {
    let (exponent, fraction) = (u32::from(bits >> 10 & 0x1F), u32::from(bits & 0x3FF));
    let size = match exponent {
        0 => fraction as f32 / (1u32 << 24) as f32,
        31 => f32::from_bits(0x7F80_0000 | fraction << 13),
        _ => f32::from_bits((exponent + 112) << 23 | fraction << 13),
    };
    if bits >> 15 == 1 {
        -size
    } else {
        size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_precision_is_read_exactly() {
        let known = [
            (0x3C00, 1.0),
            (0xC000, -2.0),
            (0x3555, 0.333_251_95),
            (0x7BFF, 65_504.0),
            (0x0400, 6.103_515_6e-5),
            (0x0001, 5.960_464_5e-8),
            (0x03FF, 6.097_555e-5),
            (0x0000, 0.0),
            (0x7C00, f32::INFINITY),
        ];
        for (bits, value) in known {
            assert_eq!(half(bits), value, "{bits:#x}");
        }
        assert!(half(0x7E00).is_nan());
    }

    /// Every way to read a matrix gives what candle reads.
    #[test]
    fn a_matrix_is_what_candle_reads() {
        let (rows, columns) = (64, 96);
        let values: Vec<f32> = (0..rows * columns)
            .map(|i| (i as f32 * 0.7).sin() / (i / columns + 1) as f32)
            .collect();
        let weights = Tensor::from_vec(values, (rows, columns), &Device::Cpu).unwrap();
        let path = std::env::temp_dir().join(format!("am-gguf-{}", std::process::id()));
        for dtype in [GgmlDType::Q8_0, GgmlDType::F32] {
            let tensor = QTensor::quantize(&weights, dtype).unwrap();
            gguf_file::write(&mut File::create(&path).unwrap(), &[], &[("first", &tensor), ("w", &tensor)]).unwrap();
            let gguf = Gguf::open(&path).unwrap();
            let all: Vec<Vec<f32>> = tensor.dequantize(&Device::Cpu).unwrap().to_vec2().unwrap();
            assert_eq!(gguf.floats("w").unwrap().to_vec2::<f32>().unwrap(), all);
            let some = gguf.rows("w", &[3, 63, 3, 0]).unwrap();
            let packed = gguf.packed("w", &mut vec![]).unwrap();
            if dtype == GgmlDType::F32 {
                assert!(some.is_none() && packed.is_none());
                continue;
            }
            let some = some.unwrap().to_vec2::<f32>().unwrap();
            assert_eq!(some, [&all[3][..], &all[63], &all[3], &all[0]]);
            assert!(gguf.rows("w", &[64]).is_err());
            assert_eq!(packed.is_some(), PackedWeight::fits_integers(rows));
            if let Some(packed) = packed {
                assert!(packed == PackedWeight::from_f32_rows_int8(&all.concat(), rows, columns));
            }
        }
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 1]).unwrap();
        assert!(Gguf::open(&path).unwrap().tensor("w").is_err(), "cut off");
        std::fs::remove_file(path).unwrap();
    }
}
