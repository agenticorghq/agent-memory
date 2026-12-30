//! The curator of a life: the same model as a server's, asked by several threads at once and only once for
//! each question. Three years hold thousands of conversations, and reading them takes most of the time of a run. The
//! model always gives the same answer, so a later run of the same life, with another verifier or another
//! rule in the engine, finds nearly all of them in the file of the first.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use agent_memory_core::ports::{CuratorAction, ExistingMemoryView, MemoryCurator, Reading, Said};
use agent_memory_embed::curator::{LocalSlmCurator, CURATOR_DIR_ENV, DEFAULT_MAX_NEW_TOKENS, DEFAULT_THREADS};
use serde_json::{json, Value};

/// One answer of the file in this many is asked for again, to notice another model or another adapter.
const CHECK_ONE_IN: u64 = 50;

/// The curator as a server runs it. `None` without `AGENT_MEMORY_CURATOR_DIR`: then nothing is learned from
/// conversations.
pub fn plain() -> Result<Option<Arc<dyn MemoryCurator>>, String> {
    let Some(dir) = std::env::var_os(CURATOR_DIR_ENV).filter(|d| !d.is_empty()) else {
        return Ok(None);
    };
    let curator = LocalSlmCurator::load(Path::new(&dir), DEFAULT_MAX_NEW_TOKENS, DEFAULT_THREADS).map_err(|e| e.to_string())?;
    Ok(Some(Arc::new(curator)))
}

pub struct Reader {
    models: Vec<Arc<dyn MemoryCurator>>,
    known: Mutex<HashMap<String, Value>>,
    file: PathBuf,
    hits: AtomicU64,
}

impl Reader {
    /// `None` when there is no curator. The answers are kept in `file`.
    pub fn open(file: PathBuf, threads: usize) -> Result<Option<Reader>, String> {
        let mut models = Vec::new();
        for _ in 0..threads.clamp(1, 4) {
            match plain()? {
                Some(m) => models.push(m),
                None => return Ok(None),
            }
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // A run that was stopped may have left half a line.
        let lines = text.lines().filter_map(|l| serde_json::from_str::<(String, Value)>(l).ok());
        Ok(Some(Reader {
            models,
            known: Mutex::new(lines.collect()),
            file,
            hits: AtomicU64::new(0),
        }))
    }

    /// The answers to `keys`: those of the file, and for the others what `ask` gives for their places, from
    /// one of the models.
    fn answers<T>(
        &self,
        keys: &[String],
        ask: impl Fn(&dyn MemoryCurator, &[usize]) -> Result<Vec<T>, String> + Sync,
        write: impl Fn(&T) -> Value,
        same: impl Fn(&Value, &Value) -> bool,
    ) -> Result<Vec<Value>, String>
    where
        T: Send,
    {
        let lock = || self.known.lock().map_err(|_| "a thread panicked".to_string());
        let mut out: Vec<Option<Value>> = {
            let known = lock()?;
            keys.iter().map(|k| known.get(k).cloned()).collect()
        };
        let checked = |v: &Option<Value>| v.is_some() && self.hits.fetch_add(1, Ordering::Relaxed).is_multiple_of(CHECK_ONE_IN);
        let open: Vec<usize> = (0..keys.len()).filter(|i| out[*i].is_none() || checked(&out[*i])).collect();
        if !open.is_empty() {
            let parts: Vec<&[usize]> = open.chunks(open.len().div_ceil(self.models.len())).collect();
            let ask = &ask;
            let got = std::thread::scope(|s| {
                let running: Vec<_> = parts
                    .iter()
                    .zip(&self.models)
                    .map(|(p, m)| s.spawn(move || ask(m.as_ref(), p)))
                    .collect();
                let done = running
                    .into_iter()
                    .map(|t| t.join().map_err(|_| "the curator panicked".to_string())?);
                done.collect::<Result<Vec<_>, String>>()
            })?;
            let mut known = lock()?;
            let mut lines = String::new();
            for (i, new) in open.into_iter().zip(got.iter().flatten().map(write)) {
                if let Some(old) = &out[i] {
                    if !same(old, &new) {
                        let file = self.file.display();
                        return Err(format!("{file} is from another curator: delete it ({old} is now {new})"));
                    }
                    continue;
                }
                lines += &format!("{}\n", json!([keys[i], new]));
                known.insert(keys[i].clone(), new.clone());
                out[i] = Some(new);
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.file)
                .map_err(|e| e.to_string())?;
            file.write_all(lines.as_bytes()).map_err(|e| e.to_string())?;
        }
        out.into_iter()
            .map(|v| v.ok_or_else(|| "the curator left a question open".into()))
            .collect()
    }
}

impl MemoryCurator for Reader {
    fn repeats_itself(&self) -> bool {
        self.models[0].repeats_itself()
    }

