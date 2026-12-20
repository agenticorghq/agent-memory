//! A populated agent store for the latency benches (P1a A14, A13): `n` consolidated memories of
//! 12 words drawn from a real vocabulary (the repository's docs), each with a vector and its code.
//!
//! The first 2,000 vectors are real embeddings; the others are those plus small noise, so the
//! resident code index has the real size and shape without embedding 100k sentences (the vector
//! branch's cost does not depend on where the vectors came from). Used by
//! `tests/recall_latency.rs` and by `agent-memory-bench recall-e2e`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use agent_memory_core::model::enums::{Kind, Stage};
use agent_memory_core::model::vectors::centred_code;
use agent_memory_core::ports::{Embedder, Purpose, SeqIds};
use agent_memory_core::storage::{EmbeddingSpace, SpaceState, VectorWrite, WriteOpts};
use agent_memory_core::Engine;

use crate::conformance::mem;

/// A small xorshift generator: the runs are reproducible.
pub struct Rng(pub u64);

impl Rng {
    pub fn step(&mut self) -> u64 {
        if self.0 == 0 {
            self.0 = 0x9e37_79b9_7f4a_7c15;
        }
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        (self.step() % n as u64) as usize
    }

    /// Zipf-ish: low indexes are more likely.
    pub fn zipf(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        let a = self.below(n);
        let b = self.below(n);
        a.min(b).min(self.below(n))
    }
}

