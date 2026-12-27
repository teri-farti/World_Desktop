use nnnoiseless::DenoiseState;

/// Time-domain normalized LMS with a delayed far-end reference. Runs on
/// the codec worker. RNNoise needs 480 samples even for 120-sample Opus.
pub struct Voice {
    weights: [f32; 256],
    history: Vec<f32>,
    cursor: usize,
    energy: f32,
    aec: bool,
    noise: Option<Box<DenoiseState<'static>>>,
}
impl Voice {
    pub fn new(aec: bool, noise: bool, delay_ms: usize) -> Self {
        Self {
            weights: [0.; 256],
            history: vec![0.; 257 + delay_ms.min(500) * 48],
            cursor: 0,
            energy: 0.,
            aec,
            noise: noise.then(DenoiseState::new),
        }
    }
    pub fn process(&mut self, near: &mut [f32; 480], far: &[f32; 480]) {
        if self.aec {
            let n = self.history.len();
            for (sample, reference) in near.iter_mut().zip(far) {
                self.history[self.cursor] = *reference;
                self.cursor = (self.cursor + 1) % n;
                let i = self.cursor;
                let old = self.history[i];
                let new = self.history[(i + 256) % n];
                self.energy = (self.energy + new * new - old * old).max(0.);
                let taps = self.history[i + 1..]
                    .iter()
                    .chain(self.history.iter())
                    .take(256);
                let echo: f32 = self
                    .weights
                    .iter()
                    .zip(taps.clone())
                    .map(|(w, x)| w * x)
                    .sum();
                let residual = (*sample - echo).clamp(-1., 1.);
                let alpha = 0.25 * residual / (0.01 + self.energy);
                for (w, x) in self.weights.iter_mut().zip(taps) {
                    *w = (*w + alpha * x).clamp(-2., 2.)
                }
                *sample = residual;
            }
        }
        if let Some(d) = self.noise.as_mut() {
            let input = near.map(|s| s * 32768.);
            d.process_frame(near, &input);
            for s in near {
                *s /= 32768.;
            }
        }
    }
}
#[test]
fn attenuates_echo() {
    let mut voice = Voice::new(true, false, 0);
    let far = std::array::from_fn(|i| (i as f32 * 0.13).sin() * 0.2);
    for _ in 0..10 {
        let mut near = far;
        voice.process(&mut near, &far)
    }
    let mut near = far;
    voice.process(&mut near, &far);
    assert!(near.iter().map(|x| x * x).sum::<f32>() < 0.5);
}