    fn writes(&self) -> bool {
        self.models[0].writes()
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        self.models[0].reconcile(observation, existing)
    }

    fn read(&self, said: &[Said<'_>]) -> Result<Option<Vec<Reading>>, String> {
        let key = json!(said.iter().map(|s| [s.speaker, s.text]).collect::<Vec<_>>()).to_string();
        let ask = |m: &dyn MemoryCurator, _: &[usize]| Ok(vec![m.read(said)?.ok_or("this curator only writes")?]);
        let write = |r: &Vec<Reading>| r.iter().map(|r| json!([r.keep, r.leans, r.quoted, r.wish])).collect::<Value>();
        let got = self.answers(&[key], ask, write, |a, b| a == b)?;
        let flag = |r: &Value, i: usize| r[i] == json!(true);
        let readings = got[0].as_array().into_iter().flatten().map(|r| Reading {
            keep: flag(r, 0),
            leans: flag(r, 1),
            quoted: flag(r, 2),
            wish: flag(r, 3),
        });
        Ok(Some(readings.collect()))
    }

    fn outdated(&self, said: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        let keys: Vec<String> = older.iter().map(|o| json!([said, o]).to_string()).collect();
        let ask = |m: &dyn MemoryCurator, part: &[usize]| {
            let older: Vec<&str> = part.iter().map(|i| older[*i]).collect();
            m.outdated(said, &older)?
                .ok_or_else(|| "this curator can't tell what is outdated".to_string())
        };
        let near = |a: &Value, b: &Value| (a.as_f64().unwrap_or(-1.0) - b.as_f64().unwrap_or(-2.0)).abs() < 0.01;
        let odds = self.answers(&keys, ask, |o: &f32| json!(o), near)?;
        Ok(Some(odds.iter().map(|o| o.as_f64().unwrap_or(0.0) as f32).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says how long each text is, and counts how often it is asked.
    struct Counting(AtomicU64);

    impl MemoryCurator for Counting {
        fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
            Ok(vec![])
        }

        fn outdated(&self, _: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
            self.0.fetch_add(older.len() as u64, Ordering::Relaxed);
            Ok(Some(older.iter().map(|o| o.len() as f32).collect()))
        }
    }

    #[test]
    fn each_question_is_asked_once_and_answers_keep_their_places() {
        let file = std::env::temp_dir().join(format!("years-reader-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let models: Vec<Arc<Counting>> = (0..3).map(|_| Arc::new(Counting(AtomicU64::new(0)))).collect();
        let reader = Reader {
            models: models.iter().map(|m| m.clone() as Arc<dyn MemoryCurator>).collect(),
            known: Mutex::new(HashMap::new()),
            file: file.clone(),
            hits: AtomicU64::new(1),
        };
        let asked = || models.iter().map(|m| m.0.load(Ordering::Relaxed)).sum::<u64>();
        assert_eq!(
            reader.outdated("x", &["a", "bb", "ccc", "dddd"]).unwrap(),
            Some(vec![1.0, 2.0, 3.0, 4.0])
        );
        assert_eq!(asked(), 4);
        assert_eq!(reader.outdated("x", &["dddd", "eeeee", "a"]).unwrap(), Some(vec![4.0, 5.0, 1.0]));
        assert_eq!(asked(), 5);
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 5);
        // An answer that changed means another model.
        reader.known.lock().unwrap().values_mut().for_each(|v| *v = json!(9.0));
        reader.hits.store(0, Ordering::Relaxed);
        assert!(reader.outdated("x", &["a"]).unwrap_err().contains("another curator"));
        let _ = std::fs::remove_file(&file);
    }
}