/// The words of the repository's docs (3 to 12 letters), sorted.
pub fn vocabulary() -> Vec<String> {
    let docs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let mut set = BTreeSet::new();
    for f in std::fs::read_dir(docs).into_iter().flatten().flatten() {
        if f.path().extension().is_some_and(|e| e == "md") {
            let t = std::fs::read_to_string(f.path()).unwrap_or_default();
            for w in t.split(|c: char| !c.is_alphabetic()) {
                if (3..=12).contains(&w.len()) {
                    set.insert(w.to_lowercase());
                }
            }
        }
    }
    if set.is_empty() {
        const FALLBACK: &str =
            "access account action active address agent alarm anchor archive array audit backup badge balance bench binder \
            board bottle branch bridge brief cabinet cable cache calendar canal card cargo case catalog center channel check \
            circuit claim class clerk clinic clock close club code coil collar column common compass concert conduit confirm \
            console contact copy corner counter court cover crate crew cross cupboard current curve custom cycle daily data \
            date deck delay delivery demo depot desk detail device dial diary digest direct dispatch dock docket draft drain \
            drawer drill drive drop drum dry duty edge edit engine entry envelope epoch equip error event exact exchange exit \
            export fabric facade factor failure fair fan farm fast field figure file filter final find finish fire firm first \
            fix flag flash flat fleet floor flour flow focus folder form frame fresh front fuel full fuse gallery game garage \
            garden gate gauge gear general glass glaze global grade grain grant graph gravel green grid ground group guard \
            guide guild hall hammer hand handle harbor hatch head health heat hedge height helm helper hinge history hold \
            hollow home hook horn host hour house hover hub hull human humid image impact index indoor inform intake intact \
            intent item jacket jar jetty join joint journal judge jug jump keep key kiln kitchen kit label labor ladder lake \
            lamp lane lantern latch launch laundry lawn layer lead leaf league leak leather ledge ledger left lens letter \
            level lever library license lid lift light lime limit line linen link list load lobby local lock lodge log long \
            loop loose lot loud lounge lower luggage lumber lunch machine magnet mail main major maker manual map marble \
            march margin mark market marsh mask mass master mat match material matrix matter meal measure medal media medical \
            medium meet member memo memory mend menu mesh message metal meter method metric middle mile milk mill mind mine \
            minor minute mirror mix mobile mode model modern module monitor month mortar motor mount move mural music nail \
            name narrow nation native nature naval near neat neck needle net network neutral next night node noise nominal \
            noon normal north note notice novel nozzle number oak oar object observe ocean offer office oil old olive open \
            opera operate optic option orange orchard order organ orient origin other outer outlet oven over owner pack \
            packet pad paddle page paint pair palace pale panel pantry paper parcel park part party pass patch path patrol \
            pattern pause pave pay peak pear pedal peg pen pencil pending people pepper percent perform permit person phase \
            phone photo piano pick piece pier pile pillar pilot pin pine pipe pitch pivot place plain plan plane plant plate \
            plaza plinth plot plug plum plumb pocket pod point pole policy polish pond pontoon pool porch port portal post \
            pot pouch pound pour powder power practice prairie press price primary print prior prism privacy private prize \
            probe problem process produce profile program project prompt proof proper protect protest prove provide proxy \
            public publish pull pulley pump punch pupil pure purple purpose push put puzzle quarry quarter quartz quay queen \
            query queue quick quiet quilt quota quote rack radar radio radius rail rain raise rake ramp ranch range rank \
            rapid rate ratio raw reach react read ready real rear reason recall receipt receive recent recipe record recover \
            red reduce reed reel refer refine reflect refresh refuge refund region register regular relay release relief \
            reload remain remark remedy remind remote remove render renew rent repair repeat replace reply report rescue \
            research reserve reset reside resign resist resolve resort resource respect respond rest restore result resume \
            retail retain retire return reveal review revise revive reward ribbon rice rich ridge rifle right rigid rim ring \
            rinse riot ripe rise risk river road roast robe robot rock rod role roll roof room root rope rose rotor rough \
            round route routine row royal rubber rudder rug ruin rule run runway rural rust sack sacred saddle safe safety \
            sail saint salad salary sale salon salt salvage same sample sand sandal sash satin sauce sauna save saw scale \
            scan scar scarf scene scent schedule scheme school science scissor scoop scope score scout scrap screen screw \
            script scroll scrub sea seal seam search season seat second secret section sector secure seed seek segment select \
            self sell send senior sense sensor sentence separate series serious serve server service session set settle \
            seven several severe sew shade shadow shaft shake shallow shame shape share sharp shed sheep sheer sheet shelf \
            shell shelter shield shift shine ship shirt shock shoe shoot shop shore short shot shoulder shovel show shower \
            shred shrink shrub shut shutter shuttle shy sibling side siege sieve sift sigh sight sign signal silent silk \
            sill silver similar simple single sink siren sister sit site situate six size skate sketch ski skill skim skin \
            skip skirt skull sky slab slack slate sled sleep sleeve slice slide slight slim sling slip slit slope slot slow \
            small smart smash smell smile smith smoke smooth snack snap snare snatch snow soak soap soar social socket soda \
            sofa soft soil solar solder sole solid solo solve some son song soon soothe sore sort soul sound soup sour source \
            south space spade span spare spark sparse speak spear special species specific speck speed spell spend sphere \
            spice spider spike spill spin spine spiral spire spirit splash split spoil spoke sponge sponsor spool spoon sport \
            spot spout spray spread spring sprint sprout spruce spur spy squad square squash squat squeeze squid stable stack \
            stadium staff stage stain stair stake stale stalk stall stamp stand standard staple star starch stare stark start \
            state static station statue status stay steady steak steal steam steel steep steer stem step stereo stern stew \
            stick stiff still silt sting stink stir stitch stock stone stool stoop stop storage store storm story stout stove \
            straight strain strand strange strap straw stray streak stream street strength stress stretch strict stride \
            strike string strip stripe strive stroke stroll strong structure struggle strum strut stub stucco stuck stud \
            student studio study stuff stumble stump stun stunt style subject submit subtle subtract suburb subway succeed \
            such sudden suffer sugar suggest suit suite sulfur sum summary summer summit sun super supply support suppose \
            sure surf surface surge surplus surprise survey survive suspect suspend sustain swab swallow swamp swan swap \
            swarm sway swear sweat sweep sweet swell swift swim swing switch swivel sword symbol symptom sync syrup system \
            table tablet tackle tag tail tailor take tale talent talk tall tame tan tank tap tape target tariff task taste \
            taxi tea teach team tear tease tech tell temper temple tenant tend tender tennis tent term terminal terrace \
            terrain test text texture thank thaw theater theme theory therapy thermal thick thief thin thing think third \
            thirst thorn thorough those though thought thread threat three thresh threshold thrift thrill thrive throat \
            throne throng through throw thrust thumb thump thunder ticket tide tidy tie tier tiger tight tile till tilt \
            timber time tin tint tiny tip tire tissue title toast today toe together token toll tomato tomb tomorrow ton tone \
            tongs tongue tonight tool tooth top topic torch tornado torrent torso total touch tough tour tow toward towel \
            tower town toy trace track tract trade tradition traffic trail train trait tram tramp trance transit translate \
            trap trash travel tray tread treasure treat treaty tree trek tremor trench trend trial tribe trick trim trio \
            trip triple triumph trolley troop trophy trot trouble trough troupe trouser trout trowel truck true trump trunk \
            trust truth try tub tube tuck tuft tug tulip tumble tuna tune tunnel turban turbine turf turn turret turtle \
            tutor tweed tweet twelve twenty twice twig twilight twin twine twirl twist two type typical";
        for w in FALLBACK.split_whitespace() {
            set.insert(w.to_owned());
        }
    }
    set.into_iter().collect()
}

