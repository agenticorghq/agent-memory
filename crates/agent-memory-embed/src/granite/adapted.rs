use super::columns::{glu_columns, packed_for_glu, side_by_side};
use super::*;

/// One adapted pass over a batch, four steps per layer, applying runtime LoRA deltas without
/// mutating the shared embedding weights.
pub(super) struct AdaptedEncode {
    pub(super) model: Arc<Granite>,
    pub(super) adapter: Arc<SecondStageAdapter>,
    pub(super) spans: Vec<Range<usize>>,
}

pub(super) struct AdaptedRows {
    pub(super) x: Vec<f32>,
    /// Precomputed `x @ A` (`[count, rank]`) for the current step's LoRA projection so `Crew`
    /// column slices share `x @ A` without repeating it.
    pub(super) lora_mid: Vec<f32>,
    pub(super) count: usize,
    pub(super) input: PackedInput,
    pub(super) cls_states: Arc<Vec<Vec<f32>>>,
}

impl Granite {
    #[cfg(test)]
    pub(crate) fn wi_parts(&self, tokens: usize, most: usize) -> usize {
        self.layers[0].wi_act.parts(2 * tokens, most)
    }

    /// Attention of each sequence over itself, from the projections of all rows; for the CLS rows only in
    /// the last layer.
    fn attend(&self, l: &Layer, spans: &[Range<usize>], mut qkv: Vec<f32>, cls_only: bool) -> Vec<f32> {
        let h = self.hidden();
        let stride = 3 * h;
        let rope = if l.local { &self.local_rope } else { &self.global_rope };
        let rows = |span: &Range<usize>| if cls_only { 1 } else { span.len() };
        let mut out = vec![0.0f32; spans.iter().map(rows).sum::<usize>() * h];
        let mut scores = vec![0.0f32; spans.iter().map(Range::len).max().unwrap_or(0)];
        let mut at = 0;
        for span in spans {
            let own = &mut qkv[span.start * stride..span.end * stride];
            for (t, row) in own.chunks_exact_mut(stride).enumerate() {
                for head in row[..2 * h].chunks_exact_mut(self.head_dim) {
                    rope.apply_inplace(head, t);
                }
            }
            math::run(Attention {
                q: own,
                q_stride: stride,
                kv: own,
                kv_stride: stride,
                k_off: h,
                v_off: 2 * h,
                q_start: 0,
                q_count: rows(span),
                tokens: span.len(),
                h,
                head_dim: self.head_dim,
                scale: (self.head_dim as f32).powf(-0.5),
                half_window: l.local.then_some(self.half_window),
                out: &mut out[at * h..(at + rows(span)) * h],
                scores: &mut scores,
            });
            at += rows(span);
        }
        out
    }
}

impl AdaptedEncode {
    fn layer(&self, step: usize) -> Option<&Layer> {
        self.model.layers.get(step / 4)
    }

    fn normed(&self, x: &[f32], gain: &[f32]) -> Vec<f32> {
        let mut rows = x.to_vec();
        layer_norm(&mut rows, gain, self.model.norm_eps);
        rows
    }
}

impl Pass for AdaptedEncode {
    type State = AdaptedRows;

    fn parts(&self, step: usize, s: &AdaptedRows, most: usize) -> usize {
        let Some(l) = self.layer(step) else { return 0 };
        match step % 4 {
            0 => l.wqkv.parts(s.count, most),
            1 => l.wo.parts(s.count, most),
            2 => l.wi_act.parts(2 * s.count, most),
            _ => l.mlp_wo.parts(s.count, most),
        }
    }

    fn part(&self, step: usize, s: &AdaptedRows, part: usize, of: usize) -> Vec<f32> {
        let l = &self.model.layers[step / 4];
        let la = self.adapter.layer(step / 4);
        let add_lora_slice = |w: &PackedWeight, lora: Option<&crate::second_stage::LoraPair>, y: &mut [f32]| {
            if let Some(lora) = lora {
                let blocks = w.blocks();
                let tile_n = w.tile_n();
                let b_start = blocks * part / of;
                let b_end = blocks * (part + 1) / of;
                let width = (b_end - b_start) * tile_n;
                if width > 0 {
                    lora.add_mid_to_slice(&s.lora_mid, s.count, b_start * tile_n, width, y);
                }
            }
        };
        match step % 4 {
            0 => {
                let mut y = l.wqkv.columns(&s.input, s.count, part, of);
                add_lora_slice(&l.wqkv, la.and_then(|a| a.wqkv.as_ref()), &mut y);
                y
            }
            1 => {
                let mut y = l.wo.columns(&s.input, s.count, part, of);
                add_lora_slice(&l.wo, la.and_then(|a| a.wo.as_ref()), &mut y);
                y
            }
            2 => {
                if let Some(wi_lora) = la.and_then(|a| a.wi.as_ref()) {
                    let inter = l.wi_act.outputs();
                    let blocks = l.wi_act.blocks();
                    let tile_n = l.wi_act.tile_n();
                    let b_start = blocks * part / of;
                    let b_end = blocks * (part + 1) / of;
                    let col_start = b_start * tile_n;
                    let width = (b_end - b_start) * tile_n;
                    if width == 0 {
                        return Vec::new();
                    }
                    let mut act_pre = l.wi_act.columns(&s.input, s.count, part, of);
                    let mut gate_pre = l.wi_gate.columns(&s.input, s.count, part, of);
                    wi_lora.add_mid_to_glu_slice(&s.lora_mid, s.count, col_start, width, inter, &mut act_pre, &mut gate_pre);
                    math::run(math::Activate {
                        act: self.model.act,
                        rows: &mut act_pre,
                        bias: None,
                    });
                    for (a, g) in act_pre.iter_mut().zip(&gate_pre) {
                        *a *= *g;
                    }
                    act_pre
                } else {
                    glu_columns(&s.input, s.count, (&l.wi_act, &l.wi_gate), self.model.act, part, of)
                }
            }
            _ => {
                let mut y = l.mlp_wo.columns(&s.input, s.count, part, of);
                add_lora_slice(&l.mlp_wo, la.and_then(|a| a.mlp_wo.as_ref()), &mut y);
                y
            }
        }
    }

