//! Safe safetensors access without mmap (server and CLI §9, S-2): the header is parsed once and
//! tensors, or single rows of the token embedding table, are read with `pread`
//! (`FileExt::read_exact_at`). No `unsafe`, and the 138 MB token table never becomes resident in
//! the process: rows are read on demand from the page cache.

use std::collections::HashMap;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use candle_core::{bail, DType, Device, Error, Result, Tensor};

/// The largest header accepted (the model's is about 30 KB).
const MAX_HEADER: u64 = 16 << 20;

pub struct StFile {
    file: File,
    base: u64,
    entries: HashMap<String, (DType, Vec<usize>, u64)>,
}

impl StFile {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut n = [0u8; 8];
        file.read_exact_at(&mut n, 0)?;
        let n = u64::from_le_bytes(n);
        if n > MAX_HEADER || 8 + n > len {
            bail!("safetensors header of {n} bytes");
        }
        let mut header = vec![0u8; n as usize];
        file.read_exact_at(&mut header, 8)?;
        let v: serde_json::Value = serde_json::from_slice(&header).map_err(Error::wrap)?;
        let mut entries = HashMap::new();
        for (name, e) in v.as_object().ok_or_else(|| Error::Msg("bad safetensors header".into()))? {
            if name == "__metadata__" {
                continue;
            }
            let dt = match e["dtype"].as_str() {
                Some("BF16") => DType::BF16,
                Some("F16") => DType::F16,
                Some("F32") => DType::F32,
                Some("I64") => DType::I64,
                d => bail!("unsupported dtype {d:?} for {name}"),
            };
            let shape: Vec<usize> = e["shape"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_u64())
                .map(|x| x as usize)
                .collect();
            let (Some(start), Some(end)) = (e["data_offsets"][0].as_u64(), e["data_offsets"][1].as_u64()) else {
                bail!("bad offsets for {name}")
            };
            if end < start || end - start != (shape.iter().product::<usize>() * dt.size_in_bytes()) as u64 || 8 + n + end > len {
                bail!("size mismatch for {name}");
            }
            entries.insert(name.clone(), (dt, shape, start));
        }
        Ok(Self {
            file,
            base: 8 + n,
            entries,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.entries.keys()
    }

    fn entry(&self, name: &str) -> Result<&(DType, Vec<usize>, u64)> {
        self.entries.get(name).ok_or_else(|| Error::Msg(format!("no tensor {name}")))
    }

    /// A whole tensor, in its stored dtype.
    pub fn tensor(&self, name: &str) -> Result<Tensor> {
        let (dt, shape, start) = self.entry(name)?;
        let mut buf = vec![0u8; shape.iter().product::<usize>() * dt.size_in_bytes()];
        self.file.read_exact_at(&mut buf, self.base + start)?;
        Tensor::from_raw_buffer(&buf, *dt, shape, &Device::Cpu)
    }

    /// Rows `ids` of a 2-D tensor, in its stored dtype.
    pub fn rows(&self, name: &str, ids: &[u32]) -> Result<Tensor> {
        let (dt, shape, start) = self.entry(name)?;
        if shape.len() != 2 {
            bail!("{name} is not a matrix");
        }
        let row = shape[1] * dt.size_in_bytes();
        let mut buf = vec![0u8; ids.len() * row];
        for (i, &id) in ids.iter().enumerate() {
            if id as usize >= shape[0] {
                bail!("token id {id} out of range");
            }
            self.file
                .read_exact_at(&mut buf[i * row..(i + 1) * row], self.base + start + u64::from(id) * row as u64)?;
        }
        Tensor::from_raw_buffer(&buf, *dt, &[ids.len(), shape[1]], &Device::Cpu)
    }
}