/// A query of `words` words from the vocabulary, cut to the 2,000-byte limit.
pub fn query_of(vocab: &[String], rng: &mut Rng, words: usize) -> String {
    if vocab.is_empty() || words == 0 {
        return String::new();
    }
    let q: Vec<&str> = (0..words).map(|_| vocab[rng.zipf(vocab.len())].as_str()).collect();
    let mut q = q.join(" ");
    q.truncate(1990);
    q
}

/// Inserts `n` consolidated memories with vectors into the store of `agent` (already created).
pub fn populate(
    engine: &Engine,
    agent: &str,
    n: usize,
    embedder: &dyn Embedder,
    vocab: &[String],
    rng: &mut Rng,
    log: &mut dyn FnMut(String),
) -> Result<(), String> {
    if n == 0 {
        return Ok(());
    }
    if vocab.is_empty() {
        return Err("vocabulary is empty".into());
    }
    let mut texts = Vec::with_capacity(n);
    for _ in 0..n {
        let s: Vec<&str> = (0..12).map(|_| vocab[rng.zipf(vocab.len())].as_str()).collect();
        texts.push(s.join(" "));
    }
    let t = Instant::now();
    let base_n = n.min(2_000);
    let mut base: Vec<Vec<f32>> = Vec::with_capacity(base_n);
    for chunk in texts[..base_n].chunks(16) {
        let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
        base.extend(embedder.embed(Purpose::Document, &refs).map_err(|e| e.to_string())?);
    }
    log(format!("embedded {base_n} documents in {:?}", t.elapsed()));
    let spec = embedder.space().clone();
    let store = engine
        .store(agent)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no store for {agent}"))?;
    let ids = SeqIds::new(5);
    let t = Instant::now();
    let mut done = 0;
    while done < n {
        let end = (done + 1000).min(n);
        let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
        let space = w
            .put_space(&EmbeddingSpace {
                id: 0,
                name: spec.space_name(),
                model: spec.model.clone(),
                weights_hash: spec.weights_hash.clone(),
                dims: spec.dims,
                pooling: spec.pooling.clone(),
                query_prefix: spec.query_prefix.clone(),
                doc_prefix: spec.doc_prefix.clone(),
                max_tokens: spec.max_tokens,
                code_center: spec.code_center.clone(),
                center_hash: agent_memory_core::model::vectors::center_hash(&spec.code_center),
                state: SpaceState::Active,
                created_at: 0,
            })
            .map_err(|e| e.to_string())?;
        let rows: Vec<_> = (done..end)
            .map(|i| {
                let mut m = mem(&ids, &texts[i], Kind::Fact, 1_000 + i as i64);
                m.memory.stage = Stage::Consolidated;
                m
            })
            .collect();
        let rids = w.insert_memories(&rows).map_err(|e| e.to_string())?;
        // C7a: indexed as the pipeline's round would (the store queues new memories).
        w.index_pending(u32::MAX).map_err(|e| e.to_string())?;
        let vecs: Vec<VectorWrite> = rids
            .iter()
            .enumerate()
            .map(|(k, rid)| {
                let i = done + k;
                let mut v = base[i % base_n].clone();
                if i >= base_n {
                    for x in v.iter_mut() {
                        *x += (rng.below(2001) as f32 - 1000.0) / 1000.0 * 0.02;
                    }
                    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                    v.iter_mut().for_each(|x| *x /= norm);
                }
                let code = centred_code(&v, &spec.code_center);
                VectorWrite {
                    memory: *rid,
                    vec: v,
                    code,
                }
            })
            .collect();
        let _ = w.put_vectors(space, &vecs).map_err(|e| e.to_string())?;
        w.commit().map_err(|e| e.to_string())?;
        done = end;
    }
    log(format!("populated {n} memories in {:?}", t.elapsed()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_and_query_of_never_panic_on_zero_or_empty_inputs() {
        let mut rng = Rng(0);
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.below(1), 0);
        assert_eq!(rng.zipf(0), 0);
        assert_eq!(rng.zipf(1), 0);
        assert!(rng.below(100) < 100);
        assert!(query_of(&[], &mut rng, 5).is_empty());
        let vocab = vocabulary();
        assert!(!vocab.is_empty());
        assert!(query_of(&vocab, &mut rng, 0).is_empty());
        assert!(!query_of(&vocab, &mut rng, 4).is_empty());
    }
}