    fn next(&self, step: usize, s: &AdaptedRows, parts: Vec<Vec<f32>>) -> AdaptedRows {
        let layer_idx = step / 4;
        let (l, h) = (&self.model.layers[layer_idx], self.model.hidden());
        let la = self.adapter.layer(layer_idx);
        let out = side_by_side(parts, s.count);
        let mut cls_states = Arc::clone(&s.cls_states);
        let (x, lora_mid, count, input) = match step % 4 {
            0 => {
                let last = layer_idx + 1 == self.model.layers.len();
                let ctx = self.model.attend(l, &self.spans, out, last);
                let x = if last {
                    self.spans
                        .iter()
                        .flat_map(|span| &s.x[span.start * h..(span.start + 1) * h])
                        .copied()
                        .collect()
                } else {
                    s.x.clone()
                };
                let count = ctx.len() / h;
                let lora_mid = la
                    .and_then(|a| a.wo.as_ref())
                    .map(|wo_lora| wo_lora.project_a(&ctx, count))
                    .unwrap_or_default();
                let input = l.wo.packed(&ctx, count);
                (x, lora_mid, count, input)
            }
            1 => {
                let x: Vec<f32> = s.x.iter().zip(&out).map(|(a, b)| a + b).collect();
                let normed = self.normed(&x, &l.mlp_norm);
                let lora_mid = la
                    .and_then(|a| a.wi.as_ref())
                    .map(|wi_lora| wi_lora.project_a(&normed, s.count))
                    .unwrap_or_default();
                let input = packed_for_glu(&normed, s.count, &l.wi_act, &l.wi_gate);
                (x, lora_mid, s.count, input)
            }
            2 => {
                let lora_mid = la
                    .and_then(|a| a.mlp_wo.as_ref())
                    .map(|mlp_wo_lora| mlp_wo_lora.project_a(&out, s.count))
                    .unwrap_or_default();
                let input = l.mlp_wo.packed(&out, s.count);
                (s.x.clone(), lora_mid, s.count, input)
            }
            _ => {
                let x: Vec<f32> = s.x.iter().zip(&out).map(|(a, b)| a + b).collect();
                let last = layer_idx + 1 == self.model.layers.len();
                if layer_idx + self.adapter.num_states >= self.model.layers.len() {
                    let mut next_cls = (*s.cls_states).clone();
                    for (seq_idx, span) in self.spans.iter().enumerate() {
                        let row = if last { seq_idx } else { span.start };
                        let mut cls = x[row * h..(row + 1) * h].to_vec();
                        if last {
                            layer_norm(&mut cls, &self.model.final_norm, self.model.norm_eps);
                        }
                        normalize_state(&mut cls);
                        next_cls[seq_idx].extend_from_slice(&cls);
                    }
                    cls_states = Arc::new(next_cls);
                }
                let next_wqkv_lora = self.adapter.layer(layer_idx + 1).and_then(|a| a.wqkv.as_ref());
                let (lora_mid, input) = match self.layer(step + 1) {
                    Some(Layer {
                        attn_norm: Some(norm),
                        wqkv,
                        ..
                    }) => {
                        let n = self.normed(&x, norm);
                        let mid = next_wqkv_lora.map(|lora| lora.project_a(&n, s.count)).unwrap_or_default();
                        let inp = wqkv.packed(&n, s.count);
                        (mid, inp)
                    }
                    Some(next) => {
                        let mid = next_wqkv_lora.map(|lora| lora.project_a(&x, s.count)).unwrap_or_default();
                        let inp = next.wqkv.packed(&x, s.count);
                        (mid, inp)
                    }
                    None => (Vec::new(), PackedInput::new()),
                };
                (x, lora_mid, s.count, input)
            }
        };
        AdaptedRows {
            x,
            lora_mid,
            count,
            input,
            cls_states,
        }
    }
}
